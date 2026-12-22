use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::serve::ListenerExt;
use tokio::net::TcpListener;
use tokio::signal;
use tokio::task::JoinSet;
use tokio::time::timeout;

pub mod actions;
pub mod auth;
pub mod cams;
pub mod config;
pub mod error;
pub mod game;
pub mod http;
pub mod hub;
pub mod players;
pub mod push;
pub mod storage;
pub mod time;
pub mod views;
pub mod wire;

use auth::Auth;
use cams::discovery::Discovery;
use cams::manager::{CamManager, ChangeKind};
use config::Config;
use game::service::GameService;
pub use http::{lan_router, public_router};
use hub::{Hub, Scope};
use players::Players;
use push::{HttpSender, Push, PushSender};
use storage::Storage;
use time::Wall;

pub type BoxErr = Box<dyn std::error::Error + Send + Sync>;

/// The database, in the data folder.
pub const DATABASE: &str = "aui.sqlite3";

const SHUTDOWN: Duration = Duration::from_secs(5);
/// WebSocket close code "service restart": the pages connect again.
const RESTART: u16 = 1012;

/// Everything a request needs.
pub struct App {
    pub config: Arc<Config>,
    pub wall: Wall,
    pub storage: Arc<Storage>,
    pub auth: Arc<Auth>,
    pub hub: Arc<Hub>,
    pub cams: Arc<CamManager>,
    pub game: GameService,
    pub players: Players,
    pub push: Push,
    /// `None` when it could not start, and after `shutdown`.
    discovery: Mutex<Option<Discovery>>,
}

pub type Ctx = Arc<App>;

/// Opens the storage and starts the cameras. Set up `tracing` first: a new server logs its setup
/// token here.
pub async fn build(config: Config) -> Result<Ctx, BoxErr> {
    let mut sender: Option<Arc<dyn PushSender>> = None;
    if !config.vapid_subject.is_empty() {
        match HttpSender::new() {
            Ok(http) => sender = Some(Arc::new(http)),
            // The game goes on without.
            Err(_) => tracing::warn!("push is off: no https, are the system's certificates there?"),
        }
    }
    build_with(config, sender).await
}

/// `build`, with another way to the push services, or none: then push is off.
pub async fn build_with(
    config: Config,
    sender: Option<Arc<dyn PushSender>>,
) -> Result<Ctx, BoxErr> {
    let config = Arc::new(config);
    let wall = Wall::new();
    std::fs::create_dir_all(&config.data_dir)?;
    let storage = Arc::new(Storage::open(&config.data_dir.join(DATABASE))?);
    storage.delete_expired_gm_sessions(wall.ms() as f64 / 1000.0);
    let auth = Arc::new(Auth::new(storage.clone(), config.clone(), wall.clone()));
    let hub = Hub::new(config.clone(), wall.clone());
    let (changed, noticed) = (hub.clone(), hub.clone());
    let cams = CamManager::new(
        storage.clone(),
        config.clone(),
        wall.clone(),
        Box::new(move |kind| {
            changed.notify(match kind {
                ChangeKind::Tiles => Scope::Screens,
                ChangeKind::Gm => Scope::Gm,
            });
        }),
        Box::new(move |code, params| {
            tracing::info!(?params, "{code}");
            noticed.add_notice(code, &params);
        }),
    );
    cams.start().await;
    // Without it phones can still be added by address.
    let discovery = Discovery::start(cams.clone(), config.clone())
        .inspect_err(|error| tracing::warn!("cannot look for phones on the network: {error}"))
        .ok();
    let game = GameService::load(storage.clone(), wall.clone());
    let players = Players::new(storage.clone(), &game);
    let push = match sender {
        Some(sender) => Push::new(storage.clone(), config.vapid_subject.clone(), sender),
        None => Push::off(storage.clone()),
    };
    let ctx = Arc::new(App {
        config,
        wall,
        storage,
        auth,
        hub,
        cams,
        game,
        players,
        push,
        discovery: Mutex::new(discovery),
    });
    ctx.hub.start(&ctx);
    GameService::spawn_timer(ctx.clone());
    Ok(ctx)
}

/// Serves until ctrl-c or SIGTERM.
pub async fn run(config: Config) -> Result<(), BoxErr> {
    // Before `build`: a second copy ends here, before it replaces the setup token of the running
    // server or takes its phones.
    let lan = bind(config.lan_bind).await?;
    let public = match config.public_bind {
        Some(address) => Some(bind(address).await?),
        None => None,
    };
    let ctx = build(config).await?;
    let mut servers = JoinSet::new();
    servers.spawn(serve(lan, lan_router(ctx.clone())));
    if let Some(public) = public {
        servers.spawn(serve(public, public_router(ctx.clone())));
    }
    stop_signal().await;
    tracing::info!("stopping");
    // Closes the listeners; requests under way go on in tasks of their own.
    servers.shutdown().await;
    shutdown(&ctx).await;
    Ok(())
}

async fn bind(address: SocketAddr) -> Result<TcpListener, BoxErr> {
    let listener = TcpListener::bind(address).await;
    let listener = listener.map_err(|error| format!("cannot listen on {address}: {error}"))?;
    tracing::info!("listening on http://{address}");
    Ok(listener)
}

async fn serve(listener: TcpListener, router: Router) {
    // A camera frame must not wait for the page to confirm the one before. Without it all still
    // works, only later.
    let listener = listener.tap_io(|tcp| {
        let _ = tcp.set_nodelay(true);
    });
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    // Never an error: axum tries a failed accept again.
    let _ = axum::serve(listener, service).await;
}

async fn stop_signal() {
    let ctrl_c = async { signal::ctrl_c().await.expect("cannot wait for ctrl-c") };
    #[cfg(unix)]
    {
        let terminate = signal::unix::signal(signal::unix::SignalKind::terminate());
        let mut terminate = terminate.expect("cannot wait for SIGTERM");
        tokio::select! {
            () = ctrl_c => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
}

/// Lights off, sockets and phones closed; takes about 5 s at most. The storage closes with the
/// last `Ctx`, and every write in it is complete anyway.
pub async fn shutdown(ctx: &Ctx) {
    ctx.game.stop_timer();
    let discovery = ctx.discovery.lock();
    let discovery = discovery.unwrap_or_else(PoisonError::into_inner).take();
    // At the same time: `cams.stop` does the lights and the video in one go, and a phone or a page
    // that hangs must not hold up the others.
    let all = async {
        tokio::join!(
            async {
                if let Some(discovery) = discovery {
                    discovery.stop().await;
                }
            },
            ctx.cams.stop(),
            ctx.hub.close_all(RESTART),
        )
    };
    if timeout(SHUTDOWN, all).await.is_err() {
        tracing::warn!("stopped without waiting for everything to close");
    }
}
