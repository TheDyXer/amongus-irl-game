//! What the pages may ask for (docs/CONTRACT.md §4 "Actions"), and who may (§2 "Authorization
//! matrix").

use std::sync::PoisonError;

use tokio::time::Instant;

use crate::Ctx;
use crate::error::{ActionResult, err};
use crate::game::{Actor, Cmd};
use crate::hub::{ConnInfo, Role, Scope, Target};
use crate::wire::{
    Action, ApprovePairing, Event, PLAYER_ACTIONS, PairedEvent, SetPairingOpen, SetSettings,
    device_actions, is_gm_action,
};

/// `conn` has to be up to date: its role decides, and for a device the view stored now.
pub async fn dispatch(ctx: &Ctx, conn: &ConnInfo, action: Action) -> ActionResult<()> {
    action.validate()?;
    if !is_allowed(ctx, conn, &action) {
        return Err(err("err.forbidden"));
    }
    let (auth, cams, hub, storage) = (&ctx.auth, &ctx.cams, &ctx.hub, &ctx.storage);
    let session = conn.gm_session_id.as_deref().unwrap_or_default();
    // Only of the player who sends it: the id never comes from the message.
    let id = conn.player_id.clone().unwrap_or_default();
    let play = |cmd| ctx.game.apply(ctx, cmd);
    match action {
        Action::UseOpen(_) => hub.set_using(ctx, conn.id, true),
        Action::UseClose(_) => hub.set_using(ctx, conn.id, false),

        Action::AssignCam(a) => cams.assign(a.slot, &a.phone_id).await?,
        Action::UnassignCam(a) => cams.unassign(a.slot).await?,
        Action::SetRoom(a) => cams.set_room(a.slot, &a.room).await?,
        Action::AddManualPhone(a) => {
            cams.add_manual(&a.host, a.port, a.slot).await?;
        }
        Action::ForgetPhone(a) => cams.forget(&a.phone_id).await?,
        Action::TestTorch(a) => cams.test_torch(a.slot).await?,
        Action::TorchFix(a) => cams.torch_fix(a.slot).await?,

        Action::SetPairingOpen(a) => set_pairing_open(ctx, &a),
        Action::ApprovePairing(a) => approve(ctx, &a)?,
        Action::RejectPairing(a) => {
            let book = auth.pairing.lock();
            let found = book.unwrap_or_else(PoisonError::into_inner).reject(&a.code);
            if !found {
                return Err(err("err.unknown_code"));
            }
            hub.notify(Scope::All);
        }
        Action::RevokeDevice(a) => {
            storage
                .device(&a.device_id)
                .ok_or_else(|| err("err.unknown_device"))?;
            storage.delete_device(&a.device_id);
            hub.reauth_device(&a.device_id);
        }
        Action::UpdateDevice(a) => {
            storage
                .update_device(&a.device_id, &a)
                .ok_or_else(|| err("err.unknown_device"))?;
            hub.reauth_device(&a.device_id);
        }

        Action::SetSettings(a) => set_settings(ctx, &a).await,
        Action::ChangePin(a) => {
            let ended = auth.change_pin(session, &a.old, &a.new).await;
            // Also after a wrong PIN: the GM page lists the failures.
            hub.notify(Scope::Gm);
            hub.reauth_gm(&ended?);
            hub.toast(Target::Conn(conn.id), "gm.toast.pin_changed", &[]);
        }
        Action::LogoutSessions(_) => {
            let ended = storage.delete_gm_sessions_except(session);
            hub.reauth_gm(&ended);
        }
        Action::DismissNotice(a) => hub.dismiss_notice(&a.id),

        Action::SetProfile(a) => play(Cmd::SetProfile {
            id,
            name: a.name,
            color: a.color,
        })?,
        Action::Leave(_) => play(Cmd::Leave { id })?,
        Action::Scan(a) => {
            if !ctx.players.may_scan(&id) {
                return Err(err("err.rate_limited"));
            }
            play(Cmd::Scan { id, token: a.token })?;
        }
        Action::Vote(a) => play(Cmd::Vote {
            id,
            target: a.target,
        })?,
        Action::SabotageComms(_) => play(Cmd::Sabotage {
            by: Actor::Player(id),
        })?,
        Action::AckDeath(_) => play(Cmd::AckDeath { id })?,

        Action::CommsFixed(_) => play(Cmd::CommsFixed { by: Actor::Station })?,
        Action::CallMeeting(a) => play(Cmd::CallMeeting {
            caller: Some(a.player_id),
        })?,

        Action::StartGame(_) => play(Cmd::Start)?,
        Action::EndGame(a) => play(Cmd::End { winner: a.winner })?,
        Action::NewLobby(_) => play(Cmd::NewLobby)?,
        Action::RotateJoinCode(_) => play(Cmd::RotateJoinCode)?,
        Action::GmCallMeeting(_) => play(Cmd::CallMeeting { caller: None })?,
        Action::MeetingAdvance(a) => play(Cmd::MeetingAdvance { stage: a.stage })?,
        Action::GmSabotageComms(_) => play(Cmd::Sabotage { by: Actor::Gm })?,
        Action::ClearComms(_) => play(Cmd::CommsFixed { by: Actor::Gm })?,
        Action::UndoKill(a) => play(Cmd::UndoKill { id: a.player_id })?,
        Action::KickPlayer(a) => play(Cmd::Kick { id: a.player_id })?,
        Action::MovePlayer(a) => {
            let ticket = ctx.players.move_ticket(ctx, &a.player_id)?;
            hub.send_event(Target::Conn(conn.id), Event::MoveTicket(ticket));
        }
        Action::LinkBadge(a) => play(Cmd::LinkBadge {
            id: a.player_id,
            badge: a.badge,
        })?,
        Action::SetGameSettings(a) => play(Cmd::SetSettings(a))?,
    }
    Ok(())
}

fn is_allowed(ctx: &Ctx, conn: &ConnInfo, action: &Action) -> bool {
    match conn.role {
        Role::Anon | Role::Pairing => false,
        Role::Device => {
            let id = conn.device_id.as_deref();
            let device = id.and_then(|id| ctx.storage.device(id));
            device.is_some_and(|d| device_actions(d.view).contains(&action.type_name()))
        }
        Role::Gm => is_gm_action(action),
        Role::Player => PLAYER_ACTIONS.contains(&action.type_name()),
    }
}

fn set_pairing_open(ctx: &Ctx, action: &SetPairingOpen) {
    {
        let book = ctx.auth.pairing.lock();
        let mut book = book.unwrap_or_else(PoisonError::into_inner);
        if action.open {
            book.open_window(action.seconds.into(), Instant::now());
        } else {
            book.close_window();
        }
    }
    ctx.hub.notify(Scope::All);
}

fn approve(ctx: &Ctx, action: &ApprovePairing) -> ActionResult<()> {
    let name = action.name.as_deref();
    let device = ctx.auth.approve(&action.code, action.view, name)?;
    ctx.hub.reauth_device(&device.id);
    let paired = Event::Paired(PairedEvent { view: device.view });
    ctx.hub.send_event(Target::Device(device.id), paired);
    ctx.hub
        .toast(Target::Gm, "gm.toast.paired", &[("name", device.name)]);
    Ok(())
}

async fn set_settings(ctx: &Ctx, patch: &SetSettings) {
    let settings = ctx.storage.update_settings(patch);
    ctx.cams.set_torch_blink(settings.torch_blink);
    // First the pages: the cameras can take a few seconds to close.
    ctx.hub.reauth_all();
    if patch.cams_enabled.is_some() {
        ctx.cams.set_enabled(settings.cams_enabled).await;
    }
}
