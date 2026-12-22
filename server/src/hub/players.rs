//! The phones of the players and what the game changes for everybody (docs/CONTRACT-PHASE2.md §2).

use std::collections::HashSet;
use std::sync::Weak;

use super::{Hub, SOCKETS_PER_ADDRESS, Scope, State};

impl State {
    /// The guests share one address, so its cap does not hold for them. Only one socket of a player
    /// stays open, but the ones that are closing need a limit as well.
    pub(super) fn has_room_for_player(&self, player_id: &str) -> bool {
        let same = |id: &&String| *id == player_id;
        let ids = self.conns.iter().filter_map(|c| c.info.player_id.as_ref());
        ids.filter(same).count() < SOCKETS_PER_ADDRESS
    }
}

impl Hub {
    /// What `admit` leaves out for a player: the cap on the sockets of one.
    pub(crate) fn admit_player(&self, player_id: &str) -> bool {
        self.state().has_room_for_player(player_id)
    }

    /// The ids of the players with an open page.
    pub(crate) fn players_online(&self) -> HashSet<String> {
        let mut state = self.state();
        let players = state.live().filter_map(|conn| conn.info.player_id.clone());
        players.collect()
    }

    /// After the end or the move of this player's session.
    pub fn reauth_player(&self, player_id: &str) {
        self.reauth(|info| info.player_id.as_deref() == Some(player_id));
    }

    /// Everybody gets their view, if it has changed, and nobody watches while the game forbids it.
    pub(crate) fn game_changed(&self) {
        let Some(app) = self.app.get().and_then(Weak::upgrade) else {
            return;
        };
        let mut state = self.state();
        self.settle(&app, &mut state);
        state.mark(Scope::All);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Hello, NORMAL, NOT_AUTHENTICATED, OVER_LIMIT, REPLACED, Want};
    use super::*;
    use crate::auth::hash_token;
    use crate::config::Config;

    /// Whoever opens one after the other cannot pile up sockets that are closing.
    #[tokio::test]
    async fn sockets_of_one_player_are_limited() {
        let dir = std::env::temp_dir().join(format!("aui-one-player-{}", std::process::id()));
        let app = crate::build(Config::for_test(&dir)).await.unwrap();
        for id in ["p1", "p2"] {
            let code = format!("code-{id}");
            assert!(app.storage.add_player(id, &hash_token(id), &code));
        }
        let register = |token: &str| {
            let hello = Hello {
                want: Want::Player,
                device_token: None,
                gm_token: None,
                player_token: Some(token.to_owned()),
                address: [192, 0, 2, 1].into(),
                user_agent: String::new(),
            };
            app.hub.register(&app, hello, false)
        };
        let mut lines: Vec<_> = (0..SOCKETS_PER_ADDRESS).map(|_| register("p1")).collect();
        let newest = lines.pop().unwrap();
        assert_eq!(*newest.end.borrow(), None);
        assert!(lines.iter().all(|l| *l.end.borrow() == Some(REPLACED)));
        assert!(!app.hub.admit_player("p1"));
        assert_eq!(*register("p1").end.borrow(), Some(OVER_LIMIT));
        assert_eq!(*newest.end.borrow(), None);

        // The others have the same address.
        assert!(app.hub.admit_player("p2"));
        let other = register("p2");
        assert_eq!(*other.end.borrow(), None);
        assert_eq!(app.hub.players_online().len(), 2);
        // The session ended while the socket was opened.
        assert_eq!(*register("p3").end.borrow(), Some(NOT_AUTHENTICATED));

        drop((lines, newest, other));
        app.hub.close_all(NORMAL).await;
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
