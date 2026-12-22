//! What happens during a round: scans, delayed kills, deaths and the end of the game.

use rand::{Rng, RngExt};

use super::state::{Actor, Effect, Outcome, PendingKill, PlayerId, PushKind, To};
use super::{Game, after};
use crate::error::{ActionResult, err};
use crate::wire::{
    Death, DeathCause, Event, GamePhaseName, GmVote, KilledEvent, MeetingStage, PublicPlayer, Role,
    ScanOutcome, ScanResultEvent, SoundCue, SoundEvent, WinReason, Winner,
};

impl Game {
    /// The table "Scanning a badge" of the contract, row by row: the first that matches decides.
    pub(super) fn scan_badge(
        &mut self,
        id: PlayerId,
        token: &str,
        now_ms: u64,
        rng: &mut impl Rng,
    ) -> ActionResult<Vec<Effect>> {
        // Rows 1 and 2.
        if self.phase == GamePhaseName::Lobby {
            return self.scan(id, token);
        }
        let scanner = self.player(&id)?;
        let nothing = Ok(vec![scan_result(&id, ScanOutcome::Nothing, None, None)]);
        // Row 3.
        if self.phase != GamePhaseName::Playing || scanner.death.is_some() {
            return nothing;
        }
        let badge = self.badges.iter().find(|badge| badge.token == token);
        let holder = badge.and_then(|badge| {
            let mut players = self.players.iter();
            players.find(|player| player.badge == Some(badge.number))
        });
        // An unknown token, or row 5: no player.
        let Some(target) = holder else {
            return nothing;
        };
        let names = (scanner.name.clone(), target.name.clone());
        let (target_id, public) = (target.id.clone(), target.public());
        // Row 4.
        if target.body {
            self.log(
                now_ms,
                "game.log.report",
                &[("name", names.0), ("body", names.1)],
            );
            let mut effects = vec![scan_result(&id, ScanOutcome::Report, Some(public), None)];
            effects.extend(self.start_meeting(Some(id), Some(target_id), now_ms));
            return Ok(effects);
        }
        // Row 5.
        if scanner.role != Some(Role::Saboteur) || target.id == id || target.death.is_some() {
            return nothing;
        }
        // Row 6.
        if target.role == Some(Role::Saboteur) {
            let teammate = scan_result(&id, ScanOutcome::Teammate, Some(public), None);
            return Ok(vec![teammate]);
        }
        // Row 7: the same answer as row 5, so it does not tell of the other kill.
        if target.pending_kill.is_some() {
            return nothing;
        }
        // Row 8.
        if let Some(ready_at) = scanner.kill_ready_at.filter(|ready_at| *ready_at > now_ms) {
            let cooldown =
                scan_result(&id, ScanOutcome::KillCooldown, Some(public), Some(ready_at));
            return Ok(vec![cooldown]);
        }
        // Row 9.
        let ms = |seconds: u16| u64::from(seconds) * 1000;
        let settings = &self.settings;
        let delay = rng.random_range(ms(settings.kill_delay_min_s)..=ms(settings.kill_delay_max_s));
        let ready_at = now_ms.saturating_add(ms(settings.kill_cooldown_s));
        self.player_mut(&id)?.kill_ready_at = Some(ready_at);
        self.player_mut(&target_id)?.pending_kill = Some(PendingKill {
            dying_at: now_ms.saturating_add(delay),
            killer: id.clone(),
        });
        self.log(
            now_ms,
            "game.log.kill",
            &[("killer", names.0), ("victim", names.1)],
        );
        Ok(vec![scan_result(
            &id,
            ScanOutcome::Kill,
            Some(public),
            None,
        )])
    }

    /// The kill that is due at `due` happens.
    pub(super) fn land_kill(&mut self, due: u64) -> Vec<Effect> {
        let mut players = self.players.iter();
        let Some(victim) = players.find(|player| player.dying_at() == Some(due)) else {
            return Vec::new();
        };
        let id = victim.id.clone();
        let mut effects = self.die(&id, due);
        if let Some(winner) = self.check_win() {
            effects.extend(self.announce_end(winner, due));
        }
        effects
    }

    /// The pending kill of a player happens. The caller checks whether that decides the game.
    pub(super) fn die(&mut self, id: &str, at: u64) -> Vec<Effect> {
        let Ok(victim) = self.player_mut(id) else {
            return Vec::new();
        };
        victim.pending_kill = None;
        victim.body = true;
        victim.death = Some(Death {
            cause: DeathCause::Killed,
            seen: false,
        });
        let (id, name) = (victim.id.clone(), victim.name.clone());
        self.log(at, "game.log.death", &[("name", name)]);
        vec![
            Effect::Event {
                to: To::Player(id.clone()),
                event: Event::Killed(KilledEvent {}),
            },
            Effect::Push {
                player: id,
                kind: PushKind::Killed,
            },
        ]
    }

    /// For somebody alive it does nothing: the GM can undo a kill just before the phone sends it.
    pub(super) fn ack_death(&mut self, id: &str) -> ActionResult<()> {
        if let Some(death) = &mut self.player_mut(id)?.death {
            death.seen = true;
        }
        Ok(())
    }

    /// A round that kills have ended goes on when nobody has won without this one. A round that
    /// ended in another way stays as it is.
    pub(super) fn undo_kill(&mut self, id: &str, now_ms: u64) -> ActionResult<()> {
        let outcome = self.outcome.as_ref();
        let decided = outcome.is_some_and(|outcome| outcome.reason != WinReason::Kills);
        let player = self.player_mut(id)?;
        let death = player.death.as_ref();
        let killed = death.is_some_and(|death| death.cause == DeathCause::Killed);
        if decided || (!killed && player.pending_kill.is_none()) {
            return Err(err("err.bad_target"));
        }
        player.pending_kill = None;
        player.death = None;
        player.body = false;
        let params = [("name", player.name.clone())];
        self.log(now_ms, "game.log.undo", &params);
        if self.phase == GamePhaseName::Ended && self.winner().is_none() {
            self.outcome = None;
            self.start_playing(now_ms);
            self.log(now_ms, "game.log.reopened", &params);
        }
        Ok(())
    }

    pub(super) fn kick(&mut self, id: PlayerId, now_ms: u64) -> ActionResult<Vec<Effect>> {
        if self.phase == GamePhaseName::Lobby {
            return self.leave(id, now_ms);
        }
        let player = self.player_mut(&id)?;
        player.death = Some(Death {
            cause: DeathCause::Kicked,
            // Only a killed player has a screen to see.
            seen: true,
        });
        player.body = false;
        player.pending_kill = None;
        player.kill_ready_at = None;
        let name = player.name.clone();
        for player in &mut self.players {
            player.pending_kill.take_if(|kill| kill.killer == id);
        }
        // Later the votes are counted already and stay as they were.
        if let Some(meeting) = &mut self.meeting
            && meeting.stage == MeetingStage::Voting
        {
            let gone = |vote: &mut GmVote| vote.voter == id || vote.target.as_ref() == Some(&id);
            let gone = meeting.votes.extract_if(.., gone);
            meeting.revote.extend(gone.map(|vote| vote.voter));
            meeting.revote.retain(|voter| *voter != id);
        }
        self.log(now_ms, "game.log.kicked", &[("name", name)]);
        let mut effects = vec![Effect::Gone { player: id }];
        if let Some(winner) = self.check_win() {
            effects.extend(self.announce_end(winner, now_ms));
        } else {
            effects.extend(self.end_voting_if_complete(now_ms));
        }
        Ok(effects)
    }

    /// The GM needs only the phase, and that the comms are not down already.
    pub(super) fn sabotage(
        &mut self,
        by: &Actor,
        now_ms: u64,
        rng: &mut impl Rng,
    ) -> ActionResult<Vec<Effect>> {
        let player = match by {
            Actor::Player(id) => Some(self.player(id)?),
            Actor::Station => return Err(err("err.not_saboteur")),
            Actor::Gm => None,
        };
        if self.phase != GamePhaseName::Playing {
            return Err(err("err.not_playing"));
        }
        if let Some(player) = player {
            let death = player.death.as_ref();
            let kicked = death.is_some_and(|death| death.cause == DeathCause::Kicked);
            if player.role != Some(Role::Saboteur) || kicked {
                return Err(err("err.not_saboteur"));
            }
        }
        if self.comms_sabotaged {
            return Err(err("err.sabotage_active"));
        }
        if player.is_some() && self.sabotage_ready_at > now_ms {
            return Err(err("err.sabotage_cooldown"));
        }
        // An empty name in the log is the GM.
        let name = player.map_or_else(String::new, |player| player.name.clone());
        self.comms_sabotaged = true;
        self.comms_seed = rng.random();
        self.log(now_ms, "game.log.sabotage", &[("name", name)]);
        Ok(vec![sound(To::All, SoundCue::Alert)])
    }

    pub(super) fn fix_comms(&mut self, by: &Actor, now_ms: u64) -> ActionResult<Vec<Effect>> {
        if matches!(by, Actor::Player(_)) {
            return Err(err("err.forbidden"));
        }
        if !self.comms_sabotaged {
            return Err(err("err.no_sabotage"));
        }
        self.comms_sabotaged = false;
        self.sabotage_ready_at = after(now_ms, self.settings.sabotage_cooldown_s);
        self.log(now_ms, "game.log.fixed", &[]);
        Ok(vec![sound(To::All, SoundCue::Fixed)])
    }

    pub(super) fn end_by_gm(&mut self, winner: Winner, now_ms: u64) -> ActionResult<Vec<Effect>> {
        if matches!(self.phase, GamePhaseName::Lobby | GamePhaseName::Ended) {
            return Err(err("err.not_playing"));
        }
        self.end(winner, WinReason::Gm);
        Ok(self.announce_end(winner, now_ms))
    }

    /// Ends a running game that a side has won. The caller passes the winner to `announce_end`.
    pub(super) fn check_win(&mut self) -> Option<Winner> {
        if matches!(self.phase, GamePhaseName::Lobby | GamePhaseName::Ended) {
            return None;
        }
        let (winner, reason) = self.winner()?;
        self.end(winner, reason);
        Some(winner)
    }

    /// The side that wins by the numbers of the living.
    fn winner(&self) -> Option<(Winner, WinReason)> {
        let saboteurs = self.living(Role::Saboteur);
        if saboteurs == 0 {
            Some((Winner::Crew, WinReason::Votes))
        } else if saboteurs >= self.living(Role::Crew) {
            Some((Winner::Saboteurs, WinReason::Kills))
        } else {
            None
        }
    }

    pub(super) fn living(&self, role: Role) -> usize {
        let living = self.players.iter().filter(|p| p.death.is_none());
        living.filter(|player| player.role == Some(role)).count()
    }

    fn end(&mut self, winner: Winner, reason: WinReason) {
        self.phase = GamePhaseName::Ended;
        self.ends_at = None;
        self.meeting = None;
        self.comms_sabotaged = false;
        self.emergency_ready_at = 0;
        self.sabotage_ready_at = 0;
        self.outcome = Some(Outcome { winner, reason });
        for player in &mut self.players {
            player.pending_kill = None;
        }
    }

    /// The log entry and the sounds of a game that has just ended.
    pub(super) fn announce_end(&mut self, winner: Winner, at: u64) -> Vec<Effect> {
        let (role, name) = match winner {
            Winner::Crew => (Role::Crew, "crew"),
            Winner::Saboteurs => (Role::Saboteur, "saboteurs"),
        };
        self.log(at, "game.log.ended", &[("winner", name.to_owned())]);
        let players = self.players.iter().map(|player| {
            let won = player.role == Some(role);
            let name = if won {
                SoundCue::Victory
            } else {
                SoundCue::Defeat
            };
            sound(To::Player(player.id.clone()), name)
        });
        let screens = sound(To::Screens, SoundCue::Victory);
        players.chain([screens]).collect()
    }
}

pub(super) fn sound(to: To, name: SoundCue) -> Effect {
    let event = Event::Sound(SoundEvent { name });
    Effect::Event { to, event }
}

fn scan_result(
    to: &str,
    outcome: ScanOutcome,
    player: Option<PublicPlayer>,
    ready_at: Option<u64>,
) -> Effect {
    Effect::Event {
        to: To::Player(to.to_owned()),
        event: Event::ScanResult(ScanResultEvent {
            outcome,
            player,
            number: None,
            ready_at,
        }),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;
    use crate::game::Cmd;
    use crate::game::lobby::tests::{NOW, fails, link, ok, ready, rng, started};
    use crate::game::state::Meeting;
    use crate::wire::MeetingReason;

    /// The reveal is over.
    pub const PLAYING: u64 = NOW + 8000;
    /// The first kill cooldown is over.
    pub const T: u64 = PLAYING + 60_000;
    /// Every kill started at `T` has landed.
    pub const LANDED: u64 = T + 20_000;

    /// `sabs` saboteurs, who are the first players, and `crew` crew members.
    pub fn playing(sabs: usize, crew: usize) -> Game {
        let mut game = started(sabs + crew);
        for (i, player) in game.players.iter_mut().enumerate() {
            player.role = Some(if i < sabs { Role::Saboteur } else { Role::Crew });
        }
        at(&mut game, PLAYING, Cmd::Tick);
        game
    }

    #[track_caller]
    pub fn at(game: &mut Game, now: u64, cmd: Cmd) -> Vec<Effect> {
        game.apply(cmd, now, &mut rng()).unwrap()
    }

    /// The GM ends the stage of the meeting that runs now.
    #[track_caller]
    pub fn advance(game: &mut Game, now: u64) -> Vec<Effect> {
        let stage = game.meeting.as_ref().unwrap().stage;
        at(game, now, Cmd::MeetingAdvance { stage })
    }

    /// Player `i` scans the badge of player `target`. The answer is the only effect, so nobody
    /// else hears of any scan but a report.
    #[track_caller]
    pub fn scan(game: &mut Game, i: usize, target: usize, now: u64) -> ScanResultEvent {
        let token = game.badges[target].token.clone();
        scan_token(game, i, token, now)
    }

    #[track_caller]
    fn scan_token(game: &mut Game, i: usize, token: String, now: u64) -> ScanResultEvent {
        let id = i.to_string();
        match &at(game, now, Cmd::Scan { id, token })[..] {
            [
                Effect::Event {
                    to: To::Player(to),
                    event: Event::ScanResult(result),
                },
                rest @ ..,
            ] => {
                assert_eq!(*to, i.to_string());
                assert!(rest.is_empty() || result.outcome == ScanOutcome::Report);
                result.clone()
            }
            other => panic!("not one scan result: {other:?}"),
        }
    }

    fn answer(
        outcome: ScanOutcome,
        player: Option<PublicPlayer>,
        ready_at: Option<u64>,
    ) -> ScanResultEvent {
        ScanResultEvent {
            outcome,
            player,
            number: None,
            ready_at,
        }
    }

    /// The scan answers `expected` and changes nothing.
    #[track_caller]
    fn only_answers(
        game: &mut Game,
        i: usize,
        target: usize,
        now: u64,
        expected: &ScanResultEvent,
    ) {
        let before = game.clone();
        assert_eq!(scan(game, i, target, now), *expected);
        assert_eq!(*game, before);
    }

    #[track_caller]
    fn nothing(game: &mut Game, i: usize, target: usize, now: u64) {
        only_answers(
            game,
            i,
            target,
            now,
            &answer(ScanOutcome::Nothing, None, None),
        );
    }

    /// Player `i` starts a kill: when it lands.
    #[track_caller]
    pub fn kill(game: &mut Game, i: usize, target: usize, now: u64) -> u64 {
        assert_eq!(scan(game, i, target, now).outcome, ScanOutcome::Kill);
        let pending = game.players[target].pending_kill.as_ref().unwrap();
        assert_eq!(pending.killer, i.to_string());
        pending.dying_at
    }

    pub fn undo(i: usize) -> Cmd {
        Cmd::UndoKill { id: i.to_string() }
    }

    pub fn kick(i: usize) -> Cmd {
        Cmd::Kick { id: i.to_string() }
    }

    pub fn gone(i: usize) -> Effect {
        Effect::Gone {
            player: i.to_string(),
        }
    }

    /// A death that has just happened: only a killed player still has to see it.
    pub fn dead(cause: DeathCause) -> Option<Death> {
        let seen = cause != DeathCause::Killed;
        Some(Death { cause, seen })
    }

    /// What the phones and the screens hear when the game is over.
    pub fn end_sounds(game: &Game, winners: Role) -> Vec<Effect> {
        let mut sounds: Vec<Effect> = Vec::new();
        for player in &game.players {
            let won = player.role == Some(winners);
            let name = if won {
                SoundCue::Victory
            } else {
                SoundCue::Defeat
            };
            sounds.push(sound(To::Player(player.id.clone()), name));
        }
        sounds.push(sound(To::Screens, SoundCue::Victory));
        sounds
    }

    #[track_caller]
    pub fn ended(game: &Game, winner: Winner, reason: WinReason) {
        assert_eq!(game.phase, GamePhaseName::Ended);
        assert_eq!(game.outcome, Some(Outcome { winner, reason }));
        assert_eq!(game.next_deadline(), None);
        assert_eq!(game.log.last().unwrap().code, "game.log.ended");
    }

    #[test]
    fn row_3_not_playing_or_dead() {
        let mut game = started(4);
        nothing(&mut game, 0, 1, NOW);

        let mut game = playing(1, 4);
        kill(&mut game, 0, 1, T);
        at(&mut game, LANDED, Cmd::Tick);
        // A ghost cannot even report the own body.
        nothing(&mut game, 1, 1, LANDED);
        nothing(&mut game, 1, 2, LANDED);

        scan(&mut game, 2, 1, LANDED);
        assert_eq!(game.phase, GamePhaseName::Meeting);
        nothing(&mut game, 0, 2, T + 60_000);
        nothing(&mut game, 2, 1, T + 60_000);

        let winner = Winner::Crew;
        ok(&mut game, Cmd::End { winner });
        nothing(&mut game, 0, 2, T + 60_000);
    }

    /// Row 4, for a crew member and a saboteur, and the shortest gathering.
    #[test]
    fn report_starts_meeting() {
        for (reporter, gather_s, gather_ms) in [(2, 45, 45_000), (0, 0, 4000)] {
            let mut game = playing(1, 4);
            game.settings.gather_s = gather_s;
            kill(&mut game, 0, 1, T);
            at(&mut game, LANDED, Cmd::Tick);
            let body = Some(game.players[1].public());
            let result = scan(&mut game, reporter, 1, LANDED);
            assert_eq!(result, answer(ScanOutcome::Report, body, None));
            assert_eq!(game.phase, GamePhaseName::Meeting);
            assert_eq!(game.ends_at, Some(LANDED + gather_ms));
            let meeting = Meeting {
                stage: MeetingStage::Gather,
                reason: MeetingReason::Body,
                caller: Some(reporter.to_string()),
                body: Some("1".into()),
                splash_until: Some(LANDED + 4000),
                votes: Vec::new(),
                revote: Vec::new(),
                voted_out: None,
                tie: false,
                result: None,
            };
            assert_eq!(game.meeting, Some(meeting));
            // The last entry is that of the meeting.
            let entry = &game.log[game.log.len() - 2];
            assert_eq!((entry.at, entry.code.as_str()), (LANDED, "game.log.report"));
            assert_eq!(entry.params["name"], format!("P{reporter}"));
            assert_eq!(entry.params["body"], "P1");
        }
    }

    #[test]
    fn row_5_nothing_to_learn() {
        let mut game = playing(2, 5);
        // A crew member learns the same from everybody, also from a player who is dying.
        kill(&mut game, 0, 2, T);
        for target in [0, 2, 3, 4] {
            nothing(&mut game, 3, target, T);
        }
        // A badge without a player.
        nothing(&mut game, 1, 14, T);
        // A dead player without a body.
        ok(&mut game, kick(4));
        nothing(&mut game, 1, 4, T);
        nothing(&mut game, 3, 4, T);
    }

    #[test]
    fn ghost_self_and_unknown_token() {
        let mut game = playing(2, 5);
        ok(&mut game, kick(1));
        nothing(&mut game, 1, 2, T);
        nothing(&mut game, 0, 0, T);
        // Row 5 comes before row 6: a dead saboteur is no teammate.
        nothing(&mut game, 0, 1, T);
        let before = game.clone();
        let unknown = scan_token(&mut game, 0, "no badge".into(), T);
        assert_eq!(unknown, answer(ScanOutcome::Nothing, None, None));
        assert_eq!(game, before);

        let stranger = Cmd::Scan {
            id: "9".into(),
            token: game.badges[2].token.clone(),
        };
        fails(&mut game, stranger, "err.unknown_player");
    }

    #[test]
    fn row_6_teammate() {
        let mut game = playing(2, 5);
        let expected = answer(ScanOutcome::Teammate, Some(game.players[1].public()), None);
        // The cooldown does not matter.
        for now in [PLAYING, T] {
            only_answers(&mut game, 0, 1, now, &expected);
        }
    }

    /// Row 7.
    #[test]
    fn second_saboteur_gets_nothing() {
        let mut game = playing(2, 5);
        kill(&mut game, 0, 2, T);
        nothing(&mut game, 1, 2, T);
        // Before row 8: the killer's own cooldown is running.
        nothing(&mut game, 0, 2, T);
        assert_eq!(game.players[1].kill_ready_at, Some(T));
    }

    #[test]
    fn row_8_kill_cooldown() {
        let mut game = playing(1, 4);
        let target = Some(game.players[1].public());
        let expected = answer(ScanOutcome::KillCooldown, target, Some(T));
        for now in [PLAYING, T - 1] {
            only_answers(&mut game, 0, 1, now, &expected);
        }
        kill(&mut game, 0, 1, T);
    }

    #[test]
    fn row_9_starts_kill() {
        let mut game = playing(1, 4);
        let mut expected = game.clone();
        let victim = Some(game.players[1].public());
        let result = scan(&mut game, 0, 1, T);
        assert_eq!(result, answer(ScanOutcome::Kill, victim, None));

        let entry = game.log.last().unwrap();
        assert_eq!((entry.at, entry.code.as_str()), (T, "game.log.kill"));
        assert_eq!(entry.params["killer"], "P0");
        assert_eq!(entry.params["victim"], "P1");
        // Nothing else is different.
        expected.log.clone_from(&game.log);
        expected.players[0].kill_ready_at = Some(T + 60_000);
        let pending = &game.players[1].pending_kill;
        expected.players[1].pending_kill.clone_from(pending);
        assert_eq!(game, expected);
    }

    #[test]
    fn kill_delay_in_range() {
        let game = playing(1, 4);
        let delay = |game: &Game, seed: u64| {
            let mut game = game.clone();
            let token = game.badges[1].token.clone();
            let id = "0".into();
            let mut rng = StdRng::seed_from_u64(seed);
            game.apply(Cmd::Scan { id, token }, T, &mut rng).unwrap();
            game.players[1].pending_kill.as_ref().unwrap().dying_at - T
        };
        let delays: Vec<u64> = (0..200).map(|seed| delay(&game, seed)).collect();
        assert!(delays.iter().all(|d| (10_000..=20_000).contains(d)));
        // Spread over the whole range.
        assert!(delays.iter().any(|d| *d < 11_000));
        assert!(delays.iter().any(|d| *d > 19_000));

        let mut fixed = game;
        fixed.settings.kill_delay_max_s = 10;
        assert!((0..20).all(|seed| delay(&fixed, seed) == 10_000));
    }

    #[test]
    fn victim_alive_until_due() {
        let mut game = playing(1, 4);
        // The emergency cooldown is over.
        at(&mut game, T, Cmd::Tick);
        let before = game.players[1].clone();
        let due = kill(&mut game, 0, 1, T);
        let dying = game.clone();
        assert_eq!(at(&mut game, due - 1, Cmd::Tick), []);
        assert_eq!(game, dying);
        // Only the hidden pending kill is new.
        let mut victim = game.players[1].clone();
        assert!(victim.pending_kill.take().is_some());
        assert_eq!(victim, before);
        assert_eq!(victim.death, None);
    }

    #[test]
    fn kill_lands() {
        // A tick that comes late changes nothing.
        for late in [0, 600_000] {
            let mut game = playing(1, 4);
            let due = kill(&mut game, 0, 1, T);
            let effects = at(&mut game, due + late, Cmd::Tick);
            let killed = Effect::Event {
                to: To::Player("1".into()),
                event: Event::Killed(KilledEvent {}),
            };
            let push = Effect::Push {
                player: "1".into(),
                kind: PushKind::Killed,
            };
            assert_eq!(effects, [killed, push]);
            let victim = &game.players[1];
            assert_eq!(victim.death, dead(DeathCause::Killed));
            assert!(victim.body);
            assert_eq!(victim.pending_kill, None);
            assert_eq!(game.phase, GamePhaseName::Playing);
            let entry = game.log.last().unwrap();
            assert_eq!((entry.at, entry.code.as_str()), (due, "game.log.death"));
            assert_eq!(entry.params["name"], "P1");
        }
    }

    #[test]
    fn cooldown_restarts_at_scan() {
        let mut game = playing(1, 5);
        kill(&mut game, 0, 1, T + 5000);
        assert_eq!(game.players[0].kill_ready_at, Some(T + 65_000));
        at(&mut game, T + 30_000, Cmd::Tick);
        assert_eq!(game.players[0].kill_ready_at, Some(T + 65_000));
        kill(&mut game, 0, 2, T + 65_000);
    }

    #[test]
    fn saboteurs_win_on_parity() {
        let mut game = playing(2, 3);
        let due = kill(&mut game, 0, 2, T);
        // One second later, so it would land after the game is over.
        kill(&mut game, 1, 3, T + 1000);
        let effects = at(&mut game, T + 600_000, Cmd::Tick);
        ended(&game, Winner::Saboteurs, WinReason::Kills);
        let entry = game.log.last().unwrap();
        assert_eq!(entry.at, due);
        assert_eq!(entry.params["winner"], "saboteurs");
        // The event and the push of the first victim come before.
        assert_eq!(effects[2..], end_sounds(&game, Role::Saboteur));
        assert_eq!(game.players[3].death, None);
        assert_eq!(game.players[3].pending_kill, None);
    }

    #[test]
    fn undo_pending_kill() {
        let mut game = playing(1, 4);
        // The emergency cooldown is over.
        at(&mut game, T, Cmd::Tick);
        let victim = game.players[1].clone();
        kill(&mut game, 0, 1, T);
        assert_eq!(at(&mut game, T, undo(1)), []);
        assert_eq!(game.players[1], victim);
        assert_eq!(game.players[0].kill_ready_at, Some(T + 60_000));
        assert_eq!(game.next_deadline(), None);
        let entry = game.log.last().unwrap();
        assert_eq!((entry.at, entry.code.as_str()), (T, "game.log.undo"));
        assert_eq!(entry.params["name"], "P1");
    }

    #[test]
    fn undo_landed_kill() {
        let mut game = playing(1, 4);
        let victim = game.players[1].clone();
        kill(&mut game, 0, 1, T);
        at(&mut game, LANDED, Cmd::Tick);
        ok(&mut game, undo(1));
        assert_eq!(game.players[1], victim);
    }

    fn last_codes(game: &Game, count: usize) -> Vec<&str> {
        let log = &game.log[game.log.len() - count..];
        log.iter().map(|entry| entry.code.as_str()).collect()
    }

    #[test]
    fn undo_brings_back_a_round_that_kills_ended() {
        let mut game = playing(2, 3);
        at(&mut game, T, sabotage(player(0)));
        kill(&mut game, 0, 2, T);
        // Still pending when the game ends, so it is dropped.
        kill(&mut game, 1, 3, T + 1000);
        at(&mut game, T + 600_000, Cmd::Tick);
        ended(&game, Winner::Saboteurs, WinReason::Kills);

        let now = T + 700_000;
        assert_eq!(at(&mut game, now, undo(2)), []);
        assert_eq!(game.phase, GamePhaseName::Playing);
        assert_eq!((&game.outcome, &game.meeting), (&None, &None));
        assert!(!game.comms_sabotaged);
        for player in &game.players {
            assert_eq!((&player.death, player.body), (&None, false));
            assert_eq!(player.pending_kill, None);
            let saboteur = player.role == Some(Role::Saboteur);
            assert_eq!(player.kill_ready_at, saboteur.then_some(now + 60_000));
        }
        assert_eq!(game.emergency_ready_at, now + 30_000);
        assert_eq!(game.sabotage_ready_at, now + 60_000);
        assert_eq!(game.next_deadline(), Some(now + 30_000));
        assert_eq!(last_codes(&game, 2), ["game.log.undo", "game.log.reopened"]);
        let entry = game.log.last().unwrap();
        assert_eq!((entry.at, entry.params["name"].as_str()), (now, "P2"));

        // It can end like any other round.
        kill(&mut game, 0, 2, now + 60_000);
        at(&mut game, now + 80_000, Cmd::Tick);
        ended(&game, Winner::Saboteurs, WinReason::Kills);
    }

    #[test]
    fn undo_leaves_a_round_ended_that_is_still_won() {
        let mut game = playing(2, 4);
        kill(&mut game, 0, 2, T);
        at(&mut game, LANDED, Cmd::Tick);
        for (i, victim) in [(0, 3), (1, 4)] {
            kill(&mut game, i, victim, T + 60_000);
        }
        // Both land: 2 saboteurs against 1 crew member.
        at(&mut game, T + 60_000, Cmd::CallMeeting { caller: None });
        ended(&game, Winner::Saboteurs, WinReason::Kills);

        let mut expected = game.clone();
        at(&mut game, T + 70_000, undo(3));
        expected.players[3].death = None;
        assert_eq!(last_codes(&game, 1), ["game.log.undo"]);
        expected.log.clone_from(&game.log);
        assert_eq!(game, expected);

        // Without a saboteur the crew would have won, so that is no round to go on with.
        let mut without = game.clone();
        for i in [0, 1] {
            ok(&mut without, kick(i));
        }
        ok(&mut without, undo(4));
        assert_eq!(without.phase, GamePhaseName::Ended);
        assert_eq!(without.outcome, game.outcome);

        at(&mut game, T + 70_000, undo(4));
        assert_eq!(game.phase, GamePhaseName::Playing);
        assert_eq!(game.outcome, None);
        // The first one was found dead by the meeting and stays so.
        assert_eq!(game.players[2].death, dead(DeathCause::Killed));
    }

    #[test]
    fn undo_after_another_end_is_refused() {
        let mut game = playing(1, 5);
        kill(&mut game, 0, 1, T);
        at(&mut game, LANDED, Cmd::Tick);
        // The kick of the only saboteur: `votes`.
        let winner = Winner::Saboteurs;
        for (cmd, reason) in [
            (kick(0), WinReason::Votes),
            (Cmd::End { winner }, WinReason::Gm),
        ] {
            let mut game = game.clone();
            ok(&mut game, cmd);
            assert_eq!(game.outcome.as_ref().unwrap().reason, reason);
            fails(&mut game, undo(1), "err.bad_target");
            fails(&mut game, undo(9), "err.unknown_player");
        }

        // The numbers decided, but a kick is no kill.
        for i in [2, 3, 4] {
            ok(&mut game, kick(i));
        }
        ended(&game, Winner::Saboteurs, WinReason::Kills);
        for i in [0, 2, 4, 5] {
            fails(&mut game, undo(i), "err.bad_target");
        }
        // The real one can be undone, also after a vote that decided by numbers.
        ok(&mut game, undo(1));
        assert_eq!(game.phase, GamePhaseName::Playing);
        let mut game = playing(2, 4);
        kill(&mut game, 0, 2, T);
        at(&mut game, LANDED, Cmd::Tick);
        at(&mut game, LANDED, Cmd::CallMeeting { caller: None });
        for _ in 0..2 {
            advance(&mut game, LANDED);
        }
        let (id, target) = ("0".into(), Some("3".into()));
        at(&mut game, LANDED, Cmd::Vote { id, target });
        for _ in 0..3 {
            advance(&mut game, LANDED);
        }
        ended(&game, Winner::Saboteurs, WinReason::Kills);
        fails(&mut game, undo(3), "err.bad_target");
        ok(&mut game, undo(2));
        assert_eq!(game.phase, GamePhaseName::Playing);
    }

    #[test]
    fn undo_needs_a_kill() {
        let mut game = playing(1, 5);
        fails(&mut game, undo(1), "err.bad_target");
        fails(&mut game, undo(9), "err.unknown_player");
        ok(&mut game, kick(1));
        fails(&mut game, undo(1), "err.bad_target");
        fails(&mut ready(4), undo(1), "err.bad_target");
    }

    #[test]
    fn kick_in_game() {
        let mut game = playing(2, 5);
        assert_eq!(ok(&mut game, kick(2)), [gone(2)]);
        assert_eq!(game.players[2].death, dead(DeathCause::Kicked));
        assert!(!game.players[2].body);
        assert_eq!(game.phase, GamePhaseName::Playing);
        let entry = game.log.last().unwrap();
        assert_eq!(entry.code, "game.log.kicked");
        assert_eq!(entry.params["name"], "P2");
        fails(&mut game, kick(9), "err.unknown_player");

        // 2 saboteurs against 3 crew members: the next one is too many.
        ok(&mut game, kick(3));
        let effects = ok(&mut game, kick(4));
        ended(&game, Winner::Saboteurs, WinReason::Kills);
        assert_eq!(effects[0], gone(4));
        assert_eq!(effects[1..], end_sounds(&game, Role::Saboteur));

        // The winner stays, whoever is kicked afterwards.
        let outcome = game.outcome.clone();
        assert_eq!(ok(&mut game, kick(0)), [gone(0)]);
        ok(&mut game, kick(1));
        assert_eq!(game.outcome, outcome);
    }

    #[test]
    fn kick_last_saboteur() {
        // Also during the reveal, which must not go on to `playing`.
        let mut revealing = started(4);
        for (i, player) in revealing.players.iter_mut().enumerate() {
            player.role = Some(if i == 0 { Role::Saboteur } else { Role::Crew });
        }
        for mut game in [playing(1, 3), revealing] {
            let effects = ok(&mut game, kick(0));
            ended(&game, Winner::Crew, WinReason::Votes);
            assert_eq!(game.log.last().unwrap().params["winner"], "crew");
            assert_eq!(effects[1..], end_sounds(&game, Role::Crew));
        }
    }

    #[test]
    fn kick_drops_pending_kills() {
        let mut game = playing(2, 7);
        // The emergency cooldown is over.
        at(&mut game, T, Cmd::Tick);
        kill(&mut game, 0, 2, T);
        let other = kill(&mut game, 1, 3, T + 1000);
        ok(&mut game, kick(0));
        // Only the kill of the other saboteur is left, and a dead one has no cooldown.
        assert_eq!(game.players[2].pending_kill, None);
        assert_eq!(game.players[0].kill_ready_at, None);
        assert_eq!(game.next_deadline(), Some(other));
        ok(&mut game, kick(3));
        assert_eq!(game.next_deadline(), None);
        assert_eq!(game.players[3].death, dead(DeathCause::Kicked));
    }

    #[test]
    fn kick_removes_body() {
        let mut game = playing(1, 5);
        kill(&mut game, 0, 1, T);
        at(&mut game, LANDED, Cmd::Tick);
        ok(&mut game, kick(1));
        assert_eq!(game.players[1].death, dead(DeathCause::Kicked));
        nothing(&mut game, 2, 1, LANDED);
    }

    #[test]
    fn kick_in_lobby() {
        let mut game = ready(5);
        assert_eq!(ok(&mut game, kick(4)), [gone(4)]);
        assert_eq!(game.players.len(), 4);
        assert_eq!(game.phase, GamePhaseName::Lobby);
    }

    #[test]
    fn ack_death_sets_seen() {
        let ack = |i: usize| Cmd::AckDeath { id: i.to_string() };
        let mut game = playing(1, 4);
        kill(&mut game, 0, 1, T);
        // Still alive: nothing happens, and nothing tells of the pending kill.
        let before = game.clone();
        assert_eq!(ok(&mut game, ack(1)), []);
        assert_eq!(game, before);

        at(&mut game, LANDED, Cmd::Tick);
        assert_eq!(ok(&mut game, ack(1)), []);
        let cause = DeathCause::Killed;
        let seen = Some(Death { cause, seen: true });
        assert_eq!(game.players[1].death, seen);
        fails(&mut game, ack(9), "err.unknown_player");
    }

    #[test]
    fn end_by_gm() {
        let winner = Winner::Crew;
        fails(&mut ready(4), Cmd::End { winner }, "err.not_playing");

        let mut game = playing(1, 4);
        kill(&mut game, 0, 1, T);
        for mut game in [started(4), game] {
            let effects = ok(&mut game, Cmd::End { winner });
            ended(&game, Winner::Crew, WinReason::Gm);
            assert_eq!(effects, end_sounds(&game, Role::Crew));
            assert!(game.players.iter().all(|p| p.pending_kill.is_none()));

            let before = game.clone();
            assert_eq!(at(&mut game, T + 600_000, Cmd::Tick), []);
            assert_eq!(game, before);
            // A second click does not end it again.
            let winner = Winner::Saboteurs;
            fails(&mut game, Cmd::End { winner }, "err.not_playing");
        }
    }

    #[test]
    fn end_clears_meeting() {
        let winner = Winner::Crew;
        // The kick of the only saboteur decides the game.
        for cmd in [Cmd::End { winner }, kick(0)] {
            let mut game = playing(1, 4);
            kill(&mut game, 0, 1, T);
            at(&mut game, LANDED, Cmd::Tick);
            scan(&mut game, 2, 1, LANDED);
            assert!(game.meeting.is_some());
            ok(&mut game, cmd);
            assert_eq!(game.phase, GamePhaseName::Ended);
            assert_eq!(game.meeting, None);
            assert_eq!(game.next_deadline(), None);
        }
    }

    fn sabotage(by: Actor) -> Cmd {
        Cmd::Sabotage { by }
    }

    fn fixed(by: Actor) -> Cmd {
        Cmd::CommsFixed { by }
    }

    fn player(i: usize) -> Actor {
        Actor::Player(i.to_string())
    }

    #[track_caller]
    fn fails_at(game: &mut Game, now: u64, cmd: Cmd, code: &str) {
        let before = game.clone();
        assert_eq!(game.apply(cmd, now, &mut rng()).unwrap_err().code, code);
        assert_eq!(*game, before);
    }

    #[test]
    fn sabotage_rules() {
        for mut game in [ready(5), started(5)] {
            fails(&mut game, sabotage(player(9)), "err.unknown_player");
            fails(&mut game, sabotage(player(0)), "err.not_playing");
            fails(&mut game, sabotage(Actor::Gm), "err.not_playing");
        }

        let mut game = playing(2, 6);
        assert_eq!(game.sabotage_ready_at, T);
        // A crew member learns nothing of the cooldown.
        fails_at(&mut game, T - 1, sabotage(player(2)), "err.not_saboteur");
        fails_at(&mut game, T, sabotage(Actor::Station), "err.not_saboteur");
        let code = "err.sabotage_cooldown";
        fails_at(&mut game, T - 1, sabotage(player(0)), code);
        let mut by_gm = game.clone();

        let alert = [sound(To::All, SoundCue::Alert)];
        assert_eq!(at(&mut game, T, sabotage(player(0))), alert);
        assert!(game.comms_sabotaged);
        let entry = game.log.last().unwrap();
        assert_eq!((entry.at, entry.code.as_str()), (T, "game.log.sabotage"));
        assert_eq!(entry.params["name"], "P0");
        // Before the cooldown, but after the role.
        let code = "err.sabotage_active";
        for by in [player(1), Actor::Gm] {
            fails_at(&mut game, T - 1, sabotage(by), code);
        }
        fails_at(&mut game, T, sabotage(player(2)), "err.not_saboteur");

        // The GM does not wait for the cooldown.
        assert_eq!(at(&mut by_gm, PLAYING, sabotage(Actor::Gm)), alert);
        assert_eq!(by_gm.log.last().unwrap().params["name"], "");
        // The seed is drawn anew each time.
        let seed = by_gm.comms_seed;
        at(&mut by_gm, PLAYING, fixed(Actor::Gm));
        assert_eq!(by_gm.comms_seed, seed);
        let mut other = StdRng::seed_from_u64(2);
        let cmd = sabotage(Actor::Gm);
        by_gm.apply(cmd, PLAYING, &mut other).unwrap();
        assert_ne!(by_gm.comms_seed, seed);
    }

    #[test]
    fn dead_saboteurs_sabotage_unless_kicked() {
        let mut game = playing(2, 6);
        game.players[0].death = dead(DeathCause::VotedOut);
        at(&mut game, T, sabotage(player(0)));
        assert!(game.comms_sabotaged);

        let mut game = playing(2, 6);
        ok(&mut game, kick(0));
        fails_at(&mut game, T, sabotage(player(0)), "err.not_saboteur");
    }

    #[test]
    fn comms_fixed_rules() {
        let mut game = playing(1, 5);
        for by in [Actor::Station, Actor::Gm] {
            fails(&mut ready(4), fixed(by.clone()), "err.no_sabotage");
            fails(&mut game, fixed(by), "err.no_sabotage");
        }
        fails(&mut game, fixed(player(0)), "err.forbidden");
        at(&mut game, T, sabotage(player(0)));
        for i in [0, 1, 9] {
            fails(&mut game, fixed(player(i)), "err.forbidden");
        }

        let mut meeting = game.clone();
        let heard = [sound(To::All, SoundCue::Fixed)];
        assert_eq!(at(&mut game, T + 5000, fixed(Actor::Station)), heard);
        assert!(!game.comms_sabotaged);
        let entry = game.log.last().unwrap();
        let expected = (T + 5000, "game.log.fixed");
        assert_eq!((entry.at, entry.code.as_str()), expected);
        // The cooldown starts again.
        let ready_at = T + 65_000;
        assert_eq!(game.sabotage_ready_at, ready_at);
        let code = "err.sabotage_cooldown";
        fails_at(&mut game, ready_at - 1, sabotage(player(0)), code);
        at(&mut game, ready_at, sabotage(player(0)));

        at(&mut meeting, T, Cmd::CallMeeting { caller: None });
        for by in [player(0), Actor::Gm] {
            fails(&mut meeting, sabotage(by), "err.not_playing");
        }
        assert_eq!(at(&mut meeting, T, fixed(Actor::Gm)), heard);
        fails(&mut meeting, fixed(Actor::Gm), "err.no_sabotage");
    }

    #[test]
    fn emergency_cooldown_is_a_deadline() {
        let mut game = playing(1, 4);
        let ready_at = PLAYING + 30_000;
        assert_eq!(game.next_deadline(), Some(ready_at));
        let mut expected = game.clone();
        assert_eq!(at(&mut game, ready_at - 1, Cmd::Tick), []);
        assert_eq!(game, expected);
        assert_eq!(at(&mut game, ready_at, Cmd::Tick), []);
        expected.emergency_ready_at = 0;
        assert_eq!(game, expected);
        assert_eq!(game.next_deadline(), None);

        // Only while playing: a meeting restarts it anyway.
        let mut game = playing(1, 4);
        at(&mut game, PLAYING, Cmd::CallMeeting { caller: None });
        at(&mut game, ready_at, Cmd::Tick);
        assert_eq!(game.next_deadline(), game.ends_at);
        assert_eq!(game.emergency_ready_at, ready_at);

        // A kill that is due at 0 is not taken for a cooldown that is over.
        let mut game = expected;
        game.players[1].pending_kill = Some(PendingKill {
            dying_at: 0,
            killer: "0".into(),
        });
        at(&mut game, 0, Cmd::Tick);
        assert_eq!(game.players[1].death, dead(DeathCause::Killed));
    }

    #[test]
    fn new_lobby_drops_kicked_players() {
        let mut game = playing(1, 6);
        let kicked = game.players[2].clone();
        kill(&mut game, 0, 1, T);
        at(&mut game, LANDED, Cmd::Tick);
        ok(&mut game, kick(2));
        let winner = Winner::Crew;
        ok(&mut game, Cmd::End { winner });
        ok(&mut game, kick(4));
        ok(&mut game, Cmd::NewLobby);
        // The killed player stays.
        let kept = |game: &Game| -> Vec<(String, Option<u8>)> {
            let players = game.players.iter();
            players.map(|p| (p.id.clone(), p.badge)).collect()
        };
        let expected = [(0, 1), (1, 2), (3, 4), (5, 6), (6, 7)];
        let expected = expected.map(|(id, badge): (u8, u8)| (id.to_string(), Some(badge)));
        assert_eq!(kept(&game), expected);

        // Name, colour and badge are free again.
        let join = Cmd::Join {
            id: "7".into(),
            short_code: "CODE7".into(),
            name: kicked.name,
            color: kicked.color,
            code: game.join_code.clone(),
        };
        ok(&mut game, join);
        assert_eq!(scan(&mut game, 7, 2, NOW).outcome, ScanOutcome::Linked);
        ok(&mut game, Cmd::Leave { id: "7".into() });
        ok(&mut game, Cmd::Leave { id: "6".into() });
        assert_eq!(game.players.len(), 4);
        ok(&mut game, Cmd::Start);
    }

    #[test]
    fn next_deadline_is_earliest() {
        let mut game = playing(2, 7);
        assert_eq!(game.next_deadline(), Some(PLAYING + 30_000));
        at(&mut game, T, Cmd::Tick);
        assert_eq!(game.next_deadline(), None);
        // The later kill hits the player who comes first.
        let first = kill(&mut game, 0, 3, T);
        let second = kill(&mut game, 1, 2, T + 1000);
        assert!(first < second);
        assert_eq!(game.next_deadline(), Some(first));
        at(&mut game, first, Cmd::Tick);
        assert_eq!(game.next_deadline(), Some(second));

        // The end of a stage counts too, before a kill and after it.
        for ends_at in [first + 1, second + 1] {
            game.ends_at = Some(ends_at);
            assert_eq!(game.next_deadline(), Some(second.min(ends_at)));
        }
        game.ends_at = None;
        at(&mut game, second, Cmd::Tick);
        assert_eq!(game.next_deadline(), None);
    }

    #[test]
    fn late_tick_lands_kills_in_order() {
        let mut game = playing(2, 7);
        let first = kill(&mut game, 0, 3, T);
        let second = kill(&mut game, 1, 2, T + 1000);
        at(&mut game, T + 600_000, Cmd::Tick);
        let deaths = game.log.iter().filter(|e| e.code == "game.log.death");
        let deaths: Vec<_> = deaths.map(|e| (e.at, e.params["name"].as_str())).collect();
        assert_eq!(deaths, [(first, "P3"), (second, "P2")]);
    }

    #[test]
    fn replaced_badge_is_the_target() {
        let mut game = playing(1, 4);
        ok(&mut game, link(1, Some(15)));
        nothing(&mut game, 0, 1, T);
        let victim = Some(game.players[1].public());
        let result = scan(&mut game, 0, 14, T);
        assert_eq!(result, answer(ScanOutcome::Kill, victim, None));
    }

    #[test]
    fn latest_time_does_not_overflow() {
        let mut game = playing(1, 4);
        assert_eq!(kill(&mut game, 0, 1, u64::MAX), u64::MAX);
        assert_eq!(game.players[0].kill_ready_at, Some(u64::MAX));
        at(&mut game, u64::MAX, Cmd::Tick);
        scan(&mut game, 2, 1, u64::MAX);
        assert_eq!(game.ends_at, Some(u64::MAX));
    }

    #[test]
    fn snapshot_roundtrip() {
        let mut dying = playing(1, 4);
        kill(&mut dying, 0, 1, T);
        let mut meeting = dying.clone();
        at(&mut meeting, LANDED, Cmd::Tick);
        scan(&mut meeting, 2, 1, LANDED);
        let mut over = meeting.clone();
        let winner = Winner::Crew;
        ok(&mut over, Cmd::End { winner });
        for game in [dying, meeting, over] {
            let json = serde_json::to_string(&game).unwrap();
            assert_eq!(serde_json::from_str::<Game>(&json).unwrap(), game);
        }
    }
}
