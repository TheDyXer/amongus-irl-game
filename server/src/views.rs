//! What each page shows (docs/CONTRACT.md §4 "Views"). Only `gm` reads anything of the GM's.

use std::sync::PoisonError;

use tokio::time::Instant;

use crate::App;
use crate::auth::{PairingBook, Pending, hint_from_user_agent};
use crate::hub::{ConnInfo, Role};
use crate::storage::{DeviceRow, GmSessionRow};
use crate::wire::{
    DeviceInfo, DeviceSelf, GmSession, GmView, HelloView, MaxFps, Monitor, MonitorMode,
    PairingState, PairingView, PendingPairing, PlayerView, ScreenBody, ScreenView, SecurityBody,
    ServerInfo, SpectatorBody, View, ViewName,
};

/// The view for this connection, as things are now.
pub fn render(ctx: &App, conn: &ConnInfo, using: bool) -> View {
    match conn.role {
        Role::Anon => View::Hello(HelloView {
            lang: ctx.storage.get_settings().lang,
        }),
        Role::Pairing => View::Pairing(pairing(ctx, conn)),
        Role::Device => {
            let device = conn.device_id.as_deref();
            match device.and_then(|id| ctx.storage.device(id)) {
                Some(device) => View::Screen(screen(ctx, device, using)),
                // Revoked a moment ago.
                None => View::Pairing(pairing(ctx, conn)),
            }
        }
        Role::Gm => View::Gm(gm(ctx, conn)),
        Role::Player => {
            let id = conn.player_id.as_deref().unwrap_or_default();
            let settings = ctx.storage.get_settings();
            match ctx.game.read(|game| game.player_view(id)) {
                Some((me, phase)) => View::Player(PlayerView {
                    lang: settings.lang,
                    volume: settings.volume,
                    me,
                    phase,
                }),
                // Gone a moment ago: the socket is about to be closed.
                None => View::Hello(HelloView {
                    lang: settings.lang,
                }),
            }
        }
    }
}

/// The request of the screen with this cookie, while the window is open.
pub(crate) fn waiting(book: &PairingBook, token_hash: &str, now: Instant) -> Option<Pending> {
    book.window_until(now)?;
    let mut pending = book.pending().into_iter();
    pending.find(|p| p.token_hash == token_hash && p.expires > now)
}

fn pairing(ctx: &App, conn: &ConnInfo) -> PairingView {
    let request = {
        let book = ctx.auth.pairing.lock();
        let book = book.unwrap_or_else(PoisonError::into_inner);
        let hash = conn.token_hash.as_deref();
        hash.and_then(|hash| waiting(&book, hash, Instant::now()))
    };
    PairingView {
        status: match request {
            Some(_) => PairingState::Pending,
            None => PairingState::Closed,
        },
        expires_at: request.as_ref().map(|r| ctx.wall.ms_at(r.expires)),
        code: request.map(|r| r.code),
        lang: ctx.storage.get_settings().lang,
    }
}

fn screen(ctx: &App, device: DeviceRow, using: bool) -> ScreenView {
    let settings = ctx.storage.get_settings();
    // Before the game is locked, see `game::service`.
    let watching = ctx.hub.watching();
    let mut tiles = ctx.cams.tiles();
    let body = ctx.game.read(|game| {
        let from_game = game.monitor_override();
        let (mode, ends_at) = from_game.unwrap_or(if settings.cams_enabled {
            (MonitorMode::Cams, None)
        } else {
            (MonitorMode::CamsOff, None)
        });
        // While the comms are down the wall keeps its layout, full of static.
        if !settings.cams_enabled || mode == MonitorMode::Meeting {
            tiles.clear();
        }
        let monitor = Monitor {
            mode,
            tiles,
            ends_at,
        };
        // The hub may not know of the change yet.
        let watching = watching && !game.blocks_watching();
        let shown = game.screen_game(device.view, &ctx.config.public_url);
        match device.view {
            ViewName::Security => ScreenBody::Security(SecurityBody {
                monitor,
                watching,
                using,
                game: shown,
            }),
            ViewName::Spectator => ScreenBody::Spectator(SpectatorBody {
                monitor,
                watching,
                game: shown,
            }),
            ViewName::Comms => ScreenBody::Comms(game.comms_body()),
            ViewName::Emergency => ScreenBody::Emergency(game.emergency_body()),
        }
    });
    ScreenView {
        body,
        device: DeviceSelf {
            max_fps: max_fps(&device),
            id: device.id,
            name: device.name,
            low_motion: device.low_motion,
        },
        lang: settings.lang,
        volume: settings.volume,
    }
}

fn gm(ctx: &App, conn: &ConnInfo) -> GmView {
    let now = Instant::now();
    let (window_until, mut pending) = {
        let book = ctx.auth.pairing.lock();
        let book = book.unwrap_or_else(PoisonError::into_inner);
        (book.window_until(now), book.pending())
    };
    // An ended window keeps its requests until the next tick.
    pending.retain(|p| window_until.is_some() && p.expires > now);
    let mut cams = ctx.cams.slots();
    for cam in &mut cams {
        cam.last_frame_at = cam.last_frame_at.map(whole_seconds);
    }
    let mut phones = ctx.cams.phones();
    for phone in &mut phones {
        phone.last_seen_at = phone.last_seen_at.map(whole_seconds);
    }
    let sessions = ctx.storage.list_gm_sessions(ctx.wall.ms() as f64 / 1000.0);
    let current = conn.gm_session_id.as_deref();
    // Before the game is locked, see `game::service`.
    let online = ctx.hub.players_online();
    let url = &ctx.config.public_url;
    GmView {
        settings: ctx.storage.get_settings(),
        cams,
        phones,
        devices: {
            let devices = ctx.storage.list_devices().into_iter();
            devices.map(|device| device_info(ctx, device)).collect()
        },
        pending: pending.iter().map(|p| request(ctx, p)).collect(),
        pairing_open_until: window_until.map(|until| ctx.wall.ms_at(until)),
        watching: ctx.hub.watching(),
        sessions: sessions
            .into_iter()
            .map(|session| session_info(session, current))
            .collect(),
        login_failures: ctx.auth.login_failures(),
        notices: ctx.hub.notices(),
        server: ServerInfo {
            address: ctx.hub.address().to_owned(),
            version: ctx.config.version.into(),
            relay_mode: ctx.config.relay_mode,
        },
        game: ctx
            .game
            .read(|game| game.gm_game(url, &|id| online.contains(id))),
    }
}

fn device_info(ctx: &App, device: DeviceRow) -> DeviceInfo {
    DeviceInfo {
        max_fps: max_fps(&device),
        online: ctx.hub.device_online(&device.id),
        address_changed: device.address != device.approved_address,
        id: device.id,
        name: device.name,
        view: device.view,
        low_motion: device.low_motion,
        last_seen_at: Some(stored_ms(device.last_seen_at)),
        address: device.address,
    }
}

fn request(ctx: &App, pending: &Pending) -> PendingPairing {
    PendingPairing {
        code: pending.code.clone(),
        created_at: ctx.wall.ms_at(pending.created),
        expires_at: ctx.wall.ms_at(pending.expires),
        address: Some(pending.address.to_string()),
        hint: hint_from_user_agent(&pending.user_agent).into(),
    }
}

fn session_info(session: GmSessionRow, current: Option<&str>) -> GmSession {
    GmSession {
        current: current == Some(&session.id),
        id: session.id,
        address: Some(session.address),
        hint: hint_from_user_agent(&session.user_agent).into(),
        last_seen_at: Some(stored_ms(session.last_seen_at)),
    }
}

fn max_fps(device: &DeviceRow) -> MaxFps {
    MaxFps::try_from(device.max_fps).expect("only valid rates are stored")
}

/// The storage keeps seconds.
fn stored_ms(seconds: f64) -> u64 {
    (seconds * 1000.0).round() as u64
}

/// The time of the last frame changes with every frame, the view must not.
fn whole_seconds(ms: u64) -> u64 {
    ms / 1000 * 1000
}
