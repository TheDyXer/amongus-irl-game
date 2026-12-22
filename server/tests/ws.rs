//! `/ws` over real sockets: views, actions and what happens to open sockets when rights change.

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use aui_server::cams::manager::CamManager;
use aui_server::config::Timings;
use aui_server::hub::{Scope, Target};
use aui_server::shutdown;
use aui_server::wire::{Event, Lang, PairedEvent, SetSettings, ToastEvent, ViewName};
use common::{PIN, TestApp, Ws, fake_cam, test_app_with};
use futures_util::future::join_all;
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{COOKIE, SET_COOKIE};
use serde_json::{Value, json};
use tokio::task::yield_now;
use tokio::time::{Instant, sleep, timeout};
use tokio_tungstenite::tungstenite::{self, Message};

/// Far more than any wait here needs; only a broken server reaches it.
const DEADLINE: Duration = Duration::from_secs(20);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Nobody is closed for being quiet, unless `change` says so.
async fn app_with(change: impl FnOnce(&mut Timings)) -> TestApp {
    test_app_with(|timings| {
        timings.ws_ping_timeout = DEADLINE * 2;
        timings.anon_idle = DEADLINE * 2;
        change(timings);
    })
    .await
}

async fn app() -> TestApp {
    app_with(|_| {}).await
}

/// A page that is open.
struct Page {
    ws: Ws,
    /// The last one it got.
    view: Value,
}

impl Page {
    /// Waits for the first view.
    async fn open(app: &TestApp, role: &str, cookie: &str) -> Page {
        let ws = app.ws(role, cookie).await.unwrap();
        let view = Value::Null;
        let mut page = Page { ws, view };
        assert_eq!(page.next().await["t"], "state");
        page
    }

    async fn raw(&mut self) -> Option<Result<Message, tungstenite::Error>> {
        let message = timeout(DEADLINE, self.ws.next()).await;
        message.expect("no message and no close")
    }

    /// The next message.
    async fn next(&mut self) -> Value {
        match self.raw().await {
            Some(Ok(Message::Text(text))) => {
                let message: Value = serde_json::from_str(&text).unwrap();
                if message["t"] == "state" {
                    assert!(message["now"].is_u64());
                    self.view = message["v"].clone();
                }
                message
            }
            other => panic!("not a message: {other:?}"),
        }
    }

    /// Waits for the next message that is not a state.
    async fn next_other(&mut self) -> Value {
        loop {
            let message = self.next().await;
            if message["t"] != "state" {
                return message;
            }
        }
    }

    /// Waits until the last view is as wanted. Nothing but states may come meanwhile.
    async fn until(&mut self, what: &str, is_it: impl Fn(&Value) -> bool) {
        let start = Instant::now();
        while !is_it(&self.view) {
            assert!(start.elapsed() < DEADLINE, "{what}: {}", self.view);
            let message = self.next().await;
            assert_eq!(message["t"], "state", "{what}: {message}");
        }
    }

    /// Everything that comes within `time`.
    async fn all_within(&mut self, time: Duration) -> Vec<Value> {
        let mut messages = Vec::new();
        let _ = timeout(time, async {
            loop {
                messages.push(self.next().await);
            }
        })
        .await;
        messages
    }

    async fn send(&mut self, text: &str) {
        self.ws.send(Message::text(text)).await.unwrap();
    }

    async fn act(&mut self, action: Value) {
        self.send(&json!({"t": "act", "a": action}).to_string())
            .await;
    }

    /// Sends an action that must be refused, and returns the code.
    async fn refused(&mut self, action: Value) -> String {
        self.send(&json!({"t": "act", "id": "r", "a": action}).to_string())
            .await;
        let error = self.next_other().await;
        assert_eq!((&error["t"], &error["ref"]), (&json!("error"), &json!("r")));
        error["code"].as_str().unwrap().to_owned()
    }

    /// Whether the server still answers.
    async fn ping(&mut self) {
        self.send(r#"{"t":"ping"}"#).await;
        let pong = self.next_other().await;
        assert_eq!(pong["t"], "pong", "{pong}");
        assert!(pong["now"].is_u64());
    }

    /// Waits for the end; the close code, or `None` when the connection just broke.
    async fn end(&mut self) -> Option<u16> {
        loop {
            match self.raw().await {
                Some(Ok(Message::Close(frame))) => return frame.map(|frame| frame.code.into()),
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return None,
            }
        }
    }
}

fn status_of(result: Result<Ws, tungstenite::Error>) -> u16 {
    match result {
        Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(error) => panic!("not an HTTP answer: {error}"),
        Ok(_) => 101,
    }
}

/// `POST /api/pair/start`; the answer and the cookie to go on with.
async fn pair_start(app: &TestApp, cookie: &str) -> (Value, String) {
    let request = app.post("/api/pair/start", "{}").header(COOKIE, cookie);
    let response = request.send().await.unwrap();
    let cookie = response.headers()[SET_COOKIE].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap().to_owned();
    let body = response.bytes().await.unwrap();
    (serde_json::from_slice(&body).unwrap(), cookie)
}

/// A GM page and a device page whose code the GM sees.
async fn waiting_screen(app: &TestApp) -> (Page, Page, String) {
    let mut gm = Page::open(app, "gm", &app.gm_session().await).await;
    let (closed, cookie) = pair_start(app, "").await;
    assert_eq!(closed["status"], "closed");
    let screen = Page::open(app, "device", &cookie).await;
    let closed = json!({"kind": "pairing", "status": "closed", "code": null,
                        "expires_at": null, "lang": "en"});
    assert_eq!(screen.view, closed);

    gm.act(json!({"type": "set_pairing_open", "open": true, "seconds": 60}))
        .await;
    gm.until("open window", |v| v["pairing_open_until"].is_u64())
        .await;
    let (pending, new_cookie) = pair_start(app, &cookie).await;
    assert_ne!(new_cookie, cookie);
    // What the page does as well: a new socket for the new cookie.
    let mut screen = Page::open(app, "device", &new_cookie).await;
    let code = pending["code"].as_str().unwrap().to_owned();
    gm.until("request", |v| v["pending"][0]["code"] == code)
        .await;
    screen.until("code", |v| v["code"] == code).await;
    assert_eq!(screen.view["status"], "pending");
    (gm, screen, code)
}

fn set_volume(app: &TestApp, volume: u8) {
    app.ctx.storage.update_settings(&SetSettings {
        lang: None,
        volume: Some(volume),
        cams_enabled: None,
        torch_blink: None,
    });
}

#[tokio::test]
async fn bad_origin_refused_before_upgrade() {
    let app = app().await;
    let gm = app.gm_session().await;
    for origin in ["http://evil:8000", "null", &app.ctx.config.public_url] {
        assert_eq!(status_of(app.ws_from(origin, "gm", &gm).await), 403);
    }
    for role in ["nobody", "", "gm&as=gm"] {
        assert_eq!(status_of(app.ws(role, &gm).await), 400, "{role}");
    }
    assert_eq!(status_of(app.ws("gm", &gm).await), 101);
}

#[tokio::test]
async fn anon_gets_hello_then_idle_close() {
    let app = app_with(|t| t.anon_idle = ms(2000)).await;
    let (device, device_cookie) = app.paired_device(ViewName::Security);
    let gm = app.gm_session().await;
    // It waits for pairing: a cookie of ours that no device has any more.
    app.ctx.storage.delete_device(&device.id);
    let mut waiting = Page::open(&app, "device", &device_cookie).await;
    assert_eq!(waiting.view["kind"], "pairing");

    let start = Instant::now();
    let hello = json!({"kind": "hello", "lang": "en"});
    let mut anon = Page::open(&app, "gm", "").await;
    assert_eq!(anon.view, hello);
    // No role falls back to another one.
    for (role, cookie) in [("gm", &device_cookie), ("device", &gm)] {
        assert_eq!(Page::open(&app, role, cookie).await.view, hello);
    }
    assert_eq!(
        anon.refused(json!({"type": "logout_sessions"})).await,
        "err.forbidden"
    );
    // Pings do not help.
    sleep(ms(1000)).await;
    anon.ping().await;
    assert_eq!(anon.end().await, Some(1000));
    let lived = start.elapsed();
    assert!(lived >= ms(2000) && lived < ms(2900), "{lived:?}");
    waiting.ping().await;
}

#[tokio::test]
async fn pairing_end_to_end() {
    let app = app().await;
    let (mut gm, mut screen, code) = waiting_screen(&app).await;
    let request = &gm.view["pending"][0];
    assert_eq!(request["address"], "127.0.0.1");
    assert_eq!(request["hint"], "Browser");

    let approve = json!({"type": "approve_pairing", "code": code, "view": "spectator"});
    gm.act(approve.clone()).await;
    // The state first, then the event.
    let state = screen.next().await;
    assert_eq!(state["v"]["kind"], "screen", "{state}");
    assert_eq!(state["v"]["body"]["view"], "spectator");
    assert_eq!(state["v"]["device"]["name"], "Spectator wall 1");
    let event = json!({"t": "event", "e": {"type": "paired", "view": "spectator"}});
    assert_eq!(screen.next().await, event);

    let toast = json!({"type": "toast", "code": "gm.toast.paired",
                       "params": {"name": "Spectator wall 1"}});
    assert_eq!(gm.next_other().await["e"], toast);
    gm.until("device", |v| v["devices"][0]["online"] == true)
        .await;
    assert_eq!(gm.view["pending"], json!([]));
    assert_eq!(gm.view["devices"][0]["address_changed"], false);
    assert_eq!(gm.refused(approve).await, "err.unknown_code");
}

#[tokio::test]
async fn rejected_screen_is_told() {
    let app = app().await;
    let (mut gm, mut screen, code) = waiting_screen(&app).await;
    let reject = json!({"type": "reject_pairing", "code": code});
    gm.act(reject.clone()).await;
    screen.until("closed", |v| v["status"] == "closed").await;
    assert_eq!(screen.view["code"], Value::Null);
    gm.until("no request", |v| v["pending"] == json!([])).await;
    assert_eq!(gm.refused(reject).await, "err.unknown_code");
}

#[tokio::test]
async fn pairing_window_ends_by_itself() {
    // The code would end long before the window, but the screen stays connected.
    let app = app_with(|t| {
        t.pairing_ttl = ms(2000);
        t.pairing_window_max = ms(6000);
    })
    .await;
    let (mut gm, mut screen, code) = waiting_screen(&app).await;
    let start = Instant::now();
    while start.elapsed() < ms(3000) {
        screen.all_within(ms(100)).await;
        assert_eq!(screen.view["code"], code, "{}", screen.view);
    }
    screen.until("closed", |v| v["status"] == "closed").await;
    let toast = json!({"type": "toast", "code": "gm.toast.pairing_closed", "params": {}});
    assert_eq!(gm.next_other().await["e"], toast);
    assert_eq!(gm.view["pairing_open_until"], Value::Null);
    assert_eq!(gm.view["pending"], json!([]));
}

#[tokio::test]
async fn revoke_falls_back_to_pairing() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Security);
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let mut screen = Page::open(&app, "device", &cookie).await;
    screen.act(json!({"type": "use_open"})).await;
    gm.until("watching", |v| v["watching"] == true).await;

    let revoke = json!({"type": "revoke_device", "device_id": device.id});
    gm.act(revoke.clone()).await;
    screen.until("pairing", |v| v["kind"] == "pairing").await;
    assert_eq!(screen.view["status"], "closed");
    assert_eq!(
        screen.refused(json!({"type": "use_open"})).await,
        "err.forbidden"
    );
    gm.until("nobody", |v| v["watching"] == false).await;
    assert_eq!(gm.view["devices"], json!([]));
    assert_eq!(gm.refused(revoke).await, "err.unknown_device");
}

/// On plain http anybody on the LAN can copy a cookie.
#[tokio::test]
async fn revoked_cookie_never_pairs_again() {
    let app = app().await;
    let (device, old) = app.paired_device(ViewName::Security);
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    gm.act(json!({"type": "revoke_device", "device_id": device.id}))
        .await;
    gm.until("no device", |v| v["devices"] == json!([])).await;
    let (closed, same) = pair_start(&app, &old).await;
    assert_eq!((&closed["status"], &same), (&json!("closed"), &old));

    gm.act(json!({"type": "set_pairing_open", "open": true, "seconds": 60}))
        .await;
    gm.until("open window", |v| v["pairing_open_until"].is_u64())
        .await;
    let (pending, new) = pair_start(&app, &old).await;
    assert_eq!(pending["status"], "pending");
    assert_ne!(new, old);
    // Asking again changes nothing.
    let (again, same) = pair_start(&app, &new).await;
    assert_eq!((&again["code"], &same), (&pending["code"], &new));

    gm.act(json!({"type": "approve_pairing", "code": pending["code"], "view": "security"}))
        .await;
    gm.until("device", |v| v["devices"][0]["view"] == "security")
        .await;
    for (cookie, kind, status) in [(&new, "screen", "paired"), (&old, "pairing", "closed")] {
        let page = Page::open(&app, "device", cookie).await;
        assert_eq!(page.view["kind"], kind);
        let answer = app.get("/api/pair/status").header(COOKIE, cookie);
        let answer = answer.send().await.unwrap().bytes().await.unwrap();
        let answer: Value = serde_json::from_slice(&answer).unwrap();
        assert_eq!(answer["status"], status);
    }
}

#[tokio::test]
async fn view_change_pushed() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Security);
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let mut screen = Page::open(&app, "device", &cookie).await;
    let monitor = json!({"mode": "cams", "tiles": [], "ends_at": null});
    let me = json!({"id": device.id, "name": "Test screen", "max_fps": 15, "low_motion": false});
    // Whole views: nothing of the GM's may slip in.
    assert_eq!(
        screen.view,
        json!({"kind": "screen", "device": me, "lang": "en", "volume": 70, "body": {
            "view": "security", "monitor": monitor, "watching": false, "using": false,
            "game": {"phase": "lobby", "overlay": null}}})
    );
    screen.act(json!({"type": "use_open"})).await;
    screen.until("using", |v| v["body"]["using"] == true).await;
    gm.until("watching", |v| v["watching"] == true).await;

    gm.act(
        json!({"type": "update_device", "device_id": device.id, "view": "comms",
                  "max_fps": 30, "name": "Hall"}),
    )
    .await;
    let comms = json!({"view": "comms", "sabotaged": false, "seed": 0});
    screen.until("comms", |v| v["body"] == comms).await;
    let me = json!({"id": device.id, "name": "Hall", "max_fps": 30, "low_motion": false});
    assert_eq!(screen.view["device"], me);
    // The rights it has now, not those it connected with.
    assert_eq!(
        screen.refused(json!({"type": "use_open"})).await,
        "err.forbidden"
    );
    gm.until("nobody", |v| v["watching"] == false).await;

    gm.act(json!({"type": "update_device", "device_id": device.id, "view": "security"}))
        .await;
    screen
        .until("security", |v| v["body"]["view"] == "security")
        .await;
    assert_eq!(screen.view["body"]["using"], false);
    let unknown = json!({"type": "update_device", "device_id": "nope"});
    assert_eq!(gm.refused(unknown).await, "err.unknown_device");
}

#[tokio::test]
async fn newer_replaces_older() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Spectator);
    let gm = app.gm_session().await;
    for (role, cookie) in [("device", &cookie), ("gm", &gm)] {
        let mut old = Page::open(&app, role, cookie).await;
        let mut new = Page::open(&app, role, cookie).await;
        assert_eq!(old.end().await, Some(4409));
        new.ping().await;
        assert!(app.ctx.hub.device_online(&device.id) == (role == "device"));
        new.ws.close(None).await.unwrap();
        new.end().await;
        let start = Instant::now();
        while app.ctx.hub.device_online(&device.id) {
            assert!(start.elapsed() < DEADLINE);
            sleep(ms(5)).await;
        }
    }
}

/// Two tabs with one cookie wait for pairing: after the approval they are one device.
#[tokio::test]
async fn approval_leaves_one_socket() {
    let app = app().await;
    let (mut gm, mut old, code) = waiting_screen(&app).await;
    // The cookie of `old`, from the only pending request.
    let (_, cookie) = pair_start(&app, "").await;
    let mut old_tab = Page::open(&app, "device", &cookie).await;
    let mut new_tab = Page::open(&app, "device", &cookie).await;
    let code = {
        // The same address asked again, so the first request is gone.
        old.until("closed", |v| v["status"] == "closed").await;
        gm.until("new code", |v| v["pending"][0]["code"] != code)
            .await;
        gm.view["pending"][0]["code"].clone()
    };
    gm.act(json!({"type": "approve_pairing", "code": code, "view": "comms", "name": "Desk"}))
        .await;
    assert_eq!(old_tab.end().await, Some(4409));
    new_tab
        .until("paired", |v| v["device"]["name"] == "Desk")
        .await;
}

#[tokio::test]
async fn ping_pong_and_timeout() {
    let app = app_with(|t| t.ws_ping_timeout = ms(2000)).await;
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let mut screen = Page::open(&app, "device", &cookie).await;
    let start = Instant::now();
    for _ in 0..4 {
        sleep(ms(800)).await;
        screen.send(r#"{"t":"ping"}"#).await;
        let pong = screen.next().await;
        assert_eq!(pong["t"], "pong");
        assert!(pong["now"].as_u64().unwrap().abs_diff(app.ctx.wall.ms()) < 1000);
    }
    assert!(start.elapsed() > ms(3000));
    let quiet = Instant::now();
    assert_eq!(screen.end().await, Some(4408));
    assert!(quiet.elapsed() > ms(1500), "{:?}", quiet.elapsed());
}

#[tokio::test]
async fn limits() {
    let app = app().await;
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let ping = Message::text(r#"{"t":"ping"}"#);

    let mut page = Page::open(&app, "device", &cookie).await;
    for _ in 0..21 {
        page.ws.feed(ping.clone()).await.unwrap();
    }
    page.ws.flush().await.unwrap();
    assert_eq!(page.end().await, Some(1008));

    let mut page = Page::open(&app, "device", &cookie).await;
    let big = format!(r#"{{"t":"ping"}}{}"#, " ".repeat(70 * 1024));
    // The server may close while this is still being sent.
    let _ = page.ws.send(Message::text(big)).await;
    page.end().await;

    for bad in ["", "{", "null", "[]", r#"{"t":"nope"}"#, r#"{"a":1}"#] {
        let mut page = Page::open(&app, "device", &cookie).await;
        page.send(bad).await;
        assert_eq!(page.end().await, Some(4400), "{bad}");
    }
    let mut page = Page::open(&app, "device", &cookie).await;
    page.ws.send(Message::binary(vec![1])).await.unwrap();
    assert_eq!(page.end().await, Some(4400));

    // The sockets above are gone: a place is free again when its page has seen the end.
    let start = Instant::now();
    let mut pages = Vec::new();
    while pages.len() < 8 {
        assert!(start.elapsed() < DEADLINE);
        match app.ws("gm", "").await {
            Ok(ws) => {
                let view = Value::Null;
                let mut page = Page { ws, view };
                page.next().await;
                pages.push(page);
            }
            Err(_) => sleep(ms(10)).await,
        }
    }
    assert_eq!(status_of(app.ws("gm", "").await), 429);
    pages.pop().unwrap().ws.close(None).await.unwrap();
    while status_of(app.ws("gm", "").await) == 429 {
        assert!(start.elapsed() < DEADLINE);
        sleep(ms(10)).await;
    }
}

/// Any cookie of the right length waits for pairing, so these must not take every place.
#[tokio::test]
async fn unpaired_sockets_leave_room() {
    let app = app().await;
    let gm = app.gm_session().await;
    let (_, device) = app.paired_device(ViewName::Spectator);
    let made_up = format!("aui_dev={}", "a".repeat(43));
    let mut pages = Vec::new();
    for address in 1..=4 {
        for n in 0..8 {
            let cookie = if n < 4 { "" } else { &made_up };
            let ws = app.ws_at([127, 0, 0, address], "device", cookie).await;
            let (ws, view) = (ws.unwrap(), Value::Null);
            let mut page = Page { ws, view };
            // From here on it is registered.
            page.next().await;
            pages.push(page);
        }
    }
    let other = [127, 0, 0, 5];
    for cookie in ["", &made_up] {
        let refused = app.ws_at(other, "device", cookie).await;
        assert_eq!(status_of(refused), 429, "{cookie}");
    }
    for (role, cookie) in [("gm", &gm), ("device", &device)] {
        let ws = app.ws_at(other, role, cookie).await.unwrap();
        let view = Value::Null;
        let mut page = Page { ws, view };
        page.next().await;
        assert_ne!(page.view["kind"], "pairing");
        pages.push(page);
    }
}

/// All of them ask for a place before the first one has taken it.
#[tokio::test]
async fn parallel_handshakes_respect_the_cap() {
    let app = app().await;
    let sockets = join_all((0..20).map(|_| app.ws("gm", ""))).await;
    let mut open = Vec::new();
    for socket in sockets {
        let ws = match socket {
            Ok(ws) => ws,
            refused => {
                assert_eq!(status_of(refused), 429);
                continue;
            }
        };
        let view = Value::Null;
        let mut page = Page { ws, view };
        match page.raw().await {
            Some(Ok(Message::Text(_))) => open.push(page),
            Some(Ok(Message::Close(Some(frame)))) => assert_eq!(u16::from(frame.code), 1008),
            other => panic!("neither open nor refused: {other:?}"),
        }
    }
    assert_eq!(open.len(), 8);
    for page in &mut open {
        page.ping().await;
    }
}

#[tokio::test]
async fn forbidden_action() {
    let app = app().await;
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let mut screen = Page::open(&app, "device", &cookie).await;
    let assign = json!({"type": "assign_cam", "slot": 1, "phone_id": "mdns:x"});
    screen
        .send(&json!({"t": "act", "id": "x1", "a": assign}).to_string())
        .await;
    let error = json!({"t": "error", "code": "err.forbidden", "ref": "x1"});
    assert_eq!(screen.next().await, error);
    let refused = screen.refused(json!({"type": "use_open"})).await;
    assert_eq!(refused, "err.forbidden");
    screen.ping().await;

    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let refused = gm.refused(json!({"type": "use_open"})).await;
    assert_eq!(refused, "err.forbidden");

    let (_, cookie) = app.paired_device(ViewName::Emergency);
    let mut button = Page::open(&app, "device", &cookie).await;
    let refused = button.refused(json!({"type": "use_open"})).await;
    assert_eq!(refused, "err.forbidden");
    assert!(!app.ctx.hub.watching());
}

#[tokio::test]
async fn waiting_screen_may_do_nothing() {
    let app = app().await;
    let (_, mut screen, code) = waiting_screen(&app).await;
    let before = app.ctx.storage.get_settings();
    for action in [
        json!({"type": "set_settings", "lang": "hu", "volume": 1, "cams_enabled": false}),
        json!({"type": "approve_pairing", "code": code, "view": "security"}),
        json!({"type": "use_open"}),
    ] {
        assert_eq!(screen.refused(action).await, "err.forbidden");
    }
    screen.ping().await;
    assert_eq!(screen.view["status"], "pending");
    assert_eq!(app.ctx.storage.get_settings(), before);
    assert_eq!(app.ctx.storage.list_devices(), []);
}

#[tokio::test]
async fn bad_actions_keep_the_socket() {
    let app = app().await;
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    for action in [
        json!({"type": "nope"}),
        json!({"type": "unassign_cam", "slot": 5}),
        json!({"type": "unassign_cam", "slot": 300}),
        json!({"type": "unassign_cam", "slot": 1, "more": 1}),
        json!({"type": "set_room", "slot": 1, "room": "x".repeat(17)}),
        json!(null),
    ] {
        let code = gm.refused(action.clone()).await;
        assert_eq!(code, "err.bad_request", "{action}");
    }
    for (message, act_id) in [
        (json!({"t": "act", "id": "a"}), json!("a")),
        (json!({"t": "act", "id": 7, "a": {}}), Value::Null),
        // Not sent back: it may be as long as a message.
        (
            json!({"t": "act", "id": "x".repeat(17), "a": {"type": "logout_sessions"}}),
            Value::Null,
        ),
        (json!({"t": "ping", "more": 1}), Value::Null),
    ] {
        gm.send(&message.to_string()).await;
        let error = json!({"t": "error", "code": "err.bad_request", "ref": act_id});
        assert_eq!(gm.next_other().await, error);
    }
    gm.ping().await;
}

#[tokio::test]
async fn coalescing() {
    let window = ms(500);
    let app = app_with(|t| t.coalesce = window).await;
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    // The first view is long past, and so is what the login changed.
    gm.all_within(window * 2).await;
    let start = Instant::now();
    let mut until = 0;
    for seconds in 1..=20 {
        // Only in memory: twenty writes to the disk could take longer than the window.
        let end = {
            let mut book = app.ctx.auth.pairing.lock().unwrap();
            book.open_window(100 + seconds, start);
            book.window_until(start).unwrap()
        };
        until = app.ctx.wall.ms_at(end);
        app.ctx.hub.notify(Scope::Gm);
        // Lets the connection send in between.
        yield_now().await;
    }
    let mut states = vec![gm.next().await];
    // The first one does not wait.
    assert!(start.elapsed() < window, "{:?}", start.elapsed());
    states.extend(gm.all_within(window * 3).await);
    assert!(states.len() <= 2, "{states:?}");
    assert_eq!(gm.view["pairing_open_until"], until);

    app.ctx.hub.notify(Scope::All);
    assert_eq!(gm.all_within(window * 2).await, Vec::<Value>::new());
}

#[tokio::test]
async fn state_before_event() {
    let app = app_with(|t| t.coalesce = DEADLINE).await;
    let (device, cookie) = app.paired_device(ViewName::Spectator);
    let mut screen = Page::open(&app, "device", &cookie).await;
    // The next state would have to wait for a long time.
    set_volume(&app, 3);
    app.ctx.hub.notify(Scope::All);
    let view = ViewName::Spectator;
    let event = Event::Paired(PairedEvent { view });
    let target = Target::Device(device.id.clone());
    app.ctx.hub.send_event(target, event.clone());
    let state = screen.next().await;
    assert_eq!(state["v"]["volume"], 3, "{state}");
    assert_eq!(screen.next().await["t"], "event");
    // Without a change there is only the event, and nobody else gets it.
    app.ctx.hub.send_event(Target::Gm, event.clone());
    app.ctx.hub.send_event(Target::Device("x".into()), event);
    assert_eq!(screen.all_within(ms(200)).await, Vec::<Value>::new());
}

fn slot(view: &Value, slot: usize) -> &Value {
    &view["cams"][slot - 1]
}

#[tokio::test]
async fn gm_camera_actions() {
    let app = app().await;
    let phone = fake_cam("Phone 1").await;
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let mut screen = Page::open(&app, "device", &cookie).await;
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    assert_eq!(gm.view["cams"].as_array().unwrap().len(), 4);
    assert_eq!(gm.view["server"]["relay_mode"], "off");
    assert_eq!(gm.view["server"]["address"], "127.0.0.1:0");

    gm.act(
        json!({"type": "add_manual_phone", "host": "127.0.0.1", "port": phone.port(), "slot": 2}),
    )
    .await;
    gm.until("phone", |v| slot(v, 2)["phone"]["port"] == phone.port())
        .await;
    gm.act(json!({"type": "set_room", "slot": 2, "room": "Kitchen"}))
        .await;
    gm.until("live", |v| {
        slot(v, 2)["room"] == "Kitchen" && slot(v, 2)["signal"] == "live"
    })
    .await;
    screen
        .until("tile", |v| {
            let tile = &v["body"]["monitor"]["tiles"][0];
            tile["room"] == "KITCHEN" && tile["status"] == "live"
        })
        .await;

    let id = slot(&gm.view, 2)["phone"]["id"].clone();
    gm.act(json!({"type": "assign_cam", "slot": 4, "phone_id": id}))
        .await;
    gm.until("move", |v| {
        slot(v, 4)["phone"]["id"] == id && slot(v, 2)["phone"].is_null()
    })
    .await;
    gm.act(json!({"type": "unassign_cam", "slot": 4})).await;
    gm.until("empty", |v| slot(v, 4)["phone"].is_null()).await;
    screen
        .until("no tile", |v| v["body"]["monitor"]["tiles"] == json!([]))
        .await;
    assert_eq!(gm.view["phones"][0]["id"], id);
    gm.act(json!({"type": "forget_phone", "phone_id": id}))
        .await;
    gm.until("forgotten", |v| v["phones"] == json!([])).await;

    for (action, code) in [
        (json!({"type": "unassign_cam", "slot": 4}), "err.slot_empty"),
        (json!({"type": "test_torch", "slot": 1}), "err.slot_empty"),
        (json!({"type": "torch_fix", "slot": 1}), "err.slot_empty"),
        (
            json!({"type": "forget_phone", "phone_id": id}),
            "err.unknown_phone",
        ),
        (
            json!({"type": "add_manual_phone", "host": "not-an-ip"}),
            "err.bad_host",
        ),
    ] {
        assert_eq!(gm.refused(action).await, code);
    }
    phone.stop().await;
}

/// A phone that hangs holds up a camera command, but not the socket it came from or any other.
#[tokio::test]
async fn camera_command_does_not_block() {
    let app = app().await;
    let phone = fake_cam("Phone 1").await;
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let mut other = Page::open(&app, "gm", &app.gm_session().await).await;
    let add = |slot| json!({"type": "add_manual_phone", "host": "127.0.0.1", "port": phone.port(), "slot": slot});
    gm.act(add(1)).await;
    gm.until("light", |v| slot(v, 1)["torch"] == "ready").await;
    phone.set_silent(true);
    gm.act(json!({"type": "test_torch", "slot": 1})).await;
    let start = Instant::now();
    gm.act(json!({"type": "unassign_cam", "slot": 1})).await;
    gm.act(json!({"type": "unassign_cam", "slot": 1})).await;
    gm.ping().await;
    other.ping().await;
    other
        .act(json!({"type": "set_settings", "volume": 9}))
        .await;
    other
        .until("volume", |v| v["settings"]["volume"] == 9)
        .await;
    gm.until("volume", |v| v["settings"]["volume"] == 9).await;
    // Only now: `until` and `ping` would have stumbled over it.
    assert_eq!(gm.next_other().await["code"], "err.slot_empty");
    assert!(start.elapsed() > ms(1000), "the phone held up nothing");
}

#[tokio::test]
async fn settings_reach_everyone() {
    let app = app().await;
    let (_, security) = app.paired_device(ViewName::Security);
    let (_, comms) = app.paired_device(ViewName::Comms);
    let (revoked, pairing) = app.paired_device(ViewName::Comms);
    app.ctx.storage.delete_device(&revoked.id);
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let mut pages = Vec::new();
    for (role, cookie) in [
        ("device", security.as_str()),
        ("device", &comms),
        ("device", &pairing),
        ("gm", ""),
    ] {
        pages.push(Page::open(&app, role, cookie).await);
    }
    gm.act(json!({"type": "set_settings", "lang": "hu"})).await;
    gm.until("lang", |v| v["settings"]["lang"] == "hu").await;
    for page in &mut pages {
        page.until("lang", |v| v["lang"] == "hu").await;
    }
    assert_eq!(app.ctx.storage.get_settings().lang, Lang::Hu);

    let screen = &mut pages[0];
    screen.act(json!({"type": "use_open"})).await;
    screen
        .until("watching", |v| v["body"]["watching"] == true)
        .await;
    gm.act(json!({"type": "set_settings", "cams_enabled": false}))
        .await;
    screen
        .until("cams off", |v| {
            v["body"]["monitor"]["mode"] == "cams_off" && v["body"]["watching"] == false
        })
        .await;
    assert_eq!(screen.view["body"]["using"], true);
    gm.act(json!({"type": "set_settings", "cams_enabled": true}))
        .await;
    screen
        .until("cams on", |v| {
            v["body"]["monitor"]["mode"] == "cams" && v["body"]["watching"] == true
        })
        .await;
}

#[tokio::test]
async fn change_pin_closes_other_gm_sockets() {
    let app = app().await;
    let cookie = app.gm_session().await;
    let mut gm = Page::open(&app, "gm", &cookie).await;
    let mut other = Page::open(&app, "gm", &app.gm_session().await).await;
    gm.until("two sessions", |v| {
        v["sessions"].as_array().unwrap().len() == 2
    })
    .await;
    let current = |s: &Value| s["current"] == true;
    let sessions = gm.view["sessions"].as_array().unwrap();
    assert_eq!(sessions.iter().filter(|s| current(s)).count(), 1);

    let wrong = json!({"type": "change_pin", "old": "999999", "new": "654321"});
    assert_eq!(gm.refused(wrong).await, "err.pin_wrong");
    gm.until("failure", |v| v["login_failures"]["count"] == 1)
        .await;
    other.ping().await;
    gm.act(json!({"type": "change_pin", "old": PIN, "new": "654321"}))
        .await;
    assert_eq!(other.end().await, Some(4401));
    gm.until("one session", |v| {
        v["sessions"].as_array().unwrap().len() == 1
    })
    .await;
    assert_eq!(gm.next_other().await["t"], "event");
    gm.ping().await;
}

#[tokio::test]
async fn changed_pin_is_confirmed_to_its_socket() {
    let app = app().await;
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let mut other = Page::open(&app, "gm", &app.gm_session().await).await;

    let wrong = json!({"type": "change_pin", "old": "999999", "new": "654321"});
    assert_eq!(gm.refused(wrong).await, "err.pin_wrong");
    let quiet = gm.all_within(Duration::from_millis(200)).await;
    assert!(quiet.iter().all(|m| m["t"] == "state"), "{quiet:?}");

    gm.act(json!({"type": "change_pin", "old": PIN, "new": "654321"}))
        .await;
    let toast = json!({"type": "toast", "code": "gm.toast.pin_changed", "params": {}});
    assert_eq!(gm.next_other().await["e"], toast);
    // The other session is only logged out.
    loop {
        match other.raw().await {
            Some(Ok(Message::Text(text))) => assert!(!text.contains("toast"), "{text}"),
            Some(Ok(Message::Close(frame))) => {
                assert_eq!(u16::from(frame.unwrap().code), 4401);
                break;
            }
            end => panic!("no close frame: {end:?}"),
        }
    }
}

#[tokio::test]
async fn logout_sessions() {
    let app = app().await;
    let cookie = app.gm_session().await;
    let mut gm = Page::open(&app, "gm", &cookie).await;
    let mut other = Page::open(&app, "gm", &app.gm_session().await).await;
    gm.act(json!({"type": "logout_sessions"})).await;
    assert_eq!(other.end().await, Some(4401));
    gm.ping().await;

    let logout = app.post("/api/gm/logout", "{}").header(COOKIE, &cookie);
    assert_eq!(logout.send().await.unwrap().status(), 204);
    assert_eq!(gm.end().await, Some(4401));
}

#[tokio::test]
async fn dismiss_notice() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Spectator);
    // Approved somewhere else.
    app.ctx.storage.delete_device(&device.id);
    let elsewhere = Some("192.168.1.9".to_owned());
    app.ctx.storage.add_device(&aui_server::storage::DeviceRow {
        address: elsewhere.clone(),
        approved_address: elsewhere,
        ..device
    });
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    assert_eq!(gm.view["notices"], json!([]));
    for _ in 0..2 {
        // The second time it is not news.
        Page::open(&app, "device", &cookie).await;
        gm.until("notice", |v| v["notices"][0].is_object()).await;
    }
    gm.all_within(ms(300)).await;
    let notices = gm.view["notices"].as_array().unwrap().clone();
    assert_eq!(notices.len(), 1, "{notices:?}");
    let notice = &notices[0];
    assert_eq!(notice["code"], "gm.notice.device_address_changed");
    assert_eq!(notice["level"], "warn");
    let params = json!({"name": "Test screen", "address": "127.0.0.1"});
    assert_eq!(notice["params"], params);
    assert_eq!(gm.view["devices"][0]["address_changed"], true);

    gm.act(json!({"type": "dismiss_notice", "id": notice["id"]}))
        .await;
    gm.until("no notice", |v| v["notices"] == json!([])).await;
}

#[tokio::test]
async fn camera_notices_reach_the_gm() {
    let app = app().await;
    let phone = fake_cam("Phone 1").await;
    phone.set_busy(true);
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let cams: &CamManager = &app.ctx.cams;
    cams.add_manual("127.0.0.1", phone.port(), Some(3))
        .await
        .unwrap();
    gm.until("notice", |v| {
        let notice = &v["notices"][0];
        notice["code"] == "gm.notice.cam_busy" && notice["params"] == json!({"slot": "3"})
    })
    .await;
}

#[tokio::test]
async fn using_and_watching() {
    let app = app_with(|t| {
        t.use_timeout = ms(1500);
        t.watch_off_debounce = ms(600);
        // The end of watching must not wait for a tick.
        t.gm_tick = ms(5000);
    })
    .await;
    let (_, station) = app.paired_device(ViewName::Security);
    let (_, wall) = app.paired_device(ViewName::Spectator);
    let mut station = Page::open(&app, "device", &station).await;
    let mut wall = Page::open(&app, "device", &wall).await;
    let open = json!({"type": "use_open"});
    let watching = |v: &Value| v["body"]["watching"] == true;
    let nobody = |v: &Value| v["body"]["watching"] == false;

    station.act(open.clone()).await;
    station
        .until("using", |v| v["body"]["using"] == true && watching(v))
        .await;
    wall.until("watching", watching).await;
    assert!(app.ctx.hub.watching());

    let closed = Instant::now();
    station.act(json!({"type": "use_close"})).await;
    station
        .until("not using", |v| v["body"]["using"] == false)
        .await;
    wall.until("nobody", nobody).await;
    let took = closed.elapsed();
    assert!(took >= ms(600) && took < ms(3000), "{took:?}");

    let close = json!({"type": "use_close"});
    for actions in [
        vec![&open, &open, &close],
        vec![&open, &close, &open, &close],
        // The third `use_open` within a second does nothing.
        vec![&open, &close, &open, &close, &open],
    ] {
        // Those before are more than a second ago.
        sleep(ms(1100)).await;
        for action in &actions {
            station.act((*action).clone()).await;
        }
        // Actions are done in order: with this one the others are done as well.
        station.refused(json!({"type": "logout_sessions"})).await;
        station.all_within(ms(100)).await;
        assert_eq!(station.view["body"]["using"], false, "{actions:?}");
        station.until("nobody", nobody).await;
    }

    // It ends as well when it is quiet for too long.
    sleep(ms(1100)).await;
    let opened = Instant::now();
    station.act(open.clone()).await;
    station.until("using", |v| v["body"]["using"] == true).await;
    station
        .until("timeout", |v| v["body"]["using"] == false)
        .await;
    assert!(opened.elapsed() >= ms(1500), "{:?}", opened.elapsed());
    station.until("nobody", nobody).await;

    // `wall` has all of this still to read.
    wall.all_within(ms(200)).await;
    assert!(nobody(&wall.view), "{}", wall.view);

    // Closing the page ends it as well.
    station.act(open).await;
    wall.until("watching", watching).await;
    drop(station);
    wall.until("nobody", nobody).await;
}

#[tokio::test]
async fn use_open_again_keeps_using() {
    let app = app_with(|t| t.use_timeout = ms(3000)).await;
    let (_, cookie) = app.paired_device(ViewName::Security);
    let mut station = Page::open(&app, "device", &cookie).await;
    let start = Instant::now();
    station.act(json!({"type": "use_open"})).await;
    station.until("using", |v| v["body"]["using"] == true).await;
    station.all_within(ms(1500)).await;
    station.act(json!({"type": "use_open"})).await;
    // Past the end of the first one, and well before the end of the second.
    station
        .all_within(ms(3700).saturating_sub(start.elapsed()))
        .await;
    assert_eq!(station.view["body"]["using"], true);
    station
        .until("timeout", |v| v["body"]["using"] == false)
        .await;
}

#[tokio::test]
async fn replaced_station_stops_using() {
    let app = app().await;
    let (_, cookie) = app.paired_device(ViewName::Security);
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let mut old = Page::open(&app, "device", &cookie).await;
    old.act(json!({"type": "use_open"})).await;
    gm.until("watching", |v| v["watching"] == true).await;

    let mut new = Page::open(&app, "device", &cookie).await;
    assert_eq!(old.end().await, Some(4409));
    assert_eq!(new.view["body"]["using"], false);
    gm.until("nobody", |v| v["watching"] == false).await;
    new.act(json!({"type": "use_open"})).await;
    gm.until("watching again", |v| v["watching"] == true).await;
}

#[tokio::test]
async fn gm_session_expiry_closes_socket() {
    let app = app_with(|t| t.gm_session_ttl = ms(2000)).await;
    let cookie = app.gm_session().await;
    let mut gm = Page::open(&app, "gm", &cookie).await;
    assert_eq!(gm.view["kind"], "gm");
    // Using it does not make it longer.
    gm.act(json!({"type": "set_room", "slot": 1, "room": "Hall"}))
        .await;
    assert_eq!(gm.end().await, Some(4401));
    // The page that comes back is not the GM any more.
    let again = Page::open(&app, "gm", &cookie).await;
    assert_eq!(again.view["kind"], "hello");
}

/// `aui-server set-pin` is another process, so nobody tells the hub.
#[tokio::test]
async fn sessions_deleted_elsewhere() {
    let app = app().await;
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    app.ctx.storage.delete_gm_sessions_except("");
    assert_eq!(gm.end().await, Some(4401));
}

#[tokio::test]
async fn slow_client_is_dropped() {
    let app = app_with(|t| t.blocked_send = ms(3000)).await;
    let (slow, slow_cookie) = app.paired_device(ViewName::Spectator);
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let _not_reading = Page::open(&app, "device", &slow_cookie).await;
    let mut screen = Page::open(&app, "device", &cookie).await;
    // More than the network takes in.
    let params = BTreeMap::from([("text".to_owned(), "x".repeat(1 << 20))]);
    for _ in 0..40 {
        let (code, params) = ("test".into(), params.clone());
        let event = Event::Toast(ToastEvent { code, params });
        app.ctx
            .hub
            .send_event(Target::Device(slow.id.clone()), event);
    }
    sleep(ms(200)).await;
    let start = Instant::now();
    set_volume(&app, 1);
    app.ctx.hub.notify(Scope::All);
    screen.until("volume", |v| v["volume"] == 1).await;
    // It is still blocked, and nobody waited for it.
    assert!(app.ctx.hub.device_online(&slow.id));
    while app.ctx.hub.device_online(&slow.id) {
        assert!(start.elapsed() < DEADLINE);
        sleep(ms(10)).await;
    }
}

#[tokio::test]
async fn shutdown_closes_sockets() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Security);
    let mut screen = Page::open(&app, "device", &cookie).await;
    let mut gm = Page::open(&app, "gm", &app.gm_session().await).await;
    let (_, screen_end, gm_end) = tokio::join!(shutdown(&app.ctx), screen.end(), gm.end());
    assert_eq!((screen_end, gm_end), (Some(1012), Some(1012)));
    assert!(!app.ctx.hub.device_online(&device.id));
    // Too late: it is told the same.
    let mut late = app.ws("device", &cookie).await.unwrap();
    let end = timeout(DEADLINE, late.next()).await.unwrap();
    assert!(
        matches!(&end, Some(Ok(Message::Close(Some(frame)))) if u16::from(frame.code) == 1012),
        "{end:?}"
    );
}
