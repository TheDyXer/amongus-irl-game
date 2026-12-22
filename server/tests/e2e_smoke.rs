//! One evening in short: two phones, a game master and a TV, over HTTP and WebSockets only.

mod common;

use std::time::Duration;

use common::{PIN, Ws, fake_cam, test_app_with};
use futures_util::{SinkExt, StreamExt};
use reqwest::Response;
use reqwest::header::SET_COOKIE;
use serde_json::{Value, json};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

/// For one step. Only a broken server reaches it.
const DEADLINE: Duration = Duration::from_secs(20);

/// The part of `Set-Cookie` that a browser sends back.
fn cookie(response: &Response) -> String {
    let whole = response.headers()[SET_COOKIE].to_str().unwrap();
    whole.split(';').next().unwrap().to_owned()
}

async fn act(page: &mut Ws, action: Value) {
    let message = json!({"t": "act", "a": action}).to_string();
    page.send(Message::text(message)).await.unwrap();
}

/// Waits until `/ws` shows a view like this, and returns it. A refused action fails the test.
async fn until(page: &mut Ws, what: &str, is_it: impl Fn(&Value) -> bool) -> Value {
    let search = async {
        loop {
            let message = page.next().await.expect("closed").unwrap();
            let mut message: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            assert_ne!(message["t"], "error", "{what}: {message}");
            if message["t"] == "state" && is_it(&message["v"]) {
                return message["v"].take();
            }
        }
    };
    let found = timeout(DEADLINE, search).await;
    found.unwrap_or_else(|_| panic!("never: {what}"))
}

/// Reads frames until every one of `slots` had five, and checks that `seq` rises in each.
async fn rising_frames(cams: &mut Ws, slots: &[u8]) {
    let mut seen = [(0, 0); 5]; // by slot: how many, the last seq
    let read = async {
        while slots.iter().any(|&slot| seen[slot as usize].0 < 5) {
            let Message::Binary(data) = cams.next().await.expect("closed").unwrap() else {
                continue;
            };
            let seq = u32::from_be_bytes(data[4..8].try_into().unwrap());
            let (count, last) = &mut seen[data[1] as usize];
            assert!(seq > *last, "slot {}: {seq} after {last}", data[1]);
            assert!(data[12..].starts_with(&[0xFF, 0xD8]), "not a JPEG");
            (*count, *last) = (*count + 1, seq);
        }
    };
    let done = timeout(DEADLINE, read).await;
    done.unwrap_or_else(|_| panic!("too few frames for {slots:?}: {seen:?}"));
}

/// Slot, room and status of every window.
fn tiles(view: &Value) -> Value {
    let tiles = view["body"]["monitor"]["tiles"].as_array();
    let short = |tile: &Value| json!([tile["slot"], tile["room"], tile["status"]]);
    tiles.into_iter().flatten().map(short).collect()
}

#[tokio::test]
async fn two_phones_a_gm_and_a_tv() {
    // The pages here send no pings, and do not read all the time.
    let app = test_app_with(|timings| {
        timings.ws_ping_timeout = DEADLINE * 10;
        timings.blocked_send = DEADLINE;
    })
    .await;
    let static_dir = &app.ctx.config.static_dir;
    std::fs::create_dir_all(static_dir).unwrap();
    std::fs::write(static_dir.join("index.html"), "<title>index</title>").unwrap();
    let index = app.get("/").send().await.unwrap();
    assert_eq!(index.status(), 200);
    assert_eq!(index.text().await.unwrap(), "<title>index</title>");

    // The first login of the GM.
    let setup_token = std::fs::read_to_string(app.ctx.config.data_dir.join("setup-token")).unwrap();
    let setup = json!({"pin": PIN, "setup_token": setup_token.trim()}).to_string();
    let setup = app.post("/api/gm/setup", &setup).send().await.unwrap();
    assert_eq!(setup.status(), 204);
    let mut gm = app.ws("gm", &cookie(&setup)).await.unwrap();

    let phones = (fake_cam("Phone 1").await, fake_cam("Phone 2").await);
    for (slot, port, room) in [
        (1, phones.0.port(), "Hall"),
        (2, phones.1.port(), "Kitchen"),
    ] {
        let phone =
            json!({"type": "add_manual_phone", "host": "127.0.0.1", "port": port, "slot": slot});
        act(&mut gm, phone).await;
        act(
            &mut gm,
            json!({"type": "set_room", "slot": slot, "room": room}),
        )
        .await;
    }
    until(&mut gm, "both phones live", |v| {
        v["cams"][0]["signal"] == "live" && v["cams"][1]["signal"] == "live"
    })
    .await;

    // The TV pairs.
    act(
        &mut gm,
        json!({"type": "set_pairing_open", "open": true, "seconds": 60}),
    )
    .await;
    until(&mut gm, "open window", |v| {
        v["pairing_open_until"].is_number()
    })
    .await;
    let start = app.post("/api/pair/start", "{}").send().await.unwrap();
    let tv_cookie = cookie(&start);
    let start: Value = serde_json::from_str(&start.text().await.unwrap()).unwrap();
    assert_eq!(start["status"], "pending", "{start}");
    let mut tv = app.ws("device", &tv_cookie).await.unwrap();
    let code = start["code"].clone();
    until(&mut tv, "the code", |v| v["code"] == code).await;
    act(
        &mut gm,
        json!({"type": "approve_pairing", "code": code, "view": "spectator"}),
    )
    .await;
    let both = json!([[1, "HALL", "live"], [2, "KITCHEN", "live"]]);
    let screen = until(&mut tv, "both windows", |v| tiles(v) == both).await;
    assert_eq!(screen["body"]["view"], "spectator");

    let mut cams = app.ws_cams("device", &tv_cookie).await.unwrap();
    let sub = json!({"t": "sub", "slots": [1, 2], "fps": 30}).to_string();
    cams.send(Message::text(sub)).await.unwrap();
    rising_frames(&mut cams, &[1, 2]).await;

    // A phone goes away: static first, then its window closes.
    timeout(DEADLINE, phones.1.stop()).await.unwrap();
    let lost = json!([[1, "HALL", "live"], [2, "KITCHEN", "lost"]]);
    until(&mut tv, "a lost window", |v| tiles(v) == lost).await;
    let one = json!([[1, "HALL", "live"]]);
    until(&mut tv, "one window", |v| tiles(v) == one).await;

    act(
        &mut gm,
        json!({"type": "revoke_device", "device_id": screen["device"]["id"]}),
    )
    .await;
    let end = async {
        loop {
            match cams.next().await {
                Some(Ok(Message::Close(frame))) => return frame.map(|frame| frame.code.into()),
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return None,
            }
        }
    };
    let end: Option<u16> = timeout(DEADLINE, end).await.expect("it stays open");
    assert_eq!(end, Some(4403));
    until(&mut tv, "pairing again", |v| v["kind"] == "pairing").await;

    timeout(DEADLINE, phones.0.stop()).await.unwrap();
}
