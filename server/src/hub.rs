//! The open sockets (docs/CONTRACT.md §2 "Live enforcement", §4): who is behind each one, who
//! watches the cameras, and when each page gets its view.
//!
//! Lock order: the pairing book, then the hub, then the storage or the camera manager. So nothing
//! here touches the pairing book while it holds the hub's lock. The game is never locked together
//! with the hub, see `game::service`.

use std::collections::{BTreeMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::AbortHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until, timeout};

use crate::actions::dispatch;
use crate::auth::hash_token;
use crate::cams::manager::{first_host, own_address};
use crate::config::Config;
use crate::error::{ActionError, err};
use crate::storage::DeviceRow;
use crate::time::Wall;
use crate::views::render;
use crate::wire::{
    ActMsg, ClientMsg, ErrorMsg, Event, EventMsg, Notice, NoticeLevel, PongMsg, ServerMsg,
    StateMsg, ToastEvent, View, ViewName,
};
use crate::{App, Ctx};

pub mod cams;
mod players;

const SOCKETS_PER_ADDRESS: usize = 8;
const SOCKETS: usize = 128;
/// Of `SOCKETS`. Anybody can open these, so they must leave room for the GM and the paired screens.
const UNPAIRED_SOCKETS: usize = 32;
const MESSAGES_PER_SECOND: usize = 20;
const OPENS_PER_SECOND: usize = 2;
const ACT_ID_CHARS: usize = 16;
/// Messages that wait for a slow client, and actions that wait for a slow phone.
const MAX_QUEUE: usize = 64;
const MAX_NOTICES: usize = 50;
/// How long a socket may take to say goodbye.
const CLOSING: Duration = Duration::from_secs(1);
const SECOND: Duration = Duration::from_secs(1);
/// How often "last seen" is written while a page is open.
const TOUCH: Duration = Duration::from_secs(60);

// Close codes, §2.
const NORMAL: u16 = 1000;
const OVER_LIMIT: u16 = 1008;
const MALFORMED: u16 = 4400;
const NOT_AUTHENTICATED: u16 = 4401;
const NOT_ALLOWED: u16 = 4403;
const SILENT: u16 = 4408;
const REPLACED: u16 = 4409;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// No valid cookie for the wanted role.
    Anon,
    /// A screen that has a cookie but is not paired.
    Pairing,
    Device,
    Gm,
    Player,
}

impl Role {
    fn is_unpaired(self) -> bool {
        matches!(self, Role::Anon | Role::Pairing)
    }
}

/// The `?as=` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Want {
    Gm,
    Device,
    Player,
}

/// What a page brings along. No `Debug`: the tokens must not reach a log.
pub struct Hello {
    pub want: Want,
    pub device_token: Option<String>,
    pub gm_token: Option<String>,
    pub player_token: Option<String>,
    pub address: IpAddr,
    pub user_agent: String,
}

/// Who is behind a socket.
#[derive(Clone)]
pub struct ConnInfo {
    pub id: u64,
    pub role: Role,
    pub token_hash: Option<String>,
    pub device_id: Option<String>,
    pub gm_session_id: Option<String>,
    pub player_id: Option<String>,
    pub address: IpAddr,
    pub user_agent: String,
}

/// Whose view has changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The paired screens.
    Screens,
    Gm,
    /// Also the pages that wait for pairing.
    All,
}

pub enum Target {
    Device(String),
    /// Every paired screen and station.
    Screens,
    Gm,
    Player(String),
    Players,
    Conn(u64),
}

pub struct Hub {
    config: Arc<Config>,
    wall: Wall,
    /// Where the screens find this server; shown to the GM.
    address: String,
    /// Set by `start`.
    app: OnceLock<Weak<App>>,
    state: Mutex<State>,
    /// Tells `close_all` that a socket is gone.
    gone: Notify,
}

struct State {
    /// Oldest first.
    conns: Vec<Conn>,
    /// Of sockets and notices.
    last_id: u64,
    notices: VecDeque<Notice>,
    /// Like the setting. Kept here because `settle` also runs in a `Drop`, where the storage must
    /// not panic a second time.
    cams_enabled: bool,
    watching: bool,
    /// Since when nobody uses the cameras, while `watching` is still on.
    unused_since: Option<Instant>,
    ticker: Option<AbortHandle>,
    /// After `close_all`: what every new socket is closed with. Ends the debug streams as well.
    closed: watch::Sender<Option<u16>>,
}

struct Conn {
    hello: Hello,
    info: ConnInfo,
    /// The row of `info.device_id`, as of the last `refresh`.
    device: Option<DeviceRow>,
    /// A `/ws/cams` socket: it gets frames, and nothing else in here.
    cams: bool,
    /// The close code, once it is known. From then on the socket has no rights and gets no news.
    end: watch::Sender<Option<u16>>,
    /// The view may have changed since it was last sent.
    dirty: bool,
    /// Everything but the view.
    queue: VecDeque<ServerMsg>,
    /// Something is `dirty` or in the `queue`.
    wake: Arc<Notify>,
    /// The last `use_open`, while the station uses the cameras.
    using: Option<Instant>,
    /// Each `use_open` that counted.
    uses: Rate,
    touched: Instant,
}

/// The events of the last second, or of another time that is always the same.
#[derive(Default)]
pub(crate) struct Rate(VecDeque<Instant>);

impl Rate {
    /// Counts one more event, unless there were `max` within a second.
    pub(crate) fn allows(&mut self, max: usize, now: Instant) -> bool {
        self.allows_within(SECOND, max, now)
    }

    pub(crate) fn allows_within(&mut self, time: Duration, max: usize, now: Instant) -> bool {
        self.0.retain(|at| now.duration_since(*at) < time);
        if self.0.len() >= max {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

impl Conn {
    fn is_live(&self) -> bool {
        self.end.borrow().is_none()
    }

    /// The first code counts.
    fn end(&mut self, code: u16) {
        self.using = None;
        self.end.send_if_modified(|end| {
            let first = end.is_none();
            end.get_or_insert(code);
            first
        });
    }

    fn mark(&mut self) {
        self.dirty = true;
        self.wake.notify_one();
    }

    fn post(&mut self, message: ServerMsg) {
        // A client that is this far behind is about to be dropped.
        if self.queue.len() < MAX_QUEUE {
            self.queue.push_back(message);
            self.wake.notify_one();
        }
    }

    /// Looks up again who this is. A GM or player whose session has ended is closed.
    fn refresh(&mut self, app: &App) {
        if !self.is_live() {
            return;
        }
        let (info, device) = resolve(app, self.info.id, &self.hello);
        if self.info.role == Role::Gm && info.role != Role::Gm {
            // An expired session is still in the storage.
            if let Some(session) = &self.info.gm_session_id {
                app.auth.logout(session);
            }
            self.end(NOT_AUTHENTICATED);
            return;
        }
        if self.info.role == Role::Player && info.role != Role::Player {
            self.end(NOT_AUTHENTICATED);
            return;
        }
        if self.cams
            && let Some(code) = cams::refusal(&info, device.as_ref())
        {
            self.end(code);
            return;
        }
        self.info = info;
        if device.as_ref().is_none_or(|d| d.view != ViewName::Security) {
            self.using = None;
        }
        self.device = device;
    }

    /// Writes down when and where it was last seen.
    fn touch(&mut self, app: &App) {
        self.touched = Instant::now();
        let now = app.wall.ms() as f64 / 1000.0;
        if let Some(device) = &self.info.device_id {
            let address = self.info.address.to_string();
            app.storage.touch_device(device, now, &address);
        }
        if let Some(session) = &self.info.gm_session_id {
            app.storage.touch_gm_session(session, now);
        }
    }

    /// The id of the device, GM session or player, which may have only one socket of each kind.
    fn principal(&self) -> Option<(bool, Role, &str)> {
        let info = &self.info;
        let id = info.device_id.as_ref().or(info.gm_session_id.as_ref());
        let id = id.or(info.player_id.as_ref())?;
        Some((self.cams, info.role, id))
    }

    fn is_in(&self, scope: Scope) -> bool {
        match scope {
            Scope::Screens => self.info.role == Role::Device,
            Scope::Gm => self.info.role == Role::Gm,
            Scope::All => true,
        }
    }
}

/// Who holds these cookies now. There is no fallback to another role.
pub(crate) fn resolve(app: &App, id: u64, hello: &Hello) -> (ConnInfo, Option<DeviceRow>) {
    let mut info = ConnInfo {
        id,
        role: Role::Anon,
        token_hash: None,
        device_id: None,
        gm_session_id: None,
        player_id: None,
        address: hello.address,
        user_agent: hello.user_agent.clone(),
    };
    let mut device = None;
    match hello.want {
        Want::Gm => {
            if let Some(session) = app.auth.gm_session_for_token(hello.gm_token.as_deref()) {
                info.role = Role::Gm;
                info.token_hash = Some(session.token_hash);
                info.gm_session_id = Some(session.id);
            }
        }
        Want::Device => {
            if let Some(token) = hello.device_token.as_deref() {
                info.token_hash = Some(hash_token(token));
                device = app.auth.device_for_token(Some(token));
                info.device_id = device.as_ref().map(|device| device.id.clone());
                info.role = match device {
                    Some(_) => Role::Device,
                    None => Role::Pairing,
                };
            }
        }
        Want::Player => {
            let token = hello.player_token.as_deref();
            if let Some(id) = app.players.player_for_token(token) {
                info.role = Role::Player;
                info.token_hash = token.map(hash_token);
                info.player_id = Some(id);
            }
        }
    }
    (info, device)
}

impl State {
    fn live(&mut self) -> impl Iterator<Item = &mut Conn> {
        self.conns.iter_mut().filter(|conn| conn.is_live())
    }

    fn conn(&mut self, id: u64) -> Option<&mut Conn> {
        self.live().find(|conn| conn.info.id == id)
    }

    /// Whether one more socket from `address` stays within the caps. One that is closing counts
    /// only for its address, so refused sockets take no place away from others. For players see
    /// `has_room_for_player`.
    fn has_room(&self, address: IpAddr, role: Role) -> bool {
        let same = |conn: &&Conn| conn.info.role != Role::Player && conn.info.address == address;
        let live = || self.conns.iter().filter(|conn| conn.is_live());
        let unpaired = live().filter(|conn| conn.info.role.is_unpaired()).count();
        live().count() < SOCKETS
            && (!role.is_unpaired() || unpaired < UNPAIRED_SOCKETS)
            && (role == Role::Player
                || self.conns.iter().filter(same).count() < SOCKETS_PER_ADDRESS)
    }

    fn mark(&mut self, scope: Scope) {
        let concerned = self.live().filter(|conn| conn.is_in(scope));
        concerned.for_each(Conn::mark);
    }

    /// Closes the older sockets of every device, GM session and player that has more than one of a
    /// kind.
    fn close_replaced(&mut self) {
        for index in 1..self.conns.len() {
            let (older, newer) = self.conns.split_at_mut(index);
            let newer = &newer[0];
            if !newer.is_live() || newer.principal().is_none() {
                continue;
            }
            for conn in older {
                if conn.principal() == newer.principal() {
                    conn.end(REPLACED);
                }
            }
        }
    }
}

impl Hub {
    pub fn new(config: Arc<Config>, wall: Wall) -> Arc<Hub> {
        Arc::new(Hub {
            address: public_address(&config),
            config,
            wall,
            app: OnceLock::new(),
            state: Mutex::new(State {
                conns: Vec::new(),
                last_id: 0,
                notices: VecDeque::new(),
                cams_enabled: true,
                watching: false,
                unused_since: None,
                ticker: None,
                closed: watch::Sender::new(None),
            }),
            gone: Notify::new(),
        })
    }

    /// Starts the ticks, which end with `close_all`.
    pub(crate) fn start(&self, app: &Ctx) {
        let weak = self.app.get_or_init(|| Arc::downgrade(app)).clone();
        let mut ticks = interval(self.config.timings.gm_tick);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let ticker = tokio::spawn(async move {
            loop {
                ticks.tick().await;
                let Some(app) = weak.upgrade() else { return };
                app.hub.tick(&app);
            }
        });
        let mut state = self.state();
        state.cams_enabled = app.storage.get_settings().cams_enabled;
        state.ticker = Some(ticker.abort_handle());
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ------------------------------------------------------------ news

    /// The matching pages get their view, if it has changed.
    pub fn notify(&self, scope: Scope) {
        self.state().mark(scope);
    }

    /// After the view, if that has changed as well. Events may get lost.
    pub fn send_event(&self, target: Target, event: Event) {
        let mut state = self.state();
        let pages = state.live().filter(|conn| !conn.cams);
        let targeted = pages.filter(|conn| match &target {
            Target::Device(id) => conn.info.device_id.as_ref() == Some(id),
            Target::Screens => conn.info.role == Role::Device,
            Target::Gm => conn.info.role == Role::Gm,
            Target::Player(id) => conn.info.player_id.as_ref() == Some(id),
            Target::Players => conn.info.role == Role::Player,
            Target::Conn(id) => conn.info.id == *id,
        });
        for conn in targeted {
            conn.post(ServerMsg::Event(EventMsg { e: event.clone() }));
        }
    }

    pub(crate) fn toast(&self, target: Target, code: &str, params: &[(&str, String)]) {
        let event = ToastEvent {
            code: code.into(),
            params: to_map(params),
        };
        self.send_event(target, Event::Toast(event));
    }

    /// Keeps a notice for the GM until it is dismissed.
    pub(crate) fn add_notice(&self, code: &str, params: &[(&str, String)]) {
        let mut state = self.state();
        state.last_id += 1;
        let notice = Notice {
            id: state.last_id.to_string(),
            level: match code {
                "gm.notice.cam_moved" => NoticeLevel::Info,
                _ => NoticeLevel::Warn,
            },
            code: code.into(),
            params: to_map(params),
            at: self.wall.ms(),
        };
        if state.notices.len() == MAX_NOTICES {
            state.notices.pop_front();
        }
        state.notices.push_back(notice);
        state.mark(Scope::Gm);
    }

    pub(crate) fn dismiss_notice(&self, id: &str) {
        let mut state = self.state();
        state.notices.retain(|notice| notice.id != id);
        state.mark(Scope::Gm);
    }

    /// Oldest first.
    pub(crate) fn notices(&self) -> Vec<Notice> {
        self.state().notices.iter().cloned().collect()
    }

    pub(crate) fn address(&self) -> &str {
        &self.address
    }

    // ------------------------------------------------------------ rights

    /// After any change to this device: approved, changed or revoked.
    pub fn reauth_device(&self, device_id: &str) {
        // Right after the approval its socket does not know the device yet.
        self.reauth(|info| {
            info.role == Role::Pairing || info.device_id.as_deref() == Some(device_id)
        });
    }

    /// After the end of these sessions.
    pub fn reauth_gm(&self, session_ids: &[String]) {
        self.reauth(|info| {
            let session = info.gm_session_id.as_ref();
            session.is_some_and(|id| session_ids.contains(id))
        });
    }

    /// After a change that concerns everybody, such as `cams_enabled`.
    pub fn reauth_all(&self) {
        self.reauth(|_| true);
    }

    fn reauth(&self, concerns: impl Fn(&ConnInfo) -> bool) {
        let Some(app) = self.app.get().and_then(Weak::upgrade) else {
            return;
        };
        let mut state = self.state();
        state.cams_enabled = app.storage.get_settings().cams_enabled;
        for conn in state.live().filter(|conn| concerns(&conn.info)) {
            conn.refresh(&app);
            conn.mark();
        }
        state.close_replaced();
        self.settle(&app, &mut state);
        state.mark(Scope::Gm);
    }

    /// Who it is at this moment, and whether it uses the cameras. `None` once it is closed.
    fn current(&self, app: &App, id: u64) -> Option<(ConnInfo, bool)> {
        let mut state = self.state();
        state.conn(id)?.refresh(app);
        let conn = state.conn(id)?;
        Some((conn.info.clone(), conn.using.is_some()))
    }

    // ------------------------------------------------------------ using and watching

    /// Whether any station watches the cameras.
    pub fn watching(&self) -> bool {
        self.state().watching
    }

    pub fn device_online(&self, device_id: &str) -> bool {
        let mut state = self.state();
        let pages = state.live().filter(|conn| !conn.cams);
        let mut devices = pages.filter_map(|conn| conn.info.device_id.as_ref());
        devices.any(|id| id == device_id)
    }

    pub(crate) fn set_using(&self, app: &Ctx, id: u64, using: bool) {
        let mut state = self.state();
        let Some(conn) = state.conn(id) else { return };
        let now = Instant::now();
        // Never the end: the station would stay "using" after its monitor closed.
        if using && !conn.uses.allows(OPENS_PER_SECOND, now) {
            return;
        }
        conn.using = using.then_some(now);
        // Its view may have changed since the action was allowed.
        conn.refresh(app);
        conn.mark();
        self.settle(app, &mut state);
    }

    /// Works out `watching` after any change to who uses the cameras. Must not touch the storage,
    /// see `State::cams_enabled`.
    fn settle(&self, app: &Ctx, state: &mut State) {
        let now = Instant::now();
        let debounce = self.config.timings.watch_off_debounce;
        let using = state.live().any(|conn| conn.using.is_some());
        if using {
            state.unused_since = None;
        } else if state.watching && state.unused_since.is_none() {
            state.unused_since = Some(now);
            let app = app.clone();
            tokio::spawn(async move {
                sleep(debounce).await;
                app.hub.settle(&app, &mut app.hub.state());
            });
        }
        let still = |since: Instant| now < since + debounce;
        let allowed = state.cams_enabled && !app.game.blocks_watching();
        let watching = allowed && (using || state.unused_since.is_some_and(still));
        if watching == state.watching {
            return;
        }
        state.watching = watching;
        state.unused_since = None;
        // Under the lock, so that two changes reach the lights in the right order.
        app.cams.set_watching(watching);
        state.mark(Scope::All);
    }

    // ------------------------------------------------------------ ticks

    fn tick(&self, app: &Ctx) {
        let now = Instant::now();
        let timings = &self.config.timings;
        let mut waiting = Vec::new();
        {
            let mut state = self.state();
            for conn in state.live() {
                if conn.info.role == Role::Gm {
                    conn.refresh(app);
                }
                let too_old = |at| now.duration_since(at) >= timings.use_timeout;
                if conn.using.is_some_and(too_old) {
                    conn.using = None;
                    conn.mark();
                }
                if conn.is_live() && now.duration_since(conn.touched) >= TOUCH {
                    conn.touch(app);
                }
                if conn.info.role == Role::Pairing {
                    waiting.extend(conn.info.token_hash.clone());
                }
            }
            self.settle(app, &mut state);
        }

        let (changed, window_ended) = {
            let book = app.auth.pairing.lock();
            let mut book = book.unwrap_or_else(PoisonError::into_inner);
            // Not on every tick: the pages show when the code ends.
            let soon = now + timings.pairing_ttl / 2;
            let mut ending = book.pending();
            ending.retain(|p| p.expires < soon && waiting.contains(&p.token_hash));
            for pending in &ending {
                book.keep_alive(&pending.token_hash, now);
            }
            let expired = book.expire(now);
            let window_ended = expired && book.window_until(now).is_none();
            (expired || !ending.is_empty(), window_ended)
        };
        // Always for the GM: frame rates, batteries and the like.
        self.notify(if changed { Scope::All } else { Scope::Gm });
        if window_ended {
            self.toast(Target::Gm, "gm.toast.pairing_closed", &[]);
        }
    }

    // ------------------------------------------------------------ sockets

    /// Whether one more socket from `address` stays within the caps. Reserves nothing, so
    /// `register` looks again.
    pub fn admit(&self, address: IpAddr, role: Role) -> bool {
        self.state().has_room(address, role)
    }

    /// Closes every socket with `code`, also those that come later, and ends the ticks. Returns
    /// when they are gone.
    pub async fn close_all(&self, code: u16) {
        {
            let mut state = self.state();
            state.closed.send_replace(Some(code));
            if let Some(ticker) = state.ticker.take() {
                ticker.abort();
            }
            state.live().for_each(|conn| conn.end(code));
        }
        loop {
            // Before the look, so that nothing is missed in between.
            let gone = self.gone.notified();
            if self.state().conns.is_empty() {
                return;
            }
            gone.await;
        }
    }

    fn register(&self, app: &Ctx, hello: Hello, cams: bool) -> Line {
        let mut state = self.state();
        state.last_id += 1;
        let id = state.last_id;
        let (info, device) = resolve(app, id, &hello);
        // Handshakes at the same time all passed `admit`.
        let player = info.player_id.as_deref();
        let has_room = state.has_room(info.address, info.role)
            && player.is_none_or(|id| state.has_room_for_player(id));
        let over = (!has_room).then_some(OVER_LIMIT);
        let closed = *state.closed.borrow();
        let no_right = if cams {
            cams::refusal(&info, device.as_ref())
        } else {
            // The session has ended since the upgrade was allowed.
            let gone = hello.want == Want::Player && info.role != Role::Player;
            gone.then_some(NOT_AUTHENTICATED)
        };
        let address = info.address.to_string();
        let mut conn = Conn {
            hello,
            info,
            device: device.clone(),
            cams,
            end: watch::Sender::new(closed.or(over).or(no_right)),
            dirty: true,
            queue: VecDeque::new(),
            wake: Arc::default(),
            using: None,
            uses: Rate::default(),
            touched: Instant::now(),
        };
        let live = conn.is_live();
        if live {
            conn.touch(app);
        }
        let line = Line {
            app: app.clone(),
            id,
            anon: conn.info.role == Role::Anon,
            wake: conn.wake.clone(),
            end: conn.end.subscribe(),
        };
        state.conns.push(conn);
        state.close_replaced();
        self.settle(app, &mut state);
        state.mark(Scope::Gm);
        drop(state);

        // Once for each new address, not on every connect.
        let known = |known: &Option<String>| known.as_ref() == Some(&address);
        let moved = |d: &DeviceRow| !known(&d.address) && !known(&d.approved_address);
        if let Some(device) = device.filter(moved).filter(|_| live) {
            let params = [("name", device.name), ("address", address)];
            self.add_notice("gm.notice.device_address_changed", &params);
        }
        line
    }

    /// Runs one `/ws` connection.
    pub async fn serve_state(self: Arc<Self>, ctx: Ctx, ws: WebSocket, hello: Hello) {
        let (mut sink, mut stream) = ws.split();
        let line = self.register(&ctx, hello, false);
        let (acts, waiting) = mpsc::channel(MAX_QUEUE);
        // Side by side, so that neither a client that does not read nor an action that waits for a
        // phone holds up the rest.
        let code = tokio::select! {
            // A socket that has ended gets its own code, whatever its client sends.
            biased;
            code = line.ended() => code,
            code = self.read(&line, &mut stream, acts) => code,
            () = self.write(&line, &mut sink) => None,
            () = self.act(&line, waiting) => None,
        };
        if let Some(code) = code {
            self.close(&line, sink, stream, code).await;
        }
    }

    async fn close(
        &self,
        line: &Line,
        mut sink: SplitSink<WebSocket, Message>,
        mut stream: SplitStream<WebSocket>,
        code: u16,
    ) {
        self.end(&line.app, line.id, code);
        let goodbye = async {
            let reason = "".into();
            let frame = Message::Close(Some(CloseFrame { code, reason }));
            if sink.send(frame).await.is_ok() {
                // Up to the answer: closing with unread messages could take the code away.
                while let Some(Ok(_)) = stream.next().await {}
            }
        };
        let _ = timeout(CLOSING, goodbye).await;
    }

    fn end(&self, app: &Ctx, id: u64, code: u16) {
        let mut state = self.state();
        if let Some(conn) = state.conn(id) {
            conn.end(code);
        }
        self.settle(app, &mut state);
        state.mark(Scope::Gm);
    }

    fn post(&self, id: u64, message: ServerMsg) {
        if let Some(conn) = self.state().conn(id) {
            conn.post(message);
        }
    }

    fn refuse(&self, id: u64, error: &ActionError, act_id: Option<String>) {
        let error = ErrorMsg {
            code: error.code.into(),
            r#ref: act_id,
        };
        self.post(id, ServerMsg::Error(error));
    }

    /// Reads until the client goes (`None`) or has to be closed.
    async fn read(
        &self,
        line: &Line,
        stream: &mut SplitStream<WebSocket>,
        acts: mpsc::Sender<ActMsg>,
    ) -> Option<u16> {
        let timings = &self.config.timings;
        let opened = Instant::now();
        let mut pinged = opened;
        let mut rate = Rate::default();
        loop {
            let message = tokio::select! {
                message = stream.next() => message?.ok()?,
                () = sleep_until(pinged + timings.ws_ping_timeout) => return Some(SILENT),
                () = sleep_until(opened + timings.anon_idle), if line.anon => return Some(NORMAL),
            };
            if !rate.allows(MESSAGES_PER_SECOND, Instant::now()) {
                return Some(OVER_LIMIT);
            }
            let text = match message {
                Message::Text(text) => text,
                Message::Binary(_) => return Some(MALFORMED),
                // The library answers them.
                Message::Ping(_) | Message::Pong(_) | Message::Close(_) => continue,
            };
            match parse(&text) {
                None => return Some(MALFORMED),
                Some(Ok(ClientMsg::Ping(_))) => {
                    pinged = Instant::now();
                    let now = self.wall.ms();
                    self.post(line.id, ServerMsg::Pong(PongMsg { now }));
                }
                Some(Ok(ClientMsg::Act(act))) => {
                    if let Err(full) = acts.try_send(act) {
                        let act_id = full.into_inner().id;
                        self.refuse(line.id, &err("err.rate_limited"), act_id);
                    }
                }
                Some(Err(act_id)) => self.refuse(line.id, &err("err.bad_request"), act_id),
            }
        }
    }

    /// Does the actions of one client, one after the other.
    async fn act(&self, line: &Line, mut waiting: mpsc::Receiver<ActMsg>) {
        while let Some(act) = waiting.recv().await {
            let (app, id) = (line.app.clone(), line.id);
            // A task of its own: once started, an action is finished, also when the client goes.
            let action = tokio::spawn(async move {
                match app.hub.current(&app, id) {
                    Some((info, _)) => dispatch(&app, &info, act.a).await,
                    None => Ok(()),
                }
            });
            if let Err(error) = action.await.expect("an action panicked") {
                self.refuse(line.id, &error, act.id);
            }
        }
    }

    /// Sends until the connection breaks or the client does not take anything for too long.
    async fn write(&self, line: &Line, sink: &mut SplitSink<WebSocket, Message>) {
        let timings = &self.config.timings;
        let mut last: Option<View> = None;
        let mut next_state = Instant::now();
        loop {
            let message = match self.next_job(line.id, next_state) {
                Job::Wait(until) => {
                    tokio::select! {
                        () = line.wake.notified() => {}
                        () = sleep_until(until.unwrap_or(next_state)), if until.is_some() => {}
                    }
                    continue;
                }
                Job::Send(message) => *message,
                Job::State => {
                    // `None`: it is being closed.
                    let Some((info, using)) = self.current(&line.app, line.id) else {
                        continue;
                    };
                    let view = render(&line.app, &info, using);
                    if last.as_ref() == Some(&view) {
                        continue;
                    }
                    last = Some(view.clone());
                    next_state = Instant::now() + timings.coalesce;
                    let now = self.wall.ms();
                    ServerMsg::State(StateMsg { now, v: view })
                }
            };
            let text = serde_json::to_string(&message).expect("a message is always valid JSON");
            let sent = timeout(timings.blocked_send, sink.send(Message::text(text)));
            if !matches!(sent.await, Ok(Ok(()))) {
                return;
            }
        }
    }

    fn next_job(&self, id: u64, next_state: Instant) -> Job {
        let mut state = self.state();
        let Some(conn) = state.conn(id) else {
            return Job::Wait(None);
        };
        let event = matches!(conn.queue.front(), Some(ServerMsg::Event(_)));
        // An event never comes before the state it belongs to.
        if conn.dirty && (event || next_state <= Instant::now()) {
            conn.dirty = false;
            return Job::State;
        }
        match conn.queue.pop_front() {
            Some(message) => Job::Send(Box::new(message)),
            None => Job::Wait(conn.dirty.then_some(next_state)),
        }
    }
}

/// What a connection does next.
enum Job {
    State,
    Send(Box<ServerMsg>),
    /// For news, at most until the time given.
    Wait(Option<Instant>),
}

/// A registered socket. It is taken off the list when this is dropped, however its task ends.
struct Line {
    app: Ctx,
    id: u64,
    anon: bool,
    wake: Arc<Notify>,
    end: watch::Receiver<Option<u16>>,
}

impl Line {
    /// Waits for the close code.
    async fn ended(&self) -> Option<u16> {
        let mut end = self.end.clone();
        let code = end.wait_for(Option::is_some).await.ok()?;
        *code
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let hub = &self.app.hub;
        let mut state = hub.state();
        state.conns.retain(|conn| conn.info.id != self.id);
        hub.settle(&self.app, &mut state);
        state.mark(Scope::Gm);
        hub.gone.notify_waiters();
    }
}

/// `None` when it is not one of our messages at all. An error is an act or ping that is not valid,
/// with its id.
fn parse(text: &str) -> Option<Result<ClientMsg, Option<String>>> {
    let value: Value = serde_json::from_str(text).ok()?;
    if !matches!(value["t"].as_str(), Some("act" | "ping")) {
        return None;
    }
    let act_id = value["id"].as_str().map(str::to_owned);
    let act_id = act_id.filter(|id| id.chars().count() <= ACT_ID_CHARS);
    Some(match serde_json::from_value(value) {
        Ok(ClientMsg::Act(act)) if act.validate().is_err() => Err(act_id),
        Ok(message) => Ok(message),
        Err(_) => Err(act_id),
    })
}

fn to_map(params: &[(&str, String)]) -> BTreeMap<String, String> {
    let owned = |(key, value): &(&str, String)| ((*key).to_owned(), value.clone());
    params.iter().map(owned).collect()
}

/// `AUI_PUBLIC_ADDRESS`, or the address and port on the LAN.
fn public_address(config: &Config) -> String {
    if !config.public_address.is_empty() {
        return config.public_address.clone();
    }
    let mut address: SocketAddr = config.lan_bind;
    if address.ip().is_unspecified()
        && let Some(own) = own_address(first_host(config.lan_cidr))
    {
        address.set_ip(own.into());
    }
    address.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Handshakes at the same time all pass `admit`; `register` has the last word.
    #[tokio::test]
    async fn over_the_cap_replaces_nobody() {
        let dir = std::env::temp_dir().join(format!("aui-over-the-cap-{}", std::process::id()));
        let app = crate::build(Config::for_test(&dir)).await.unwrap();
        let address = IpAddr::from([127, 0, 0, 1]);
        let token = "token".to_owned();
        app.storage.add_device(&DeviceRow {
            id: "id".into(),
            token_hash: hash_token(&token),
            name: "Hall".into(),
            view: ViewName::Security,
            max_fps: 15,
            low_motion: false,
            created_at: 1.0,
            last_seen_at: 1.0,
            address: Some(address.to_string()),
            approved_address: Some(address.to_string()),
        });
        let register = |device_token: Option<&String>| {
            let hello = Hello {
                want: Want::Device,
                device_token: device_token.cloned(),
                gm_token: None,
                player_token: None,
                address,
                user_agent: String::new(),
            };
            app.hub.register(&app, hello, false)
        };
        let first = register(Some(&token));
        let others: Vec<Line> = (1..SOCKETS_PER_ADDRESS).map(|_| register(None)).collect();
        assert!(!app.hub.admit(address, Role::Device));
        let over = register(Some(&token));
        assert_eq!(*over.end.borrow(), Some(OVER_LIMIT));
        assert_eq!(*first.end.borrow(), None);
        assert!(others.iter().all(|line| line.end.borrow().is_none()));

        drop(first);
        assert!(!app.hub.device_online("id"));
        drop((others, over));
        app.hub.close_all(NORMAL).await;
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rate_is_per_second() {
        let mut rate = Rate::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(rate.allows(2, at(0)));
        assert!(rate.allows(2, at(900)));
        assert!(!rate.allows(2, at(999)));
        // The refused one did not count.
        assert!(rate.allows(2, at(1000)));
        assert!(!rate.allows(2, at(1899)));
        assert!(rate.allows(2, at(1900)));
    }

    #[test]
    fn address_shown_to_the_gm() {
        let mut config = Config::for_test(std::path::Path::new("unused"));
        config.lan_bind = "127.0.0.1:8740".parse().unwrap();
        assert_eq!(public_address(&config), "127.0.0.1:8740");
        config.public_address = "192.168.1.5:8740".into();
        assert_eq!(public_address(&config), "192.168.1.5:8740");
    }
}
