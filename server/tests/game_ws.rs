//! A game over real sockets: joining, the players' pages, the screens and the timer
//! (docs/CONTRACT-PHASE2.md §2 to §4).

mod common;

use std::time::Duration;

use aui_server::DATABASE;
use aui_server::auth::hash_token;
use aui_server::game::{Cmd, PushKind};
use aui_server::storage::Storage;
use aui_server::wire::{
    GamePhaseName, Lang, MeetingStage, PlayerMe, PushSub, SetSettings, ViewName,
};
use axum::http::StatusCode;
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use common::{Page, Player, PushPhone, TestApp, Ws, handshake, open_ws, test_app_with};
use futures_util::future::join_all;
use reqwest::RequestBuilder;
use reqwest::header::{CONTENT_TYPE, COOKIE, ORIGIN, SET_COOKIE};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};
use tokio_tungstenite::tungstenite;

/// Far more than any wait here needs; only a broken server reaches it.
const DEADLINE: Duration = Duration::from_secs(20);

const COLORS: [&str; 15] = [
    "red", "orange", "yellow", "lime", "green", "teal", "sky", "blue", "purple", "pink", "brown",
    "olive", "white", "grey", "black",
];

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Nobody is closed for being quiet.
async fn app() -> TestApp {
    test_app_with(|timings| {
        timings.ws_ping_timeout = DEADLINE * 6;
        timings.anon_idle = DEADLINE * 6;
    })
    .await
}

/// Status and JSON body; `null` when there is no body.
async fn answer(request: RequestBuilder) -> (u16, Value) {
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let body = response.bytes().await.unwrap();
    if body.is_empty() {
        return (status, Value::Null);
    }
    (status, serde_json::from_slice(&body).unwrap())
}

fn refusal(status: u16, code: &str) -> (u16, Value) {
    (status, json!({ "detail": code }))
}

fn status_of(result: Result<Ws, tungstenite::Error>) -> u16 {
    match result {
        Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(error) => panic!("not an HTTP answer: {error}"),
        Ok(_) => 101,
    }
}

async fn joined(app: &TestApp, cookie: &str) -> bool {
    let url = format!("http://{}/api/player/me", app.public);
    let response = app.client.get(url).header(COOKIE, cookie);
    let body = response.send().await.unwrap().bytes().await.unwrap();
    serde_json::from_slice::<PlayerMe>(&body).unwrap().joined
}

async fn gm_page(app: &TestApp) -> Page {
    Page::new(app.ws("gm", &app.gm_session().await).await.unwrap()).await
}

async fn screen(app: &TestApp, view: ViewName) -> Page {
    let (_, cookie) = app.paired_device(view);
    Page::new(app.ws("device", &cookie).await.unwrap()).await
}

/// Players `P0`, `P1`, … with the colours in order and the badges 1, 2, …
async fn lobby(app: &TestApp, count: u8) -> Vec<Player> {
    let mut players = Vec::new();
    for number in 1..=count {
        let index = usize::from(number) - 1;
        let mut player = app.player(&format!("P{index}"), COLORS[index]).await;
        let linked = player.page.scan(&app.badge_token(number)).await;
        assert_eq!(
            linked,
            json!({"type": "scan_result", "outcome": "linked",
                                  "player": null, "number": number, "ready_at": null})
        );
        players.push(player);
    }
    players
}

/// The GM starts the game with these settings, and the reveal is over.
async fn start(gm: &mut Page, settings: Value) {
    let mut action = settings;
    action["type"] = json!("set_game_settings");
    gm.act(action).await;
    gm.act(json!({"type": "start_game"})).await;
    gm.until("the reveal", |v| v["game"]["phase"] == "reveal")
        .await;
    gm.until("the round", |v| v["game"]["phase"] == "playing")
        .await;
}

/// The GM ends this stage of the meeting.
async fn advance(gm: &mut Page, stage: &str) {
    gm.act(json!({"type": "meeting_advance", "stage": stage}))
        .await;
}

fn quick() -> Value {
    json!({"kill_cooldown_s": 10, "kill_delay_min_s": 0, "kill_delay_max_s": 0,
           "emergency_cooldown_s": 0, "gather_s": 0, "discussion_s": 0, "reveal_role": false})
}

/// The saboteur and the crew, as the GM sees them.
fn by_role(gm: &Page, players: Vec<Player>) -> (Player, Vec<Player>) {
    let roles = gm.view["game"]["players"].as_array().unwrap().clone();
    let is_saboteur = |player: &Player| {
        let mut rows = roles.iter();
        let row = rows.find(|row| row["player"]["id"] == player.id.as_str());
        row.unwrap()["role"] == "saboteur"
    };
    let (mut saboteurs, crew): (Vec<_>, Vec<_>) = players.into_iter().partition(is_saboteur);
    assert_eq!(saboteurs.len(), 1);
    (saboteurs.pop().unwrap(), crew)
}

fn token_of(app: &TestApp, id: &str) -> String {
    let game = app.game();
    let player = game.players.iter().find(|p| p.player.id == id).unwrap();
    app.badge_token(player.badge.unwrap())
}

/// Waits until the saboteur may kill, and scans the badge of `victim`. Returns how long the answer
/// took.
async fn kill(app: &TestApp, saboteur: &mut Player, victim: &str) -> Duration {
    let ready = |v: &Value| v["phase"]["saboteur"]["kill_ready_at"].as_u64();
    let page = &mut saboteur.page;
    page.until("a kill cooldown", |v| ready(v).is_some()).await;
    let wait = ready(&page.view).unwrap().saturating_sub(app.ctx.wall.ms());
    assert!(wait <= 10_000, "{wait}");
    sleep(ms(wait + 20)).await;
    let token = token_of(app, victim);
    let start = Instant::now();
    let result = page.scan(&token).await;
    let took = start.elapsed();
    assert_eq!(result["outcome"], "kill", "{result}");
    assert_eq!(result["player"]["id"], victim);
    took
}

/// Whether a role of a saboteur or a pending kill is anywhere in there.
fn tells_a_secret(message: &Value) -> bool {
    match message {
        Value::String(text) => text == "saboteur",
        Value::Array(items) => items.iter().any(tells_a_secret),
        Value::Object(fields) => {
            fields.contains_key("dying_at") || fields.values().any(tells_a_secret)
        }
        _ => false,
    }
}

/// The answer to a scan that started a kill.
fn is_kill(message: &Value) -> bool {
    message["e"]["type"] == "scan_result" && message["e"]["outcome"] == "kill"
}

fn names_teammates(message: &Value) -> bool {
    match message {
        Value::Array(items) => items.iter().any(names_teammates),
        Value::Object(fields) => {
            fields.get("teammates").is_some_and(|t| *t != json!([]))
                || fields.values().any(names_teammates)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------- sessions

#[tokio::test]
async fn join_sets_cookie() {
    let app = app().await;
    let public = app.post_public("/api/join", &app.join_body("Ann", "red"));
    let lan = app.post("/api/join", &app.join_body("Bob", "blue").to_string());
    for (request, secure) in [(public, true), (lan, false)] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 204);
        let whole = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
        let mut parts = whole.split("; ");
        let cookie = parts.next().unwrap();
        let mut expected = vec!["HttpOnly", "SameSite=Lax", "Path=/", "Max-Age=43200"];
        if secure {
            expected.push("Secure");
        }
        assert_eq!(parts.collect::<Vec<_>>(), expected);
        assert!(joined(&app, cookie).await);
        assert_eq!(cookie.len(), "aui_player=".len() + 43);
    }
    for stranger in [
        "",
        "aui_player=x",
        &format!("aui_player={}", "a".repeat(43)),
    ] {
        assert!(!joined(&app, stranger).await, "{stranger}");
    }
    let players = app.game().players;
    let names: Vec<&str> = players.iter().map(|p| p.player.name.as_str()).collect();
    assert_eq!(names, ["Ann", "Bob"]);
}

#[tokio::test]
async fn join_errors() {
    let app = app().await;
    app.player("Ann", "red").await;
    let right = app.join_body("Bob", "blue");
    let with = |field: &str, value: &str| {
        let mut body = right.clone();
        body[field] = json!(value);
        answer(app.post_public("/api/join", &body))
    };
    let wrong_code = if right["code"] == "AAAA" {
        "CCCC"
    } else {
        "AAAA"
    };
    for (field, value, status, code) in [
        ("code", wrong_code, 403, "err.bad_join_code"),
        ("code", "AAAAA", 403, "err.bad_join_code"),
        ("name", "ann", 409, "err.name_taken"),
        ("name", " ", 422, "err.name_invalid"),
        ("name", "ABCDEFGHIJK", 422, "err.name_invalid"),
        ("color", "gold", 400, "err.bad_request"),
    ] {
        assert_eq!(with(field, value).await, refusal(status, code), "{value}");
    }
    // Only whoever has the right code hears which colours are left.
    let (status, body) = with("color", "red").await;
    let left = json!({"detail": "err.color_taken", "free_colors": COLORS[1..]});
    assert_eq!((status, body), (409, left));
    let mut stranger = right.clone();
    (stranger["code"], stranger["color"]) = (json!(wrong_code), json!("red"));
    let refused = answer(app.post_public("/api/join", &stranger)).await;
    assert_eq!(refused, refusal(403, "err.bad_join_code"));
    // Nobody who was refused has a session, and the lower-case code works.
    assert_eq!(app.ctx.storage.list_players().len(), 1);
    let code = right["code"].as_str().unwrap().to_lowercase();
    assert_eq!(with("code", &code).await.0, 204);

    lobby_of_four(&app).await;
    app.ctx.game.apply(&app.ctx, Cmd::Start).unwrap();
    let late = app.post_public("/api/join", &app.join_body("P5", "black"));
    assert_eq!(answer(late).await, refusal(409, "err.game_running"));
}

/// A double tap, or the QR code scanned again.
#[tokio::test]
async fn join_again_changes_nothing() {
    let app = app().await;
    let ann = app.player("Ann", "red").await;
    let before = app.game();
    // More often than anybody may join.
    for _ in 0..31 {
        let again = app.post_public("/api/join", &app.join_body("Bob", "blue"));
        let response = again.header(COOKIE, &ann.cookie).send().await.unwrap();
        assert_eq!(response.status(), 204);
        assert!(!response.headers().contains_key(SET_COOKIE));
    }
    assert_eq!(app.game(), before);
    let page = app.player_page(&ann.cookie).await;
    assert_eq!(page.view["me"]["name"], "Ann");
    // Somebody else can still join from this address.
    app.player("Bob", "blue").await;
}

/// Two more players for the two of `join_errors`, and a badge for everybody.
async fn lobby_of_four(app: &TestApp) {
    app.player("P3", "pink").await;
    app.player("P4", "white").await;
    for (player, badge) in app.game().players.into_iter().zip(1..) {
        let (id, badge) = (player.player.id, Some(badge));
        let link = Cmd::LinkBadge { id, badge };
        app.ctx.game.apply(&app.ctx, link).unwrap();
    }
}

#[tokio::test]
async fn player_socket_needs_cookie() {
    let app = app().await;
    let gm = app.gm_session().await;
    let (_, device) = app.paired_device(ViewName::Security);
    let made_up = format!("aui_player={}", "a".repeat(43));
    for cookie in ["", &made_up, &gm, &device] {
        let public = app.ws_public("/ws?as=player", cookie).await;
        assert_eq!(status_of(public), 401, "{cookie}");
        assert_eq!(status_of(app.ws("player", cookie).await), 401, "{cookie}");
    }
    let player = app.player("Ann", "red").await;
    let view = &player.page.view;
    assert_eq!(view["kind"], "player");
    assert_eq!((&view["lang"], &view["volume"]), (&json!("en"), &json!(70)));
    assert_eq!(view["me"]["name"], "Ann");
    assert_eq!(view["phase"]["phase"], "lobby");
    // The LAN listener serves the same; a player has one socket.
    let ws = app.ws("player", &player.cookie).await.unwrap();
    let mut lan = Page::new(ws).await;
    assert_eq!(lan.view["me"]["id"], player.id.as_str());
    let mut page = player.page;
    assert_eq!(page.end().await, Some(4409));
    // The cookie gives nothing else.
    for (role, status) in [("gm", 101), ("device", 101)] {
        let ws = app.ws(role, &player.cookie).await;
        assert_eq!(status_of(ws), status);
    }
    let stranger = Page::new(app.ws("gm", &player.cookie).await.unwrap()).await;
    assert_eq!(stranger.view["kind"], "hello");
    let cams = app.ws_cams("player", &player.cookie).await;
    assert_eq!(status_of(cams), 401);
    lan.act(json!({"type": "leave"})).await;
    assert_eq!(lan.end().await, Some(4401));
}

#[tokio::test]
async fn relink_moves_the_session() {
    let app = app().await;
    let mut old = app.player("Ann", "red").await;
    let other = app.player("Bob", "blue").await;
    let code = old.page.view["me"]["short_code"].as_str().unwrap();
    assert_eq!(code.len(), 6);
    let relink = |code: &str| {
        let body = json!({ "short_code": code });
        app.post_public("/api/player/relink", &body)
    };
    // The page may send small letters.
    let response = relink(&code.to_lowercase()).send().await.unwrap();
    assert_eq!(response.status(), 204);
    let whole = response.headers()[SET_COOKIE].to_str().unwrap();
    assert!(whole.ends_with("; Max-Age=43200; Secure"), "{whole}");
    let new = common::player_cookie(&response);

    assert_eq!(old.page.end().await, Some(4401));
    assert!(!joined(&app, &old.cookie).await);
    let gone = app.ws_public("/ws?as=player", &old.cookie).await;
    assert_eq!(status_of(gone), 401);
    let page = app.player_page(&new).await;
    assert_eq!(page.view["me"], old.page.view["me"]);
    assert!(joined(&app, &other.cookie).await);
    // The GM can see it.
    let entry = app.game().log.pop().unwrap();
    assert_eq!(entry.code, "game.log.relinked");
    assert_eq!(entry.params["name"], "Ann");

    let taken = [&old.page.view, &other.page.view].map(|v| v["me"]["short_code"].clone());
    let free = ["AAAAAA", "CCCCCC", "DDDDDD"].map(|code| json!(code));
    let free = free.iter().find(|code| !taken.contains(code)).unwrap();
    for _ in 0..9 {
        let wrong = answer(relink(free.as_str().unwrap())).await;
        assert_eq!(wrong, refusal(403, "err.bad_short_code"));
    }
    // Ten a minute, also for a code that is right.
    let right = taken[1].as_str().unwrap();
    let refused = answer(relink(right)).await;
    assert_eq!(refused, refusal(429, "err.rate_limited"));
    let elsewhere = relink(right).header("CF-Connecting-IP", "192.0.2.9");
    assert_eq!(answer(elsewhere).await.0, 204);
    // That was the 11th; twenty a minute from all addresses together.
    for n in 10..19 {
        let guess = relink(free.as_str().unwrap());
        let guess = guess.header("CF-Connecting-IP", format!("192.0.2.{n}"));
        assert_eq!(answer(guess).await.0, 403);
    }
    let last = relink(right).header("CF-Connecting-IP", "192.0.2.19");
    assert_eq!(answer(last).await, refusal(429, "err.rate_limited"));
}

/// The GM asks for a ticket: the event, and the ticket in its address.
async fn move_ticket(app: &TestApp, gm: &mut Page, id: &str) -> (Value, String) {
    gm.act(json!({"type": "move_player", "player_id": id}))
        .await;
    let event = gm.event("move_ticket").await;
    let page = format!("{}/join?m=", app.ctx.config.public_url);
    let ticket = event["url"].as_str().unwrap().strip_prefix(&page);
    let ticket = ticket.unwrap().to_owned();
    (event, ticket)
}

fn relink(app: &TestApp, body: Value) -> RequestBuilder {
    app.post_public("/api/player/relink", &body)
}

#[tokio::test]
async fn ticket_moves_the_session_once() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let mut other_gm = gm_page(&app).await;
    let mut wall = screen(&app, ViewName::Spectator).await;
    let mut ann = app.player("Ann", "red").await;
    let mut bo = app.player("Bo", "blue").await;
    push_phone(&app, &ann, "a").await;
    let on = |v: &Value| v["me"]["push"] == true;
    ann.page.until("push on", on).await;

    let before = app.ctx.wall.ms();
    let (event, ticket) = move_ticket(&app, &mut gm, &ann.id).await;
    let after = app.ctx.wall.ms();
    assert_eq!(event["player_id"], ann.id.as_str());
    let made_at = event["expires_at"].as_u64().unwrap() - 300_000;
    assert!((before..=after).contains(&made_at), "{event}");
    assert_eq!(ticket.len(), 43);
    // Until it is used, nothing changes.
    assert!(joined(&app, &ann.cookie).await);

    for (body, status, code) in [
        (json!({}), 400, "err.bad_request"),
        (
            json!({"ticket": ticket, "short_code": "AAAAAA"}),
            400,
            "err.bad_request",
        ),
        (json!({"ticket": "a".repeat(43)}), 403, "err.bad_ticket"),
        (json!({"ticket": "a"}), 403, "err.bad_ticket"),
    ] {
        let refused = answer(relink(&app, body.clone())).await;
        assert_eq!(refused, refusal(status, code), "{body}");
    }
    let response = relink(&app, json!({ "ticket": ticket }));
    let response = response.send().await.unwrap();
    assert_eq!(response.status(), 204);
    let cookie = common::player_cookie(&response);
    assert_eq!(ann.page.end().await, Some(4401));
    assert!(!joined(&app, &ann.cookie).await);
    assert!(!is_subscribed(&app, &ann.id));
    let mut new = app.player_page(&cookie).await;
    let mut me = ann.page.view["me"].clone();
    me["push"] = json!(false);
    new.until("the same player", |v| v["me"] == me).await;
    let again = answer(relink(&app, json!({ "ticket": ticket }))).await;
    assert_eq!(again, refusal(403, "err.bad_ticket"));
    assert!(joined(&app, &cookie).await);

    // Everybody hears of a change after it, so whatever they would have got is there.
    let moved = |v: &Value| {
        let mut log = v["game"]["log"].as_array().unwrap().iter();
        log.any(|entry| entry["code"] == "game.log.moved" && entry["params"]["name"] == "Ann")
    };
    gm.until("the log", moved).await;
    other_gm.until("the log", moved).await;
    let profile = json!({"type": "set_profile", "name": "Cy", "color": "blue"});
    bo.page.act(profile).await;
    bo.page
        .until("the new name", |v| v["me"]["name"] == "Cy")
        .await;
    let names = |v: &Value| v["body"]["game"]["overlay"]["players"][1]["name"] == "Cy";
    wall.until("the new name", names).await;
    let has_ticket = |m: &&Value| m.to_string().contains(&ticket);
    for page in [&other_gm, &wall, &ann.page, &bo.page, &new] {
        assert_eq!(page.seen.iter().find(has_ticket), None);
    }
    // Once, and in no view.
    let mut told = gm.seen.iter().filter(has_ticket);
    assert_eq!(told.next().unwrap()["e"], event);
    assert_eq!(told.next(), None);
    let saved: Value = app.ctx.storage.get_json("game").unwrap();
    assert!(!saved.to_string().contains(&ticket));
}

#[tokio::test]
async fn ticket_needs_no_free_try() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let ann = app.player("Ann", "red").await;
    let bad = || json!({"ticket": "a".repeat(43)});
    // They do not count...
    for _ in 0..25 {
        let refused = answer(relink(&app, bad())).await;
        assert_eq!(refused, refusal(403, "err.bad_ticket"));
    }
    let own = &ann.page.view["me"]["short_code"];
    let wrong = ["AAAAAA", "CCCCCC"].into_iter().find(|code| own != code);
    let guess = |n: u8| {
        let guess = relink(&app, json!({ "short_code": wrong }));
        answer(guess.header("CF-Connecting-IP", format!("192.0.2.{n}")))
    };
    for n in 0..20 {
        assert_eq!(guess(n).await, refusal(403, "err.bad_short_code"));
    }
    assert_eq!(guess(20).await, refusal(429, "err.rate_limited"));
    // ...and nothing holds them up. A new ticket ends the one before.
    let (_, first) = move_ticket(&app, &mut gm, &ann.id).await;
    let (_, second) = move_ticket(&app, &mut gm, &ann.id).await;
    let old = answer(relink(&app, json!({ "ticket": first }))).await;
    assert_eq!(old, refusal(403, "err.bad_ticket"));
    let moved = answer(relink(&app, json!({ "ticket": second }))).await;
    assert_eq!(moved.0, 204);
    assert!(!joined(&app, &ann.cookie).await);
}

#[tokio::test]
async fn ticket_ends_with_the_session() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let mut players = lobby(&app, 6).await;
    let nobody = json!({"type": "move_player", "player_id": "nobody"});
    assert_eq!(gm.refused(nobody).await, "err.unknown_player");

    let mut left = players.pop().unwrap();
    let (_, ticket) = move_ticket(&app, &mut gm, &left.id).await;
    left.page.act(json!({"type": "leave"})).await;
    assert_eq!(left.page.end().await, Some(4401));
    let refused = answer(relink(&app, json!({ "ticket": ticket }))).await;
    assert_eq!(refused, refusal(403, "err.bad_ticket"));

    // In a game the kicked player stays in the list.
    app.ctx.game.apply(&app.ctx, Cmd::Start).unwrap();
    let mut kicked = players.pop().unwrap();
    let (_, ticket) = move_ticket(&app, &mut gm, &kicked.id).await;
    let kick = json!({"type": "kick_player", "player_id": kicked.id});
    gm.act(kick).await;
    assert_eq!(kicked.page.end().await, Some(4401));
    let refused = answer(relink(&app, json!({ "ticket": ticket }))).await;
    assert_eq!(refused, refusal(403, "err.bad_ticket"));
    let again = json!({"type": "move_player", "player_id": kicked.id});
    assert_eq!(gm.refused(again).await, "err.bad_target");
}

/// Every guest on the home network has the same public address.
#[tokio::test]
async fn shared_ip_party() {
    let app = app().await;
    let join = |name: &str, color: &str| {
        let request = app.post_public("/api/join", &app.join_body(name, color));
        request.header("CF-Connecting-IP", "192.0.2.7")
    };
    let mut cookies = Vec::new();
    for (index, color) in COLORS.into_iter().enumerate() {
        let response = join(&format!("P{index}"), color).send().await.unwrap();
        assert_eq!(response.status(), 204);
        cookies.push(common::player_cookie(&response));
    }
    // All at once, as when everybody's phone wakes up.
    let mut pages = join_all(cookies.iter().map(|cookie| app.player_page(cookie))).await;
    let mut gm = gm_page(&app).await;
    gm.until("everybody online", |v| {
        let players = v["game"]["players"].as_array().unwrap();
        players.len() == 15 && players.iter().all(|p| p["connected"] == true)
    })
    .await;
    let mut left = pages.pop().unwrap();
    left.ws.close(None).await.unwrap();
    gm.until("somebody offline", |v| {
        v["game"]["players"][14]["connected"] == false
    })
    .await;
    // They leave the places of this address to others.
    for _ in 0..7 {
        pages.push(screen(&app, ViewName::Spectator).await);
    }

    for _ in 0..15 {
        let full = answer(join("Late", "red")).await;
        assert_eq!(full, refusal(409, "err.lobby_full"));
    }
    assert_eq!(
        answer(join("Late", "red")).await,
        refusal(429, "err.rate_limited")
    );
    let elsewhere = app.post_public("/api/join", &app.join_body("Late", "red"));
    let full = answer(elsewhere.header("CF-Connecting-IP", "192.0.2.8")).await;
    assert_eq!(full, refusal(409, "err.lobby_full"));
}

#[tokio::test]
async fn scan_rate_limit() {
    let app = app().await;
    let mut ann = app.player("Ann", "red").await;
    let mut bob = app.player("Bob", "blue").await;
    let scan = json!({"type": "scan", "token": "x"});
    for _ in 0..2 {
        assert_eq!(ann.page.scan("x").await["outcome"], "nothing");
    }
    assert_eq!(ann.page.refused(scan.clone()).await, "err.rate_limited");
    // A new socket does not help, and it is one player's limit.
    let mut again = app.player_page(&ann.cookie).await;
    assert_eq!(again.refused(scan).await, "err.rate_limited");
    assert_eq!(bob.page.scan("x").await["outcome"], "nothing");
    sleep(ms(1000)).await;
    assert_eq!(again.scan("x").await["outcome"], "nothing");
}

#[tokio::test]
async fn kick_ends_session() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let mut ann = app.player("Ann", "red").await;
    let mut bob = app.player("Bob", "blue").await;
    let kick = json!({"type": "kick_player", "player_id": ann.id});
    gm.act(kick.clone()).await;
    assert_eq!(ann.page.end().await, Some(4401));
    assert!(!joined(&app, &ann.cookie).await);
    let gone = app.ws_public("/ws?as=player", &ann.cookie).await;
    assert_eq!(status_of(gone), 401);
    let short_code = ann.page.view["me"]["short_code"].clone();
    let relink = app.post_public("/api/player/relink", &json!({ "short_code": short_code }));
    assert_eq!(answer(relink).await, refusal(403, "err.bad_short_code"));
    assert_eq!(gm.refused(kick).await, "err.unknown_player");

    let alone = |v: &Value| v["phase"]["players"].as_array().unwrap().len() == 1;
    bob.page.until("alone", alone).await;
    let profile = json!({"type": "set_profile", "name": "Ann", "color": "red"});
    bob.page.act(profile).await;
    let renamed = |v: &Value| v["me"]["name"] == "Ann" && v["me"]["color"] == "red";
    bob.page.until("renamed", renamed).await;
    bob.page.act(json!({"type": "leave"})).await;
    assert_eq!(bob.page.end().await, Some(4401));
    assert!(!joined(&app, &bob.cookie).await);
    gm.until("nobody", |v| v["game"]["players"] == json!([]))
        .await;
}

// ---------------------------------------------------------------- a round

#[tokio::test]
async fn round_over_sockets() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let mut wall = screen(&app, ViewName::Spectator).await;
    assert_eq!(wall.view["body"]["game"]["overlay"]["kind"], "lobby");
    let mut players = lobby(&app, 5).await;
    let taken = players[0].page.scan(&app.badge_token(2)).await;
    assert_eq!(taken["outcome"], "badge_taken");
    assert_eq!(taken["number"], 2);
    assert_eq!(taken["player"]["id"], players[1].id.as_str());
    start(&mut gm, quick()).await;
    let (mut saboteur, mut crew) = by_role(&gm, players);
    for page in crew.iter_mut().map(|p| &mut p.page).chain([&mut wall]) {
        assert_eq!(page.event("sound").await["name"], "reveal");
    }
    let playing = |v: &Value| v["phase"]["phase"] == "playing";
    saboteur.page.until("the round", playing).await;
    assert_eq!(saboteur.page.view["me"]["role"], "saboteur");

    let (id, mut victim) = (crew[0].id.clone(), crew.remove(0));
    kill(&app, &mut saboteur, &id).await;
    let dead = |v: &Value| v["me"]["alive"] == false;
    victim.page.until("dead", dead).await;
    assert_eq!(victim.page.event("killed").await, json!({"type": "killed"}));
    let death = json!({"cause": "killed", "seen": false});
    assert_eq!(victim.page.view["me"]["death"], death);
    victim.page.act(json!({"type": "ack_death"})).await;
    let seen = |v: &Value| v["me"]["death"]["seen"] == true;
    victim.page.until("seen", seen).await;

    let report = crew[0].page.scan(&token_of(&app, &id)).await;
    assert_eq!(report["outcome"], "report");
    let meeting = |v: &Value| v["phase"]["phase"] == "meeting";
    let everybody = |saboteur: Player, victim: Player, crew: Vec<Player>| {
        let mut all = vec![saboteur, victim];
        all.extend(crew);
        all
    };
    // From here on: the saboteur, the victim, the three others.
    let mut all = everybody(saboteur, victim, crew);
    for player in &mut all {
        player.page.until("a meeting", meeting).await;
        assert_eq!(player.page.view["phase"]["reason"], "body");
        assert_eq!(player.page.view["phase"]["body"]["id"], id.as_str());
    }
    wall.until("a meeting", |v| v["body"]["game"]["phase"] == "meeting")
        .await;

    advance(&mut gm, "gather").await;
    let voting = |v: &Value| v["phase"]["stage"] == "voting";
    let target = all[0].id.clone();
    for (index, player) in all.iter_mut().enumerate() {
        player.page.until("voting", voting).await;
        // The saboteur votes for skip.
        let target = (index > 0).then_some(target.as_str());
        let vote = json!({"type": "vote", "target": target});
        if index == 1 {
            assert_eq!(player.page.refused(vote).await, "err.not_alive");
        } else {
            player.page.act(vote).await;
            let voted = |v: &Value| !v["phase"]["my_vote"].is_null();
            player.page.until("a vote", voted).await;
        }
    }
    for stage in ["results", "vote_out"] {
        advance(&mut gm, stage).await;
    }
    for (index, player) in all.iter_mut().enumerate() {
        let ended = |v: &Value| v["phase"]["phase"] == "ended";
        player.page.until("the end", ended).await;
        let phase = &player.page.view["phase"];
        assert_eq!(phase["winner"], "crew");
        assert_eq!(phase["won"], index > 0);
        assert_eq!(phase["roles"].as_array().unwrap().len(), 5);
    }
    let ended = |v: &Value| v["body"]["game"]["overlay"]["kind"] == "ended";
    wall.until("the end", ended).await;

    // What nobody but the saboteur and the GM may learn before the end.
    let crew = all[1..].iter().map(|player| &player.page).chain([&wall]);
    for page in crew {
        let is_end = |m: &&Value| {
            let phase = &m["v"]["phase"]["phase"];
            *phase == "ended" || m["v"]["body"]["game"]["phase"] == "ended"
        };
        let before: Vec<_> = page.seen.iter().take_while(|m| !is_end(m)).collect();
        // How many views that are depends on how fast the server was, but the meeting is in it.
        let in_meeting = |m: &&Value| {
            let phase = &m["v"]["phase"]["phase"];
            *phase == "meeting" || m["v"]["body"]["game"]["phase"] == "meeting"
        };
        assert!(before.iter().any(in_meeting));
        let told = before.into_iter().find(|message| tells_a_secret(message));
        assert_eq!(told, None);
        for message in &page.seen {
            assert!(!is_kill(message), "{message}");
            assert!(message["v"]["phase"]["saboteur"].is_null(), "{message}");
            assert!(!names_teammates(message), "{message}");
        }
    }
    // The checks would find it.
    let of_saboteur = &all[0].page.seen;
    assert!(of_saboteur.iter().any(tells_a_secret));
    assert_eq!(of_saboteur.iter().filter(|m| is_kill(m)).count(), 1);
    let has_part = |m: &Value| m["v"]["phase"]["saboteur"].is_object();
    assert!(of_saboteur.iter().any(has_part));
    // Only the victim is told of the death, once.
    let pages = all.iter().map(|player| &player.page).chain([&wall, &gm]);
    let deaths = pages.map(|page| {
        let mut events = page.seen.iter().map(|m| &m["e"]["type"]);
        (events.any(|name| name == "killed")) as u8
    });
    assert_eq!(deaths.collect::<Vec<_>>(), [0, 1, 0, 0, 0, 0, 0]);
}

#[tokio::test]
async fn timer_lands_kill_without_clients() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let players = lobby(&app, 5).await;
    let mut settings = quick();
    // Long enough to be seen, as in `stations`.
    settings["kill_delay_min_s"] = json!(5);
    settings["kill_delay_max_s"] = json!(5);
    start(&mut gm, settings).await;
    let (mut saboteur, mut crew) = by_role(&gm, players);
    let victim = &mut crew[0];
    kill(&app, &mut saboteur, &victim.id).await;
    let dying_at = |v: &Value| {
        let mut players = v["game"]["players"].as_array().unwrap().iter();
        players.find_map(|p| p["dying_at"].as_u64())
    };
    gm.until("a pending kill", |v| dying_at(v).is_some()).await;
    let due = dying_at(&gm.view).unwrap();
    // From here on nobody sends anything.
    let dead = |v: &Value| v["me"]["alive"] == false;
    victim.page.until("dead", dead).await;
    // When the server sent that view.
    let mut states = victim.page.seen.iter().rev();
    let died = states.find_map(|m| m["now"].as_u64()).unwrap();
    assert!((due..due + 2000).contains(&died), "{due} {died}");
    victim.page.event("killed").await;
}

#[tokio::test]
async fn kick_during_a_round() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let players = lobby(&app, 5).await;
    start(&mut gm, quick()).await;
    let (_saboteur, mut crew) = by_role(&gm, players);
    let mut kicked = crew.pop().unwrap();
    gm.act(json!({"type": "kick_player", "player_id": kicked.id}))
        .await;
    assert_eq!(kicked.page.end().await, Some(4401));
    assert!(!joined(&app, &kicked.cookie).await);
    let again = app.ws_public("/ws?as=player", &kicked.cookie).await;
    assert_eq!(status_of(again), 401);
    // The round goes on, and the others stay.
    let cause = |v: &Value| {
        let mut players = v["game"]["players"].as_array().unwrap().iter();
        let row = players.find(|p| p["player"]["id"] == kicked.id.as_str());
        row.unwrap()["cause"].clone()
    };
    gm.until("the kick", |v| cause(v) == "kicked").await;
    assert_eq!(gm.view["game"]["phase"], "playing");
    assert_eq!(crew[0].page.scan("x").await["outcome"], "nothing");
}

#[tokio::test]
async fn restart_restores_game() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let players = lobby(&app, 4).await;
    start(&mut gm, json!({})).await;
    gm.act(json!({"type": "gm_call_meeting"})).await;
    let stage = |v: &Value| v["game"]["meeting"]["stage"].clone();
    gm.until("a meeting", |v| stage(v) == "gather").await;
    advance(&mut gm, "gather").await;
    gm.until("the discussion", |v| stage(v) == "discussion")
        .await;
    let before = app.game();
    let cookies: Vec<String> = players.iter().map(|p| p.cookie.clone()).collect();
    let mut pages: Vec<Page> = players.into_iter().map(|player| player.page).collect();
    let (app, ends) = tokio::join!(
        app.restart(),
        join_all(pages.iter_mut().map(|page| page.end()))
    );
    assert_eq!(ends, [Some(1012); 4]);

    assert_eq!(app.game(), before);
    assert_eq!(before.phase, GamePhaseName::Meeting);
    let discussion = before.meeting.unwrap();
    assert_eq!(discussion.stage, MeetingStage::Discussion);
    for (cookie, old) in cookies.iter().zip(&pages) {
        let page = app.player_page(cookie).await;
        assert_eq!(page.view["me"], old.view["me"]);
        assert_eq!(page.view["phase"]["stage"], "discussion");
        assert_eq!(page.view["phase"]["ends_at"], discussion.ends_at);
    }
}

// ---------------------------------------------------------------- screens and stations

#[tokio::test]
async fn stations() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let mut comms = screen(&app, ViewName::Comms).await;
    let mut button = screen(&app, ViewName::Emergency).await;
    let mut wall = screen(&app, ViewName::Spectator).await;
    let players = lobby(&app, 4).await;
    let state = |v: &Value| v["body"]["state"].clone();
    assert_eq!(state(&button.view), "idle");
    let fixed = json!({"type": "comms_fixed"});
    let call = json!({"type": "call_meeting", "player_id": players[0].id});
    assert_eq!(comms.refused(fixed.clone()).await, "err.no_sabotage");
    assert_eq!(button.refused(call.clone()).await, "err.not_playing");
    let mut settings = quick();
    // Longer than any save may hold up the server: a page never sees a state that ends before its
    // view is sent.
    settings["emergency_cooldown_s"] = json!(5);
    start(&mut gm, settings).await;

    // The end of the cooldown changes the view, and nobody sends anything.
    button.until("a cooldown", |v| state(v) == "cooldown").await;
    button.until("the button", |v| state(v) == "ready").await;
    gm.act(json!({"type": "gm_sabotage_comms"})).await;
    comms
        .until("a sabotage", |v| v["body"]["sabotaged"] == true)
        .await;
    assert_eq!(comms.event("sound").await["name"], "reveal");
    assert_eq!(comms.event("sound").await["name"], "alert");
    button.until("a lock", |v| state(v) == "locked").await;
    assert_eq!(button.refused(call.clone()).await, "err.comms_down");
    assert_eq!(button.refused(fixed.clone()).await, "err.forbidden");
    assert_eq!(comms.refused(call.clone()).await, "err.forbidden");
    comms.act(fixed.clone()).await;
    comms
        .until("the repair", |v| v["body"]["sabotaged"] == false)
        .await;

    for action in [&call, &fixed] {
        assert_eq!(wall.refused(action.clone()).await, "err.forbidden");
    }
    button.act(call).await;
    button.until("a meeting", |v| state(v) == "meeting").await;
    gm.until("a meeting", |v| {
        let meeting = &v["game"]["meeting"];
        meeting["reason"] == "button" && meeting["caller"]["id"] == players[0].id.as_str()
    })
    .await;
}

#[tokio::test]
async fn monitor_follows_game() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let mut wall = screen(&app, ViewName::Spectator).await;
    let mut station = screen(&app, ViewName::Security).await;
    lobby(&app, 4).await;
    start(&mut gm, quick()).await;
    station.act(json!({"type": "use_open"})).await;
    let mode = |v: &Value| v["body"]["monitor"]["mode"].clone();
    let watched = |v: &Value| v["body"]["watching"] == true;
    let normal = |v: &Value| mode(v) == "cams" && watched(v);
    for page in [&mut wall, &mut station] {
        page.until("watching", normal).await;
    }
    for (action, expected) in [
        ("gm_sabotage_comms", "comms_down"),
        ("gm_call_meeting", "meeting"),
    ] {
        gm.act(json!({ "type": action })).await;
        for page in [&mut wall, &mut station] {
            page.until(expected, |v| mode(v) == expected).await;
            assert_eq!(page.view["body"]["watching"], false);
            let ends_at = &page.view["body"]["monitor"]["ends_at"];
            assert_eq!(ends_at.is_u64(), expected == "meeting");
        }
        assert_eq!(station.view["body"]["using"], true);
        assert!(!app.ctx.hub.watching());
        gm.until("nobody watching", |v| v["watching"] == false)
            .await;
    }
    // Back in the round the station still uses the cameras.
    gm.act(json!({"type": "clear_comms"})).await;
    for stage in ["gather", "voting", "results", "vote_out"] {
        advance(&mut gm, stage).await;
    }
    for page in [&mut wall, &mut station] {
        page.until("watching again", normal).await;
        for message in &page.seen {
            let v = &message["v"];
            assert!(!watched(v) || mode(v) == "cams", "{message}");
        }
    }
}

// ---------------------------------------------------------------- web push

fn subscribe(app: &TestApp, player: &Player, sub: &Value) -> RequestBuilder {
    let request = app.post_public("/api/push/subscribe", sub);
    request.header(COOKIE, &player.cookie)
}

/// A new phone for the player, which has allowed push messages.
async fn push_phone(app: &TestApp, player: &Player, name: &str) -> PushPhone {
    let phone = PushPhone::new(name);
    let answer = answer(subscribe(app, player, &phone.sub())).await;
    assert_eq!(answer, (204, Value::Null));
    phone
}

fn is_subscribed(app: &TestApp, id: &str) -> bool {
    app.ctx.storage.push_sub(id).is_some()
}

#[tokio::test]
async fn push_key_needs_cookie() {
    let app = app().await;
    let ann = app.player("Ann", "red").await;
    let key = |address, cookie: &str| {
        let url = format!("http://{address}/api/push/key");
        answer(app.client.get(url).header(COOKIE, cookie))
    };
    for address in [app.lan, app.public] {
        let refused = key(address, "").await;
        assert_eq!(refused, refusal(401, "err.forbidden"));
        let (status, body) = key(address, &ann.cookie).await;
        assert_eq!(status, 200);
        assert_eq!(body, json!({"key": app.ctx.push.public_key().unwrap()}));
    }
    let sub = PushPhone::new("a").sub();
    let refused = answer(app.post_public("/api/push/subscribe", &sub)).await;
    assert_eq!(refused, refusal(401, "err.forbidden"));
}

#[tokio::test]
async fn push_is_off_without_a_contact() {
    let app = app().await;
    let ann = app.player("Ann", "red").await;
    push_phone(&app, &ann, "a").await;
    let app = app
        .restart_with(|config| config.vapid_subject.clear())
        .await;
    let url = format!("http://{}/api/push/key", app.public);
    let key = answer(app.client.get(&url).header(COOKIE, &ann.cookie)).await;
    assert_eq!(key, refusal(404, "err.bad_request"));
    let sub = PushPhone::new("b").sub();
    // Whether push is on is nobody else's business.
    let subscribing = app.post_public("/api/push/subscribe", &sub);
    for stranger in [app.client.get(&url), subscribing] {
        assert_eq!(answer(stranger).await, refusal(401, "err.forbidden"));
    }
    let refused = answer(subscribe(&app, &ann, &sub)).await;
    assert_eq!(refused, refusal(404, "err.bad_request"));
    app.ctx.push.send(&ann.id, PushKind::Killed, Lang::En);
    app.push.take(0).await;
}

#[tokio::test]
async fn subscribe_replaces() {
    let app = app().await;
    let mut ann = app.player("Ann", "red").await;
    let bob = app.player("Bob", "blue").await;
    assert_eq!(ann.page.view["me"]["push"], false);
    push_phone(&app, &ann, "old").await;
    let on = |v: &Value| v["me"]["push"] == true;
    ann.page.until("push on", on).await;
    let new = push_phone(&app, &ann, "new").await;
    app.ctx.push.send(&ann.id, PushKind::Meeting, Lang::Hu);
    // Nobody has allowed it on this one.
    app.ctx.push.send(&bob.id, PushKind::Meeting, Lang::Hu);
    let got = app.push.take(1).await;
    assert_eq!(new.open(&got[0]), json!({"t": "meeting", "lang": "hu"}));
    assert!(!app.game().players[1].push);
}

#[tokio::test]
async fn subscribe_bad_endpoint() {
    let app = app().await;
    let ann = app.player("Ann", "red").await;
    let with = |field: &str, value: &str| {
        let mut sub = PushPhone::new("a").sub();
        sub[field] = json!(value);
        answer(subscribe(&app, &ann, &sub))
    };
    let bad = refusal(422, "err.bad_push_endpoint");
    assert_eq!(with("endpoint", "https://evil.example/x").await, bad);
    // Keys that no message can be made with.
    assert_eq!(with("p256dh", "AAAA").await, bad);
    assert_eq!(with("auth", "AAAA").await, bad);
    // These do not count, so there is room for two more.
    for _ in 0..6 {
        assert_eq!(with("auth", "").await, bad);
    }
    let unknown = with("extra", "x").await;
    assert_eq!(unknown, refusal(400, "err.bad_request"));
    assert!(!is_subscribed(&app, &ann.id));
    assert!(!app.game().players[0].push);

    for _ in 0..2 {
        push_phone(&app, &ann, "a").await;
    }
    // Five a minute, and it is one player's limit.
    let sixth = answer(subscribe(&app, &ann, &PushPhone::new("a").sub())).await;
    assert_eq!(sixth, refusal(429, "err.rate_limited"));
    let bob = app.player("Bob", "blue").await;
    push_phone(&app, &bob, "b").await;
}

/// A round of five whose reveal and cooldowns are over, because the server was off meanwhile.
async fn round_without_waiting() -> (TestApp, Player, Vec<Player>) {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let players = lobby(&app, 5).await;
    let cookies: Vec<String> = players.into_iter().map(|player| player.cookie).collect();
    let mut settings = quick();
    settings["type"] = json!("set_game_settings");
    gm.act(settings).await;
    gm.act(json!({"type": "start_game"})).await;
    gm.until("the reveal", |v| v["game"]["phase"] == "reveal")
        .await;
    drop(gm);
    let app = app.restart_with(|config| {
        let storage = Storage::open(&config.data_dir.join(DATABASE)).unwrap();
        let mut game: Value = storage.get_json("game").unwrap();
        // The end of the reveal, long ago; the cooldowns count from it.
        game["ends_at"] = json!(1);
        storage.set_json("game", &game);
    });
    let app = app.await;
    let gm = gm_page(&app).await;
    let players = join_all(cookies.into_iter().map(|cookie| app.player_again(cookie))).await;
    let (saboteur, crew) = by_role(&gm, players);
    (app, saboteur, crew)
}

/// Push messages for all, a kill, a report and the meeting. Returns the phones with the victim's
/// first, and how long the answers to the two scans took.
async fn round_with_push(
    app: &TestApp,
    mut saboteur: Player,
    mut crew: Vec<Player>,
) -> (Vec<PushPhone>, [Duration; 2]) {
    let mut phones = Vec::new();
    for player in crew.iter().chain([&saboteur]) {
        phones.push(push_phone(app, player, &player.id).await);
    }
    let killing = kill(app, &mut saboteur, &crew[0].id).await;
    crew[0].page.event("killed").await;
    let token = token_of(app, &crew[0].id);
    let start = Instant::now();
    let report = crew[1].page.scan(&token).await;
    let reporting = start.elapsed();
    assert_eq!(report["outcome"], "report");
    (phones, [killing, reporting])
}

#[tokio::test]
async fn payload_shape() {
    let (app, saboteur, crew) = round_without_waiting().await;
    let (phones, _) = round_with_push(&app, saboteur, crew).await;
    let got = app.push.take(6).await;
    let to = |phone: &PushPhone| {
        let mut messages: Vec<Value> = Vec::new();
        for message in &got {
            if *message.uri() == *phone.endpoint {
                messages.push(phone.open(message));
            }
        }
        messages
    };
    let killed = json!({"t": "killed", "lang": "en"});
    let meeting = json!({"t": "meeting", "lang": "en"});
    let of_victim = to(&phones[0]);
    assert_eq!(of_victim.len(), 2);
    assert!(of_victim.contains(&killed) && of_victim.contains(&meeting));
    for phone in &phones[1..] {
        assert_eq!(to(phone), std::slice::from_ref(&meeting));
    }

    let key = app.ctx.push.public_key().unwrap();
    for message in &got {
        let header = |name: &str| message.headers()[name].to_str().unwrap();
        assert_eq!((header("ttl"), header("urgency")), ("30", "high"));
        assert_eq!(header("content-encoding"), "aes128gcm");
        let signature = header("authorization").strip_prefix("vapid t=").unwrap();
        let (token, signed_by) = signature.split_once(", k=").unwrap();
        assert_eq!(signed_by, key);
        let claims = token.split('.').nth(1).unwrap();
        let claims = BASE64_URL_SAFE_NO_PAD.decode(claims).unwrap();
        let claims: Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(claims["aud"], "https://fcm.googleapis.com");
        assert_eq!(claims["sub"], "mailto:admin@example.org");
    }
}

#[tokio::test]
async fn hanging_sender_does_not_delay_the_game() {
    let (app, saboteur, crew) = round_without_waiting().await;
    *app.push.answer.lock().unwrap() = None;
    // The other language than in `payload_shape`.
    app.ctx.storage.update_settings(&SetSettings {
        lang: Some(Lang::Hu),
        volume: None,
        cams_enabled: None,
        torch_blink: None,
    });
    let (phones, took) = round_with_push(&app, saboteur, crew).await;
    // A game that waited for the sender would need the 10 s after which a message is given up. The
    // answer does come after a save, which takes its time on a busy disk.
    for took in took {
        assert!(took < Duration::from_secs(2), "{took:?}");
    }
    for message in app.push.take(6).await {
        let mut phones = phones.iter();
        let phone = phones.find(|phone| *message.uri() == *phone.endpoint);
        assert_eq!(phone.unwrap().open(&message)["lang"], "hu");
    }
    // 32 may be on their way at once; the others are dropped.
    let id = &app.game().players[0].player.id;
    for _ in 0..30 {
        app.ctx.push.send(id, PushKind::Killed, Lang::En);
    }
    app.push.take(26).await;
}

#[tokio::test]
async fn gone_deletes_subscription() {
    let app = app().await;
    let ann = app.player("Ann", "red").await;
    push_phone(&app, &ann, "a").await;
    let send = async |status| {
        *app.push.answer.lock().unwrap() = Some(status);
        app.ctx.push.send(&ann.id, PushKind::Killed, Lang::En);
        app.push.take(1).await;
    };
    // Trouble of another kind passes.
    for status in [StatusCode::FORBIDDEN, StatusCode::SERVICE_UNAVAILABLE] {
        send(status).await;
        assert!(is_subscribed(&app, &ann.id), "{status}");
    }
    for status in [StatusCode::NOT_FOUND, StatusCode::GONE] {
        send(status).await;
        assert!(!is_subscribed(&app, &ann.id), "{status}");
        push_phone(&app, &ann, "a").await;
    }
}

/// One that was saved when more was allowed, or by hand.
#[tokio::test]
async fn saved_endpoint_is_checked_again() {
    let app = app().await;
    let ann = app.player("Ann", "red").await;
    let mut phone = push_phone(&app, &ann, "a").await;
    let token = ann.cookie.strip_prefix("aui_player=").unwrap();
    let mut save = |endpoint: &str| {
        phone.endpoint = endpoint.into();
        let sub: PushSub = serde_json::from_value(phone.sub()).unwrap();
        let storage = &app.ctx.storage;
        assert!(storage.save_push_sub(&ann.id, &hash_token(token), &sub));
        app.ctx.push.send(&ann.id, PushKind::Killed, Lang::En);
    };
    save("https://evil.example/x");
    save("http://fcm.googleapis.com/x");
    // Only the one that is allowed gets through.
    save("https://fcm.googleapis.com/x");
    let got = app.push.take(1).await;
    assert_eq!(got[0].uri(), "https://fcm.googleapis.com/x");
}

/// The old phone must not get what is meant for the new one, nor anybody who has left.
#[tokio::test]
async fn push_ends_with_the_session() {
    let app = app().await;
    let ann = app.player("Ann", "red").await;
    let bob = app.player("Bob", "blue").await;
    push_phone(&app, &ann, "a").await;
    push_phone(&app, &bob, "b").await;
    let short_code = &ann.page.view["me"]["short_code"];
    let relink = app.post_public("/api/player/relink", &json!({ "short_code": short_code }));
    let response = relink.send().await.unwrap();
    let cookie = common::player_cookie(&response);
    assert!(!is_subscribed(&app, &ann.id));
    let page = app.player_page(&cookie).await;
    assert_eq!(page.view["me"]["push"], false);
    // The old cookie cannot turn it on again.
    let again = answer(subscribe(&app, &ann, &PushPhone::new("a").sub())).await;
    assert_eq!(again, refusal(401, "err.forbidden"));

    // Neither does whoever had this phone before get anything on it.
    assert!(is_subscribed(&app, &bob.id));
    let cy = app.player("Cy", "green").await;
    push_phone(&app, &cy, "c").await;
    let short_code = &bob.page.view["me"]["short_code"];
    let relink = app.post_public("/api/player/relink", &json!({ "short_code": short_code }));
    let response = relink.header(COOKIE, &cy.cookie).send().await.unwrap();
    assert_eq!(response.status(), 204);
    assert!(!is_subscribed(&app, &cy.id));
    assert!(app.game().players.iter().all(|player| !player.push));
    // A refused one changes nothing.
    let mut bob = app.player_again(common::player_cookie(&response)).await;
    push_phone(&app, &bob, "b").await;
    let relink = app.post_public("/api/player/relink", &json!({"ticket": "a".repeat(43)}));
    let refused = answer(relink.header(COOKIE, &bob.cookie)).await;
    assert_eq!(refused, refusal(403, "err.bad_ticket"));

    assert!(is_subscribed(&app, &bob.id));
    bob.page.act(json!({"type": "leave"})).await;
    assert_eq!(bob.page.end().await, Some(4401));
    assert!(!is_subscribed(&app, &bob.id));
}

// ---------------------------------------------------------------- rights

#[tokio::test]
async fn everybody_has_their_own_actions() {
    let app = app().await;
    let mut gm = gm_page(&app).await;
    let mut ann = app.player("Ann", "red").await;
    let id = &ann.id;
    let of_players = [
        json!({"type": "set_profile", "name": "Bob", "color": "blue"}),
        json!({"type": "leave"}),
        json!({"type": "scan", "token": "x"}),
        json!({"type": "vote", "target": null}),
        json!({"type": "sabotage_comms"}),
        json!({"type": "ack_death"}),
    ];
    let of_stations = [
        json!({"type": "comms_fixed"}),
        json!({"type": "call_meeting", "player_id": id}),
        json!({"type": "use_open"}),
    ];
    let of_gm = [
        json!({"type": "start_game"}),
        json!({"type": "end_game", "winner": "crew"}),
        json!({"type": "new_lobby"}),
        json!({"type": "rotate_join_code"}),
        json!({"type": "gm_call_meeting"}),
        json!({"type": "meeting_advance", "stage": "voting"}),
        json!({"type": "gm_sabotage_comms"}),
        json!({"type": "clear_comms"}),
        json!({"type": "undo_kill", "player_id": id}),
        json!({"type": "kick_player", "player_id": id}),
        json!({"type": "link_badge", "player_id": id, "badge": 1}),
        json!({"type": "set_game_settings", "gather_s": 1}),
        json!({"type": "logout_sessions"}),
        json!({"type": "move_player", "player_id": id}),
    ];
    let before = app.game();
    let page = &mut ann.page;
    for action in of_stations.iter().chain(&of_gm) {
        assert_eq!(page.refused(action.clone()).await, "err.forbidden");
    }
    for action in of_stations.iter().chain(&of_players) {
        assert_eq!(gm.refused(action.clone()).await, "err.forbidden");
    }
    for view in [ViewName::Comms, ViewName::Emergency, ViewName::Spectator] {
        let mut page = screen(&app, view).await;
        for action in of_players.iter().chain(&of_gm[..9]) {
            assert_eq!(page.refused(action.clone()).await, "err.forbidden");
        }
    }
    assert_eq!(app.game(), before);
    // The GM's reach the game.
    for (action, code) in of_gm.iter().zip(["err.too_few_players", "err.not_playing"]) {
        assert_eq!(gm.refused(action.clone()).await, code);
    }
    gm.act(of_gm[10].clone()).await;
    gm.act(of_gm[11].clone()).await;
    gm.act(of_gm[3].clone()).await;
    gm.until("the changes", |v| {
        let game = &v["game"];
        game["players"][0]["badge"] == 1
            && game["settings"]["gather_s"] == 1
            && game["join_code"] != before.join_code
    })
    .await;
}

#[tokio::test]
async fn public_listener_still_closed() {
    let app = app().await;
    let gm = app.gm_session().await;
    let (_, device) = app.paired_device(ViewName::Spectator);
    let player = app.player("Ann", "red").await;
    let all = format!("{gm}; {device}; {}", player.cookie);
    let public = format!("http://{}", app.public);
    for path in [
        "/gm",
        "/api/gm/status",
        "/api/pair/start",
        "/api/pair/status",
        "/cam/1.mjpg",
        "/ws",
        "/ws?as=nobody",
    ] {
        let request = app.client.get(format!("{public}{path}"));
        let request = request.header(COOKIE, &all).header(ORIGIN, &public);
        let closed = refusal(404, "err.bad_request");
        assert_eq!(answer(request).await, closed, "{path}");
    }
    for path in [
        "/ws?as=gm",
        "/ws?as=device",
        "/ws",
        "/ws?as=player&as=gm",
        "/ws/cams?as=gm",
        "/ws/cams?as=device",
        "/ws/cams?as=player",
    ] {
        let refused = app.ws_public(path, &all).await;
        assert_eq!(status_of(refused), 404, "{path}");
    }

    let evil = "https://evil.example";
    let lan = format!("http://{}", app.lan);
    for origin in [evil, "null", &lan] {
        let request = handshake(app.public, origin, "/ws?as=player", &player.cookie);
        assert_eq!(status_of(open_ws(request).await), 403, "{origin}");
        for (path, body) in [
            ("/api/join", app.join_body("Bob", "blue")),
            ("/api/player/relink", json!({"short_code": "AAAAAA"})),
            ("/api/push/subscribe", PushPhone::new("a").sub()),
        ] {
            let request = app.client.post(format!("{public}{path}"));
            let request = request.header(CONTENT_TYPE, "application/json");
            let request = request.header(ORIGIN, origin).body(body.to_string());
            let refused = answer(request).await;
            assert_eq!(refused, refusal(403, "err.bad_origin"), "{path} {origin}");
        }
    }
    assert_eq!(app.game().players.len(), 1);
    let right = app.ws_public("/ws?as=player", &all).await;
    assert_eq!(status_of(right), 101);
}
