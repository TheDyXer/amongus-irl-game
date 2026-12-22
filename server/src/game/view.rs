//! What the phones, the screens and the GM see of the game. Nothing here knows the time: whatever
//! depends on it is state with a deadline.

use super::state::Player;
use super::{Game, MAX_PLAYERS, MIN_PLAYERS};
use crate::wire::{
    Color, CommsBody, EmergencyBody, EmergencyCaller, EmergencyState, EndedOverlay, EndedPhase,
    GamePhaseName, GmBadge, GmComms, GmGame, GmMeeting, GmPlayer, HushOverlay, LobbyOverlay,
    LobbyPhase, LobbyPlayer, Me, MeetingCalledOverlay, MeetingPhase, MeetingPlayer, MeetingStage,
    MonitorMode, MyVote, Overlay, PlayerPhase, PlayerRole, PlayingPhase, PublicPlayer, RevealPhase,
    Role, SaboteurInfo, ScreenGame, ViewName, VoteOutOverlay, Winner,
};

impl Game {
    /// Before the end it tells nothing of another player's role, a pending kill or a killer, except
    /// a saboteur's teammates and the role in the result of a vote.
    pub fn player_view(&self, id: &str) -> Option<(Me, PlayerPhase)> {
        let player = self.player(id).ok()?;
        let me = Me {
            id: player.id.clone(),
            name: player.name.clone(),
            color: player.color,
            badge: player.badge,
            short_code: player.short_code.clone(),
            role: player.role,
            alive: player.death.is_none(),
            death: player.death.clone(),
            body: player.body,
            meetings_left: player.meetings_left,
            push: player.push,
        };
        let phase = match self.phase {
            GamePhaseName::Lobby => PlayerPhase::Lobby(self.lobby_phase()),
            GamePhaseName::Reveal => PlayerPhase::Reveal(RevealPhase {
                ends_at: self.ends_at?,
                teammates: self.teammates(player),
                saboteur_count: self.saboteurs().count() as u8,
            }),
            GamePhaseName::Playing => PlayerPhase::Playing(PlayingPhase {
                comms_down: self.comms_sabotaged,
                saboteur: (player.role == Some(Role::Saboteur)).then(|| SaboteurInfo {
                    kill_ready_at: player.kill_ready_at,
                    sabotage_ready_at: self.sabotage_ready_at,
                    teammates: self.teammates(player),
                }),
                tasks: (),
                task_bar: (),
            }),
            GamePhaseName::Meeting => PlayerPhase::Meeting(self.meeting_phase(player)?),
            GamePhaseName::Ended => {
                let outcome = self.outcome.as_ref()?;
                let side = match outcome.winner {
                    Winner::Crew => Role::Crew,
                    Winner::Saboteurs => Role::Saboteur,
                };
                PlayerPhase::Ended(EndedPhase {
                    winner: outcome.winner,
                    reason: outcome.reason,
                    won: player.role == Some(side),
                    roles: self.roles(),
                })
            }
        };
        Some((me, phase))
    }

    pub fn free_colors(&self) -> Vec<Color> {
        let used = |color: &Color| self.players.iter().any(|player| player.color == *color);
        Color::ALL.into_iter().filter(|c| !used(c)).collect()
    }

    fn lobby_phase(&self) -> LobbyPhase {
        let players = self.players.iter().map(|player| LobbyPlayer {
            player: player.public(),
            has_badge: player.badge.is_some(),
        });
        LobbyPhase {
            players: players.collect(),
            free_colors: self.free_colors(),
            min_players: MIN_PLAYERS,
            max_players: MAX_PLAYERS,
        }
    }

    fn meeting_phase(&self, me: &Player) -> Option<MeetingPhase> {
        let meeting = self.meeting.as_ref()?;
        // Before, only who has voted is known, not for whom.
        let counted = matches!(meeting.stage, MeetingStage::Results | MeetingStage::VoteOut);
        let votes_for = |target: Option<&str>| -> (u8, Vec<PublicPlayer>) {
            let votes = meeting.votes.iter();
            let votes = votes.filter(|vote| counted && vote.target.as_deref() == target);
            let mut voters: Vec<_> = votes.filter_map(|v| self.public(Some(&v.voter))).collect();
            let count = voters.len() as u8;
            if self.settings.anonymous_votes {
                voters.clear();
            }
            (count, voters)
        };
        let vote_of = |id: &str| meeting.votes.iter().find(|vote| vote.voter == id);
        let votes_again = |id: &str| meeting.revote.iter().any(|voter| voter == id);
        let players = self.players.iter().map(|player| {
            let (vote_count, voters) = votes_for(Some(&player.id));
            MeetingPlayer {
                player: player.public(),
                alive: player.death.is_none(),
                voted: vote_of(&player.id).is_some()
                    || (player.id != me.id && votes_again(&player.id)),
                vote_count,
                voters,
            }
        });
        let (skip_count, skip_voters) = votes_for(None);
        let my_vote = vote_of(&me.id).map(|vote| MyVote {
            target: vote.target.clone(),
        });
        Some(MeetingPhase {
            stage: meeting.stage,
            ends_at: self.ends_at?,
            reason: meeting.reason,
            caller: self.public(meeting.caller.as_deref()),
            body: self.public(meeting.body.as_deref()),
            players: players.collect(),
            skip_count,
            skip_voters,
            can_vote: meeting.stage == MeetingStage::Voting
                && me.death.is_none()
                && my_vote.is_none(),
            vote_again: meeting.stage == MeetingStage::Voting && votes_again(&me.id),
            my_vote,
            result: meeting.result.clone(),
        })
    }

    /// Everything, for the GM only. `connected` tells whether the player with this id is online.
    pub fn gm_game(&self, public_url: &str, connected: &dyn Fn(&str) -> bool) -> GmGame {
        let players = self.players.iter().map(|player| GmPlayer {
            player: player.public(),
            badge: player.badge,
            short_code: player.short_code.clone(),
            role: player.role,
            alive: player.death.is_none(),
            cause: player.death.as_ref().map(|death| death.cause),
            body: player.body,
            dying_at: player.dying_at(),
            connected: connected(&player.id),
            kill_ready_at: player.kill_ready_at,
            meetings_left: player.meetings_left,
            push: player.push,
        });
        let badges = self.badges.iter().map(|badge| {
            let mut players = self.players.iter();
            let holder = players.find(|player| player.badge == Some(badge.number));
            GmBadge {
                number: badge.number,
                url: link(public_url, &format!("b/{}", badge.token)),
                player_id: holder.map(|player| player.id.clone()),
            }
        });
        let meeting = self.meeting.as_ref().zip(self.ends_at);
        GmGame {
            phase: self.phase,
            join_code: self.join_code.clone(),
            join_url: self.join_url(public_url),
            settings: self.settings.clone(),
            start_problems: self.start_problems().into_iter().map(Into::into).collect(),
            players: players.collect(),
            badges: badges.collect(),
            meeting: meeting.map(|(meeting, ends_at)| GmMeeting {
                stage: meeting.stage,
                ends_at,
                reason: meeting.reason,
                caller: self.public(meeting.caller.as_deref()),
                body: self.public(meeting.body.as_deref()),
                votes: meeting.votes.clone(),
            }),
            comms: GmComms {
                sabotaged: self.comms_sabotaged,
                ready_at: self.sabotage_ready_at,
            },
            emergency_ready_at: self.emergency_ready_at,
            winner: self.outcome.as_ref().map(|outcome| outcome.winner),
            reason: self.outcome.as_ref().map(|outcome| outcome.reason),
            log: self.log.clone(),
        }
    }

    pub fn screen_game(&self, view: ViewName, public_url: &str) -> ScreenGame {
        ScreenGame {
            phase: self.phase,
            overlay: self.overlay(view, public_url),
        }
    }

    fn overlay(&self, view: ViewName, public_url: &str) -> Option<Overlay> {
        Some(match self.phase {
            GamePhaseName::Lobby if view == ViewName::Spectator => Overlay::Lobby(LobbyOverlay {
                join_url: self.join_url(public_url),
                join_code: self.join_code.clone(),
                players: self.players.iter().map(Player::public).collect(),
                max_players: MAX_PLAYERS,
                saboteurs: self.saboteurs_to_deal() as u8,
            }),
            GamePhaseName::Lobby | GamePhaseName::Playing => return None,
            GamePhaseName::Reveal => Overlay::Hush(HushOverlay {
                until: self.ends_at?,
            }),
            GamePhaseName::Meeting => {
                let meeting = self.meeting.as_ref()?;
                if let Some(until) = meeting.splash_until {
                    Overlay::MeetingCalled(MeetingCalledOverlay {
                        reason: meeting.reason,
                        caller: self.public(meeting.caller.as_deref()),
                        body: self.public(meeting.body.as_deref()),
                        until,
                    })
                } else {
                    Overlay::VoteOut(VoteOutOverlay {
                        result: meeting.result.clone()?,
                        until: self.ends_at?,
                    })
                }
            }
            GamePhaseName::Ended => Overlay::Ended(EndedOverlay {
                winner: self.outcome.as_ref()?.winner,
                reason: self.outcome.as_ref()?.reason,
                roles: self.roles(),
            }),
        })
    }

    /// What the monitors show instead of the cameras, and until when.
    pub fn monitor_override(&self) -> Option<(MonitorMode, Option<u64>)> {
        if self.phase == GamePhaseName::Meeting {
            Some((MonitorMode::Meeting, self.ends_at))
        } else {
            self.comms_sabotaged
                .then_some((MonitorMode::CommsDown, None))
        }
    }

    /// Nobody can watch the cameras now, so the "watching" lights are off.
    pub fn blocks_watching(&self) -> bool {
        self.monitor_override().is_some()
    }

    pub fn comms_body(&self) -> CommsBody {
        CommsBody {
            sabotaged: self.comms_sabotaged,
            seed: self.comms_seed,
        }
    }

    /// `callers` are the players whose death is not public: the living, and the killed whose body
    /// nobody has reported. Whoever is missing there would be known to be dead.
    pub fn emergency_body(&self) -> EmergencyBody {
        let state = match self.phase {
            GamePhaseName::Lobby | GamePhaseName::Reveal | GamePhaseName::Ended => {
                EmergencyState::Idle
            }
            GamePhaseName::Meeting => EmergencyState::Meeting,
            GamePhaseName::Playing if self.comms_sabotaged => EmergencyState::Locked,
            GamePhaseName::Playing if self.emergency_ready_at > 0 => EmergencyState::Cooldown,
            GamePhaseName::Playing => EmergencyState::Ready,
        };
        let players = self.players.iter();
        let listed = players.filter(|player| player.death.is_none() || player.body);
        let callers = listed.map(|player| EmergencyCaller {
            player: player.public(),
            can_call: player.meetings_left > 0,
        });
        EmergencyBody {
            state,
            cooldown_until: (state == EmergencyState::Cooldown).then_some(self.emergency_ready_at),
            callers: callers.collect(),
        }
    }

    fn public(&self, id: Option<&str>) -> Option<PublicPlayer> {
        self.player(id?).ok().map(Player::public)
    }

    /// Dead ones too: a number that goes down would tell the role of whoever has just died.
    fn saboteurs(&self) -> impl Iterator<Item = &Player> {
        let players = self.players.iter();
        players.filter(|player| player.role == Some(Role::Saboteur))
    }

    /// Nobody for a crew member.
    fn teammates(&self, me: &Player) -> Vec<PublicPlayer> {
        if me.role != Some(Role::Saboteur) {
            return Vec::new();
        }
        let others = self.saboteurs().filter(|player| player.id != me.id);
        others.map(Player::public).collect()
    }

    /// Only for a game that is over.
    fn roles(&self) -> Vec<PlayerRole> {
        let roles = self.players.iter().filter_map(|player| {
            Some(PlayerRole {
                player: player.public(),
                role: player.role?,
            })
        });
        roles.collect()
    }

    fn join_url(&self, public_url: &str) -> String {
        link(public_url, &format!("join?c={}", self.join_code))
    }
}

/// The address of a page for the players.
pub(crate) fn link(public_url: &str, path: &str) -> String {
    format!("{}/{path}", public_url.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::game::lobby::tests::{NOW, link, ok, ready, started};
    use crate::game::play::tests::{LANDED, PLAYING, T, advance, at, kick, kill, playing};
    use crate::game::{Actor, Cmd, LOG_SIZE};
    use crate::wire::{Death, DeathCause, MeetingReason, WinReason};

    const URL: &str = "https://game.example";
    const STAGES: [MeetingStage; 5] = [
        MeetingStage::Gather,
        MeetingStage::Discussion,
        MeetingStage::Voting,
        MeetingStage::Results,
        MeetingStage::VoteOut,
    ];

    #[track_caller]
    fn view(game: &Game, i: usize) -> (Me, PlayerPhase) {
        game.player_view(&i.to_string()).unwrap()
    }

    #[track_caller]
    fn playing_view(game: &Game, i: usize) -> PlayingPhase {
        match view(game, i).1 {
            PlayerPhase::Playing(phase) => phase,
            other => panic!("not playing: {other:?}"),
        }
    }

    #[track_caller]
    fn meeting_view(game: &Game, i: usize) -> MeetingPhase {
        match view(game, i).1 {
            PlayerPhase::Meeting(phase) => phase,
            other => panic!("no meeting: {other:?}"),
        }
    }

    fn public(game: &Game, i: usize) -> PublicPlayer {
        game.players[i].public()
    }

    fn sabotage(game: &mut Game, now: u64) {
        at(game, now, Cmd::Sabotage { by: Actor::Gm });
    }

    /// The GM calls a meeting at `T`.
    fn call(game: &mut Game) {
        at(game, T, Cmd::CallMeeting { caller: None });
    }

    /// The GM moves the meeting on to `stage`.
    #[track_caller]
    fn advance_to(game: &mut Game, stage: MeetingStage) {
        while game.meeting.as_ref().unwrap().stage != stage {
            advance(game, T);
        }
    }

    #[track_caller]
    fn vote(game: &mut Game, i: usize, target: Option<usize>) {
        let id = i.to_string();
        let target = target.map(|i| i.to_string());
        at(game, T, Cmd::Vote { id, target });
    }

    #[test]
    fn unknown_player_has_no_view() {
        assert_eq!(ready(4).player_view("9"), None);
    }

    #[test]
    fn monitor_override() {
        let mut game = playing(1, 4);
        for quiet in [&ready(4), &started(4), &game] {
            assert_eq!(quiet.monitor_override(), None);
            assert!(!quiet.blocks_watching());
        }
        sabotage(&mut game, T);
        let comms_down = Some((MonitorMode::CommsDown, None));
        assert_eq!(game.monitor_override(), comms_down);
        assert!(game.blocks_watching());

        // The meeting comes first; the sabotage is still there after it.
        call(&mut game);
        for stage in STAGES {
            advance_to(&mut game, stage);
            let expected = Some((MonitorMode::Meeting, game.ends_at));
            assert!(game.ends_at.is_some());
            assert_eq!(game.monitor_override(), expected);
            assert!(game.blocks_watching());
        }
        advance(&mut game, T);
        assert_eq!(game.monitor_override(), comms_down);
    }

    #[test]
    fn comms_body() {
        let mut game = playing(1, 4);
        let body = |sabotaged, seed| CommsBody { sabotaged, seed };
        assert_eq!(game.comms_body(), body(false, 0));
        sabotage(&mut game, T);
        let seed = game.comms_seed;
        assert_ne!(seed, 0);
        assert_eq!(game.comms_body(), body(true, seed));
        call(&mut game);
        assert_eq!(game.comms_body(), body(true, seed));
        at(&mut game, T, Cmd::CommsFixed { by: Actor::Gm });
        assert_eq!(game.comms_body(), body(false, seed));
    }

    #[test]
    fn emergency_body_states() {
        let state = |game: &Game| {
            let body = game.emergency_body();
            (body.state, body.cooldown_until)
        };
        for game in [ready(4), started(4)] {
            assert_eq!(state(&game), (EmergencyState::Idle, None));
        }
        let mut game = playing(1, 5);
        let ready_at = PLAYING + 30_000;
        let cooldown = (EmergencyState::Cooldown, Some(ready_at));
        assert_eq!(state(&game), cooldown);
        at(&mut game, ready_at - 1, Cmd::Tick);
        assert_eq!(state(&game), cooldown);
        // Locked comes before the cooldown.
        let mut locked = game.clone();
        sabotage(&mut locked, ready_at - 1);
        assert_eq!(state(&locked), (EmergencyState::Locked, None));
        at(&mut game, ready_at, Cmd::Tick);
        assert_eq!(state(&game), (EmergencyState::Ready, None));

        // Without a meeting left a player is still in the list.
        ok(&mut game, kick(3));
        game.players[2].meetings_left = 0;
        let callers = game.emergency_body().callers;
        let callers: Vec<(&str, bool)> = callers
            .iter()
            .map(|caller| (caller.player.name.as_str(), caller.can_call))
            .collect();
        let expected = [
            ("P0", true),
            ("P1", true),
            ("P2", false),
            ("P4", true),
            ("P5", true),
        ];
        assert_eq!(callers, expected);

        // The meeting comes before everything else.
        sabotage(&mut game, T);
        call(&mut game);
        assert_eq!(state(&game), (EmergencyState::Meeting, None));
        let winner = Winner::Crew;
        ok(&mut game, Cmd::End { winner });
        assert_eq!(state(&game), (EmergencyState::Idle, None));
    }

    /// The names on the list of the emergency station, and who may call.
    fn callers(game: &Game) -> Vec<(String, bool)> {
        let callers = game.emergency_body().callers.into_iter();
        callers.map(|c| (c.player.name, c.can_call)).collect()
    }

    #[test]
    fn callers_do_not_tell_of_a_death() {
        let mut game = playing(2, 6);
        game.players[3].meetings_left = 0;
        let before = callers(&game);
        assert_eq!(before.len(), 8);
        assert_eq!(before[3], ("P3".into(), false));
        let without = |i: usize| {
            let mut left = before.clone();
            left.remove(i);
            left
        };
        for victim in [2, 3] {
            let mut game = game.clone();
            let due = kill(&mut game, 0, victim, T);
            at(&mut game, due, Cmd::Tick);
            assert!(game.players[victim].body);
            assert_eq!(callers(&game), before);

            let mut undone = game.clone();
            let id = victim.to_string();
            at(&mut undone, due, Cmd::UndoKill { id });
            assert_eq!(callers(&undone), before);

            // Everybody hears of it once the body is reported or any meeting starts.
            let mut called = game.clone();
            at(&mut called, due, Cmd::CallMeeting { caller: None });
            assert_eq!(callers(&called), without(victim));
            let token = game.badges[victim].token.clone();
            let id = "4".to_string();
            at(&mut game, due, Cmd::Scan { id, token });
            assert_eq!(game.phase, GamePhaseName::Meeting);
            assert_eq!(callers(&game), without(victim));
        }

        let mut kicked = game.clone();
        ok(&mut kicked, kick(5));
        assert_eq!(callers(&kicked), without(5));

        call(&mut game);
        advance_to(&mut game, MeetingStage::Voting);
        vote(&mut game, 1, Some(6));
        advance_to(&mut game, MeetingStage::Results);
        assert_eq!(callers(&game), before);
        advance_to(&mut game, MeetingStage::VoteOut);
        assert_eq!(callers(&game), without(6));
    }

    /// Neither a pending kill nor a body that nobody has found.
    #[test]
    fn screens_do_not_tell_of_a_kill() {
        let mut game = playing(2, 6);
        at(&mut game, T, Cmd::Tick);
        let screens = |game: &Game| {
            (
                game.emergency_body(),
                game.screen_game(ViewName::Security, URL),
                game.screen_game(ViewName::Spectator, URL),
                game.comms_body(),
                game.monitor_override(),
            )
        };
        let before = screens(&game);
        let due = kill(&mut game, 0, 2, T);
        assert_eq!(screens(&game), before);
        at(&mut game, due, Cmd::Tick);
        assert!(game.players[2].body);
        assert_eq!(screens(&game), before);
    }

    #[test]
    fn reported_body_is_in_the_meeting_view() {
        let mut game = playing(1, 5);
        let due = kill(&mut game, 0, 2, T);
        at(&mut game, due, Cmd::Tick);
        let token = game.badges[2].token.clone();
        let id = "3".to_string();
        at(&mut game, due, Cmd::Scan { id, token });
        for i in 0..6 {
            let phase = meeting_view(&game, i);
            assert_eq!(phase.reason, MeetingReason::Body);
            assert_eq!(phase.caller, Some(public(&game, 3)));
            assert_eq!(phase.body, Some(public(&game, 2)));
        }
    }

    #[test]
    fn meetings_left_and_push_are_shown() {
        let mut game = playing(1, 5);
        let id = "2".to_string();
        ok(&mut game, Cmd::SetPush { id, on: true });
        let push: Vec<bool> = (0..6).map(|i| view(&game, i).0.push).collect();
        assert_eq!(push, [false, false, true, false, false, false]);
        let players = game.gm_game(URL, &|_| true).players;
        let shown: Vec<bool> = players.iter().map(|player| player.push).collect();
        assert_eq!(shown, push);

        let left = |game: &Game| -> Vec<u8> {
            let players = (0..6).map(|i| view(game, i).0.meetings_left);
            players.collect()
        };
        assert_eq!(left(&game), [1; 6]);
        let caller = Some("3".to_string());
        at(&mut game, T, Cmd::CallMeeting { caller });
        assert_eq!(left(&game), [1, 1, 1, 0, 1, 1]);
    }

    #[test]
    fn new_lobby_ends_the_sabotage() {
        let mut game = playing(1, 4);
        sabotage(&mut game, T);
        assert_ne!(game.comms_seed, 0);
        ok(&mut game, Cmd::NewLobby);
        let expected = CommsBody {
            sabotaged: false,
            seed: 0,
        };
        assert_eq!(game.comms_body(), expected);
        assert_eq!(game.monitor_override(), None);
    }

    #[test]
    fn screen_overlays() {
        let overlay = |game: &Game, view: ViewName| {
            let screen = game.screen_game(view, URL);
            assert_eq!(screen.phase, game.phase);
            serde_json::to_value(screen.overlay).unwrap()
        };
        // The same on both screens but in the lobby.
        #[track_caller]
        fn both(game: &Game, expected: &Value) {
            for view in [ViewName::Security, ViewName::Spectator] {
                let overlay = game.screen_game(view, URL).overlay;
                assert_eq!(serde_json::to_value(overlay).unwrap(), *expected);
            }
        }

        let game = ready(4);
        assert_eq!(overlay(&game, ViewName::Security), Value::Null);
        let players: Vec<PublicPlayer> = (0..4).map(|i| public(&game, i)).collect();
        let expected = json!({
            "kind": "lobby",
            "join_url": format!("{URL}/join?c={}", game.join_code),
            "join_code": game.join_code,
            "players": players,
            "max_players": 15,
            "saboteurs": 1,
        });
        assert_eq!(overlay(&game, ViewName::Spectator), expected);
        // An address that ends in a slash gives the same link.
        let slash = game.screen_game(ViewName::Spectator, "https://game.example/");
        assert_eq!(serde_json::to_value(slash.overlay).unwrap(), expected);

        both(&started(4), &json!({ "kind": "hush", "until": NOW + 8000 }));

        let mut game = playing(1, 4);
        both(&game, &Value::Null);
        let due = kill(&mut game, 0, 1, T);
        at(&mut game, due, Cmd::Tick);
        let token = game.badges[1].token.clone();
        let id = "2".to_string();
        at(&mut game, due, Cmd::Scan { id, token });
        let called = json!({
            "kind": "meeting_called",
            "reason": "body",
            "caller": public(&game, 2),
            "body": public(&game, 1),
            "until": due + 4000,
        });
        at(&mut game, due + 3999, Cmd::Tick);
        both(&game, &called);
        at(&mut game, due + 4000, Cmd::Tick);
        assert_eq!(
            game.meeting.as_ref().unwrap().stage,
            MeetingStage::Gather,
            "the stage goes on without the splash"
        );
        for stage in &STAGES[..4] {
            advance_to(&mut game, *stage);
            both(&game, &Value::Null);
            if *stage == MeetingStage::Voting {
                for (i, target) in [(0, None), (2, Some(3)), (3, Some(3)), (4, Some(0))] {
                    vote(&mut game, i, target);
                }
            }
        }
        advance_to(&mut game, MeetingStage::VoteOut);
        let vote_out = json!({
            "kind": "vote_out",
            "result": {
                "voted_out": public(&game, 3),
                "role": "crew",
                "saboteurs_left": 1,
                "tie": false,
            },
            "until": T + 7000,
        });
        both(&game, &vote_out);

        // One saboteur against two crew members goes on.
        advance(&mut game, T);
        both(&game, &Value::Null);
        let winner = Winner::Saboteurs;
        ok(&mut game, Cmd::End { winner });
        let role = |i| if i == 0 { "saboteur" } else { "crew" };
        let roles = (0..5).map(|i| json!({ "player": public(&game, i), "role": role(i) }));
        let roles: Vec<Value> = roles.collect();
        let ended = json!({
            "kind": "ended",
            "winner": "saboteurs",
            "reason": "gm",
            "roles": roles,
        });
        both(&game, &ended);
    }

    #[test]
    fn player_view_shapes() {
        // Lobby.
        let mut game = ready(4);
        ok(&mut game, link(1, None));
        let (me, phase) = view(&game, 1);
        let expected = Me {
            id: "1".into(),
            name: "P1".into(),
            color: Color::Orange,
            badge: None,
            short_code: "CODE1".into(),
            role: None,
            alive: true,
            death: None,
            body: false,
            meetings_left: 0,
            push: false,
        };
        assert_eq!(me, expected);
        let PlayerPhase::Lobby(phase) = phase else {
            panic!("not the lobby: {phase:?}");
        };
        assert_eq!(phase.free_colors, Color::ALL[4..]);
        assert_eq!((phase.min_players, phase.max_players), (4, 15));
        let badges: Vec<bool> = phase.players.iter().map(|p| p.has_badge).collect();
        assert_eq!(badges, [true, false, true, true]);
        assert_eq!(phase.players[2].player, public(&game, 2));

        // Reveal: everybody hears how many, only a saboteur who.
        let mut game = started(7);
        for (i, player) in game.players.iter_mut().enumerate() {
            player.role = Some(if i < 2 { Role::Saboteur } else { Role::Crew });
        }
        for (i, teammates) in [(0, vec![1]), (1, vec![0]), (2, vec![])] {
            let (me, phase) = view(&game, i);
            assert_eq!(me.role, game.players[i].role);
            let PlayerPhase::Reveal(phase) = phase else {
                panic!("not the reveal: {phase:?}");
            };
            let teammates: Vec<PublicPlayer> =
                teammates.into_iter().map(|i| public(&game, i)).collect();
            assert_eq!(phase.teammates, teammates);
            assert_eq!((phase.ends_at, phase.saboteur_count), (NOW + 8000, 2));
        }

        // Playing.
        let mut game = playing(2, 6);
        let crew = PlayingPhase {
            comms_down: false,
            saboteur: None,
            tasks: (),
            task_bar: (),
        };
        assert_eq!(playing_view(&game, 2), crew);
        let info = playing_view(&game, 0).saboteur.unwrap();
        assert_eq!(info.kill_ready_at, Some(T));
        assert_eq!(info.sabotage_ready_at, T);
        assert_eq!(info.teammates, [public(&game, 1)]);

        // Nobody but the GM sees that player 2 is dying; the killer sees the own cooldown.
        let views = |game: &Game| -> Vec<_> { (1..8).map(|i| view(game, i)).collect() };
        let before = views(&game);
        let due = kill(&mut game, 0, 2, T);
        assert_eq!(views(&game), before);
        let info = playing_view(&game, 0).saboteur.unwrap();
        assert_eq!(info.kill_ready_at, Some(T + 60_000));
        at(&mut game, due, Cmd::Tick);
        let (me, phase) = view(&game, 2);
        let cause = DeathCause::Killed;
        assert_eq!(me.death, Some(Death { cause, seen: false }));
        assert!(!me.alive);
        assert_eq!(phase, PlayerPhase::Playing(crew));
        // The others are not told.
        assert_eq!(view(&game, 3), before[2]);

        sabotage(&mut game, LANDED);
        assert!((0..8).all(|i| playing_view(&game, i).comms_down));

        // A saboteur who was voted out can only sabotage.
        at(&mut game, T + 60_000, Cmd::CallMeeting { caller: None });
        advance_to(&mut game, MeetingStage::Voting);
        for i in [3, 4] {
            vote(&mut game, i, Some(0));
        }
        advance_to(&mut game, MeetingStage::VoteOut);
        advance(&mut game, T);
        let info = playing_view(&game, 0).saboteur.unwrap();
        assert_eq!(info.kill_ready_at, None);
        assert_eq!(info.sabotage_ready_at, game.sabotage_ready_at);

        // Ended: the dead win with their side.
        let winner = Winner::Crew;
        ok(&mut game, Cmd::End { winner });
        for i in 0..8 {
            let PlayerPhase::Ended(phase) = view(&game, i).1 else {
                panic!("not ended");
            };
            assert_eq!(phase.won, i >= 2, "player {i}");
            assert_eq!((phase.winner, phase.reason), (winner, WinReason::Gm));
            assert_eq!(phase.roles.len(), 8);
            assert_eq!(phase.roles[1].player, public(&game, 1));
            assert_eq!(phase.roles[1].role, Role::Saboteur);
        }
    }

    #[test]
    fn votes_are_secret_before_results() {
        let mut game = playing(1, 5);
        ok(&mut game, kick(5));
        call(&mut game);
        let phase = meeting_view(&game, 1);
        assert_eq!(
            (phase.stage, phase.reason),
            (MeetingStage::Gather, MeetingReason::Gm)
        );
        assert_eq!((phase.caller, phase.body), (None, None));
        assert!(!phase.can_vote);

        advance_to(&mut game, MeetingStage::Voting);
        assert!(meeting_view(&game, 1).can_vote);
        assert!(!meeting_view(&game, 5).can_vote, "dead");
        vote(&mut game, 1, Some(2));
        vote(&mut game, 0, None);
        for i in 0..6 {
            let phase = meeting_view(&game, i);
            assert_eq!(Some(phase.ends_at), game.ends_at);
            let my_vote = match i {
                0 => Some(MyVote { target: None }),
                1 => Some(MyVote {
                    target: Some("2".into()),
                }),
                _ => None,
            };
            assert_eq!(phase.my_vote, my_vote);
            assert_eq!(phase.can_vote, (2..5).contains(&i));
            let voted: Vec<bool> = phase.players.iter().map(|p| p.voted).collect();
            assert_eq!(voted, [true, true, false, false, false, false]);
            let alive: Vec<bool> = phase.players.iter().map(|p| p.alive).collect();
            assert_eq!(alive, [true, true, true, true, true, false]);
            let hidden = |p: &MeetingPlayer| p.vote_count == 0 && p.voters.is_empty();
            assert!(phase.players.iter().all(hidden));
            assert_eq!((phase.skip_count, phase.skip_voters), (0, vec![]));
            assert_eq!(phase.result, None);
        }
    }

    /// Whoever has to vote again must have voted for the player who was kicked.
    #[test]
    fn a_kick_does_not_tell_whose_vote_went_back() {
        let mut game = playing(2, 6);
        call(&mut game);
        advance_to(&mut game, MeetingStage::Voting);
        for (i, target) in [
            (0, Some(3)),
            (1, Some(3)),
            (2, Some(0)),
            (3, None),
            (4, None),
        ] {
            vote(&mut game, i, target);
        }
        let screens = |game: &Game| {
            [ViewName::Security, ViewName::Spectator].map(|view| game.screen_game(view, URL))
        };
        let before = (meeting_view(&game, 5), screens(&game));
        at(&mut game, T, kick(3));

        // The others see the kick and nothing else.
        let mut expected = before.0;
        expected.players[3].alive = false;
        expected.players[3].voted = false;
        assert_eq!(meeting_view(&game, 5), expected);
        assert_eq!(screens(&game), before.1);
        let own = meeting_view(&game, 0);
        assert_eq!(
            (own.my_vote, own.can_vote, own.vote_again),
            (None, true, true)
        );
        // Not a word of the other one, who is in the same place.
        let voted: Vec<bool> = own.players.iter().map(|p| p.voted).collect();
        assert_eq!(voted, [false, true, true, false, true, false, false, false]);
        let kept = meeting_view(&game, 2);
        assert!(kept.my_vote.is_some() && !kept.can_vote && !kept.vote_again);
        // The GM sees what is so.
        let votes = game.gm_game(URL, &|_| true).meeting.unwrap().votes;
        let voters: Vec<&str> = votes.iter().map(|vote| vote.voter.as_str()).collect();
        assert_eq!(voters, ["2", "4"]);

        vote(&mut game, 0, Some(2));
        let own = meeting_view(&game, 0);
        assert!(own.my_vote.is_some() && !own.can_vote && !own.vote_again);
        assert!(own.players[0].voted);
        assert_eq!(meeting_view(&game, 5), expected);
    }

    /// The marks do not change when the votes are counted either.
    #[test]
    fn results_do_not_tell_whose_vote_went_back() {
        let mut game = playing(2, 6);
        game.settings.anonymous_votes = true;
        call(&mut game);
        advance_to(&mut game, MeetingStage::Voting);
        for (i, target) in [(0, Some(3)), (4, Some(2))] {
            vote(&mut game, i, target);
        }
        at(&mut game, T, kick(3));
        let marks = |game: &Game, i: usize| -> Vec<bool> {
            let players = meeting_view(game, i).players;
            players.iter().map(|player| player.voted).collect()
        };
        let before = marks(&game, 5);
        assert!(before[0]);
        assert!(meeting_view(&game, 0).vote_again);
        for stage in [MeetingStage::Results, MeetingStage::VoteOut] {
            advance_to(&mut game, stage);
            assert_eq!(marks(&game, 5), before);
            let own = meeting_view(&game, 0);
            assert!(!own.vote_again && !own.can_vote);
            assert_eq!(own.my_vote, None);
            // Only the real vote counts, also for the GM.
            let counts = own.players.iter().map(|player| player.vote_count);
            assert_eq!(counts.sum::<u8>() + own.skip_count, 1);
            let votes = game.gm_game(URL, &|_| true).meeting.unwrap().votes;
            assert_eq!(votes.len(), 1);
        }
        assert_eq!(
            game.players[2].death.as_ref().unwrap().cause,
            DeathCause::VotedOut
        );
    }

    #[test]
    fn lobby_overlay_tells_the_number_of_saboteurs() {
        let shown = |game: &Game| match game.screen_game(ViewName::Spectator, URL).overlay {
            Some(Overlay::Lobby(lobby)) => usize::from(lobby.saboteurs),
            other => panic!("not the lobby: {other:?}"),
        };
        for players in [4, 7, 10] {
            let dealt = started(players).saboteurs().count();
            assert_eq!(shown(&ready(players)), dealt, "{players} players");
        }
        // As the setting says, also when that would stop the start.
        let mut game = ready(3);
        assert_eq!(shown(&game), 1);
        game.settings.saboteurs = 3;
        assert_eq!(shown(&game), 3);
    }

    #[test]
    fn only_the_victim_is_told_of_the_body() {
        let bodies =
            |game: &Game| -> Vec<usize> { (0..7).filter(|i| view(game, *i).0.body).collect() };
        let mut game = playing(2, 5);
        let due = kill(&mut game, 0, 2, T);
        // A pending kill is still a secret.
        assert_eq!(bodies(&game), [0; 0]);
        at(&mut game, due, Cmd::Tick);
        assert_eq!(bodies(&game), [2]);

        let id = "2".to_string();
        let token = game.badges[2].token.clone();
        for cmd in [
            Cmd::UndoKill { id },
            kick(2),
            Cmd::CallMeeting { caller: None },
            Cmd::Scan {
                id: "3".into(),
                token,
            },
        ] {
            let mut game = game.clone();
            at(&mut game, due, cmd);
            assert_eq!(bodies(&game), [0; 0]);
        }

        // Nobody is killed by a vote.
        call(&mut game);
        advance_to(&mut game, MeetingStage::Voting);
        vote(&mut game, 1, Some(3));
        advance_to(&mut game, MeetingStage::VoteOut);
        assert!(!view(&game, 3).0.alive);
        assert_eq!(bodies(&game), [0; 0]);
    }

    #[test]
    fn anonymous_votes() {
        for anonymous in [false, true] {
            let mut game = playing(2, 5);
            game.settings.anonymous_votes = anonymous;
            call(&mut game);
            advance_to(&mut game, MeetingStage::Voting);
            for (i, target) in [(4, Some(0)), (1, Some(0)), (3, None), (0, Some(4))] {
                vote(&mut game, i, target);
            }
            for stage in [MeetingStage::Results, MeetingStage::VoteOut] {
                advance_to(&mut game, stage);
                let phase = meeting_view(&game, 6);
                let voters = |ids: &[usize]| -> Vec<PublicPlayer> {
                    let shown = ids.iter().filter(|_| !anonymous);
                    shown.map(|i| public(&game, *i)).collect()
                };
                let counts: Vec<u8> = phase.players.iter().map(|p| p.vote_count).collect();
                assert_eq!(counts, [2, 0, 0, 0, 1, 0, 0]);
                assert_eq!(phase.players[0].voters, voters(&[4, 1]));
                assert_eq!(phase.players[4].voters, voters(&[0]));
                assert_eq!((phase.skip_count, phase.skip_voters), (1, voters(&[3])));
                // Whom the votes picked is not told before the last stage.
                let vote_out = stage == MeetingStage::VoteOut;
                assert_eq!(phase.result.is_some(), vote_out);
                assert_eq!(phase.players[0].alive, !vote_out);
                let result = &game.meeting.as_ref().unwrap().result;
                assert_eq!(phase.result, *result);
            }
        }
    }

    #[test]
    fn view_restores_after_snapshot() {
        #[track_caller]
        fn restores(game: &Game) {
            let json = serde_json::to_string(game).unwrap();
            let restored: Game = serde_json::from_str(&json).unwrap();
            for i in 0..game.players.len() {
                assert_eq!(view(&restored, i), view(game, i));
            }
            let gm = |game: &Game| game.gm_game(URL, &|_| true);
            assert_eq!(gm(&restored), gm(game));
            assert_eq!(restored.emergency_body(), game.emergency_body());
            assert_eq!(restored.comms_body(), game.comms_body());
        }

        restores(&ready(7));
        restores(&started(7));
        let mut game = playing(2, 5);
        restores(&game);
        let due = kill(&mut game, 0, 2, T);
        sabotage(&mut game, T);
        restores(&game);
        at(&mut game, due, Cmd::Tick);
        restores(&game);
        call(&mut game);
        for stage in STAGES {
            advance_to(&mut game, stage);
            if stage == MeetingStage::Voting {
                vote(&mut game, 3, Some(1));
                vote(&mut game, 4, None);
                vote(&mut game, 5, Some(1));
            }
            restores(&game);
        }
        let winner = Winner::Crew;
        ok(&mut game, Cmd::End { winner });
        restores(&game);
    }

    #[test]
    fn gm_game_shows_everything() {
        let gm = |game: &Game| game.gm_game("https://game.example/", &|id| id == "1");
        let mut game = ready(5);
        ok(&mut game, link(3, None));
        let lobby = gm(&game);
        assert_eq!(lobby.phase, GamePhaseName::Lobby);
        assert_eq!(lobby.join_code, game.join_code);
        assert_eq!(lobby.join_url, format!("{URL}/join?c={}", game.join_code));
        assert_eq!(lobby.start_problems, ["err.badge_missing"]);
        assert_eq!(lobby.settings, game.settings);
        assert_eq!(
            (lobby.meeting, lobby.winner, lobby.reason),
            (None, None, None)
        );
        assert_eq!((lobby.comms.ready_at, lobby.emergency_ready_at), (0, 0));
        assert_eq!(lobby.badges.len(), 15);
        let token = &game.badges[1].token;
        assert_eq!(lobby.badges[1].number, 2);
        assert_eq!(lobby.badges[1].url, format!("{URL}/b/{token}"));
        assert_eq!(lobby.badges[1].player_id.as_deref(), Some("1"));
        assert_eq!(lobby.badges[3].player_id, None);
        let connected: Vec<bool> = lobby.players.iter().map(|p| p.connected).collect();
        assert_eq!(connected, [false, true, false, false, false]);

        let mut game = playing(2, 5);
        let due = kill(&mut game, 0, 2, T);
        let shown = gm(&game);
        let expected = json!({
            "player": public(&game, 2),
            "badge": 3,
            "short_code": "CODE2",
            "role": "crew",
            "alive": true,
            "cause": null,
            "body": false,
            "dying_at": due,
            "connected": false,
            "kill_ready_at": null,
            "meetings_left": 1,
            "push": false,
        });
        assert_eq!(serde_json::to_value(&shown.players[2]).unwrap(), expected);
        assert_eq!(shown.players[0].role, Some(Role::Saboteur));
        assert_eq!(shown.players[0].kill_ready_at, Some(T + 60_000));
        assert_eq!(shown.emergency_ready_at, PLAYING + 30_000);
        assert_eq!((shown.comms.sabotaged, shown.comms.ready_at), (false, T));
        at(&mut game, due, Cmd::Tick);
        let victim = &gm(&game).players[2];
        assert_eq!((victim.alive, victim.body), (false, true));
        assert_eq!(victim.cause, Some(DeathCause::Killed));
        assert_eq!(victim.dying_at, None);

        // The GM sees the votes at once.
        at(
            &mut game,
            due,
            Cmd::CallMeeting {
                caller: Some("4".into()),
            },
        );
        advance_to(&mut game, MeetingStage::Voting);
        vote(&mut game, 3, Some(0));
        let meeting = gm(&game).meeting.unwrap();
        assert_eq!(meeting.stage, MeetingStage::Voting);
        assert_eq!(meeting.reason, MeetingReason::Button);
        assert_eq!(meeting.caller, Some(public(&game, 4)));
        assert_eq!(meeting.body, None);
        assert_eq!(Some(meeting.ends_at), game.ends_at);
        assert_eq!(meeting.votes, game.meeting.as_ref().unwrap().votes);

        let winner = Winner::Saboteurs;
        ok(&mut game, Cmd::End { winner });
        assert_eq!(
            (gm(&game).winner, gm(&game).reason),
            (Some(winner), Some(WinReason::Gm))
        );

        for _ in 0..200 {
            game.log(T, "game.log.vote", &[]);
        }
        assert_eq!(gm(&game).log, game.log);
        assert_eq!(gm(&game).log.len(), LOG_SIZE);
    }

    /// The end of a game ends the sabotage too.
    #[test]
    fn ended_game_has_no_comms_down() {
        let mut game = playing(1, 4);
        sabotage(&mut game, PLAYING);
        let winner = Winner::Crew;
        ok(&mut game, Cmd::End { winner });
        assert_eq!(game.monitor_override(), None);
        assert!(!game.blocks_watching());
        assert!(!game.comms_body().sabotaged);
        assert_eq!(game.emergency_body().state, EmergencyState::Idle);
        let shown = game.gm_game(URL, &|_| true);
        assert_eq!((shown.comms.sabotaged, shown.comms.ready_at), (false, 0));
        assert_eq!(shown.emergency_ready_at, 0);
    }
}
