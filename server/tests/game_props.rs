//! Rules of the game that hold after every command, whatever the players, the screens and the GM
//! do. Random rounds, played through the engine's public functions only.

use aui_server::game::{Actor, Cmd, Game};
use aui_server::wire::{
    Color, GamePhaseName, GameSettingsPatch, GmGame, GmPlayer, MeetingStage, Role, ViewName, Winner,
};
use proptest::prelude::*;
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::{Value, json};

const URL: &str = "https://game.example";

/// The numbers are players or badges, see `Round::id`.
#[derive(Debug, Clone)]
enum Op {
    Tick,
    Start,
    NewLobby,
    RotateJoinCode,
    MeetingAdvance,
    GmMeeting,
    Join(u8),
    Leave(u8),
    SetProfile(u8, u8),
    LinkBadge(u8, Option<u8>),
    Scan(u8, u8),
    Vote(u8, Option<u8>),
    AckDeath(u8),
    Sabotage(By),
    CommsFixed(By),
    CallMeeting(u8),
    UndoKill(u8),
    Kick(u8),
    SetPush(u8, bool),
    Moved(u8),
    Relinked(u8),
    SetSettings(GameSettingsPatch),
    End(bool),
}

#[derive(Debug, Clone)]
enum By {
    Player(u8),
    Station,
    Gm,
}

#[derive(Debug, Clone)]
struct Round {
    players: u8,
    settings: GameSettingsPatch,
    seed: u64,
    /// Each with the milliseconds since the one before.
    steps: Vec<(u32, Op)>,
}

fn by() -> impl Strategy<Value = By> {
    prop_oneof![
        3 => any::<u8>().prop_map(By::Player),
        1 => Just(By::Station),
        1 => Just(By::Gm),
    ]
}

/// Short cooldowns and stages but the voting, so that a round gets far.
fn settings() -> impl Strategy<Value = GameSettingsPatch> {
    let numbers = (0..=3u8, 10..=20u16, 0..=10u16, 0..=20u16, 0..=3u8);
    let more = (0..=20u16, 0..=10u16, 0..=10u16, 10..=20u16);
    (numbers, more, any::<bool>(), any::<bool>()).prop_map(
        |(numbers, more, reveal_role, anonymous_votes)| {
            let (saboteurs, kill_cooldown_s, delay, spread, emergency_meetings) = numbers;
            let (emergency_cooldown_s, gather_s, discussion_s, sabotage_cooldown_s) = more;
            GameSettingsPatch {
                saboteurs: Some(saboteurs),
                kill_cooldown_s: Some(kill_cooldown_s),
                kill_delay_min_s: Some(delay),
                kill_delay_max_s: Some(delay + spread),
                emergency_meetings: Some(emergency_meetings),
                emergency_cooldown_s: Some(emergency_cooldown_s),
                gather_s: Some(gather_s),
                discussion_s: Some(discussion_s),
                // Long, so that kicks come while it runs. It ends once everybody has voted.
                voting_s: Some(300),
                reveal_role: Some(reveal_role),
                anonymous_votes: Some(anonymous_votes),
                sabotage_cooldown_s: Some(sabotage_cooldown_s),
                tasks_per_player: None,
            }
        },
    )
}

fn op() -> impl Strategy<Value = Op> {
    let n = any::<u8>;
    prop_oneof![
        20 => Just(Op::Tick),
        10 => Just(Op::Start),
        1 => Just(Op::NewLobby),
        1 => Just(Op::RotateJoinCode),
        5 => Just(Op::MeetingAdvance),
        2 => Just(Op::GmMeeting),
        3 => n().prop_map(Op::Join),
        1 => n().prop_map(Op::Leave),
        1 => (n(), n()).prop_map(|(i, color)| Op::SetProfile(i, color)),
        2 => (n(), prop::option::weighted(0.8, n())).prop_map(|(i, b)| Op::LinkBadge(i, b)),
        50 => (n(), n()).prop_map(|(i, badge)| Op::Scan(i, badge)),
        50 => (n(), prop::option::weighted(0.8, n())).prop_map(|(i, t)| Op::Vote(i, t)),
        2 => n().prop_map(Op::AckDeath),
        8 => by().prop_map(Op::Sabotage),
        4 => by().prop_map(Op::CommsFixed),
        3 => n().prop_map(Op::CallMeeting),
        6 => n().prop_map(Op::UndoKill),
        5 => n().prop_map(Op::Kick),
        1 => (n(), any::<bool>()).prop_map(|(i, on)| Op::SetPush(i, on)),
        1 => n().prop_map(Op::Moved),
        1 => n().prop_map(Op::Relinked),
        1 => settings().prop_map(Op::SetSettings),
        1 => any::<bool>().prop_map(Op::End),
    ]
}

fn round() -> impl Strategy<Value = Round> {
    let wait = prop_oneof![6 => Just(0), 10 => 0..2000u32, 4 => 0..20_000u32, 1 => 0..200_000u32];
    let steps = prop::collection::vec((wait, op()), 0..=200);
    (4..=15u8, settings(), any::<u64>(), steps).prop_map(|(players, settings, seed, steps)| Round {
        players,
        settings,
        seed,
        steps,
    })
}

impl Round {
    /// The players of the start, and one more who may join in a later lobby.
    fn id(&self, i: u8) -> String {
        (i % (self.players + 1)).to_string()
    }

    fn actor(&self, by: &By) -> Actor {
        match by {
            By::Player(i) => Actor::Player(self.id(*i)),
            By::Station => Actor::Station,
            By::Gm => Actor::Gm,
        }
    }

    fn command(&self, op: &Op, gm: &GmGame) -> Cmd {
        let id = |i: &u8| self.id(*i);
        match op {
            Op::Tick => Cmd::Tick,
            Op::Start => Cmd::Start,
            Op::NewLobby => Cmd::NewLobby,
            Op::RotateJoinCode => Cmd::RotateJoinCode,
            Op::MeetingAdvance => Cmd::MeetingAdvance {
                stage: gm
                    .meeting
                    .as_ref()
                    .map_or(MeetingStage::Gather, |m| m.stage),
            },
            Op::GmMeeting => Cmd::CallMeeting { caller: None },
            Op::Join(i) => Cmd::Join {
                id: id(i),
                short_code: format!("CODE{}", id(i)),
                name: format!("P{}", id(i)),
                color: Color::ALL[usize::from(i % (self.players + 1)) % Color::ALL.len()],
                code: gm.join_code.clone(),
            },
            Op::Leave(i) => Cmd::Leave { id: id(i) },
            Op::SetProfile(i, color) => Cmd::SetProfile {
                id: id(i),
                name: format!("P{}", id(i)),
                color: Color::ALL[usize::from(*color) % Color::ALL.len()],
            },
            // Now and then a number that does not exist.
            Op::LinkBadge(i, badge) => Cmd::LinkBadge {
                id: id(i),
                badge: badge.map(|number| number % 17),
            },
            // The badges of the players, and one more that is not linked or does not exist.
            Op::Scan(i, badge) => {
                let badge = gm.badges.get(usize::from(badge % (self.players + 1)));
                let token = badge.and_then(|badge| badge.url.rsplit('/').next());
                Cmd::Scan {
                    id: id(i),
                    token: token.unwrap_or("no badge").to_owned(),
                }
            }
            Op::Vote(i, target) => Cmd::Vote {
                id: id(i),
                target: target.as_ref().map(id),
            },
            Op::AckDeath(i) => Cmd::AckDeath { id: id(i) },
            Op::Sabotage(by) => Cmd::Sabotage { by: self.actor(by) },
            Op::CommsFixed(by) => Cmd::CommsFixed { by: self.actor(by) },
            Op::CallMeeting(i) => Cmd::CallMeeting {
                caller: Some(id(i)),
            },
            Op::UndoKill(i) => Cmd::UndoKill { id: id(i) },
            Op::Kick(i) => Cmd::Kick { id: id(i) },
            Op::SetPush(i, on) => Cmd::SetPush { id: id(i), on: *on },
            Op::Moved(i) => Cmd::Moved { id: id(i) },
            Op::Relinked(i) => Cmd::Relinked { id: id(i) },
            Op::SetSettings(patch) => Cmd::SetSettings(patch.clone()),
            Op::End(true) => Cmd::End {
                winner: Winner::Crew,
            },
            Op::End(false) => Cmd::End {
                winner: Winner::Saboteurs,
            },
        }
    }

    /// Everybody joins and takes a badge, the game starts, and then come the steps. `check` runs
    /// after each one.
    fn play(
        &self,
        mut check: impl FnMut(&Game, &GmGame, u64) -> Result<(), TestCaseError>,
    ) -> Result<(), TestCaseError> {
        let rng = &mut StdRng::seed_from_u64(self.seed);
        let mut game = Game::new(rng);
        let mut settings = self.settings.clone();
        // Not more than this many players allow.
        let most = (self.players - 1) / 2;
        settings.saboteurs = settings.saboteurs.map(|count| count.min(most));
        let mut setup = vec![Op::SetSettings(settings)];
        for i in 0..self.players {
            setup.extend([Op::Join(i), Op::Scan(i, i)]);
        }
        setup.push(Op::Start);
        let start = setup.len() - 1;
        let setup = setup.iter().map(|op| (0, op));
        let steps = self.steps.iter().map(|(wait, op)| (*wait, op));

        let mut now = 1_000_000;
        let mut gm = view(&game);
        for (index, (wait, op)) in setup.chain(steps).enumerate() {
            now += u64::from(wait);
            let before = game.clone();
            let result = game.apply(self.command(op, &gm), now, rng);
            if result.is_err() {
                prop_assert_eq!(&game, &before, "an error changed the game: {:?}", op);
            }
            if matches!(op, Op::Tick) {
                let next = game.next_deadline();
                prop_assert!(next.is_none_or(|next| next > now), "left over: {:?}", next);
            }
            gm = view(&game);
            if index == start {
                prop_assert_eq!(gm.phase, GamePhaseName::Reveal, "the setup did not work");
            }
            check(&game, &gm, now)?;
        }
        Ok(())
    }
}

fn view(game: &Game) -> GmGame {
    game.gm_game(URL, &|_| true)
}

fn count(gm: &GmGame, is: impl Fn(&GmPlayer) -> bool) -> usize {
    gm.players.iter().filter(|player| is(player)).count()
}

proptest! {
    // Bounded on failure too, and no file is written.
    #![proptest_config(ProptestConfig {
        cases: 64,
        max_shrink_iters: 500,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Neither the commands nor any view; an error changes nothing and a tick leaves nothing due.
    #[test]
    fn never_panics(round in round()) {
        round.play(|game, gm, _| {
            for player in &gm.players {
                prop_assert!(game.player_view(&player.player.id).is_some());
            }
            for name in [ViewName::Security, ViewName::Spectator] {
                game.screen_game(name, URL);
            }
            game.comms_body();
            game.emergency_body();
            let idle = matches!(gm.phase, GamePhaseName::Lobby | GamePhaseName::Ended);
            if idle {
                prop_assert_eq!(game.next_deadline(), None);
                prop_assert!(!game.blocks_watching());
            }
            prop_assert_eq!(game.blocks_watching(), game.monitor_override().is_some());
            Ok(())
        })?;
    }

    #[test]
    fn saboteur_count_constant(round in round()) {
        let mut dealt = None;
        round.play(|_, gm, _| {
            let saboteurs = count(gm, |player| player.role == Some(Role::Saboteur));
            if gm.phase == GamePhaseName::Lobby {
                prop_assert_eq!(saboteurs, 0);
                dealt = None;
            } else {
                prop_assert!(saboteurs > 0);
                prop_assert_eq!(saboteurs, *dealt.get_or_insert(saboteurs));
            }
            Ok(())
        })?;
    }

    #[test]
    fn only_living_crew_are_dying(round in round()) {
        round.play(|_, gm, _| {
            for player in gm.players.iter().filter(|player| player.dying_at.is_some()) {
                prop_assert!(player.alive);
                prop_assert_eq!(player.role, Some(Role::Crew));
                prop_assert_eq!(gm.phase, GamePhaseName::Playing);
            }
            Ok(())
        })?;
    }

    #[test]
    fn playing_means_not_won(round in round()) {
        round.play(|_, gm, _| {
            if gm.phase == GamePhaseName::Playing {
                let living = |role| count(gm, |player| player.alive && player.role == Some(role));
                let saboteurs = living(Role::Saboteur);
                prop_assert!(saboteurs > 0);
                prop_assert!(saboteurs < living(Role::Crew));
            }
            Ok(())
        })?;
    }

    #[test]
    fn ended_has_winner(round in round()) {
        round.play(|_, gm, _| {
            prop_assert_eq!(gm.phase == GamePhaseName::Ended, gm.winner.is_some());
            prop_assert_eq!(gm.winner.is_some(), gm.reason.is_some());
            Ok(())
        })?;
    }

    #[test]
    fn votes_are_between_the_living(round in round()) {
        round.play(|_, gm, _| {
            let voting = gm.meeting.as_ref().filter(|m| m.stage == MeetingStage::Voting);
            for vote in voting.iter().flat_map(|meeting| &meeting.votes) {
                let alive = |id: &String| count(gm, |p| p.alive && p.player.id == *id) == 1;
                prop_assert!(alive(&vote.voter));
                prop_assert!(vote.target.as_ref().is_none_or(alive));
            }
            Ok(())
        })?;
    }

    #[test]
    fn snapshot_roundtrip_every_step(round in round()) {
        round.play(|game, _, _| {
            let json = serde_json::to_string(game).unwrap();
            let restored: Game = serde_json::from_str(&json).unwrap();
            prop_assert_eq!(&restored, game);
            Ok(())
        })?;
    }

    /// Looks at the JSON text, so that a field added later is seen too.
    #[test]
    fn crew_view_is_secret(round in round()) {
        round.play(|game, gm, _| {
            if gm.phase == GamePhaseName::Ended {
                return Ok(());
            }
            let crew = gm.players.iter().filter(|player| player.role == Some(Role::Crew));
            for player in crew {
                let mut view = json!(game.player_view(&player.player.id));
                let phase = &mut view[1];
                // The only place where the role of somebody else may be.
                let result = phase.get_mut("result").map_or(Value::Null, Value::take);
                if !gm.settings.reveal_role {
                    prop_assert_eq!(&result["role"], &Value::Null);
                    prop_assert_eq!(&result["saboteurs_left"], &Value::Null);
                }
                let stage = gm.meeting.as_ref().map(|meeting| meeting.stage);
                if stage != Some(MeetingStage::VoteOut) {
                    prop_assert_eq!(&result, &Value::Null);
                }
                use MeetingStage::{Discussion, Gather, Voting};
                if matches!(stage, Some(Gather | Discussion | Voting)) {
                    let votes = |of: &Value, count: &str, voters: &str| {
                        of[count] == 0 && of[voters] == json!([])
                    };
                    prop_assert!(votes(phase, "skip_count", "skip_voters"), "{}", phase);
                    for player in phase["players"].as_array().unwrap() {
                        prop_assert!(votes(player, "vote_count", "voters"), "{}", player);
                    }
                }
                prop_assert_eq!(&phase["saboteur"], &Value::Null);
                let teammates = phase.get("teammates").and_then(Value::as_array);
                prop_assert!(teammates.is_none_or(Vec::is_empty));
                let text = view.to_string();
                prop_assert!(text.contains(r#""role":"crew""#), "not a crew view: {}", text);
                prop_assert!(!text.contains(r#""role":"saboteur""#), "{}", text);
                prop_assert!(!text.contains("dying_at"), "{}", text);
            }
            Ok(())
        })?;
    }
}
