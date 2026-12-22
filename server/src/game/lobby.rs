//! Joining, profiles, badges, the start and the way back to the lobby.

use std::mem;

use rand::Rng;
use rand::seq::SliceRandom;

use super::state::{Effect, Player, PlayerId, To};
use super::{Game, MAX_PLAYERS, MIN_PLAYERS, random_text};
use crate::error::{ActionResult, err};
use crate::wire::{
    Color, DeathCause, Event, GamePhaseName, PAIR_ALPHABET, Role, ScanOutcome, ScanResultEvent,
    SoundCue, SoundEvent, valid_name,
};

const REVEAL_MS: u64 = 8000;

impl Game {
    pub(super) fn check_lobby(&self) -> ActionResult<()> {
        match self.phase {
            GamePhaseName::Lobby => Ok(()),
            _ => Err(err("err.not_in_lobby")),
        }
    }

    pub(super) fn join(&mut self, player: Player, code: &str, now_ms: u64) -> ActionResult<()> {
        // First of all: without the code nobody learns anything about the game.
        if !code.eq_ignore_ascii_case(&self.join_code) {
            return Err(err("err.bad_join_code"));
        }
        if self.phase != GamePhaseName::Lobby {
            return Err(err("err.game_running"));
        }
        if self.players.len() >= usize::from(MAX_PLAYERS) {
            return Err(err("err.lobby_full"));
        }
        self.check_profile(&player.id, &player.name, player.color)?;
        let mut others = self.players.iter();
        if others.any(|other| other.id == player.id || other.short_code == player.short_code) {
            return Err(err("err.bad_request"));
        }
        self.log(now_ms, "game.log.joined", &[("name", player.name.clone())]);
        self.players.push(player);
        Ok(())
    }

    /// `name` is trimmed already.
    pub(super) fn set_profile(&mut self, id: &str, name: &str, color: Color) -> ActionResult<()> {
        self.check_lobby()?;
        self.player(id)?;
        self.check_profile(id, name, color)?;
        let player = self.player_mut(id)?;
        player.name = name.to_owned();
        player.color = color;
        Ok(())
    }

    /// May the player `id` have this name and colour?
    fn check_profile(&self, id: &str, name: &str, color: Color) -> ActionResult<()> {
        if !valid_name(name) {
            return Err(err("err.name_invalid"));
        }
        let others = || self.players.iter().filter(|other| other.id != id);
        if others().any(|other| name_key(&other.name) == name_key(name)) {
            return Err(err("err.name_taken"));
        }
        if others().any(|other| other.color == color) {
            return Err(err("err.color_taken"));
        }
        Ok(())
    }

    /// The new phone has not allowed push messages yet. `code` tells the GM how the player moved.
    pub(super) fn moved(&mut self, id: &str, code: &str, now_ms: u64) -> ActionResult<()> {
        let player = self.player_mut(id)?;
        player.push = false;
        let name = player.name.clone();
        self.log(now_ms, code, &[("name", name)]);
        Ok(())
    }

    pub(super) fn leave(&mut self, id: PlayerId, now_ms: u64) -> ActionResult<Vec<Effect>> {
        self.check_lobby()?;
        let name = self.player(&id)?.name.clone();
        self.players.retain(|player| player.id != id);
        self.log(now_ms, "game.log.left", &[("name", name)]);
        Ok(vec![Effect::Gone { player: id }])
    }

    /// Takes the badge from the player who has it. `None` unlinks.
    pub(super) fn link_badge(&mut self, id: &str, badge: Option<u8>) -> ActionResult<()> {
        self.player(id)?;
        if badge.is_some_and(|number| self.badges.iter().all(|b| b.number != number)) {
            return Err(err("err.unknown_badge"));
        }
        for player in &mut self.players {
            if player.id == id {
                player.badge = badge;
            } else if player.badge == badge {
                player.badge = None;
            }
        }
        Ok(())
    }

    pub(super) fn scan(&mut self, id: PlayerId, token: &str) -> ActionResult<Vec<Effect>> {
        self.player(&id)?;
        let badge = self.badges.iter().find(|badge| badge.token == token);
        let (outcome, number, player) = match badge.map(|badge| badge.number) {
            Some(number) if self.phase == GamePhaseName::Lobby => {
                let holder = self.players.iter().find(|p| p.badge == Some(number));
                if let Some(holder) = holder.filter(|holder| holder.id != id) {
                    let holder = Some(holder.public());
                    (ScanOutcome::BadgeTaken, Some(number), holder)
                } else {
                    self.link_badge(&id, Some(number))?;
                    (ScanOutcome::Linked, Some(number), None)
                }
            }
            _ => (ScanOutcome::Nothing, None, None),
        };
        let result = ScanResultEvent {
            outcome,
            player,
            number,
            ready_at: None,
        };
        Ok(vec![Effect::Event {
            to: To::Player(id),
            event: Event::ScanResult(result),
        }])
    }

    /// How many saboteurs a start deals now.
    pub(super) fn saboteurs_to_deal(&self) -> usize {
        match (self.settings.saboteurs, self.players.len()) {
            (0, ..=6) => 1,
            (0, 7..=9) => 2,
            (0, _) => 3,
            (count, _) => count.into(),
        }
    }

    /// Why the lobby cannot start yet, the most important reason first. With too few players the
    /// number of saboteurs is not looked at: it would be too high only because of them.
    pub(super) fn start_problems(&self) -> Vec<&'static str> {
        let players = self.players.len();
        let too_few = players < usize::from(MIN_PLAYERS);
        let mut problems = Vec::new();
        if too_few {
            problems.push("err.too_few_players");
        }
        if self.players.iter().any(|player| player.badge.is_none()) {
            problems.push("err.badge_missing");
        }
        if !too_few && self.saboteurs_to_deal() * 2 >= players {
            problems.push("err.too_many_saboteurs");
        }
        problems
    }

    pub(super) fn start(&mut self, now_ms: u64, rng: &mut impl Rng) -> ActionResult<Vec<Effect>> {
        self.check_lobby()?;
        if let Some(problem) = self.start_problems().first() {
            return Err(err(problem));
        }
        let saboteurs = self.saboteurs_to_deal();
        let mut roles = vec![Role::Crew; self.players.len()];
        roles[..saboteurs].fill(Role::Saboteur);
        roles.shuffle(rng);
        for (player, role) in self.players.iter_mut().zip(roles) {
            player.role = Some(role);
            player.meetings_left = self.settings.emergency_meetings;
        }
        self.phase = GamePhaseName::Reveal;
        self.ends_at = Some(now_ms.saturating_add(REVEAL_MS));
        let params = [
            ("players", self.players.len().to_string()),
            ("saboteurs", saboteurs.to_string()),
        ];
        self.log(now_ms, "game.log.started", &params);
        let name = SoundCue::Reveal;
        Ok(vec![Effect::Event {
            to: To::All,
            event: Event::Sound(SoundEvent { name }),
        }])
    }

    /// Names what is kept, so whatever else a round adds to a game or a player is cleared.
    /// Kicked players have no session any more, so they do not come back.
    pub(super) fn new_lobby(&mut self, rng: &mut impl Rng) {
        let join_code = self.other_join_code(rng);
        let kicked = Some(DeathCause::Kicked);
        self.players
            .retain(|player| player.death.as_ref().map(|death| death.cause) != kicked);
        let players = mem::take(&mut self.players).into_iter().map(|p| Player {
            badge: p.badge,
            push: p.push,
            ..Player::new(p.id, p.short_code, p.name, p.color)
        });
        *self = Game {
            players: players.collect(),
            settings: self.settings.clone(),
            log: mem::take(&mut self.log),
            ..Game::lobby(join_code, mem::take(&mut self.badges))
        };
    }

    /// A join code that is not the one now.
    pub(super) fn other_join_code(&self, rng: &mut impl Rng) -> String {
        loop {
            let code = random_text(PAIR_ALPHABET, 4, rng);
            if code != self.join_code {
                return code;
            }
        }
    }
}

/// Equal for names that count as the same: a symbol looks alike with and without the selector of
/// its emoji form, and so do two with and without a joiner that makes no emoji of them. A page draws
/// several spaces like one.
fn name_key(name: &str) -> String {
    let name = name.to_lowercase().replace(['\u{FE0F}', '\u{200D}'], "");
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::HashSet;

    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;
    use crate::game::{Cmd, LOG_SIZE};
    use crate::wire::{Death, GameSettings, GameSettingsPatch};

    pub const NOW: u64 = 1_000_000;

    pub fn rng() -> StdRng {
        StdRng::seed_from_u64(1)
    }

    /// Players `P0`, `P1`, … with the ids `0`, `1`, …, the colours in order and no badges.
    fn lobby(players: usize) -> Game {
        let mut game = Game::new(&mut rng());
        for i in 0..players {
            let cmd = join(&game, i, &format!("P{i}"), Color::ALL[i]);
            game.apply(cmd, NOW, &mut rng()).unwrap();
        }
        game
    }

    /// Everybody has a badge: player 0 number 1, and so on.
    pub fn ready(players: usize) -> Game {
        let mut game = lobby(players);
        for i in 0..players {
            ok(&mut game, link(i, Some(i as u8 + 1)));
        }
        game
    }

    pub fn started(players: usize) -> Game {
        let mut game = ready(players);
        ok(&mut game, Cmd::Start);
        game
    }

    fn join(game: &Game, i: usize, name: &str, color: Color) -> Cmd {
        Cmd::Join {
            id: i.to_string(),
            short_code: format!("CODE{i}"),
            name: name.into(),
            color,
            code: game.join_code.clone(),
        }
    }

    fn profile(i: usize, name: &str, color: Color) -> Cmd {
        Cmd::SetProfile {
            id: i.to_string(),
            name: name.into(),
            color,
        }
    }

    fn leave(i: usize) -> Cmd {
        Cmd::Leave { id: i.to_string() }
    }

    pub fn link(i: usize, badge: Option<u8>) -> Cmd {
        Cmd::LinkBadge {
            id: i.to_string(),
            badge,
        }
    }

    fn saboteurs(count: u8) -> Cmd {
        let patch = serde_json::json!({ "saboteurs": count });
        Cmd::SetSettings(serde_json::from_value(patch).unwrap())
    }

    #[track_caller]
    pub fn ok(game: &mut Game, cmd: Cmd) -> Vec<Effect> {
        game.apply(cmd, NOW, &mut rng()).unwrap()
    }

    /// The command fails with `code` and leaves the game as it was.
    #[track_caller]
    pub fn fails(game: &mut Game, cmd: Cmd, code: &str) {
        let before = game.clone();
        let error = game.apply(cmd, NOW, &mut rng()).unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(*game, before);
    }

    /// Player `i` scans badge `number`: the outcome and the number in the answer.
    #[track_caller]
    fn scan(game: &mut Game, i: usize, number: u8) -> (ScanOutcome, Option<u8>) {
        let badge = game.badges.iter().find(|badge| badge.number == number);
        let token = badge.unwrap().token.clone();
        scan_token(game, i, token)
    }

    #[track_caller]
    fn scan_token(game: &mut Game, i: usize, token: String) -> (ScanOutcome, Option<u8>) {
        let id = i.to_string();
        let cmd = Cmd::Scan {
            id: id.clone(),
            token,
        };
        match &ok(game, cmd)[..] {
            [
                Effect::Event {
                    to: To::Player(to),
                    event: Event::ScanResult(result),
                },
            ] => {
                assert_eq!(*to, id);
                let mut players = game.players.iter();
                let holder = players.find(|p| p.badge.is_some() && p.badge == result.number);
                let taken = result.outcome == ScanOutcome::BadgeTaken;
                let named = holder.filter(|_| taken).map(Player::public);
                assert_eq!(result.player.is_some(), taken);
                assert_eq!((&result.player, result.ready_at), (&named, None));
                (result.outcome, result.number)
            }
            other => panic!("not one scan result: {other:?}"),
        }
    }

    fn badges(game: &Game) -> Vec<Option<u8>> {
        game.players.iter().map(|player| player.badge).collect()
    }

    fn roles(game: &Game) -> Vec<Option<Role>> {
        game.players.iter().map(|player| player.role).collect()
    }

    #[test]
    fn new_game() {
        let game = Game::new(&mut rng());
        let numbers: Vec<u8> = game.badges.iter().map(|badge| badge.number).collect();
        assert_eq!(numbers, (1..=15).collect::<Vec<u8>>());
        let tokens: HashSet<&str> = game.badges.iter().map(|b| b.token.as_str()).collect();
        assert_eq!(tokens.len(), 15);
        for token in tokens {
            assert_eq!(token.len(), 16);
            let alphabet = "abcdefghijklmnopqrstuvwxyz234567";
            assert!(token.chars().all(|c| alphabet.contains(c)), "{token}");
        }
        assert_eq!(game.phase, GamePhaseName::Lobby);
        assert_eq!(game.join_code.len(), 4);
        assert!(game.join_code.chars().all(|c| PAIR_ALPHABET.contains(c)));
        assert_eq!(game.settings, GameSettings::default());
        assert_eq!(game.next_deadline(), None);
    }

    #[test]
    fn join_rules() {
        let mut game = Game::new(&mut rng());
        let mut wrong = join(&game, 0, "Ann", Color::Red);
        if let Cmd::Join { code, .. } = &mut wrong {
            *code = "----".into();
        }
        fails(&mut game, wrong, "err.bad_join_code");
        for name in ["", "   ", "elevenchars", "<b>"] {
            let cmd = join(&game, 0, name, Color::Red);
            fails(&mut game, cmd, "err.name_invalid");
        }

        let mut lower = join(&game, 0, "  Ann ", Color::Red);
        if let Cmd::Join { code, .. } = &mut lower {
            *code = code.to_lowercase();
        }
        assert_eq!(ok(&mut game, lower), []);
        assert_eq!(game.players[0].name, "Ann");

        let cmd = join(&game, 1, "ann", Color::Blue);
        fails(&mut game, cmd, "err.name_taken");
        let cmd = join(&game, 1, "Bo", Color::Red);
        fails(&mut game, cmd, "err.color_taken");
        // Ten characters, twenty bytes.
        let cmd = join(&game, 1, "ŰŰŰŰŰŰŰŰŰŰ", Color::Blue);
        ok(&mut game, cmd);
        let cmd = join(&game, 2, "űűűűűűűűűű", Color::Green);
        fails(&mut game, cmd, "err.name_taken");

        let mut full = lobby(15);
        let cmd = join(&full, 15, "Bo", Color::Red);
        fails(&mut full, cmd, "err.lobby_full");
    }

    /// They look the same, or nearly so.
    #[test]
    fn emoji_selector_makes_no_other_name() {
        let mut game = Game::new(&mut rng());
        let cmd = join(&game, 0, "Ann\u{2764}\u{FE0F}", Color::Red);
        ok(&mut game, cmd);
        assert_eq!(game.players[0].name, "Ann\u{2764}\u{FE0F}");
        for name in ["Ann\u{2764}", "ANN\u{2764}\u{FE0F}"] {
            let cmd = join(&game, 1, name, Color::Blue);
            fails(&mut game, cmd, "err.name_taken");
        }
        let cmd = join(&game, 1, "Bo", Color::Blue);
        ok(&mut game, cmd);
        let cmd = profile(1, "ann\u{2764}", Color::Blue);
        fails(&mut game, cmd, "err.name_taken");
        // The own name is free, as ever.
        ok(&mut game, profile(0, "Ann\u{2764}", Color::Red));

        // Two symbols that a joiner makes no emoji of look like the two alone.
        ok(&mut game, profile(0, "😀😀", Color::Red));
        let joined = "😀\u{200D}😀";
        fails(&mut game, profile(1, joined, Color::Blue), "err.name_taken");
        let cmd = join(&game, 2, joined, Color::Green);
        fails(&mut game, cmd, "err.name_taken");
    }

    /// A page draws several spaces like one.
    #[test]
    fn more_spaces_make_no_other_name() {
        let mut game = Game::new(&mut rng());
        let cmd = join(&game, 0, "A B", Color::Red);
        ok(&mut game, cmd);
        for name in ["A  B", "a   b"] {
            let cmd = join(&game, 1, name, Color::Blue);
            fails(&mut game, cmd, "err.name_taken");
        }
        let cmd = join(&game, 1, "AB", Color::Blue);
        ok(&mut game, cmd);
    }

    #[test]
    fn join_needs_new_id_and_short_code() {
        let mut game = lobby(1);
        for (id, short_code) in [("0", "OTHER"), ("1", "CODE0")] {
            let cmd = Cmd::Join {
                id: id.into(),
                short_code: short_code.into(),
                name: "Bo".into(),
                color: Color::Blue,
                code: game.join_code.clone(),
            };
            fails(&mut game, cmd, "err.bad_request");
        }
    }

    #[test]
    fn join_outside_lobby() {
        let mut game = started(4);
        let cmd = join(&game, 4, "Bo", Color::Black);
        fails(&mut game, cmd, "err.game_running");
    }

    #[test]
    fn set_profile_rules() {
        let mut game = lobby(2);
        // The player's own name and colour are not taken.
        ok(&mut game, profile(0, "p0", Color::Red));
        ok(&mut game, profile(0, " Ann ", Color::Black));
        assert_eq!(game.players[0].name, "Ann");
        assert_eq!(game.players[0].color, Color::Black);

        fails(&mut game, profile(0, "p1", Color::Black), "err.name_taken");
        let taken = Color::ALL[1];
        fails(&mut game, profile(0, "Ann", taken), "err.color_taken");
        for name in ["  ", "elevenchars"] {
            fails(
                &mut game,
                profile(0, name, Color::Black),
                "err.name_invalid",
            );
        }
        fails(
            &mut game,
            profile(9, "Cy", Color::White),
            "err.unknown_player",
        );
    }

    #[test]
    fn profile_and_leave_only_in_lobby() {
        let mut game = ready(5);
        let gone = Effect::Gone { player: "4".into() };
        assert_eq!(ok(&mut game, leave(4)), [gone]);
        assert_eq!(game.players.len(), 4);
        fails(&mut game, leave(4), "err.unknown_player");
        // The badge and the colour are free again.
        assert_eq!(scan(&mut game, 0, 5), (ScanOutcome::Linked, Some(5)));
        ok(&mut game, profile(0, "P0", Color::ALL[4]));

        ok(&mut game, Cmd::Start);
        fails(&mut game, leave(0), "err.not_in_lobby");
        fails(
            &mut game,
            profile(0, "Ann", Color::Black),
            "err.not_in_lobby",
        );
    }

    #[test]
    fn scan_links_badge() {
        let mut game = lobby(2);
        assert_eq!(scan(&mut game, 0, 3), (ScanOutcome::Linked, Some(3)));
        assert_eq!(scan(&mut game, 0, 3), (ScanOutcome::Linked, Some(3)));
        assert_eq!(scan(&mut game, 0, 7), (ScanOutcome::Linked, Some(7)));
        assert_eq!(badges(&game), [Some(7), None]);

        let before = game.clone();
        assert_eq!(scan(&mut game, 1, 7), (ScanOutcome::BadgeTaken, Some(7)));
        let unknown = scan_token(&mut game, 1, "no badge".into());
        assert_eq!(unknown, (ScanOutcome::Nothing, None));
        assert_eq!(game, before);

        let stranger = Cmd::Scan {
            id: "9".into(),
            token: game.badges[0].token.clone(),
        };
        fails(&mut game, stranger, "err.unknown_player");
    }

    #[test]
    fn gm_link_badge() {
        let mut game = lobby(3);
        ok(&mut game, link(0, Some(1)));
        ok(&mut game, link(1, Some(1)));
        assert_eq!(badges(&game), [None, Some(1), None]);
        ok(&mut game, link(1, None));
        assert_eq!(badges(&game), [None, None, None]);

        fails(&mut game, link(9, Some(1)), "err.unknown_player");
        for number in [0, 16] {
            fails(&mut game, link(0, Some(number)), "err.unknown_badge");
        }

        // A lost badge is replaced during a game.
        let mut game = started(4);
        ok(&mut game, link(0, Some(15)));
        assert_eq!(badges(&game), [Some(15), Some(2), Some(3), Some(4)]);
    }

    #[test]
    fn start_problems() {
        let mut game = ready(3);
        assert_eq!(game.start_problems(), ["err.too_few_players"]);
        fails(&mut game, Cmd::Start, "err.too_few_players");

        let mut game = ready(5);
        assert!(game.start_problems().is_empty());
        ok(&mut game, link(2, None));
        fails(&mut game, Cmd::Start, "err.badge_missing");
        ok(&mut game, link(2, Some(3)));
        ok(&mut game, saboteurs(3));
        fails(&mut game, Cmd::Start, "err.too_many_saboteurs");
        ok(&mut game, saboteurs(2));
        ok(&mut game, Cmd::Start);
        fails(&mut game, Cmd::Start, "err.not_in_lobby");

        // As many saboteurs as crew members are too many.
        let mut game = ready(4);
        ok(&mut game, saboteurs(2));
        fails(&mut game, Cmd::Start, "err.too_many_saboteurs");

        let mut game = lobby(3);
        ok(&mut game, saboteurs(2));
        let all = ["err.too_few_players", "err.badge_missing"];
        assert_eq!(game.start_problems(), all);
        let mut game = lobby(5);
        ok(&mut game, saboteurs(3));
        let all = ["err.badge_missing", "err.too_many_saboteurs"];
        assert_eq!(game.start_problems(), all);
    }

    #[test]
    fn auto_saboteurs() {
        for (players, expected) in [(4, 1), (6, 1), (7, 2), (9, 2), (10, 3), (15, 3)] {
            let dealt = roles(&started(players));
            let count = dealt.iter().filter(|r| **r == Some(Role::Saboteur)).count();
            assert_eq!(count, expected, "{players} players");
            assert!(dealt.iter().all(Option::is_some));
        }
    }

    #[test]
    fn start_deals_and_reveals() {
        let mut game = ready(7);
        ok(&mut game, saboteurs(3));
        let mut again = game.clone();
        let effects = ok(&mut game, Cmd::Start);
        let sound = Event::Sound(SoundEvent {
            name: SoundCue::Reveal,
        });
        let to = To::All;
        assert_eq!(effects, [Effect::Event { to, event: sound }]);
        assert_eq!(game.phase, GamePhaseName::Reveal);
        assert_eq!(game.ends_at, Some(NOW + 8000));
        assert_eq!(game.next_deadline(), Some(NOW + 8000));
        let count = |game: &Game| {
            let roles = roles(game).into_iter();
            roles.filter(|r| *r == Some(Role::Saboteur)).count()
        };
        assert_eq!(count(&game), 3);
        assert!(game.players.iter().all(|player| player.meetings_left == 1));

        ok(&mut again, Cmd::Start);
        assert_eq!(roles(&again), roles(&game));
        // Another seed deals other roles sooner or later.
        assert!((2..20).any(|seed| {
            let mut other = ready(7);
            let mut rng = StdRng::seed_from_u64(seed);
            other.apply(Cmd::Start, NOW, &mut rng).unwrap();
            roles(&other)[..2] != roles(&game)[..2]
        }));
    }

    #[test]
    fn reveal_ends() {
        // A tick that comes late counts from the end of the reveal too.
        for late in [0, 600_000] {
            let mut game = started(7);
            let revealing = game.clone();
            let end = NOW + 8000;
            game.apply(Cmd::Tick, end - 1, &mut rng()).unwrap();
            assert_eq!(game, revealing);

            game.apply(Cmd::Tick, end + late, &mut rng()).unwrap();
            assert_eq!(game.phase, GamePhaseName::Playing);
            // The emergency cooldown is a deadline of its own; late, it is over already.
            let emergency = if late == 0 { end + 30_000 } else { 0 };
            assert_eq!(game.emergency_ready_at, emergency);
            assert_eq!(game.next_deadline(), (late == 0).then_some(emergency));
            for player in &game.players {
                let saboteur = player.role == Some(Role::Saboteur);
                assert_eq!(player.kill_ready_at, saboteur.then_some(end + 60_000));
            }
            assert_eq!(game.sabotage_ready_at, end + 60_000);
        }
    }

    #[test]
    fn latest_time_does_not_overflow() {
        let mut game = ready(4);
        game.apply(Cmd::Start, u64::MAX, &mut rng()).unwrap();
        assert_eq!(game.ends_at, Some(u64::MAX));
        game.apply(Cmd::Tick, u64::MAX, &mut rng()).unwrap();
        assert_eq!(game.phase, GamePhaseName::Playing);
    }

    #[test]
    fn scan_outside_lobby_links_nothing() {
        let mut game = started(4);
        let before = game.clone();
        assert_eq!(scan(&mut game, 0, 9), (ScanOutcome::Nothing, None));
        assert_eq!(game, before);
    }

    #[test]
    fn new_lobby_keeps_people() {
        let mut game = ready(5);
        ok(&mut game, saboteurs(2));
        let id = "2".to_string();
        ok(&mut game, Cmd::SetPush { id, on: true });
        let before = game.clone();

        ok(&mut game, Cmd::Start);
        game.apply(Cmd::Tick, NOW + 8000, &mut rng()).unwrap();
        game.players[0].death = Some(Death {
            cause: DeathCause::Killed,
            seen: true,
        });
        let log = game.log.clone();
        ok(&mut game, Cmd::NewLobby);

        assert_ne!(game.join_code, before.join_code);
        // All else is as before the start: roles, deaths, cooldowns and meetings are gone.
        let expected = Game {
            join_code: game.join_code.clone(),
            log,
            ..before
        };
        assert_eq!(game, expected);
        ok(&mut game, Cmd::Start);
    }

    #[test]
    fn rotate_join_code() {
        for mut game in [lobby(1), started(4)] {
            // `ok` uses the seed that made the first code, so the first draw is the same code.
            let old = game.join_code.clone();
            ok(&mut game, Cmd::RotateJoinCode);
            assert_ne!(game.join_code, old);
            assert_eq!(game.join_code.len(), 4);
        }
    }

    #[test]
    fn set_push() {
        let mut game = started(4);
        for on in [true, false] {
            let id = "1".to_string();
            ok(&mut game, Cmd::SetPush { id, on });
            assert_eq!(game.players[1].push, on);
        }
        let id = "9".to_string();
        fails(
            &mut game,
            Cmd::SetPush { id, on: true },
            "err.unknown_player",
        );
    }

    #[test]
    fn moved_to_another_phone() {
        let id = || "1".to_string();
        let mut game = started(4);
        ok(&mut game, Cmd::SetPush { id: id(), on: true });
        assert_eq!(ok(&mut game, Cmd::Moved { id: id() }), []);
        // The new phone has not allowed it yet.
        assert!(!game.players[1].push);
        let entry = game.log.last().unwrap();
        assert_eq!((entry.at, entry.code.as_str()), (NOW, "game.log.moved"));
        assert_eq!(entry.params["name"], "P1");
        ok(&mut game, Cmd::SetPush { id: id(), on: true });
        ok(&mut game, Cmd::Relinked { id: id() });
        assert!(!game.players[1].push);
        assert_eq!(game.log.last().unwrap().code, "game.log.relinked");
        let id = "9".to_string();
        fails(&mut game, Cmd::Moved { id }, "err.unknown_player");
    }

    #[test]
    fn set_settings() {
        let patch = |json: &str| -> Cmd {
            Cmd::SetSettings(serde_json::from_str::<GameSettingsPatch>(json).unwrap())
        };
        let mut game = ready(4);
        ok(&mut game, patch(r#"{"kill_delay_min_s": 15}"#));
        assert_eq!(game.settings.kill_delay_min_s, 15);
        assert_eq!(game.settings.kill_delay_max_s, 20);
        // Below the minimum set before.
        let cmd = patch(r#"{"kill_delay_max_s": 14}"#);
        fails(&mut game, cmd, "err.bad_request");
        ok(&mut game, patch(r#"{"emergency_meetings": 2}"#));
        ok(&mut game, Cmd::Start);
        assert!(game.players.iter().all(|player| player.meetings_left == 2));
        fails(&mut game, patch("{}"), "err.not_in_lobby");
    }

    #[test]
    fn log_entries() {
        let mut game = ready(5);
        ok(&mut game, leave(4));
        ok(&mut game, Cmd::Start);
        let codes: Vec<&str> = game.log.iter().map(|entry| entry.code.as_str()).collect();
        assert_eq!(codes[..5], ["game.log.joined"; 5]);
        assert_eq!(codes[5..], ["game.log.left", "game.log.started"]);
        assert_eq!(game.log[0].at, NOW);
        assert_eq!(game.log[5].params["name"], "P4");
        assert_eq!(game.log[6].params["players"], "4");
        assert_eq!(game.log[6].params["saboteurs"], "1");

        // Only the last ones are kept, oldest first.
        ok(&mut game, Cmd::NewLobby);
        for at in 0..200 {
            let cmd = join(&game, 4, "Cy", Color::Black);
            game.apply(cmd, at, &mut rng()).unwrap();
            game.apply(leave(4), at, &mut rng()).unwrap();
        }
        assert_eq!(game.log.len(), LOG_SIZE);
        assert_eq!(game.log[0].at, 150);
        assert_eq!(game.log[LOG_SIZE - 1].at, 199);
    }

    #[test]
    fn snapshot_roundtrip() {
        let mut playing = started(7);
        playing.apply(Cmd::Tick, NOW + 8000, &mut rng()).unwrap();
        for game in [ready(7), started(7), playing] {
            let json = serde_json::to_string(&game).unwrap();
            assert_eq!(serde_json::from_str::<Game>(&json).unwrap(), game);
        }
    }
}
