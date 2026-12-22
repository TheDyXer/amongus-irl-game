//! The sessions of the players (docs/CONTRACT-PHASE2.md §2): who holds which cookie, and how often
//! somebody may try. Everything else about a player is in the game.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use crate::App;
use crate::auth::{
    MINUTE, count_recent, forget_old, hash_token, hex, lock, new_token, random_bytes,
    random_letters,
};
use crate::error::{ActionResult, err};
use crate::game::service::GameService;
use crate::game::{Cmd, PlayerId, link};
use crate::hub::Rate;
use crate::storage::Storage;
use crate::wire::{DeathCause, JoinBody, MoveTicketEvent};

pub const COOKIE_PLAYER: &str = "aui_player";

const JOINS_PER_ADDRESS: usize = 30;
const JOINS: usize = 60;
const RELINKS_PER_ADDRESS: usize = 10;
/// Nothing else guards a short code, so guesses from ever new addresses need an end as well.
const RELINKS: usize = 20;
const SCANS_PER_SECOND: usize = 2;
const SUBSCRIBES_PER_MINUTE: usize = 5;
/// How long a move ticket works.
const TICKET: Duration = Duration::from_secs(5 * 60);
/// For an id and a short code that nobody else has.
const TRIES: usize = 50;

/// Moves one player to another phone, once.
struct Ticket {
    hash: String,
    short_code: String,
    until: Instant,
}

/// No lock in here is held while another one is taken.
pub struct Players {
    storage: Arc<Storage>,
    /// The joins and relinks of the last minute, also those that failed.
    joins: Mutex<VecDeque<(Instant, IpAddr)>>,
    relinks: Mutex<VecDeque<(Instant, IpAddr)>>,
    /// Not kept per socket: a new one must not start again at zero.
    scans: Mutex<HashMap<PlayerId, Rate>>,
    subscribes: Mutex<HashMap<PlayerId, Rate>>,
    /// One per player. Only here, so a restart ends them.
    tickets: Mutex<HashMap<PlayerId, Ticket>>,
}

impl Players {
    /// Ends the sessions of everybody who is not in the game any more: the server may have stopped
    /// after a kick was saved and before the session was deleted, or the game was lost.
    pub fn new(storage: Arc<Storage>, game: &GameService) -> Players {
        let players = game.read(|game| game.gm_game("", &|_| false).players);
        for id in storage.list_players() {
            let mut players = players.iter();
            let kicked = Some(DeathCause::Kicked);
            if !players.any(|p| p.player.id == id && p.cause != kicked) {
                storage.delete_player(&id);
            }
        }
        Players {
            storage,
            joins: Mutex::default(),
            relinks: Mutex::default(),
            scans: Mutex::default(),
            subscribes: Mutex::default(),
            tickets: Mutex::default(),
        }
    }

    /// Adds a player to the lobby. Returns the cookie token.
    pub fn join(&self, ctx: &App, body: &JoinBody, address: IpAddr) -> ActionResult<String> {
        self.count_join(address)?;
        for _ in 0..TRIES {
            let id = hex(&random_bytes::<4>());
            let short_code = random_letters(6, &mut rand::rng());
            let token = new_token();
            // Before the game, so that a kick right after the join finds a session to end.
            let added = self
                .storage
                .add_player(&id, &hash_token(&token), &short_code);
            if !added {
                continue;
            }
            let join = Cmd::Join {
                id: id.clone(),
                short_code,
                name: body.name.clone(),
                color: body.color,
                code: body.code.clone(),
            };
            match ctx.game.apply(ctx, join) {
                Ok(()) => return Ok(token),
                Err(error) => {
                    self.forget(&id);
                    // The id or short code of a kicked player, who has no session any more.
                    if error.code != "err.bad_request" {
                        return Err(error);
                    }
                }
            }
        }
        Err(err("err.bad_request"))
    }

    /// Moves the player with this short code to a new cookie token, which it returns. A socket with
    /// the old one is closed, and the old phone gets no more push messages.
    pub fn relink(&self, ctx: &App, short_code: &str, address: IpAddr) -> ActionResult<String> {
        self.count_relink(address)?;
        let moved = self.move_session(ctx, &short_code.to_ascii_uppercase());
        let (id, token) = moved.ok_or_else(|| err("err.bad_short_code"))?;
        // The session has moved, whatever the game says to this.
        let _ = ctx.game.apply(ctx, Cmd::Relinked { id });
        Ok(token)
    }

    /// The player's id and the new cookie token. The caller tells the game.
    fn move_session(&self, ctx: &App, short_code: &str) -> Option<(PlayerId, String)> {
        let token = new_token();
        let id = self
            .storage
            .relink_player(short_code, &hash_token(&token))?;
        ctx.push.forget(&id);
        ctx.hub.reauth_player(&id);
        Some((id, token))
    }

    /// A new ticket for this player, in place of the one before.
    pub fn move_ticket(&self, ctx: &App, id: &str) -> ActionResult<MoveTicketEvent> {
        let players = ctx.game.read(|game| game.gm_game("", &|_| false).players);
        let player = players.into_iter().find(|p| p.player.id == id);
        let player = player.ok_or_else(|| err("err.unknown_player"))?;
        if player.cause == Some(DeathCause::Kicked) {
            return Err(err("err.bad_target"));
        }
        let ticket = new_token();
        let now = Instant::now();
        let until = now + TICKET;
        let kept = Ticket {
            hash: hash_token(&ticket),
            short_code: player.short_code,
            until,
        };
        let mut tickets = lock(&self.tickets);
        // A kick at this very moment can leave a useless one behind: it goes here.
        tickets.retain(|_, ticket| now < ticket.until);
        tickets.insert(id.to_owned(), kept);
        Ok(MoveTicketEvent {
            player_id: id.to_owned(),
            url: link(&ctx.config.public_url, &format!("join?m={ticket}")),
            expires_at: ctx.wall.ms_at(until),
        })
    }

    /// `relink` with a ticket. Not counted: nobody guesses 256 random bits, and too many tries with
    /// short codes must not close this way as well.
    pub fn relink_with_ticket(&self, ctx: &App, ticket: &str) -> ActionResult<String> {
        let short_code = take_ticket(&mut lock(&self.tickets), ticket, Instant::now());
        let moved = short_code.and_then(|short_code| self.move_session(ctx, &short_code));
        let (id, token) = moved.ok_or_else(|| err("err.bad_ticket"))?;
        let _ = ctx.game.apply(ctx, Cmd::Moved { id });
        Ok(token)
    }

    fn count_join(&self, address: IpAddr) -> ActionResult<()> {
        let mut joins = lock(&self.joins);
        count(
            &mut joins,
            address,
            JOINS_PER_ADDRESS,
            JOINS,
            Instant::now(),
        )
    }

    fn count_relink(&self, address: IpAddr) -> ActionResult<()> {
        let mut relinks = lock(&self.relinks);
        let now = Instant::now();
        count(&mut relinks, address, RELINKS_PER_ADDRESS, RELINKS, now)
    }

    /// The player who holds this cookie.
    pub fn player_for_token(&self, token: Option<&str>) -> Option<PlayerId> {
        self.storage.player_by_token_hash(&hash_token(token?))
    }

    /// Deletes the session, the push subscription and the ticket. The caller tells the hub.
    pub fn forget(&self, id: &str) {
        self.storage.delete_player(id);
        lock(&self.scans).remove(id);
        lock(&self.subscribes).remove(id);
        lock(&self.tickets).remove(id);
    }

    /// Counts one more scan, unless there were too many within a second.
    pub(crate) fn may_scan(&self, id: &str) -> bool {
        let mut scans = lock(&self.scans);
        let scans = scans.entry(id.to_owned()).or_default();
        scans.allows(SCANS_PER_SECOND, Instant::now())
    }

    /// Counts one more push subscription, unless there were too many within a minute.
    pub(crate) fn may_subscribe(&self, id: &str) -> bool {
        let mut subscribes = lock(&self.subscribes);
        let subscribes = subscribes.entry(id.to_owned()).or_default();
        subscribes.allows_within(MINUTE, SUBSCRIBES_PER_MINUTE, Instant::now())
    }
}

/// Counts one more try, unless there were too many within a minute.
fn count(
    tries: &mut VecDeque<(Instant, IpAddr)>,
    address: IpAddr,
    per_address: usize,
    overall: usize,
    now: Instant,
) -> ActionResult<()> {
    forget_old(tries, MINUTE, now);
    if tries.len() >= overall || count_recent(tries, address, now) >= per_address {
        return Err(err("err.rate_limited"));
    }
    tries.push_back((now, address));
    Ok(())
}

/// Uses up the ticket and returns the short code of its player.
fn take_ticket(
    tickets: &mut HashMap<PlayerId, Ticket>,
    ticket: &str,
    now: Instant,
) -> Option<String> {
    let hash = hash_token(ticket);
    let (_, found) = tickets.extract_if(|_, t| t.hash == hash).next()?;
    (now < found.until).then_some(found.short_code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::wire::Color;

    #[test]
    fn tickets_work_once_and_in_time() {
        let start = Instant::now();
        let tickets = || {
            let ticket = |hash: &str, short_code: &str| Ticket {
                hash: hash_token(hash),
                short_code: short_code.into(),
                until: start + TICKET,
            };
            let (ann, bo) = (ticket("a", "AAAAAA"), ticket("b", "CCCCCC"));
            HashMap::from([("1".to_owned(), ann), ("2".to_owned(), bo)])
        };
        let last = start + Duration::from_secs(300) - Duration::from_millis(1);
        let mut open = tickets();
        assert_eq!(take_ticket(&mut open, "c", last), None);
        assert_eq!(take_ticket(&mut open, "b", last).unwrap(), "CCCCCC");
        assert_eq!(take_ticket(&mut open, "b", last), None);
        // The other one is not touched.
        assert_eq!(take_ticket(&mut open, "a", last).unwrap(), "AAAAAA");
        let mut late = tickets();
        for ticket in ["a", "b"] {
            assert_eq!(take_ticket(&mut late, ticket, start + TICKET), None);
        }
    }

    /// Looks at the store itself.
    #[tokio::test]
    async fn stored_tickets() {
        let dir = std::env::temp_dir().join(format!("aui-tickets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = crate::build(Config::for_test(&dir)).await.unwrap();
        let players = &ctx.players;
        let address = IpAddr::from([192, 0, 2, 1]);
        for (name, color) in [("Ann", Color::Red), ("Bo", Color::Blue)] {
            let body = JoinBody {
                code: ctx.game.read(|game| game.gm_game("", &|_| false).join_code),
                name: name.into(),
                color,
            };
            players.join(&ctx, &body, address).unwrap();
        }
        let rows = ctx.game.read(|game| game.gm_game("", &|_| false).players);
        let (ann, bo) = (&rows[0].player.id, &rows[1].player.id);
        let new_ticket = |id: &str| {
            let url = players.move_ticket(&ctx, id).unwrap().url;
            url.rsplit_once("?m=").unwrap().1.to_owned()
        };
        let holders = || -> Vec<PlayerId> { lock(&players.tickets).keys().cloned().collect() };

        let ticket = new_ticket(ann);
        {
            let mut tickets = lock(&players.tickets);
            let kept = tickets.get_mut(ann).unwrap();
            assert_eq!(kept.hash, hash_token(&ticket));
            assert_eq!(kept.short_code, rows[0].short_code);
            kept.until = Instant::now();
        }
        // The next one sweeps out those that are too old.
        let ticket = new_ticket(bo);
        assert_eq!(holders(), [bo.as_str()]);

        // The way of the GM stays open when somebody used the short code.
        let by_code = players.relink(&ctx, &rows[1].short_code, address);
        let by_ticket = players.relink_with_ticket(&ctx, &ticket).unwrap();
        assert_eq!(players.player_for_token(Some(&by_code.unwrap())), None);
        let moved = players.player_for_token(Some(&by_ticket));
        assert_eq!(moved.as_ref(), Some(bo));
        assert_eq!(holders(), [""; 0]);

        for id in [ann, bo] {
            new_ticket(id);
        }
        players.forget(ann);
        assert_eq!(holders(), [bo.as_str()]);
        crate::shutdown(&ctx).await;
        drop(ctx);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tries_per_minute() {
        let start = Instant::now();
        let mut tries = VecDeque::new();
        // At most 3 from one address and 5 from all.
        let mut from = |n: u8, second| {
            let now = start + Duration::from_secs(second);
            count(&mut tries, [192, 0, 2, n].into(), 3, 5, now).is_ok()
        };
        assert!(from(1, 0) && from(1, 0) && from(1, 0));
        assert!(!from(1, 1));
        // The refused one took no place from the others.
        assert!(from(2, 30) && from(2, 30));
        assert!(!from(3, 59));
        assert!(from(1, 60) && from(1, 60) && from(1, 60));
        assert!(!from(3, 60));
    }

    #[test]
    fn relinks_from_many_addresses() {
        let start = Instant::now();
        let mut tries = VecDeque::new();
        let mut from = |n: u8, now| {
            let address = [192, 0, 2, n].into();
            count(&mut tries, address, RELINKS_PER_ADDRESS, RELINKS, now)
        };
        for n in 1..=20 {
            from(n, start).unwrap();
        }
        assert_eq!(from(21, start), Err(err("err.rate_limited")));
        from(21, start + MINUTE).unwrap();
    }
}
