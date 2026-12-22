//! The one running game: it changes, is saved and tells the pages here, and its timer runs here
//! (docs/CONTRACT-PHASE2.md §6).
//!
//! Lock order: the game, then the storage. No lock of the hub, the players or the cameras is ever
//! taken while the game is locked, and the game is never locked while one of those is held: the hub
//! reads `blocks_watching`, which needs no lock. So `apply` delivers its effects after it has let
//! go of the game, and whoever needs something of the hub inside `read` gets it before.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until};

use super::{Cmd, Effect, Game, To};
use crate::auth::lock;
use crate::error::ActionResult;
use crate::hub::Target;
use crate::storage::Storage;
use crate::time::Wall;
use crate::{App, Ctx};

const GAME_KEY: &str = "game";
/// The last saved game that could not be read.
const UNREADABLE_KEY: &str = "game.unreadable";
/// After a tick that panicked.
const RETRY: Duration = Duration::from_secs(1);

pub struct GameService {
    game: Mutex<Game>,
    /// Of `game`, written while that is locked.
    blocks_watching: AtomicBool,
    storage: Arc<Storage>,
    wall: Wall,
    /// The game has changed, so the timer looks at the next deadline again.
    wake: Arc<Notify>,
    timer: Mutex<Option<AbortHandle>>,
}

impl GameService {
    /// The saved game, or a new one.
    pub fn load(storage: Arc<Storage>, wall: Wall) -> GameService {
        let saved = storage.try_get_json(GAME_KEY).unwrap_or_else(|error| {
            // Only where: the text of the error can quote a secret.
            let (line, column) = (error.line(), error.column());
            tracing::warn!(
                line,
                column,
                "the saved game cannot be read: starting a new one, with new badges"
            );
            storage.copy_json(GAME_KEY, UNREADABLE_KEY);
            None
        });
        let game = saved.unwrap_or_else(|| {
            let game = Game::new(&mut rand::rng());
            // At once, or badges printed now would be others after a restart.
            storage.set_json(GAME_KEY, &game);
            game
        });
        GameService {
            blocks_watching: game.blocks_watching().into(),
            game: Mutex::new(game),
            storage,
            wall,
            wake: Arc::default(),
            timer: Mutex::default(),
        }
    }

    /// First does what is overdue, as if the timer had come in time; that stays done when `cmd` is
    /// refused.
    pub fn apply(&self, ctx: &App, cmd: Cmd) -> ActionResult<()> {
        let (effects, changed, result) = {
            let mut current = lock(&self.game);
            // On a copy: if it cannot be saved, nothing has happened, and the next try does it all.
            let mut game = current.clone();
            // Read under the lock, so that the time never runs backwards for the game.
            let (now, mut rng) = (self.wall.ms(), rand::rng());
            let mut effects = game.apply(Cmd::Tick, now, &mut rng)?;
            let result = game.apply(cmd, now, &mut rng);
            let result = result.map(|more| effects.extend(more));
            let changed = game != *current;
            if changed {
                self.storage.set_json(GAME_KEY, &game);
                let blocks = game.blocks_watching();
                self.blocks_watching.store(blocks, Ordering::SeqCst);
                *current = game;
            }
            (effects, changed, result)
        };
        if changed {
            self.wake.notify_one();
        }
        deliver(ctx, effects, changed);
        result
    }

    pub fn read<T>(&self, f: impl FnOnce(&Game) -> T) -> T {
        f(&lock(&self.game))
    }

    /// `Game::blocks_watching` without a lock, for the hub.
    pub fn blocks_watching(&self) -> bool {
        self.blocks_watching.load(Ordering::SeqCst)
    }

    /// Does what came due while the server was off, then everything else in time, until
    /// `stop_timer`.
    pub fn spawn_timer(ctx: Ctx) {
        let tick = |ctx: &App| {
            // A storage error panics. Without this the game would stand still from then on.
            let done = catch_unwind(AssertUnwindSafe(|| ctx.game.apply(ctx, Cmd::Tick)));
            if done.is_err() {
                tracing::error!("the game timer failed and tries again in a second");
                return Some(Instant::now() + RETRY);
            }
            let due = ctx.game.read(Game::next_deadline)?;
            let wait = due.saturating_sub(ctx.wall.ms());
            Some(Instant::now() + Duration::from_millis(wait))
        };
        let mut due = tick(&ctx);
        let (app, wake) = (Arc::downgrade(&ctx), ctx.game.wake.clone());
        let timer = tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = wake.notified() => {}
                    () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {}
                }
                let Some(ctx) = app.upgrade() else { return };
                due = tick(&ctx);
            }
        });
        *lock(&ctx.game.timer) = Some(timer.abort_handle());
    }

    pub(crate) fn stop_timer(&self) {
        if let Some(timer) = lock(&self.timer).take() {
            timer.abort();
        }
    }
}

/// Called without any lock.
fn deliver(ctx: &App, effects: Vec<Effect>, changed: bool) {
    // First of all, so that nobody who is gone gets any of the rest.
    for effect in &effects {
        if let Effect::Gone { player } = effect {
            ctx.players.forget(player);
            ctx.hub.reauth_player(player);
        }
    }
    // Before the events: the hub sends a view that is waiting ahead of them.
    if changed {
        ctx.hub.game_changed();
    }
    for effect in effects {
        match effect {
            Effect::Event { to, event } => {
                let targets = match to {
                    To::Player(id) => vec![Target::Player(id)],
                    To::Players => vec![Target::Players],
                    To::Screens => vec![Target::Screens],
                    To::All => vec![Target::Players, Target::Screens, Target::Gm],
                };
                for target in targets {
                    ctx.hub.send_event(target, event.clone());
                }
            }
            Effect::Push { player, kind } => {
                let lang = ctx.storage.get_settings().lang;
                ctx.push.send(&player, kind, lang);
            }
            Effect::Gone { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::net::SocketAddr;
    use std::path::{Path, PathBuf};

    use futures_util::{SinkExt, StreamExt};
    use serde_json::Value;
    use tokio::net::TcpListener;
    use tokio::task::JoinSet;
    use tokio::time::{sleep, timeout};
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::{ClientRequestBuilder, Message};

    use super::*;
    use crate::DATABASE;
    use crate::auth::{hash_token, new_token};
    use crate::config::Config;
    use crate::error::err;
    use crate::game::play::tests::{T, advance, at, kick, kill, playing};
    use crate::players::COOKIE_PLAYER;
    use crate::wire::{GamePhaseName, MeetingStage, PushSub, WinReason};

    /// A server that finds `saved` in its data folder. The timer only runs at the start.
    async fn app(test: &str, saved: impl FnOnce(&Storage)) -> (Ctx, PathBuf) {
        let dir = std::env::temp_dir().join(format!("aui-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        saved(&Storage::open(&dir.join(DATABASE)).unwrap());
        let ctx = crate::build(Config::for_test(&dir)).await.unwrap();
        ctx.game.stop_timer();
        (ctx, dir)
    }

    async fn end(ctx: Ctx, dir: &Path) {
        crate::shutdown(&ctx).await;
        drop(ctx);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn stored(ctx: &App) -> Game {
        ctx.storage.get_json(GAME_KEY).unwrap()
    }

    /// Deadlines that are not over for a long time, so that only the test makes time pass.
    fn voting(now: u64) -> Game {
        let mut game = playing(1, 4);
        at(&mut game, T, Cmd::CallMeeting { caller: None });
        while game.meeting.as_ref().unwrap().stage != MeetingStage::Voting {
            advance(&mut game, T);
        }
        game.ends_at = Some(now + 600_000);
        game
    }

    #[tokio::test]
    async fn late_vote_is_refused() {
        let game = voting(Wall::new().ms());
        let (ctx, dir) = app("late-vote", |s| s.set_json(GAME_KEY, &game)).await;
        let vote = |id: &str| Cmd::Vote {
            id: id.into(),
            target: None,
        };
        ctx.game.apply(&ctx, vote("1")).unwrap();
        lock(&ctx.game.game).ends_at = Some(ctx.wall.ms() - 1);
        // The timer has not come yet.
        let late = ctx.game.apply(&ctx, vote("2"));
        assert_eq!(late, Err(err("err.not_voting")));
        let game = ctx.game.read(Game::clone);
        let meeting = game.meeting.as_ref().unwrap();
        assert_eq!(meeting.stage, MeetingStage::Results);
        assert_eq!(meeting.votes.len(), 1);
        assert_eq!(stored(&ctx), game);
        end(ctx, &dir).await;
    }

    /// The GM presses just as the voting ends by itself: the press is not for the next stage.
    #[tokio::test]
    async fn late_advance_is_refused() {
        let game = voting(Wall::new().ms());
        let (ctx, dir) = app("late-advance", |s| s.set_json(GAME_KEY, &game)).await;
        lock(&ctx.game.game).ends_at = Some(ctx.wall.ms() - 1);
        let stage = MeetingStage::Voting;
        let late = ctx.game.apply(&ctx, Cmd::MeetingAdvance { stage });
        assert_eq!(late, Err(err("err.stage_over")));
        let stage = ctx.game.read(|game| game.meeting.as_ref().unwrap().stage);
        assert_eq!(stage, MeetingStage::Results);
        end(ctx, &dir).await;
    }

    /// What the tick before a refused command has changed reaches the pages all the same.
    #[tokio::test]
    async fn late_vote_shows_the_next_stage() {
        let game = voting(Wall::new().ms());
        let token = new_token();
        let (ctx, dir) = app("late-vote-socket", |s| {
            s.set_json(GAME_KEY, &game);
            assert!(s.add_player("2", &hash_token(&token), "AAAAAA"));
        })
        .await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let service = crate::public_router(ctx.clone());
        let service = service.into_make_service_with_connect_info::<SocketAddr>();
        let mut server = JoinSet::new();
        server.spawn(async move { axum::serve(listener, service).await });
        let uri = format!("ws://{address}/ws?as=player").parse().unwrap();
        let request = ClientRequestBuilder::new(uri)
            .with_header("Origin", &ctx.config.public_url)
            .with_header("Cookie", format!("{COOKIE_PLAYER}={token}"));
        let (mut ws, _) = connect_async(request).await.unwrap();
        // The first few messages until one is as wanted, at most 20 s each.
        let mut until = async |is_it: &dyn Fn(&Value) -> bool, vote: Option<&str>| {
            if let Some(vote) = vote {
                ws.send(Message::text(vote)).await.unwrap();
            }
            for _ in 0..10 {
                let message = timeout(Duration::from_secs(20), ws.next()).await;
                let message = message.unwrap().unwrap().unwrap();
                let message = serde_json::from_str(message.to_text().unwrap()).unwrap();
                if is_it(&message) {
                    return;
                }
            }
            panic!("it never came");
        };
        let stage = |m: &Value, stage: &str| m["v"]["phase"]["stage"] == stage;
        until(&|m| stage(m, "voting"), None).await;

        // The timer has not come yet.
        lock(&ctx.game.game).ends_at = Some(ctx.wall.ms() - 1);
        let (shown, refused) = (Cell::new(false), Cell::new(false));
        let both = |m: &Value| {
            shown.set(shown.get() || stage(m, "results"));
            refused.set(refused.get() || m["code"] == "err.not_voting");
            shown.get() && refused.get()
        };
        let vote = r#"{"t":"act","a":{"type":"vote","target":null}}"#;
        until(&both, Some(vote)).await;
        drop(server);
        end(ctx, &dir).await;
    }

    /// Whatever stops the storage for a while does not stop the game for good.
    #[tokio::test]
    async fn timer_survives_a_storage_error() {
        let game = voting(Wall::new().ms());
        let (ctx, dir) = app("storage-error", |s| s.set_json(GAME_KEY, &game)).await;
        GameService::spawn_timer(ctx.clone());
        let db = rusqlite::Connection::open(dir.join(DATABASE)).unwrap();
        db.execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON kv BEGIN SELECT RAISE(ABORT, 'full'); END",
        )
        .unwrap();
        let end_stage = || {
            lock(&ctx.game.game).ends_at = Some(ctx.wall.ms());
            ctx.game.wake.notify_one();
        };
        let stage = || {
            let meeting = ctx.game.read(|game| game.meeting.clone());
            meeting.unwrap().stage
        };
        let until = async |wanted: MeetingStage| {
            let start = Instant::now();
            while stage() != wanted {
                assert!(start.elapsed() < Duration::from_secs(20), "no {wanted:?}");
                sleep(Duration::from_millis(20)).await;
            }
        };
        end_stage();
        sleep(Duration::from_millis(300)).await;
        // Not saved, so it has not happened: the next try tells the pages of it.
        assert_eq!(stage(), MeetingStage::Voting);
        db.execute_batch("DROP TRIGGER full").unwrap();
        until(MeetingStage::Results).await;
        end_stage();
        until(MeetingStage::VoteOut).await;
        drop(db);
        end(ctx, &dir).await;
    }

    #[tokio::test]
    async fn refused_command_changes_nothing() {
        let game = voting(Wall::new().ms());
        let (ctx, dir) = app("refused", |s| s.set_json(GAME_KEY, &game)).await;
        assert!(ctx.game.blocks_watching());
        assert_eq!(
            ctx.game.apply(&ctx, Cmd::Start),
            Err(err("err.not_in_lobby"))
        );
        assert_eq!(ctx.game.read(Game::clone), game);
        assert_eq!(stored(&ctx), game);
        ctx.game.apply(&ctx, Cmd::NewLobby).unwrap();
        assert!(!ctx.game.blocks_watching());
        assert_eq!(stored(&ctx), ctx.game.read(Game::clone));
        assert_eq!(stored(&ctx).phase, GamePhaseName::Lobby);
        end(ctx, &dir).await;
    }

    #[tokio::test]
    async fn overdue_kill_lands_at_the_start() {
        let mut game = playing(1, 4);
        kill(&mut game, 0, 1, T);
        let (ctx, dir) = app("overdue", |s| s.set_json(GAME_KEY, &game)).await;
        // `build` has done it already, whoever asks first.
        let game = stored(&ctx);
        assert!(game.players[1].body);
        assert_eq!(game.next_deadline(), None);
        assert_eq!(game, ctx.game.read(Game::clone));
        end(ctx, &dir).await;
    }

    /// A game that the first version saved. If this fails, the server cannot read the saved games
    /// of an older build any more: at the upgrade every session ends and the badges get new tokens,
    /// so the printed ones stop working. A new field needs a serde default (and a line in the
    /// files, or another file); a renamed one an alias.
    #[track_caller]
    fn still_loads(text: &str) -> GameService {
        let saved: Value = serde_json::from_str(text).unwrap();
        let storage = Arc::new(Storage::open(Path::new(":memory:")).unwrap());
        storage.set_json(GAME_KEY, &saved);
        let service = GameService::load(storage.clone(), Wall::new());
        let kept: Option<Value> = storage.get_json(UNREADABLE_KEY);
        assert_eq!(kept, None);
        let game = serde_json::to_value(service.read(Game::clone));
        assert_eq!(game.unwrap(), saved);
        service
    }

    #[test]
    fn first_snapshot_still_loads() {
        let service = still_loads(include_str!("../../tests/fixtures/game-snapshot-v1.json"));
        let game = service.read(Game::clone);
        assert_eq!(game.phase, GamePhaseName::Playing);
        assert!(service.blocks_watching());
        assert_eq!((game.players.len(), game.badges.len()), (8, 15));
        assert_eq!(game.badges[0].token, "gngfyiq6zm7wdqem");
        assert!(game.players[2].body);
        assert_eq!(game.players[3].dying_at(), Some(1_107_486));
        assert_eq!(game.next_deadline(), Some(1_107_486));
    }

    /// One with votes and their result, and one that kills have ended.
    #[test]
    fn first_snapshots_of_a_meeting_and_an_end_still_load() {
        let text = include_str!("../../tests/fixtures/game-snapshot-v1-vote-out.json");
        let meeting = still_loads(text).read(|game| game.meeting.clone()).unwrap();
        assert_eq!(meeting.stage, MeetingStage::VoteOut);
        assert_eq!((meeting.votes.len(), meeting.revote.len()), (4, 1));
        assert!(meeting.result.unwrap().voted_out.is_some());
        let text = include_str!("../../tests/fixtures/game-snapshot-v1-ended.json");
        let outcome = still_loads(text).read(|game| game.outcome.clone()).unwrap();
        assert_eq!(outcome.reason, WinReason::Kills);
    }

    #[tokio::test]
    async fn sessions_follow_the_saved_game() {
        let mut game = playing(1, 5);
        at(&mut game, T, kick(5));
        let sub = PushSub {
            endpoint: "https://fcm.googleapis.com/fcm/send/x".into(),
            p256dh: "key".into(),
            auth: "auth".into(),
        };
        let sessions = |s: &Storage| {
            for (id, code) in [("0", "AAAAAA"), ("5", "CCCCCC"), ("9", "DDDDDD")] {
                assert!(s.add_player(id, &format!("hash-{id}"), code));
                s.save_push_sub(id, &format!("hash-{id}"), &sub);
                assert!(s.push_sub(id).is_some());
            }
        };
        let (ctx, dir) = app("sessions", |s| {
            sessions(s);
            s.set_json(GAME_KEY, &game);
        })
        .await;
        // Neither the kicked player nor the unknown one.
        assert_eq!(ctx.storage.list_players(), ["0"]);
        let subscribed = |id: &&str| ctx.storage.push_sub(id).is_some();
        let subscribed: Vec<&str> = ["0", "5", "9"].into_iter().filter(subscribed).collect();
        assert_eq!(subscribed, ["0"]);
        end(ctx, &dir).await;

        // The game of another build.
        let (ctx, dir) = app("unreadable", |s| {
            sessions(s);
            s.set_json(GAME_KEY, &["not", "a", "game"]);
        })
        .await;
        assert_eq!(ctx.storage.list_players(), [""; 0]);
        let kept: Option<Vec<String>> = ctx.storage.get_json(UNREADABLE_KEY);
        assert_eq!(kept.unwrap(), ["not", "a", "game"]);
        let game = stored(&ctx);
        assert_eq!(game.phase, GamePhaseName::Lobby);
        assert_eq!((game.players.len(), game.badges.len()), (0, 15));
        assert_eq!(game, ctx.game.read(Game::clone));
        end(ctx, &dir).await;
    }
}
