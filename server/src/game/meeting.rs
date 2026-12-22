//! Meetings: the call, the stages, the votes and what comes of them.

use super::play::sound;
use super::state::{Effect, Meeting, Player, PlayerId, PushKind, To};
use super::{Game, after};
use crate::error::{ActionResult, err};
use crate::wire::{
    Death, DeathCause, GamePhaseName, GmVote, MeetingReason, MeetingStage, Role, SoundCue, VoteOut,
};

/// The stage `gather` is at least this long, so that the splash can end.
const SPLASH_S: u16 = 4;
const RESULTS_S: u16 = 6;
const VOTE_OUT_S: u16 = 7;

impl Game {
    /// No `caller`: the GM calls it, and only the phase can stop that.
    pub(super) fn call_meeting(
        &mut self,
        caller: Option<PlayerId>,
        now_ms: u64,
    ) -> ActionResult<Vec<Effect>> {
        if self.phase != GamePhaseName::Playing {
            return Err(err("err.not_playing"));
        }
        if let Some(id) = &caller {
            if self.comms_sabotaged {
                return Err(err("err.comms_down"));
            }
            if self.emergency_ready_at > now_ms {
                return Err(err("err.emergency_cooldown"));
            }
            let player = self.player_mut(id)?;
            if player.death.is_some() {
                return Err(err("err.not_alive"));
            }
            let left = player.meetings_left.checked_sub(1);
            player.meetings_left = left.ok_or_else(|| err("err.no_meetings_left"))?;
        }
        Ok(self.start_meeting(caller, None, now_ms))
    }

    /// `body` is the player whose body the `caller` has found.
    pub(super) fn start_meeting(
        &mut self,
        caller: Option<PlayerId>,
        body: Option<PlayerId>,
        at: u64,
    ) -> Vec<Effect> {
        let pending = self.players.iter().filter(|p| p.pending_kill.is_some());
        let victims: Vec<PlayerId> = pending.map(|player| player.id.clone()).collect();
        let mut effects = Vec::new();
        for id in victims {
            effects.extend(self.die(&id, at));
        }
        for player in &mut self.players {
            player.body = false;
        }
        if let Some(winner) = self.check_win() {
            effects.extend(self.announce_end(winner, at));
            return effects;
        }

        let (reason, reason_name) = match (&caller, &body) {
            (None, _) => (MeetingReason::Gm, "gm"),
            (Some(_), None) => (MeetingReason::Button, "button"),
            (Some(_), Some(_)) => (MeetingReason::Body, "body"),
        };
        let player = caller.as_deref().and_then(|id| self.player(id).ok());
        let name = player.map_or_else(String::new, |player| player.name.clone());
        let params = [("reason", reason_name.to_owned()), ("name", name)];
        self.log(at, "game.log.meeting", &params);
        self.phase = GamePhaseName::Meeting;
        self.ends_at = Some(after(at, self.settings.gather_s.max(SPLASH_S)));
        self.meeting = Some(Meeting {
            stage: MeetingStage::Gather,
            reason,
            caller,
            body,
            splash_until: Some(after(at, SPLASH_S)),
            votes: Vec::new(),
            revote: Vec::new(),
            voted_out: None,
            tie: false,
            result: None,
        });
        effects.push(sound(To::All, SoundCue::Alarm));
        effects.extend(self.players.iter().map(|player| Effect::Push {
            player: player.id.clone(),
            kind: PushKind::Meeting,
        }));
        effects
    }

    /// `stage` is the one the GM saw. It may have ended by itself since, and the next one must not
    /// end with it.
    pub(super) fn advance_meeting(
        &mut self,
        stage: MeetingStage,
        now_ms: u64,
    ) -> ActionResult<Vec<Effect>> {
        if self.meeting.as_ref().map(|meeting| meeting.stage) != Some(stage) {
            return Err(err("err.stage_over"));
        }
        Ok(self.end_stage(now_ms))
    }

    /// The stage of the meeting ends and the next one begins, or the meeting is over.
    pub(super) fn end_stage(&mut self, at: u64) -> Vec<Effect> {
        let Some(meeting) = &mut self.meeting else {
            return Vec::new();
        };
        let settings = &self.settings;
        let (stage, seconds) = match meeting.stage {
            MeetingStage::Gather if settings.discussion_s > 0 => {
                (MeetingStage::Discussion, settings.discussion_s)
            }
            MeetingStage::Gather | MeetingStage::Discussion => {
                (MeetingStage::Voting, settings.voting_s)
            }
            MeetingStage::Voting => {
                (meeting.voted_out, meeting.tie) = tally(&self.players, &meeting.votes);
                (MeetingStage::Results, RESULTS_S)
            }
            MeetingStage::Results => (MeetingStage::VoteOut, VOTE_OUT_S),
            MeetingStage::VoteOut => {
                if let Some(winner) = self.check_win() {
                    return self.announce_end(winner, at);
                }
                self.start_playing(at);
                return Vec::new();
            }
        };
        meeting.stage = stage;
        meeting.splash_until = None;
        self.ends_at = Some(after(at, seconds));
        if stage == MeetingStage::VoteOut {
            self.vote_out(at)
        } else {
            Vec::new()
        }
    }

    pub(super) fn vote(
        &mut self,
        id: PlayerId,
        target: Option<PlayerId>,
        now_ms: u64,
    ) -> ActionResult<Vec<Effect>> {
        let voter = self.player(&id)?;
        let meeting = self.meeting.as_ref();
        let Some(meeting) = meeting.filter(|m| m.stage == MeetingStage::Voting) else {
            return Err(err("err.not_voting"));
        };
        if voter.death.is_some() {
            return Err(err("err.not_alive"));
        }
        if meeting.votes.iter().any(|vote| vote.voter == id) {
            return Err(err("err.already_voted"));
        }
        // An empty name in the log is a vote for skip.
        let target_name = match &target {
            None => String::new(),
            Some(target) => match self.player(target) {
                Ok(player) if player.death.is_none() => player.name.clone(),
                _ => return Err(err("err.bad_target")),
            },
        };
        let params = [("name", voter.name.clone()), ("target", target_name)];
        self.log(now_ms, "game.log.vote", &params);
        let mut effects = vec![sound(To::Player(id.clone()), SoundCue::Vote)];
        if let Some(meeting) = &mut self.meeting {
            meeting.revote.retain(|voter| *voter != id);
            meeting.votes.push(GmVote { voter: id, target });
        }
        effects.extend(self.end_voting_if_complete(now_ms));
        Ok(effects)
    }

    /// The voting does not go on once every living player has voted.
    pub(super) fn end_voting_if_complete(&mut self, at: u64) -> Vec<Effect> {
        let complete = self.meeting.as_ref().is_some_and(|meeting| {
            let voted = |player: &Player| meeting.votes.iter().any(|vote| vote.voter == player.id);
            let mut living = self.players.iter().filter(|p| p.death.is_none());
            meeting.stage == MeetingStage::Voting && living.all(voted)
        });
        if complete {
            self.end_stage(at)
        } else {
            Vec::new()
        }
    }

    /// The stage `vote_out` begins: from here on the player whom the votes picked is dead.
    fn vote_out(&mut self, at: u64) -> Vec<Effect> {
        let Some(meeting) = &self.meeting else {
            return Vec::new();
        };
        let tie = meeting.tie;
        // A player who was kicked after the voting is dead already: then it is nobody.
        let picked = self.players.iter_mut().find(|player| {
            player.death.is_none() && Some(&player.id) == meeting.voted_out.as_ref()
        });
        let (voted_out, role) = picked
            .map(|player| {
                player.death = Some(Death {
                    cause: DeathCause::VotedOut,
                    // Only a killed player has a screen to see.
                    seen: true,
                });
                player.kill_ready_at = None;
                (player.public(), player.role)
            })
            .unzip();
        if let Some(player) = &voted_out {
            self.log(at, "game.log.voted_out", &[("name", player.name.clone())]);
        }
        let reveal = self.settings.reveal_role;
        let result = VoteOut {
            voted_out,
            role: role.flatten().filter(|_| reveal),
            saboteurs_left: reveal.then_some(self.living(Role::Saboteur) as u8),
            tie,
        };
        if let Some(meeting) = &mut self.meeting {
            meeting.result = Some(result);
        }
        vec![sound(To::All, SoundCue::VoteOut)]
    }
}

/// Whom the votes pick, and whether nobody is picked because of a tie. Skip needs only as many
/// votes as the leaders.
fn tally(players: &[Player], votes: &[GmVote]) -> (Option<PlayerId>, bool) {
    let count = |target: Option<&PlayerId>| {
        let votes = votes.iter().filter(|vote| vote.target.as_ref() == target);
        votes.count()
    };
    let most = players.iter().map(|player| count(Some(&player.id))).max();
    let most = most.unwrap_or(0);
    if most <= count(None) {
        return (None, false);
    }
    let mut leaders = players.iter().filter(|p| count(Some(&p.id)) == most);
    match (leaders.next(), leaders.next()) {
        (Some(leader), None) => (Some(leader.id.clone()), false),
        _ => (None, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Cmd;
    use crate::game::lobby::tests::{fails, ok, ready, rng, started};
    use crate::game::play::tests::{
        LANDED, T, advance, at, dead, end_sounds, ended, gone, kick, kill, playing, undo,
    };
    use crate::wire::{Event, KilledEvent, ScanOutcome, WinReason, Winner};

    /// When the voting of a meeting called at `T` begins and ends, with the default settings.
    const VOTING: u64 = T + 45_000 + 90_000;
    const VOTED: u64 = VOTING + 60_000;
    const OUT: u64 = VOTED + 6000;
    const OVER: u64 = OUT + 7000;

    fn call(i: usize) -> Cmd {
        let caller = Some(i.to_string());
        Cmd::CallMeeting { caller }
    }

    fn by_gm() -> Cmd {
        Cmd::CallMeeting { caller: None }
    }

    fn vote(i: usize, target: Option<usize>) -> Cmd {
        let target = target.map(|i| i.to_string());
        let id = i.to_string();
        Cmd::Vote { id, target }
    }

    /// Player 0, 1, … votes for the target at that place. Whoever is not in the list does not vote.
    #[track_caller]
    fn vote_all(game: &mut Game, targets: &[Option<usize>]) {
        for (i, target) in targets.iter().enumerate() {
            at(game, VOTING, vote(i, *target));
        }
    }

    /// The voting has begun: the GM called a meeting at `T`.
    fn voting(sabs: usize, crew: usize) -> Game {
        let mut game = playing(sabs, crew);
        at(&mut game, T, by_gm());
        at(&mut game, VOTING, Cmd::Tick);
        assert_eq!(stage(&game), MeetingStage::Voting);
        game
    }

    #[track_caller]
    fn stage(game: &Game) -> MeetingStage {
        assert_eq!(game.phase, GamePhaseName::Meeting);
        game.meeting.as_ref().unwrap().stage
    }

    fn votes(game: &Game) -> Vec<(&str, Option<&str>)> {
        let votes = game.meeting.as_ref().unwrap().votes.iter();
        votes
            .map(|vote| (vote.voter.as_str(), vote.target.as_deref()))
            .collect()
    }

    fn revote(game: &Game) -> &[PlayerId] {
        &game.meeting.as_ref().unwrap().revote
    }

    fn result(game: &Game) -> Option<VoteOut> {
        game.meeting.as_ref().unwrap().result.clone()
    }

    fn nobody(saboteurs_left: u8, tie: bool) -> Option<VoteOut> {
        Some(VoteOut {
            voted_out: None,
            role: None,
            saboteurs_left: Some(saboteurs_left),
            tie,
        })
    }

    /// The result after these votes in a game of 2 saboteurs and 5 crew members.
    #[track_caller]
    fn outcome(targets: &[Option<usize>]) -> Game {
        let mut game = voting(2, 5);
        vote_all(&mut game, targets);
        at(&mut game, OUT, Cmd::Tick);
        assert_eq!(stage(&game), MeetingStage::VoteOut);
        game
    }

    #[track_caller]
    fn nobody_out(targets: &[Option<usize>], tie: bool) {
        let game = outcome(targets);
        assert_eq!(result(&game), nobody(2, tie), "{targets:?}");
        assert!(game.players.iter().all(|player| player.death.is_none()));
        assert!(game.log.iter().all(|e| e.code != "game.log.voted_out"));
    }

    #[test]
    fn emergency_rules() {
        for mut game in [ready(5), started(5)] {
            fails(&mut game, call(1), "err.not_playing");
            fails(&mut game, by_gm(), "err.not_playing");
        }

        // `fails` acts at a time when every cooldown is still running.
        let mut game = playing(1, 5);
        ok(&mut game, kick(2));
        game.comms_sabotaged = true;
        fails(&mut game, call(2), "err.comms_down");
        game.comms_sabotaged = false;
        fails(&mut game, call(2), "err.emergency_cooldown");
        game.emergency_ready_at = 0;
        fails(&mut game, call(2), "err.not_alive");
        game.players[2].meetings_left = 0;
        fails(&mut game, call(2), "err.not_alive");
        fails(&mut game, call(9), "err.unknown_player");
        game.players[1].meetings_left = 0;
        fails(&mut game, call(1), "err.no_meetings_left");

        // Nothing but the phase stops the GM.
        game.comms_sabotaged = true;
        game.emergency_ready_at = u64::MAX;
        ok(&mut game, by_gm());
        assert_eq!(stage(&game), MeetingStage::Gather);
        assert_eq!(game.meeting.as_ref().unwrap().reason, MeetingReason::Gm);
        for cmd in [call(0), by_gm()] {
            fails(&mut game, cmd, "err.not_playing");
        }
    }

    #[test]
    fn button_uses_up_a_meeting() {
        let mut game = playing(1, 4);
        let ready_at = game.emergency_ready_at;
        let too_early = game.apply(call(1), ready_at - 1, &mut rng()).unwrap_err();
        assert_eq!(too_early.code, "err.emergency_cooldown");
        at(&mut game, ready_at, call(1));
        let meeting = game.meeting.as_ref().unwrap();
        assert_eq!(meeting.reason, MeetingReason::Button);
        assert_eq!(meeting.caller.as_deref(), Some("1"));
        assert_eq!(meeting.body, None);
        let left: Vec<u8> = game.players.iter().map(|p| p.meetings_left).collect();
        assert_eq!(left, [1, 0, 1, 1, 1]);
        let entry = game.log.last().unwrap();
        let expected = (ready_at, "game.log.meeting");
        assert_eq!((entry.at, entry.code.as_str()), expected);
        assert_eq!(entry.params["reason"], "button");
        assert_eq!(entry.params["name"], "P1");
    }

    #[test]
    fn meeting_start_lands_kills_without_bodies() {
        let mut game = playing(2, 7);
        kill(&mut game, 0, 2, T);
        at(&mut game, LANDED, Cmd::Tick);
        assert!(game.players[2].body);
        // Nobody finds player 2; player 3 is still dying and calls the meeting.
        kill(&mut game, 1, 3, LANDED);
        let effects = at(&mut game, LANDED, call(3));

        assert_eq!(stage(&game), MeetingStage::Gather);
        assert!(game.players.iter().all(|player| !player.body));
        assert_eq!(game.players[3].death, dead(DeathCause::Killed));
        assert_eq!(game.players[3].pending_kill, None);
        // Only the victim is told of the kill.
        let push = |i: usize, kind| Effect::Push {
            player: i.to_string(),
            kind,
        };
        let killed = Effect::Event {
            to: To::Player("3".into()),
            event: Event::Killed(KilledEvent {}),
        };
        let mut expected = vec![killed, push(3, PushKind::Killed)];
        expected.push(sound(To::All, SoundCue::Alarm));
        expected.extend((0..9).map(|i| push(i, PushKind::Meeting)));
        assert_eq!(effects, expected);
        let codes: Vec<&str> = game.log.iter().map(|e| e.code.as_str()).collect();
        assert!(codes.ends_with(&["game.log.death", "game.log.meeting"]));
    }

    /// The scan answers the reporter, and the same happens as with every other meeting.
    #[test]
    fn report_lands_kills_too() {
        let mut game = playing(2, 7);
        kill(&mut game, 0, 2, T);
        at(&mut game, LANDED, Cmd::Tick);
        kill(&mut game, 1, 3, LANDED);
        let mut called = game.clone();
        let id = "4".to_string();
        let token = game.badges[2].token.clone();
        let effects = at(&mut game, LANDED, Cmd::Scan { id, token });
        let Effect::Event { to, event } = &effects[0] else {
            panic!("no answer: {effects:?}");
        };
        assert_eq!(*to, To::Player("4".into()));
        assert!(matches!(event, Event::ScanResult(r) if r.outcome == ScanOutcome::Report));
        assert_eq!(effects[1..], at(&mut called, LANDED, call(4)));
        assert!(game.players.iter().all(|player| !player.body));
        assert_eq!(game.players[4].meetings_left, 1);
        assert_eq!(game.log.last().unwrap().params["reason"], "body");
    }

    #[test]
    fn meeting_start_can_end_the_game() {
        // After the first kill it is 2 against 3. Of the two that are pending one alone would
        // decide the game, but both victims die.
        let mut game = playing(2, 4);
        kill(&mut game, 0, 2, T);
        at(&mut game, LANDED, Cmd::Tick);
        for (i, victim) in [(0, 3), (1, 4)] {
            kill(&mut game, i, victim, T + 60_000);
        }
        let mut reported = game.clone();
        let effects = at(&mut game, T + 60_000, call(5));
        ended(&game, Winner::Saboteurs, WinReason::Kills);
        assert_eq!(game.meeting, None);
        for victim in [2, 3, 4] {
            assert_eq!(game.players[victim].death, dead(DeathCause::Killed));
            assert!(!game.players[victim].body);
        }
        // An event and a push for each victim, the end, and no alarm.
        let mut expected = Vec::new();
        for player in ["3", "4"].map(String::from) {
            let to = To::Player(player.clone());
            let event = Event::Killed(KilledEvent {});
            expected.push(Effect::Event { to, event });
            let kind = PushKind::Killed;
            expected.push(Effect::Push { player, kind });
        }
        expected.extend(end_sounds(&game, Role::Saboteur));
        assert_eq!(effects, expected);

        let id = "5".to_string();
        let token = reported.badges[2].token.clone();
        let effects = at(&mut reported, T + 60_000, Cmd::Scan { id, token });
        let Effect::Event { to, event } = &effects[0] else {
            panic!("no answer: {effects:?}");
        };
        assert_eq!(*to, To::Player("5".into()));
        assert!(matches!(event, Event::ScanResult(r) if r.outcome == ScanOutcome::Report));
        assert_eq!(effects[1..], expected);
        ended(&reported, Winner::Saboteurs, WinReason::Kills);
        assert_eq!(reported.meeting, None);
    }

    #[test]
    fn stage_lengths() {
        use MeetingStage::{Discussion, Gather, Results, VoteOut, Voting};
        let run = |gather_s, discussion_s, expected: &[(MeetingStage, u64)]| {
            let mut game = playing(1, 4);
            game.settings.gather_s = gather_s;
            game.settings.discussion_s = discussion_s;
            at(&mut game, T, by_gm());
            let mut now = T;
            for (expected, length) in expected {
                assert_eq!(stage(&game), *expected);
                assert_eq!(game.ends_at, Some(now + length));
                now += length;
                let before = stage(&game);
                at(&mut game, now - 1, Cmd::Tick);
                assert_eq!(stage(&game), before);
                at(&mut game, now, Cmd::Tick);
            }
            assert_eq!(game.phase, GamePhaseName::Playing);
        };
        let rest = [(Voting, 60_000), (Results, 6000), (VoteOut, 7000)];
        let all = [&[(Gather, 45_000), (Discussion, 90_000)][..], &rest].concat();
        run(45, 90, &all);
        run(0, 0, &[&[(Gather, 4000)][..], &rest].concat());
    }

    #[test]
    fn splash_ends() {
        let mut game = playing(1, 4);
        at(&mut game, T, by_gm());
        assert_eq!(game.next_deadline(), Some(T + 4000));
        let mut expected = game.clone();
        assert_eq!(at(&mut game, T + 3999, Cmd::Tick), []);
        assert_eq!(game, expected);
        assert_eq!(at(&mut game, T + 4000, Cmd::Tick), []);
        expected.meeting.as_mut().unwrap().splash_until = None;
        assert_eq!(game, expected);
        assert_eq!(game.next_deadline(), Some(T + 45_000));

        // It does not outlive the stage.
        let mut game = playing(1, 4);
        at(&mut game, T, by_gm());
        advance(&mut game, T + 1000);
        assert_eq!(game.meeting.as_ref().unwrap().splash_until, None);
        assert_eq!(game.next_deadline(), Some(T + 91_000));
    }

    #[test]
    fn voting_ends_early() {
        let mut game = voting(1, 4);
        at(&mut game, VOTING, kick(4));
        vote_all(&mut game, &[None, None, None]);
        assert_eq!(stage(&game), MeetingStage::Voting);
        at(&mut game, VOTING + 5000, vote(3, Some(0)));
        assert_eq!(stage(&game), MeetingStage::Results);
        assert_eq!(game.ends_at, Some(VOTING + 11_000));
    }

    #[test]
    fn meeting_advance_skips_one_stage() {
        use MeetingStage::{Discussion, Results, VoteOut, Voting};
        let over = |game: &mut Game, stage| {
            fails(game, Cmd::MeetingAdvance { stage }, "err.stage_over");
        };
        for mut game in [ready(5), started(5), playing(1, 4)] {
            over(&mut game, Voting);
        }
        let mut game = playing(1, 4);
        at(&mut game, T, by_gm());
        let stages = [(Discussion, 90), (Voting, 60), (Results, 6), (VoteOut, 7)];
        for (i, (expected, seconds)) in (1..).zip(stages) {
            let now = T + i * 1000;
            advance(&mut game, now);
            assert_eq!(stage(&game), expected);
            assert_eq!(game.ends_at, Some(now + seconds * 1000));
        }
        advance(&mut game, T + 5000);
        assert_eq!(game.phase, GamePhaseName::Playing);
        assert_eq!(game.players[0].kill_ready_at, Some(T + 65_000));
        over(&mut game, VoteOut);
    }

    /// A second press, or one that comes just after the stage has ended by itself.
    #[test]
    fn meeting_advance_ends_only_its_stage() {
        use MeetingStage::{Discussion, Gather, Results, VoteOut, Voting};
        let mut game = voting(1, 5);
        at(&mut game, VOTING, vote(1, Some(0)));
        for stage in [Gather, Discussion, Results, VoteOut] {
            fails(&mut game, Cmd::MeetingAdvance { stage }, "err.stage_over");
        }
        at(&mut game, VOTED, Cmd::Tick);
        let late = Cmd::MeetingAdvance { stage: Voting };
        fails(&mut game, late, "err.stage_over");
        assert_eq!(stage(&game), Results);
        advance(&mut game, VOTED);
        assert_eq!(stage(&game), VoteOut);
    }

    #[test]
    fn vote_rules() {
        let mut game = voting(1, 5);
        at(&mut game, VOTING, kick(2));
        fails(&mut game, vote(2, None), "err.not_alive");
        fails(&mut game, vote(9, None), "err.unknown_player");
        for target in [2, 9] {
            fails(&mut game, vote(1, Some(target)), "err.bad_target");
        }
        // Voting for oneself is allowed, and nobody else hears of any vote.
        let heard = [sound(To::Player("1".into()), SoundCue::Vote)];
        assert_eq!(at(&mut game, VOTING, vote(1, Some(1))), heard);
        for target in [Some(1), Some(3), None] {
            fails(&mut game, vote(1, target), "err.already_voted");
        }
        let entry = game.log.last().unwrap();
        assert_eq!((entry.at, entry.code.as_str()), (VOTING, "game.log.vote"));
        assert_eq!(entry.params["name"], "P1");
        assert_eq!(entry.params["target"], "P1");
        at(&mut game, VOTING, vote(3, None));
        assert_eq!(game.log.last().unwrap().params["target"], "");
        assert_eq!(votes(&game), [("1", Some("1")), ("3", None)]);

        at(&mut game, VOTED, Cmd::Tick);
        fails(&mut game, vote(4, None), "err.not_voting");
        let mut game = playing(1, 4);
        fails(&mut game, vote(1, None), "err.not_voting");
        at(&mut game, T, by_gm());
        fails(&mut game, vote(1, None), "err.not_voting");
        at(&mut game, T + 45_000, Cmd::Tick);
        fails(&mut game, vote(1, None), "err.not_voting");
    }

    #[test]
    fn tally_plurality() {
        let mut game = voting(2, 5);
        let targets = [Some(2), Some(2), Some(0), Some(0), Some(0), None, None];
        vote_all(&mut game, &targets);
        // Counted when the voting ends, but nobody is dead before `vote_out`.
        assert_eq!(stage(&game), MeetingStage::Results);
        assert_eq!(result(&game), None);
        assert_eq!(game.players[0].death, None);

        let effects = at(&mut game, VOTING + 6000, Cmd::Tick);
        assert_eq!(effects, [sound(To::All, SoundCue::VoteOut)]);
        let expected = VoteOut {
            voted_out: Some(game.players[0].public()),
            role: Some(Role::Saboteur),
            saboteurs_left: Some(1),
            tie: false,
        };
        assert_eq!(result(&game), Some(expected));
        let voted_out = &game.players[0];
        assert_eq!(voted_out.death, dead(DeathCause::VotedOut));
        assert!(!voted_out.body);
        assert_eq!(voted_out.kill_ready_at, None);
        let entry = game.log.last().unwrap();
        let expected = (VOTING + 6000, "game.log.voted_out");
        assert_eq!((entry.at, entry.code.as_str()), expected);
        assert_eq!(entry.params["name"], "P0");
        // No kill, so there is nothing to undo.
        fails(&mut game, undo(0), "err.bad_target");
    }

    #[test]
    fn tally_tie() {
        nobody_out(&[Some(2), Some(3), Some(2), Some(3), None], true);
        nobody_out(&[Some(0), Some(1), Some(2), Some(3)], true);
        // A tie behind the leader does not matter.
        let game = outcome(&[Some(2), Some(2), Some(3), Some(4)]);
        assert_eq!(game.players[2].death, dead(DeathCause::VotedOut));
    }

    #[test]
    fn tally_skip_wins_or_ties() {
        nobody_out(&[Some(2), None, None], false);
        nobody_out(&[Some(2), Some(2), None, None], false);
        nobody_out(&[None; 6], false);
        // Skip is as good as both leaders, or better: skipped, not a tie.
        nobody_out(&[Some(2), Some(3), None], false);
        nobody_out(&[Some(2), Some(3), None, None], false);
    }

    #[test]
    fn tally_nobody_voted() {
        nobody_out(&[], false);
    }

    /// Whether the votes are anonymous or not, no effect tells who voted for whom.
    #[test]
    fn votes_are_not_told() {
        for anonymous in [false, true] {
            let mut game = voting(1, 4);
            game.settings.anonymous_votes = anonymous;
            for (i, target) in [Some(1), Some(1), None, Some(0), Some(1)]
                .into_iter()
                .enumerate()
            {
                let heard = sound(To::Player(i.to_string()), SoundCue::Vote);
                assert_eq!(at(&mut game, VOTING, vote(i, target)), [heard]);
            }
            let effects = at(&mut game, VOTING + 6000, Cmd::Tick);
            assert_eq!(effects, [sound(To::All, SoundCue::VoteOut)]);
            assert_eq!(game.players[1].death, dead(DeathCause::VotedOut));
        }
    }

    #[test]
    fn reveal_role_off() {
        for (targets, voted_out) in [([Some(0); 5], Some(0)), ([None; 5], None)] {
            let mut game = voting(2, 5);
            game.settings.reveal_role = false;
            vote_all(&mut game, &targets);
            at(&mut game, OUT, Cmd::Tick);
            let expected = VoteOut {
                voted_out: voted_out.map(|i: usize| game.players[i].public()),
                role: None,
                saboteurs_left: None,
                tie: false,
            };
            assert_eq!(result(&game), Some(expected));
        }
    }

    #[test]
    fn last_saboteur_voted_out() {
        let mut game = voting(1, 4);
        vote_all(&mut game, &[Some(1), Some(0), Some(0)]);
        at(&mut game, OVER - 1, Cmd::Tick);
        assert_eq!(stage(&game), MeetingStage::VoteOut);
        assert_eq!(result(&game).unwrap().saboteurs_left, Some(0));
        let effects = at(&mut game, OVER, Cmd::Tick);
        ended(&game, Winner::Crew, WinReason::Votes);
        assert_eq!(game.meeting, None);
        assert_eq!(game.log.last().unwrap().at, OVER);
        assert_eq!(effects, end_sounds(&game, Role::Crew));
    }

    #[test]
    fn crew_member_voted_out_gives_parity() {
        let mut game = voting(2, 3);
        vote_all(&mut game, &[Some(2), Some(2)]);
        at(&mut game, OVER, Cmd::Tick);
        ended(&game, Winner::Saboteurs, WinReason::Kills);
    }

    #[test]
    fn back_to_playing_restarts_cooldowns() {
        let mut game = playing(2, 6);
        game.comms_sabotaged = true;
        at(&mut game, T, by_gm());
        at(&mut game, VOTING, Cmd::Tick);
        vote_all(&mut game, &[None, Some(0)]);
        let mut in_time = game.clone();
        at(&mut in_time, OVER, Cmd::Tick);
        assert_eq!(in_time.emergency_ready_at, OVER + 30_000);
        assert_eq!(in_time.next_deadline(), Some(OVER + 30_000));
        // The tick comes late, but the cooldowns count from the end of the meeting.
        at(&mut game, OVER + 600_000, Cmd::Tick);
        assert_eq!(game.phase, GamePhaseName::Playing);
        assert_eq!(game.meeting, None);
        assert_eq!(game.next_deadline(), None);
        // One vote for skip is as much as the one for player 0.
        for saboteur in &game.players[..2] {
            assert_eq!(saboteur.kill_ready_at, Some(OVER + 60_000));
        }
        assert_eq!(game.emergency_ready_at, 0);
        assert_eq!(game.sabotage_ready_at, OVER + 60_000);
        assert!(game.comms_sabotaged);
    }

    #[test]
    fn voted_out_saboteur_has_no_cooldown() {
        let mut game = voting(2, 6);
        vote_all(&mut game, &[None, Some(0), Some(0)]);
        at(&mut game, OVER, Cmd::Tick);
        assert_eq!(game.phase, GamePhaseName::Playing);
        assert_eq!(game.players[0].kill_ready_at, None);
        assert_eq!(game.players[1].kill_ready_at, Some(OVER + 60_000));
    }

    #[test]
    fn dying_voter_cannot_vote() {
        let mut game = playing(1, 5);
        kill(&mut game, 0, 1, T);
        at(&mut game, T, by_gm());
        at(&mut game, VOTING, Cmd::Tick);
        fails(&mut game, vote(1, None), "err.not_alive");
        fails(&mut game, vote(2, Some(1)), "err.bad_target");
        // The voting does not wait for them either.
        for i in [0, 2, 3, 4, 5] {
            assert_eq!(stage(&game), MeetingStage::Voting);
            at(&mut game, VOTING, vote(i, None));
        }
        assert_eq!(stage(&game), MeetingStage::Results);
    }

    #[test]
    fn overdue_timers_fire_in_order() {
        let restored = |game: &Game| -> Game {
            serde_json::from_str(&serde_json::to_string(game).unwrap()).unwrap()
        };
        let mut game = playing(1, 5);
        at(&mut game, T, by_gm());
        let mut game = restored(&game);
        let effects = at(&mut game, T + 600_000, Cmd::Tick);
        assert_eq!(effects, [sound(To::All, SoundCue::VoteOut)]);
        assert_eq!(game.phase, GamePhaseName::Playing);
        assert_eq!(game.players[0].kill_ready_at, Some(OVER + 60_000));

        // With votes: the tally is applied, and the game is over.
        let mut game = voting(1, 5);
        vote_all(&mut game, &[None, Some(0), Some(0)]);
        let mut game = restored(&game);
        let effects = at(&mut game, T + 600_000, Cmd::Tick);
        ended(&game, Winner::Crew, WinReason::Votes);
        assert_eq!(game.players[0].death, dead(DeathCause::VotedOut));
        assert_eq!(effects[0], sound(To::All, SoundCue::VoteOut));
        assert_eq!(effects[1..], end_sounds(&game, Role::Crew));
        let log = &game.log[game.log.len() - 2..];
        assert_eq!((log[0].at, log[1].at), (OUT, OVER));
    }

    #[test]
    fn snapshot_roundtrip_in_every_stage() {
        let mut game = playing(1, 5);
        at(&mut game, T, by_gm());
        while game.phase == GamePhaseName::Meeting {
            if stage(&game) == MeetingStage::Voting {
                vote_all(&mut game, &[None, Some(2), Some(2)]);
            }
            let json = serde_json::to_string(&game).unwrap();
            assert_eq!(serde_json::from_str::<Game>(&json).unwrap(), game);
            advance(&mut game, VOTING);
        }
    }

    #[test]
    fn latest_time_does_not_overflow() {
        let mut game = playing(1, 4);
        at(&mut game, u64::MAX, by_gm());
        assert_eq!(game.next_deadline(), Some(u64::MAX));
        at(&mut game, u64::MAX, Cmd::Tick);
        assert_eq!(game.phase, GamePhaseName::Playing);
    }

    #[test]
    fn kick_during_voting_drops_votes() {
        let mut game = voting(2, 6);
        let targets = [Some(3), Some(3), Some(0), Some(0), None];
        vote_all(&mut game, &targets);
        assert_eq!(at(&mut game, VOTING, kick(3)), [gone(3)]);
        assert_eq!(votes(&game), [("2", Some("0")), ("4", None)]);
        assert_eq!(revote(&game), ["0", "1"]);
        assert_eq!(stage(&game), MeetingStage::Voting);
        // Those who voted for player 3 may vote again; the others may not.
        at(&mut game, VOTING, vote(0, Some(2)));
        fails(&mut game, vote(2, None), "err.already_voted");
        assert_eq!(revote(&game), ["1"]);

        // The voting waits for the votes that went back.
        for i in [5, 6, 7] {
            at(&mut game, VOTING, vote(i, None));
        }
        assert_eq!(stage(&game), MeetingStage::Voting);
        let mut in_time = game.clone();
        at(&mut in_time, VOTED, Cmd::Tick);
        assert_eq!(stage(&in_time), MeetingStage::Results);
        // Kept until the meeting is over: the marks stay as they were.
        assert_eq!(revote(&in_time), ["1"]);
        // Whoever is kicked does not vote again.
        let mut kicked = game.clone();
        at(&mut kicked, VOTING, kick(1));
        assert_eq!(stage(&kicked), MeetingStage::Results);
        // A second kick can take the new vote away as well.
        let mut again = game.clone();
        at(&mut again, VOTING, kick(2));
        assert_eq!(revote(&again), ["1", "0"]);
        at(&mut game, VOTING, vote(1, None));
        assert_eq!(stage(&game), MeetingStage::Results);
        assert_eq!(revote(&game), [""; 0]);
    }

    /// A meeting that a server without `revote` has saved.
    #[test]
    fn meeting_without_revote_loads() {
        let game = voting(1, 4);
        let mut saved = serde_json::to_value(&game).unwrap();
        let meeting = saved["meeting"].as_object_mut().unwrap();
        assert!(meeting.remove("revote").is_some());
        assert_eq!(serde_json::from_value::<Game>(saved).unwrap(), game);
    }

    #[test]
    fn kick_of_the_last_voter_ends_voting() {
        let mut game = voting(1, 5);
        vote_all(&mut game, &[None, Some(0), Some(0), Some(0), Some(0)]);
        assert_eq!(stage(&game), MeetingStage::Voting);
        assert_eq!(at(&mut game, VOTING + 1000, kick(5)), [gone(5)]);
        assert_eq!(stage(&game), MeetingStage::Results);
        assert_eq!(game.ends_at, Some(VOTING + 7000));
        at(&mut game, VOTING + 7000, Cmd::Tick);
        assert_eq!(game.players[0].death, dead(DeathCause::VotedOut));
    }

    #[test]
    fn kick_can_end_the_game_in_a_meeting() {
        // Only the kicked player has not voted: the end of the game comes before that of the
        // voting.
        let mut game = voting(1, 4);
        for i in 1..5 {
            at(&mut game, VOTING, vote(i, None));
        }
        let effects = at(&mut game, VOTING, kick(0));
        ended(&game, Winner::Crew, WinReason::Votes);
        assert_eq!(game.meeting, None);
        assert_eq!(effects[0], gone(0));
        assert_eq!(effects[1..], end_sounds(&game, Role::Crew));
    }

    #[test]
    fn deciding_kick_in_other_stages() {
        use MeetingStage::{Gather, VoteOut};
        let sides = [
            (2, 3, 4, Winner::Saboteurs, WinReason::Kills, Role::Saboteur),
            (1, 4, 0, Winner::Crew, WinReason::Votes, Role::Crew),
        ];
        for (now, expected) in [(T, Gather), (OUT, VoteOut)] {
            for (sabs, crew, kicked, winner, reason, winners) in sides {
                let mut game = playing(sabs, crew);
                at(&mut game, T, by_gm());
                at(&mut game, now, Cmd::Tick);
                assert_eq!(stage(&game), expected);
                let effects = at(&mut game, now, kick(kicked));
                // No deadline either.
                ended(&game, winner, reason);
                assert_eq!(game.meeting, None);
                assert_eq!(effects[0], gone(kicked));
                assert_eq!(effects[1..], end_sounds(&game, winners));
            }
        }
    }

    #[test]
    fn new_lobby_during_meeting() {
        let mut game = voting(1, 4);
        at(&mut game, VOTING, vote(1, Some(0)));
        let ids = |game: &Game| -> Vec<PlayerId> {
            let players = game.players.iter();
            players.map(|player| player.id.clone()).collect()
        };
        let before = ids(&game);
        assert_eq!(at(&mut game, VOTING, Cmd::NewLobby), []);
        assert_eq!(game.phase, GamePhaseName::Lobby);
        assert_eq!(game.meeting, None);
        assert_eq!(game.next_deadline(), None);
        assert_eq!(ids(&game), before);
    }

    /// The tally is fixed, so nobody else is voted out in their place.
    #[test]
    fn kick_during_results() {
        let mut game = voting(2, 6);
        vote_all(&mut game, &[Some(3), Some(3), Some(3), Some(0), Some(0)]);
        at(&mut game, VOTED, Cmd::Tick);
        assert_eq!(stage(&game), MeetingStage::Results);
        // One who voted and got votes, and one who only voted: what was counted stays.
        let counted = game.meeting.clone();
        for i in [3, 4] {
            assert_eq!(at(&mut game, VOTED, kick(i)), [gone(i)]);
            assert_eq!(game.meeting, counted);
        }
        at(&mut game, OUT, Cmd::Tick);
        assert_eq!(result(&game), nobody(2, false));
        assert_eq!(game.players[3].death, dead(DeathCause::Kicked));
        assert_eq!(game.players[0].death, None);
    }

    #[test]
    fn kick_during_vote_out() {
        let mut game = voting(2, 6);
        vote_all(&mut game, &[Some(3), Some(3)]);
        at(&mut game, OUT, Cmd::Tick);
        let voted_out = result(&game).unwrap().voted_out;
        assert_eq!(voted_out, Some(game.players[3].public()));
        let before = game.meeting.clone();
        assert_eq!(at(&mut game, OUT, kick(3)), [gone(3)]);
        assert_eq!(game.meeting, before);
        assert_eq!(game.players[3].death, dead(DeathCause::Kicked));
        assert_eq!(game.ends_at, Some(OVER));
    }

    #[test]
    fn undo_during_voting_brings_back_a_voter() {
        let mut game = playing(1, 5);
        kill(&mut game, 0, 1, T);
        at(&mut game, T, by_gm());
        at(&mut game, VOTING, Cmd::Tick);
        for i in [0, 2, 3, 4] {
            at(&mut game, VOTING, vote(i, None));
        }
        at(&mut game, VOTING, undo(1));
        assert_eq!(game.players[1].death, None);
        // Everybody else has voted: the voting waits for the player who is back.
        at(&mut game, VOTING, vote(5, Some(1)));
        assert_eq!(stage(&game), MeetingStage::Voting);
        at(&mut game, VOTING, vote(1, None));
        assert_eq!(stage(&game), MeetingStage::Results);
    }

    #[test]
    fn end_by_gm_in_every_stage() {
        let mut game = playing(1, 4);
        at(&mut game, T, by_gm());
        for _ in 0..5 {
            assert_eq!(game.phase, GamePhaseName::Meeting);
            let mut over = game.clone();
            let winner = Winner::Crew;
            let effects = at(&mut over, T, Cmd::End { winner });
            ended(&over, Winner::Crew, WinReason::Gm);
            assert_eq!(over.meeting, None);
            assert_eq!(effects, end_sounds(&over, Role::Crew));
            advance(&mut game, T);
        }
        assert_eq!(game.phase, GamePhaseName::Playing);
    }
}
