//! `/ws/cams` and `/cam/{slot}.mjpg` over real sockets. Most tests write into the frame buffers
//! themselves; only one needs a (fake) phone.

mod common;

use std::sync::Arc;
use std::time::Duration;

use aui_server::cams::buffer::FrameBuffer;
use aui_server::cams::mjpeg::{MjpegParser, parse_boundary};
use aui_server::config::Timings;
use aui_server::game::{Actor, Cmd};
use aui_server::hub::Role;
use aui_server::shutdown;
use aui_server::wire::{FRAME_VERSION, GamePhaseName, SetSettings, UpdateDevice, ViewName};
use bytes::Bytes;
use common::{TestApp, Ws, fake_cam, test_app_with};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{CONTENT_TYPE, COOKIE};
use serde_json::{Value, json};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use tokio_tungstenite::tungstenite::{self, Message};

/// Far more than any wait here needs; only a broken server reaches it.
const DEADLINE: Duration = Duration::from_secs(20);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Nobody is closed for being quiet or slow, unless `change` says so.
async fn app_with(change: impl FnOnce(&mut Timings)) -> TestApp {
    test_app_with(|timings| {
        timings.ws_ping_timeout = DEADLINE * 2;
        timings.anon_idle = DEADLINE * 2;
        timings.use_timeout = DEADLINE * 2;
        timings.blocked_send = DEADLINE;
        change(timings);
    })
    .await
}

async fn app() -> TestApp {
    app_with(|_| {}).await
}

fn jpeg(text: &str) -> Bytes {
    [b"\xFF\xD8", text.as_bytes(), b"\xFF\xD9"].concat().into()
}

/// New frames in these slots until it is dropped.
fn feed(app: &TestApp, slots: &[u8], every: Duration) -> JoinSet<()> {
    let buffers: Vec<Arc<FrameBuffer>> = slots.iter().map(|&s| app.ctx.cams.buffer(s)).collect();
    let mut task = JoinSet::new();
    task.spawn(async move {
        loop {
            for buffer in &buffers {
                buffer.publish(jpeg("feed"));
            }
            sleep(every).await;
        }
    });
    task
}

#[derive(Debug)]
struct Frame {
    slot: u8,
    r#gen: u16,
    seq: u32,
    age_ms: u32,
    jpeg: Bytes,
}

#[derive(Debug)]
enum Got {
    Frame(Frame),
    Heartbeat,
    /// The close code, or `None` when the connection just broke.
    End(Option<u16>),
}

/// A page that shows cameras.
struct Viewer {
    ws: Ws,
}

impl Viewer {
    async fn open(app: &TestApp, role: &str, cookie: &str) -> Viewer {
        let ws = app.ws_cams(role, cookie).await.unwrap();
        Viewer { ws }
    }

    /// Opens it and asks for `slots`.
    async fn watch(app: &TestApp, role: &str, cookie: &str, slots: &[u8]) -> Viewer {
        let mut viewer = Viewer::open(app, role, cookie).await;
        viewer.sub(slots, 30).await;
        viewer
    }

    async fn sub(&mut self, slots: &[u8], fps: u32) {
        let sub = json!({"t": "sub", "slots": slots, "fps": fps});
        self.send(Message::text(sub.to_string())).await;
    }

    async fn send(&mut self, message: Message) {
        self.ws.send(message).await.unwrap();
    }

    async fn next(&mut self) -> Got {
        let message = timeout(DEADLINE, self.ws.next()).await;
        match message.expect("no message and no close") {
            Some(Ok(Message::Binary(data))) => {
                assert_eq!(data[0], FRAME_VERSION);
                Got::Frame(Frame {
                    slot: data[1],
                    r#gen: u16::from_be_bytes(data[2..4].try_into().unwrap()),
                    seq: u32::from_be_bytes(data[4..8].try_into().unwrap()),
                    age_ms: u32::from_be_bytes(data[8..12].try_into().unwrap()),
                    jpeg: data.slice(12..),
                })
            }
            Some(Ok(Message::Text(text))) => {
                let message: Value = serde_json::from_str(&text).unwrap();
                assert!(message["now"].is_u64(), "{message}");
                assert_eq!(message, json!({"t": "hb", "now": message["now"]}));
                Got::Heartbeat
            }
            Some(Ok(Message::Close(frame))) => Got::End(frame.map(|frame| frame.code.into())),
            Some(Ok(other)) => panic!("{other:?}"),
            Some(Err(_)) | None => Got::End(None),
        }
    }

    /// Waits for the next frame.
    async fn frame(&mut self) -> Frame {
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < DEADLINE, "no frame");
            match self.next().await {
                Got::Frame(frame) => return frame,
                Got::Heartbeat => {}
                Got::End(code) => panic!("closed: {code:?}"),
            }
        }
    }

    /// Everything that comes within `time`, up to the end.
    async fn all_within(&mut self, time: Duration) -> Vec<Got> {
        let mut all = Vec::new();
        let _ = timeout(time, async {
            // A closed socket answers at once, every time: without this the list would grow for ever.
            while !matches!(all.last(), Some(Got::End(_))) {
                all.push(self.next().await);
                assert!(all.len() < 1000, "a flood of messages");
            }
        })
        .await;
        all
    }

    async fn frames_within(&mut self, time: Duration) -> Vec<Frame> {
        let all = self.all_within(time).await.into_iter();
        let frames = all.filter_map(|got| match got {
            Got::Frame(frame) => Some(frame),
            Got::Heartbeat => None,
            Got::End(code) => panic!("closed: {code:?}"),
        });
        frames.collect()
    }

    /// The socket is open and gets no frames. What is under way may still come before.
    async fn quiet(&mut self) {
        self.all_within(ms(500)).await;
        let all = self.all_within(ms(800)).await;
        assert!(
            !all.is_empty() && all.iter().all(|got| matches!(got, Got::Heartbeat)),
            "{all:?}"
        );
    }

    /// Waits for the end.
    async fn end(&mut self) -> Option<u16> {
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < DEADLINE, "it stays open");
            if let Got::End(code) = self.next().await {
                return code;
            }
        }
    }
}

/// An action on `/ws`.
async fn act(page: &mut Ws, action: Value) {
    let message = json!({"t": "act", "a": action}).to_string();
    page.send(Message::text(message)).await.unwrap();
}

/// Waits until `/ws` shows a view like this.
async fn until(page: &mut Ws, what: &str, is_it: impl Fn(&Value) -> bool) {
    let search = async {
        loop {
            let message = page.next().await.expect("closed").unwrap();
            let message: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            if message["t"] == "state" && is_it(&message["v"]) {
                return;
            }
        }
    };
    let found = timeout(DEADLINE, search).await;
    found.unwrap_or_else(|_| panic!("never: {what}"));
}

fn status_of(result: Result<Ws, tungstenite::Error>) -> u16 {
    match result {
        Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(error) => panic!("not an HTTP answer: {error}"),
        Ok(_) => 101,
    }
}

fn set_cams_enabled(app: &TestApp, on: bool) {
    app.ctx.storage.update_settings(&SetSettings {
        lang: None,
        volume: None,
        cams_enabled: Some(on),
        torch_blink: None,
    });
    app.ctx.hub.reauth_all();
}

fn update_device(app: &TestApp, id: &str, change: Value) {
    let mut patch = json!({"device_id": id});
    let fields = change.as_object().unwrap().clone();
    patch.as_object_mut().unwrap().extend(fields);
    let patch: UpdateDevice = serde_json::from_value(patch).unwrap();
    app.ctx.storage.update_device(id, &patch).unwrap();
    app.ctx.hub.reauth_device(id);
}

/// All the way from a phone.
#[tokio::test]
async fn spectator_gets_frames() {
    let app = app().await;
    let phone = fake_cam("Phone 1").await;
    let added = app
        .ctx
        .cams
        .add_manual("127.0.0.1", phone.port(), Some(2))
        .await;
    added.unwrap();
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1, 2, 3, 4]).await;
    let mut last = 0;
    for _ in 0..5 {
        let frame = viewer.frame().await;
        let r#gen = app.ctx.cams.buffer(2).r#gen();
        assert_eq!((frame.slot, frame.r#gen), (2, r#gen));
        assert!(frame.seq > last, "{} after {last}", frame.seq);
        assert!(frame.age_ms < 2000, "{}", frame.age_ms);
        assert!(frame.jpeg.starts_with(&[0xFF, 0xD8]) && frame.jpeg.ends_with(&[0xFF, 0xD9]));
        last = frame.seq;
    }
    phone.stop().await;
}

#[tokio::test]
async fn security_only_while_using() {
    let app = app().await;
    let (_, cookie) = app.paired_device(ViewName::Security);
    let (_, other) = app.paired_device(ViewName::Security);
    let _feed = feed(&app, &[1], ms(20));
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1]).await;
    let mut page = app.ws("device", &cookie).await.unwrap();
    let mut other = app.ws("device", &other).await.unwrap();
    // Another station does not count.
    act(&mut other, json!({"type": "use_open"})).await;
    until(&mut other, "using", |v| v["body"]["using"] == true).await;
    viewer.quiet().await;

    // The second time without a new `sub`.
    for _ in 0..2 {
        act(&mut page, json!({"type": "use_open"})).await;
        viewer.frame().await;
        act(&mut page, json!({"type": "use_close"})).await;
        until(&mut page, "not using", |v| v["body"]["using"] == false).await;
        viewer.quiet().await;
    }

    // Closing the monitor's page ends it as well.
    act(&mut page, json!({"type": "use_open"})).await;
    viewer.frame().await;
    drop(page);
    viewer.quiet().await;
}

#[tokio::test]
async fn use_timeout_stops_frames() {
    let use_timeout = ms(2000);
    let app = app_with(|t| t.use_timeout = use_timeout).await;
    let (_, cookie) = app.paired_device(ViewName::Security);
    let _feed = feed(&app, &[1], ms(20));
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1]).await;
    let mut page = app.ws("device", &cookie).await.unwrap();
    let start = Instant::now();
    act(&mut page, json!({"type": "use_open"})).await;
    viewer.frame().await;
    until(&mut page, "using", |v| v["body"]["using"] == true).await;
    until(&mut page, "timeout", |v| v["body"]["using"] == false).await;
    assert!(start.elapsed() >= use_timeout, "{:?}", start.elapsed());
    viewer.quiet().await;
}

#[tokio::test]
async fn who_is_refused() {
    let app = app().await;
    let gm = app.gm_session().await;
    let (_, spectator) = app.paired_device(ViewName::Spectator);
    let (revoked, revoked_cookie) = app.paired_device(ViewName::Spectator);
    app.ctx.storage.delete_device(&revoked.id);
    // It could be one of ours, but nobody got it.
    let unknown = format!("aui_gm={}", "A".repeat(43));

    for origin in ["http://evil:8000", "null", &app.ctx.config.public_url] {
        // Also with a bad cookie: nobody learns from here whether it is known.
        for cookie in [&gm, ""] {
            let answer = app.connect(origin, "/ws/cams?as=gm", cookie).await;
            assert_eq!(status_of(answer), 403, "{origin}");
        }
    }
    for (role, cookie) in [
        ("gm", ""),
        ("device", ""),
        ("gm", "aui_gm=short"),
        ("gm", &unknown),
        ("device", &revoked_cookie),
        // No role falls back to another one.
        ("gm", &spectator),
        ("device", &gm),
        // The players see no cameras.
        ("player", &gm),
    ] {
        let answer = app.ws_cams(role, cookie).await;
        assert_eq!(status_of(answer), 401, "{role} {cookie}");
    }
    assert_eq!(status_of(app.ws_cams("nobody", &gm).await), 400);

    for view in [ViewName::Comms, ViewName::Emergency] {
        let (_, cookie) = app.paired_device(view);
        let mut viewer = Viewer::open(&app, "device", &cookie).await;
        assert_eq!(viewer.end().await, Some(4403), "{view:?}");
    }

    let _feed = feed(&app, &[3], ms(20));
    let mut viewer = Viewer::watch(&app, "gm", &gm, &[3]).await;
    assert_eq!(viewer.frame().await.slot, 3);
}

#[tokio::test]
async fn sub_rules() {
    let app = app().await;
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let _feed = feed(&app, &[1, 2], ms(20));

    let mut viewer = Viewer::open(&app, "device", &cookie).await;
    // Nothing before the first `sub`, but the heartbeat.
    viewer.quiet().await;
    let start = Instant::now();
    for _ in 0..5 {
        assert!(matches!(viewer.next().await, Got::Heartbeat));
    }
    // One of them may have been waiting.
    assert!(start.elapsed() >= ms(600), "{:?}", start.elapsed());

    viewer.sub(&[2, 2], 30).await;
    for _ in 0..5 {
        assert_eq!(viewer.frame().await.slot, 2);
    }
    // The frames do not push the heartbeat away.
    let all = viewer.all_within(ms(1000)).await;
    assert!(all.iter().any(|got| matches!(got, Got::Heartbeat)));
    viewer.sub(&[], 30).await;
    viewer.quiet().await;
    viewer.sub(&[1], 30).await;
    assert_eq!(viewer.frame().await.slot, 1);

    for bad in [
        "",
        "{",
        "null",
        r#"{"t":"ping"}"#,
        r#"{"t":"sub"}"#,
        r#"{"t":"sub","slots":[0]}"#,
        r#"{"t":"sub","slots":[5]}"#,
        r#"{"t":"sub","slots":[1],"fps":0}"#,
        r#"{"t":"sub","slots":[1],"fps":31}"#,
        r#"{"t":"sub","slots":[1],"more":1}"#,
        r#"["sub",[1],30]"#,
    ] {
        let mut viewer = Viewer::open(&app, "device", &cookie).await;
        viewer.send(Message::text(bad)).await;
        assert_eq!(viewer.end().await, Some(4400), "{bad}");
    }
    let mut viewer = Viewer::open(&app, "device", &cookie).await;
    viewer.send(Message::binary(vec![1])).await;
    assert_eq!(viewer.end().await, Some(4400));

    let mut viewer = Viewer::open(&app, "device", &cookie).await;
    let sub = Message::text(r#"{"t":"sub","slots":[]}"#);
    for _ in 0..21 {
        viewer.ws.feed(sub.clone()).await.unwrap();
    }
    viewer.ws.flush().await.unwrap();
    assert_eq!(viewer.end().await, Some(1008));
}

#[tokio::test]
async fn latest_only() {
    let app = app().await;
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1]).await;
    let buffer = app.ctx.cams.buffer(1);
    buffer.publish(jpeg("0"));
    assert_eq!(viewer.frame().await.jpeg, jpeg("0"));
    // Once right after a frame, and once when the next one is long due.
    for (pause, last) in [(0, "a9"), (300, "b9")] {
        sleep(ms(pause)).await;
        for n in 0..10 {
            buffer.publish(jpeg(&format!("{}{n}", &last[..1])));
        }
        assert_eq!(viewer.frame().await.jpeg, jpeg(last));
    }
    let more = viewer.frames_within(ms(300)).await;
    assert!(more.is_empty(), "{more:?}");
}

#[tokio::test]
async fn age_is_that_of_the_sending() {
    let app = app().await;
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let mut viewer = Viewer::open(&app, "device", &cookie).await;
    app.ctx.cams.buffer(1).publish(jpeg("old"));
    sleep(ms(300)).await;
    viewer.sub(&[1], 30).await;
    let age = viewer.frame().await.age_ms;
    assert!((300..2000).contains(&age), "{age}");
}

#[tokio::test]
async fn revoke_closes_within_a_second() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Spectator);
    let _feed = feed(&app, &[1], ms(20));
    let mut gm = app.ws("gm", &app.gm_session().await).await.unwrap();
    let mut page = app.ws("device", &cookie).await.unwrap();
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1]).await;
    viewer.frame().await;

    let start = Instant::now();
    act(
        &mut gm,
        json!({"type": "revoke_device", "device_id": device.id}),
    )
    .await;
    assert_eq!(viewer.end().await, Some(4403));
    assert!(start.elapsed() < ms(1000), "{:?}", start.elapsed());
    until(&mut page, "pairing", |v| v["kind"] == "pairing").await;
}

#[tokio::test]
async fn view_change_ends_the_right() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Spectator);
    let _feed = feed(&app, &[1], ms(20));
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1]).await;
    viewer.frame().await;
    // A Security station keeps the socket, but it is not using the cameras.
    update_device(&app, &device.id, json!({"view": "security"}));
    viewer.quiet().await;
    update_device(&app, &device.id, json!({"view": "spectator"}));
    viewer.frame().await;
    update_device(&app, &device.id, json!({"view": "comms"}));
    assert_eq!(viewer.end().await, Some(4403));
}

#[tokio::test]
async fn gm_session_end_closes() {
    let app = app_with(|t| t.gm_session_ttl = ms(3000)).await;
    let _feed = feed(&app, &[1], ms(20));
    let cookie = app.gm_session().await;
    let mut viewer = Viewer::watch(&app, "gm", &cookie, &[1]).await;
    viewer.frame().await;
    let logout = app.post("/api/gm/logout", "{}").header(COOKIE, &cookie);
    assert_eq!(logout.send().await.unwrap().status(), 204);
    assert_eq!(viewer.end().await, Some(4401));

    // It ends by itself.
    let cookie = app.gm_session().await;
    let mut viewer = Viewer::watch(&app, "gm", &cookie, &[1]).await;
    viewer.frame().await;
    assert_eq!(viewer.end().await, Some(4401));
}

#[tokio::test]
async fn logout_sessions_closes_the_others() {
    let app = app().await;
    let _feed = feed(&app, &[1], ms(20));
    let (old, new) = (app.gm_session().await, app.gm_session().await);
    let mut other = Viewer::watch(&app, "gm", &old, &[1]).await;
    let mut own = Viewer::watch(&app, "gm", &new, &[1]).await;
    other.frame().await;
    let mut page = app.ws("gm", &new).await.unwrap();
    act(&mut page, json!({"type": "logout_sessions"})).await;
    assert_eq!(other.end().await, Some(4401));
    own.all_within(ms(200)).await;
    own.frame().await;
}

#[tokio::test]
async fn max_fps_respected() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Spectator);
    update_device(&app, &device.id, json!({"max_fps": 5}));
    let _feed = feed(&app, &[1], ms(10));
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1]).await;
    let count = viewer.frames_within(ms(2000)).await.len();
    assert!((8..=12).contains(&count), "{count}");

    // At once for the open socket.
    update_device(&app, &device.id, json!({"max_fps": 30}));
    let count = viewer.frames_within(ms(2000)).await.len();
    assert!(count > 20, "{count}");
    // Fewer when the page wants fewer.
    viewer.sub(&[1], 5).await;
    let count = viewer.frames_within(ms(2000)).await.len();
    assert!((8..=13).contains(&count), "{count}");
}

#[tokio::test]
async fn slow_client_is_cut() {
    let blocked_send = ms(2000);
    let app = app_with(|t| t.blocked_send = blocked_send).await;
    let (_, slow) = app.paired_device(ViewName::Spectator);
    let (_, cookie) = app.paired_device(ViewName::Spectator);
    let mut slow = Viewer::watch(&app, "device", &slow, &[1, 3, 4]).await;
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[2]).await;
    // All other places of this address: `admit` tells when the slow one is gone.
    let mut others = Vec::new();
    for _ in 0..6 {
        others.push(app.ws("gm", "").await.unwrap());
    }
    let small = app.ctx.cams.buffer(2);
    small.publish(jpeg("first"));
    viewer.frame().await;

    let start = Instant::now();
    let big = Bytes::from(vec![0; 1 << 20]);
    let (mut published, mut received) = (0, 0);
    while !app.ctx.hub.admit([127, 0, 0, 1].into(), Role::Gm) {
        assert!(start.elapsed() < DEADLINE, "the slow one is still there");
        // More than the network takes in.
        for slot in [1, 3, 4] {
            app.ctx.cams.buffer(slot).publish(big.clone());
        }
        small.publish(jpeg("next"));
        published += 1;
        received += viewer.frames_within(ms(100)).await.len();
    }
    assert!(start.elapsed() >= blocked_send, "{:?}", start.elapsed());
    received += viewer.frames_within(ms(200)).await.len();
    assert!(received * 10 >= published * 8, "{received} of {published}");
    // What the network had taken in, and no close frame.
    assert_eq!(slow.end().await, None);
}

#[tokio::test]
async fn newer_replaces_older() {
    let app = app().await;
    let gm = app.gm_session().await;
    let (_, device) = app.paired_device(ViewName::Spectator);
    let _feed = feed(&app, &[1], ms(20));
    for (role, cookie) in [("gm", &gm), ("device", &device)] {
        let mut old = Viewer::watch(&app, role, cookie, &[1]).await;
        old.frame().await;
        let mut new = Viewer::watch(&app, role, cookie, &[1]).await;
        assert_eq!(old.end().await, Some(4409));
        new.frame().await;
    }
}

/// The two sockets of one page leave each other alone.
#[tokio::test]
async fn camera_socket_is_no_page() {
    let app = app().await;
    let (device, cookie) = app.paired_device(ViewName::Spectator);
    let _feed = feed(&app, &[1], ms(20));
    let mut viewer = Viewer::watch(&app, "device", &cookie, &[1]).await;
    viewer.frame().await;
    assert!(!app.ctx.hub.device_online(&device.id));

    let mut page = app.ws("device", &cookie).await.unwrap();
    until(&mut page, "view", |v| v["kind"] == "screen").await;
    assert!(app.ctx.hub.device_online(&device.id));
    viewer.frame().await;
    // A view and an event for this device: `Viewer::next` would stumble over them.
    let event = serde_json::from_value(json!({"type": "paired", "view": "spectator"})).unwrap();
    let target = aui_server::hub::Target::Device(device.id.clone());
    app.ctx.hub.send_event(target, event);
    app.ctx.hub.notify(aui_server::hub::Scope::All);
    assert!(!viewer.frames_within(ms(300)).await.is_empty());

    page.close(None).await.unwrap();
    let start = Instant::now();
    while app.ctx.hub.device_online(&device.id) {
        assert!(start.elapsed() < DEADLINE);
        sleep(ms(5)).await;
    }
    viewer.frame().await;
}

#[tokio::test]
async fn camera_sockets_count_toward_the_cap() {
    let app = app().await;
    let mut viewers = Vec::new();
    for _ in 0..8 {
        let (_, cookie) = app.paired_device(ViewName::Spectator);
        viewers.push(Viewer::open(&app, "device", &cookie).await);
    }
    let gm = app.gm_session().await;
    let start = Instant::now();
    // The last of them registers a moment after its handshake.
    while app.ctx.hub.admit([127, 0, 0, 1].into(), Role::Gm) {
        assert!(start.elapsed() < DEADLINE);
        sleep(ms(5)).await;
    }
    assert_eq!(status_of(app.ws_cams("gm", &gm).await), 429);
    assert_eq!(status_of(app.ws("gm", &gm).await), 429);
    assert_eq!(status_of(app.ws_cams("gm", "").await), 401);
}

#[tokio::test]
async fn cams_off_stops_frames() {
    let app = app().await;
    let gm = app.gm_session().await;
    let (_, device) = app.paired_device(ViewName::Spectator);
    let _feed = feed(&app, &[1], ms(20));
    let mut screen = Viewer::watch(&app, "device", &device, &[1]).await;
    let mut gm = Viewer::watch(&app, "gm", &gm, &[1]).await;
    screen.frame().await;
    gm.frame().await;
    set_cams_enabled(&app, false);
    tokio::join!(screen.quiet(), gm.quiet());
    set_cams_enabled(&app, true);
    screen.frame().await;
    gm.frame().await;
}

/// The monitors show "comms down" or the meeting then. Only the GM still sees the cameras.
#[tokio::test]
async fn game_stops_frames() {
    let app = app().await;
    let gm = app.gm_session().await;
    let (_, wall) = app.paired_device(ViewName::Spectator);
    let (_, station) = app.paired_device(ViewName::Security);
    let play = |cmd| app.ctx.game.apply(&app.ctx, cmd).unwrap();
    for (number, color) in (1..).zip(["red", "blue", "green", "pink"]) {
        let id = app.player(&format!("P{number}"), color).await.id;
        play(Cmd::LinkBadge {
            id,
            badge: Some(number),
        });
    }
    play(Cmd::Start);

    let _feed = feed(&app, &[1], ms(20));
    let mut page = app.ws("device", &station).await.unwrap();
    act(&mut page, json!({"type": "use_open"})).await;
    let mut wall = Viewer::watch(&app, "device", &wall, &[1]).await;
    let mut station = Viewer::watch(&app, "device", &station, &[1]).await;
    let mut gm = Viewer::watch(&app, "gm", &gm, &[1]).await;
    // Also during the reveal.
    for viewer in [&mut wall, &mut station, &mut gm] {
        viewer.frame().await;
    }
    let start = Instant::now();
    while app.game().phase != GamePhaseName::Playing {
        assert!(start.elapsed() < DEADLINE, "the reveal does not end");
        sleep(ms(50)).await;
    }
    play(Cmd::Sabotage { by: Actor::Gm });
    tokio::join!(wall.quiet(), station.quiet());
    play(Cmd::CallMeeting { caller: None });
    play(Cmd::CommsFixed { by: Actor::Gm });
    tokio::join!(wall.quiet(), station.quiet());
    gm.frame().await;
    play(Cmd::NewLobby);
    wall.frame().await;
    station.frame().await;
}

#[tokio::test]
async fn shutdown_closes_camera_sockets() {
    let app = app().await;
    let gm = app.gm_session().await;
    let _feed = feed(&app, &[1], ms(20));
    let mut viewer = Viewer::watch(&app, "gm", &gm, &[1]).await;
    viewer.frame().await;
    let start = Instant::now();
    let ((), end) = tokio::join!(shutdown(&app.ctx), viewer.end());
    assert_eq!(end, Some(1012));
    assert!(start.elapsed() < ms(4000), "{:?}", start.elapsed());
}

mod mjpg {
    use super::*;

    #[tokio::test]
    async fn gm_only() {
        let app = app().await;
        let gm = app.gm_session().await;
        let (_, device) = app.paired_device(ViewName::Spectator);
        let get = |path: &str, cookie: &str| app.get(path).header(COOKIE, cookie).send();
        for cookie in ["", &device] {
            assert_eq!(get("/cam/1.mjpg", cookie).await.unwrap().status(), 401);
        }
        for path in ["0.mjpg", "5.mjpg", "x.mjpg", "1", "1.jpg", "1.mjpg/x"] {
            let answer = get(&format!("/cam/{path}"), &gm).await.unwrap();
            assert_eq!(answer.status(), 404, "{path}");
        }

        let buffer = app.ctx.cams.buffer(1);
        buffer.publish(jpeg("one"));
        let mut response = get("/cam/1.mjpg", &gm).await.unwrap();
        assert_eq!(response.status(), 200);
        let content_type = response.headers()[CONTENT_TYPE].to_str().unwrap();
        assert_eq!(content_type, "multipart/x-mixed-replace; boundary=frame");
        let mut parser = MjpegParser::new(parse_boundary(content_type));
        for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
            if n > 0 {
                buffer.publish(jpeg(text));
            }
            let part = timeout(DEADLINE, response.chunk()).await.expect("no part");
            let part = part.unwrap().unwrap();
            let head = format!(
                "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                text.len() + 4
            );
            assert!(part.starts_with(head.as_bytes()), "{part:?}");
            assert_eq!(parser.feed(&part), [jpeg(text)]);
        }

        // Open and silent, also while a slot that had a picture is empty.
        let mut empty = get("/cam/2.mjpg", &gm).await.unwrap();
        assert_eq!(empty.status(), 200);
        buffer.bump_gen();
        for stream in [&mut empty, &mut response] {
            assert!(timeout(ms(300), stream.chunk()).await.is_err());
        }

        // It ends with the session.
        let logout = app.post("/api/gm/logout", "{}").header(COOKIE, &gm);
        assert_eq!(logout.send().await.unwrap().status(), 204);
        buffer.publish(jpeg("secret"));
        let end = timeout(DEADLINE, response.chunk()).await.expect("no end");
        assert_eq!(end.unwrap(), None);
    }

    #[tokio::test]
    async fn ends_on_shutdown() {
        let app = app().await;
        let gm = app.gm_session().await;
        let get = || app.get("/cam/1.mjpg").header(COOKIE, &gm).send();
        let mut open = get().await.unwrap();
        assert_eq!(open.status(), 200);
        let ((), end) = tokio::join!(shutdown(&app.ctx), timeout(ms(2000), open.chunk()));
        assert_eq!(end.expect("it stays open").unwrap(), None);
        // Too late: it ends at once.
        let mut late = get().await.unwrap();
        let end = timeout(ms(2000), late.chunk()).await;
        assert_eq!(end.expect("it stays open").unwrap(), None);
    }
}
