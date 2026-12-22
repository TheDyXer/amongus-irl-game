//! The rules of the game (docs/CONTRACT-PHASE2.md §1 and §6), without I/O, clock or globals: the
//! time and the randomness come from the caller, `service`.

mod lobby;
mod meeting;
mod play;
pub mod service;
mod state;
mod view;

use rand::{Rng, RngExt};
use serde::{Deserialize, Serialize};

use crate::error::{ActionResult, err};
use crate::wire::{GameLogEntry, GamePhaseName, GameSettings, PAIR_ALPHABET, Role};
pub use state::{Actor, Cmd, Effect, PlayerId, PushKind, To};
use state::{Badge, Meeting, Outcome, Player};
pub(crate) use view::link;

pub const MIN_PLAYERS: u8 = 4;
/// Also the number of badges.
pub const MAX_PLAYERS: u8 = 15;

const BADGE_ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz234567";
const LOG_SIZE: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Game {
    join_code: String,
    badges: Vec<Badge>,
    /// In the order they joined.
    players: Vec<Player>,
    settings: GameSettings,
    phase: GamePhaseName,
    /// When the phase ends by itself.
    ends_at: Option<u64>,
    /// 0 once the cooldown is over, and outside a game: views have no clock to compare it with.
    emergency_ready_at: u64,
    /// 0 until the first reveal is over, and after the end.
    sabotage_ready_at: u64,
    comms_sabotaged: bool,
    /// Where the dish and the satellite of the last sabotage are; 0 before the first.
    comms_seed: u32,
    /// Only in the phase `meeting`.
    meeting: Option<Meeting>,
    /// Only in the phase `ended`.
    outcome: Option<Outcome>,
    /// The last `LOG_SIZE` entries, oldest first. Only for the GM: it tells everything.
    log: Vec<GameLogEntry>,
}

impl Game {
    pub fn new(rng: &mut impl Rng) -> Game {
        let join_code = random_text(PAIR_ALPHABET, 4, rng);
        let badges = (1..=MAX_PLAYERS).map(|number| Badge {
            number,
            token: random_text(BADGE_ALPHABET, 16, rng),
        });
        Game::lobby(join_code, badges.collect())
    }

    fn lobby(join_code: String, badges: Vec<Badge>) -> Game {
        Game {
            join_code,
            badges,
            players: Vec::new(),
            settings: GameSettings::default(),
            phase: GamePhaseName::Lobby,
            ends_at: None,
            emergency_ready_at: 0,
            sabotage_ready_at: 0,
            comms_sabotaged: false,
            comms_seed: 0,
            meeting: None,
            outcome: None,
            log: Vec::new(),
        }
    }

    /// The only way to change a game. After an error it is as before, so every command checks
    /// first and changes then.
    pub fn apply(
        &mut self,
        cmd: Cmd,
        now_ms: u64,
        rng: &mut impl Rng,
    ) -> ActionResult<Vec<Effect>> {
        match cmd {
            Cmd::Join {
                id,
                short_code,
                name,
                color,
                code,
            } => {
                let player = Player::new(id, short_code, name.trim().to_owned(), color);
                self.join(player, &code, now_ms)?;
            }
            Cmd::SetProfile { id, name, color } => self.set_profile(&id, name.trim(), color)?,
            Cmd::Leave { id } => return self.leave(id, now_ms),
            Cmd::Scan { id, token } => return self.scan_badge(id, &token, now_ms, rng),
            Cmd::Start => return self.start(now_ms, rng),
            Cmd::NewLobby => self.new_lobby(rng),
            Cmd::RotateJoinCode => self.join_code = self.other_join_code(rng),
            Cmd::LinkBadge { id, badge } => self.link_badge(&id, badge)?,
            Cmd::SetSettings(patch) => {
                self.check_lobby()?;
                patch.validate(&self.settings)?;
                self.settings = self.settings.merged(&patch);
            }
            Cmd::SetPush { id, on } => self.player_mut(&id)?.push = on,
            Cmd::Moved { id } => self.moved(&id, "game.log.moved", now_ms)?,
            Cmd::Relinked { id } => self.moved(&id, "game.log.relinked", now_ms)?,
            Cmd::AckDeath { id } => self.ack_death(&id)?,
            Cmd::UndoKill { id } => self.undo_kill(&id, now_ms)?,
            Cmd::Kick { id } => return self.kick(id, now_ms),
            Cmd::End { winner } => return self.end_by_gm(winner, now_ms),
            Cmd::CallMeeting { caller } => return self.call_meeting(caller, now_ms),
            Cmd::Vote { id, target } => return self.vote(id, target, now_ms),
            Cmd::MeetingAdvance { stage } => return self.advance_meeting(stage, now_ms),
            Cmd::Sabotage { by } => return self.sabotage(&by, now_ms, rng),
            Cmd::CommsFixed { by } => return self.fix_comms(&by, now_ms),
            Cmd::Tick => return Ok(self.tick(now_ms)),
        }
        Ok(Vec::new())
    }

    /// When the next `Cmd::Tick` has something to do.
    pub fn next_deadline(&self) -> Option<u64> {
        let kills = self.players.iter().filter_map(Player::dying_at);
        let splash = self.meeting.as_ref().and_then(|m| m.splash_until);
        let timers = [self.ends_at, splash, self.emergency_deadline()];
        kills.chain(timers.into_iter().flatten()).min()
    }

    /// When the running cooldown of the emergency station ends. A meeting restarts it anyway.
    fn emergency_deadline(&self) -> Option<u64> {
        let runs = self.phase == GamePhaseName::Playing && self.emergency_ready_at > 0;
        runs.then_some(self.emergency_ready_at)
    }

    /// Everything happens as of its own deadline, however late the tick comes.
    fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        let mut effects = Vec::new();
        while let Some(due) = self.next_deadline().filter(|due| *due <= now_ms) {
            if self.ends_at == Some(due) {
                if self.meeting.is_some() {
                    effects.extend(self.end_stage(due));
                } else {
                    self.start_playing(due);
                }
            } else if let Some(meeting) = &mut self.meeting
                && meeting.splash_until == Some(due)
            {
                meeting.splash_until = None;
            } else if self.emergency_deadline() == Some(due) {
                self.emergency_ready_at = 0;
            } else {
                effects.extend(self.land_kill(due));
            }
        }
        effects
    }

    fn start_playing(&mut self, at: u64) {
        self.phase = GamePhaseName::Playing;
        self.ends_at = None;
        self.meeting = None;
        self.emergency_ready_at = after(at, self.settings.emergency_cooldown_s);
        self.sabotage_ready_at = after(at, self.settings.sabotage_cooldown_s);
        for player in &mut self.players {
            if player.role == Some(Role::Saboteur) && player.death.is_none() {
                player.kill_ready_at = Some(after(at, self.settings.kill_cooldown_s));
            }
        }
    }

    fn player(&self, id: &str) -> ActionResult<&Player> {
        let player = self.players.iter().find(|player| player.id == id);
        player.ok_or_else(|| err("err.unknown_player"))
    }

    fn player_mut(&mut self, id: &str) -> ActionResult<&mut Player> {
        let player = self.players.iter_mut().find(|player| player.id == id);
        player.ok_or_else(|| err("err.unknown_player"))
    }

    fn log(&mut self, at: u64, code: &str, params: &[(&str, String)]) {
        if self.log.len() == LOG_SIZE {
            self.log.remove(0);
        }
        let params = params
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()));
        self.log.push(GameLogEntry {
            at,
            code: code.to_owned(),
            params: params.collect(),
        });
    }
}

fn after(at: u64, seconds: u16) -> u64 {
    at.saturating_add(u64::from(seconds) * 1000)
}

fn random_text(alphabet: &str, len: usize, rng: &mut impl Rng) -> String {
    let letters = alphabet.as_bytes();
    (0..len)
        .map(|_| char::from(letters[rng.random_range(0..letters.len())]))
        .collect()
}
