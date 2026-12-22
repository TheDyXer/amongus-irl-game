//! The camera relay against a fake phone and against raw sockets, in real time.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use aui_server::cams::buffer::FrameBuffer;
use aui_server::cams::relay::{Link, PhoneRelay, RelayStatus};
use aui_server::config::{Config, Timings};
use fake_droidcam::{FakeDroidCam, Options};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};

const LOCALHOST: &str = "127.0.0.1";
/// Far more than any wait here needs; only a broken relay reaches it.
const DEADLINE: Duration = Duration::from_secs(20);
const STREAM_HEAD: &str =
    "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=--dcmjpeg\r\n\r\n";
const PART: &[u8] = b"--dcmjpeg\r\nContent-Length: 4\r\n\r\n\xFF\xD8\xFF\xD9\r\n";

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Patient timeouts, so a slow machine never looks like a dead phone; each test shortens what it is about.
fn config(change: impl FnOnce(&mut Timings)) -> Arc<Config> {
    let mut config = Config::for_test(Path::new("unused"));
    config.video_size = "64x48".into();
    config.timings.cam_connect_timeout = DEADLINE;
    config.timings.cam_read_timeout = DEADLINE;
    config.timings.frame_watchdog = DEADLINE;
    change(&mut config.timings);
    Arc::new(config)
}

async fn fake() -> FakeDroidCam {
    let any_port = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    FakeDroidCam::start(Options::default(), any_port, false).await
}

fn spawn(port: u16, config: &Arc<Config>) -> PhoneRelay {
    PhoneRelay::spawn("test".into(), LOCALHOST.into(), port, config.clone())
}

async fn wait_for(
    changes: &mut watch::Receiver<RelayStatus>,
    what: &str,
    is_it: impl FnMut(&RelayStatus) -> bool,
) -> RelayStatus {
    let found = timeout(DEADLINE, changes.wait_for(is_it)).await;
    found
        .unwrap_or_else(|_| panic!("no {what}"))
        .unwrap()
        .clone()
}

async fn streaming(changes: &mut watch::Receiver<RelayStatus>) -> RelayStatus {
    wait_for(changes, "stream", |s| s.link == Link::Streaming).await
}

/// Waits for a frame newer than the ones `buffer` already has.
async fn new_frame(buffer: &FrameBuffer) {
    let before = buffer.latest().map_or(0, |frame| frame.seq);
    let mut frames = buffer.subscribe();
    let newer = frames.wait_for(|f| f.as_ref().is_some_and(|f| f.seq > before));
    drop(
        timeout(DEADLINE, newer)
            .await
            .expect("no new frame")
            .unwrap(),
    );
}

async fn listen() -> (TcpListener, u16) {
    let listener = TcpListener::bind((LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

/// The relay's next connection, with its request read.
async fn next_request(listener: &TcpListener) -> (TcpStream, Instant) {
    let (mut socket, _) = timeout(DEADLINE, listener.accept())
        .await
        .expect("no connection")
        .unwrap();
    let at = Instant::now();
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        assert_ne!(socket.read_buf(&mut request).await.unwrap(), 0);
    }
    assert!(request.starts_with(b"GET /video/64x48 HTTP/1.1\r\n"));
    (socket, at)
}

#[tokio::test]
async fn frames_arrive() {
    let phone = fake().await;
    let buffer = Arc::new(FrameBuffer::new(1));
    let relay = spawn(phone.port(), &config(|_| {}));
    relay.bind(Some(buffer.clone()));
    let mut changes = relay.changes();
    assert!(relay.status().link == Link::Connecting);

    let status = streaming(&mut changes).await;
    assert_eq!(status.error, None);
    new_frame(&buffer).await;
    new_frame(&buffer).await;
    let frame = buffer.latest().unwrap();
    assert!(frame.jpeg.starts_with(&[0xFF, 0xD8]) && frame.jpeg.ends_with(&[0xFF, 0xD9]));
    assert!(relay.status().last_frame.is_some());
    let status = wait_for(&mut changes, "frame rate", |s| s.fps > 0.0).await;
    assert!(status.fps < 30.0, "{}", status.fps);

    relay.stop().await;
    let seq = buffer.latest().unwrap().seq;
    sleep(ms(200)).await;
    assert_eq!(buffer.latest().unwrap().seq, seq);
    phone.stop().await;
}

#[tokio::test]
async fn busy() {
    let phone = fake().await;
    phone.set_busy(true);
    let relay = spawn(phone.port(), &config(|_| {}));
    let mut changes = relay.changes();
    let status = wait_for(&mut changes, "busy", |s| s.link != Link::Connecting).await;
    assert!(status.link == Link::Busy);
    assert_eq!(status.error, Some("err.cam_busy"));

    phone.set_busy(false);
    // The alert stays up until the phone answers, it does not flicker with every retry.
    let status = wait_for(&mut changes, "stream", |s| s.link != Link::Busy).await;
    assert!(status.link == Link::Streaming);
    assert_eq!(status.error, None);
}

#[tokio::test]
async fn self_busy_stays_connecting() {
    let phone = fake().await;
    let config = config(|t| {
        t.frame_watchdog = ms(300);
        t.self_busy_window = ms(2000);
    });
    let relay = spawn(phone.port(), &config);
    let mut changes = relay.changes();
    streaming(&mut changes).await;

    phone.set_busy(true);
    phone.set_stalled(true);
    let status = wait_for(&mut changes, "busy answer", |s| {
        matches!(s.error, Some("err.cam_releasing" | "err.cam_busy"))
    })
    .await;
    assert_eq!(status.error, Some("err.cam_releasing"));
    assert!(status.link == Link::Connecting);
    // Long after our own stream it must be another app.
    let status = wait_for(&mut changes, "busy", |s| s.link == Link::Busy).await;
    assert_eq!(status.error, Some("err.cam_busy"));
}

/// The phone sends the busy page without a length and never closes the connection.
#[tokio::test]
async fn busy_page_on_open_socket() {
    let (listener, port) = listen().await;
    let relay = spawn(port, &config(|t| t.cam_read_timeout = ms(300)));
    let mut changes = relay.changes();
    let (mut socket, _) = next_request(&listener).await;
    let page = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<body class=droidcam_busy>";
    socket.write_all(page).await.unwrap();
    // A late byte restarts reqwest's own read timeout, so the limit for the whole page ends this.
    sleep(ms(100)).await;
    let _ = socket.write_all(b" ").await;
    let status = wait_for(&mut changes, "answer", |s| s.link != Link::Connecting).await;
    assert_eq!(status.error, Some("err.cam_busy"));
    assert!(status.link == Link::Busy);
}

/// The phone may still hold the stream of the relay before this one.
#[tokio::test]
async fn respawn_after_stop_is_not_busy() {
    let phone = fake().await;
    let config = config(|t| t.self_busy_window = DEADLINE);
    let relay = spawn(phone.port(), &config);
    streaming(&mut relay.changes()).await;
    relay.stop().await;

    phone.set_busy(true);
    let relay = spawn(phone.port(), &config);
    let status = wait_for(&mut relay.changes(), "answer", |s| s.error.is_some()).await;
    assert_eq!(status.error, Some("err.cam_releasing"));
    assert!(status.link == Link::Connecting);
}

#[tokio::test]
async fn stall_reconnects() {
    let phone = fake().await;
    let relay = spawn(phone.port(), &config(|t| t.frame_watchdog = ms(300)));
    let mut changes = relay.changes();
    streaming(&mut changes).await;
    let before = phone.video_clients();

    phone.set_stalled(true);
    let status = wait_for(&mut changes, "watchdog", |s| s.link == Link::Backoff).await;
    assert_eq!(status.error, Some("err.cam_timeout"));
    assert_eq!(status.fps, 0.0);
    phone.set_stalled(false);
    streaming(&mut changes).await;
    assert!(phone.video_clients() > before);
    assert_eq!(phone.max_concurrent_video_clients(), 1);
}

#[tokio::test]
async fn backoff_grows_and_resets() {
    let (listener, port) = listen().await;
    let long = ms(1500);
    let relay = spawn(port, &config(|t| t.backoff = vec![ms(20), ms(200), long]));
    let refuse = async || {
        let (mut socket, at) = next_request(&listener).await;
        let answer = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        socket.write_all(answer).await.unwrap();
        at
    };
    let first = refuse().await;
    let second = refuse().await;
    let third = refuse().await;
    assert!(second - first >= ms(20));
    assert!(third - second >= ms(200));

    // A few frames are no proof of a good stream: the next wait is still the longest one.
    let (mut socket, fourth) = next_request(&listener).await;
    assert!(fourth - third >= long);
    socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
    socket.write_all(&PART.repeat(3)).await.unwrap();
    drop(socket);

    let (mut socket, fifth) = next_request(&listener).await;
    assert!(fifth - fourth >= long);
    socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
    let started = Instant::now();
    while started.elapsed() < long + ms(300) {
        socket.write_all(PART).await.unwrap();
        sleep(ms(50)).await;
    }
    drop(socket);
    let ended = Instant::now();
    let (_socket, sixth) = next_request(&listener).await;
    assert!(sixth - ended < long, "{:?}", sixth - ended);
    relay.stop().await;
}

#[tokio::test]
async fn rebind_without_reconnect() {
    let phone = fake().await;
    let (first, other) = (Arc::new(FrameBuffer::new(1)), Arc::new(FrameBuffer::new(2)));
    let relay = spawn(phone.port(), &config(|_| {}));
    relay.bind(Some(first.clone()));
    new_frame(&first).await;

    relay.bind(None);
    let seq = first.latest().unwrap().seq;
    relay.bind(Some(other.clone()));
    new_frame(&other).await;
    new_frame(&other).await;
    assert_eq!(first.latest().unwrap().seq, seq);
    assert_eq!(phone.video_clients(), 1);
}

#[tokio::test]
async fn retarget_waits_for_a_live_stream() {
    let (old, new) = (fake().await, fake().await);
    let relay = spawn(old.port(), &config(|t| t.backoff = vec![DEADLINE * 3]));
    let buffer = Arc::new(FrameBuffer::new(1));
    relay.bind(Some(buffer.clone()));
    let mut changes = relay.changes();
    streaming(&mut changes).await;

    relay.retarget(LOCALHOST.into(), new.port());
    new_frame(&buffer).await;
    new_frame(&buffer).await;
    assert_eq!((old.video_clients(), new.video_clients()), (1, 0));

    // The old address dies: the new one is tried at once, not after the (endless) wait.
    old.stop().await;
    let status = wait_for(&mut changes, "end", |s| s.link != Link::Streaming).await;
    assert_eq!(status.error, Some("err.cam_bad_stream"));
    streaming(&mut changes).await;
    assert_eq!(new.video_clients(), 1);

    // The same while the relay already waits.
    new.stop().await;
    wait_for(&mut changes, "end", |s| s.link == Link::Backoff).await;
    let third = fake().await;
    relay.retarget(LOCALHOST.into(), third.port());
    streaming(&mut changes).await;
}

/// Away and back again is no new address, so it is no reason to skip the wait.
#[tokio::test]
async fn retarget_back_keeps_the_backoff() {
    let (listener, port) = listen().await;
    let relay = spawn(port, &config(|t| t.backoff = vec![DEADLINE * 3]));
    let mut changes = relay.changes();
    let (mut socket, _) = next_request(&listener).await;
    socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
    socket.write_all(PART).await.unwrap();
    streaming(&mut changes).await;

    relay.retarget(LOCALHOST.into(), port.wrapping_add(1));
    relay.retarget(LOCALHOST.into(), port);
    drop(socket);
    wait_for(&mut changes, "end", |s| s.link != Link::Streaming).await;
    let again = timeout(ms(500), listener.accept()).await;
    assert!(again.is_err(), "reconnected without waiting");
}

#[tokio::test]
async fn one_connection_invariant() {
    let config = config(|t| {
        t.frame_watchdog = ms(300);
        t.busy_retry = ms(20);
    });
    let phones = [fake().await, fake().await];
    let buffers = [1, 2].map(|slot| Arc::new(FrameBuffer::new(slot)));
    let seed = rand::rng().random();
    println!("seed {seed}");
    let mut rng = StdRng::seed_from_u64(seed);
    let mut relay = spawn(phones[0].port(), &config);
    streaming(&mut relay.changes()).await;
    for _ in 0..30 {
        let phone = &phones[rng.random_range(0..2)];
        match rng.random_range(0..4) {
            0 => relay.bind(buffers.get(rng.random_range(0..3)).cloned()),
            1 => relay.retarget(LOCALHOST.into(), phone.port()),
            // Breaks a stream now and then, so that a new address is used at all.
            2 => phone.set_stalled(rng.random()),
            _ => {
                relay.stop().await;
                relay = spawn(phone.port(), &config);
            }
        }
        sleep(ms(rng.random_range(0..60))).await;
    }
    relay.stop().await;
    for phone in &phones {
        phone.set_stalled(false);
        let relay = spawn(phone.port(), &config);
        streaming(&mut relay.changes()).await;
        relay.stop().await;
        assert_eq!(phone.max_concurrent_video_clients(), 1, "seed {seed}");
    }
}

#[tokio::test]
async fn unexpected_answers() {
    let (listener, port) = listen().await;
    let relay = spawn(port, &config(|t| t.backoff = vec![ms(200)]));
    let mut changes = relay.changes();
    let html = "Content-Type: text/html\r\nConnection: close\r\n\r\n<h1>Oops</h1>";
    for (answer, code) in [
        (format!("HTTP/1.1 200 OK\r\n{html}"), "err.cam_bad_stream"),
        (format!("HTTP/1.1 500 Oops\r\n{html}"), "err.cam_http"),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".into(),
            "err.cam_bad_stream",
        ),
        // The right type but no picture.
        (STREAM_HEAD.into(), "err.cam_bad_stream"),
        (
            format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{LOCALHOST}:{port}/elsewhere\r\nContent-Length: 0\r\n\r\n"
            ),
            "err.cam_http",
        ),
        (
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".into(),
            "err.cam_http",
        ),
        ("not http at all\r\n\r\n".into(), "err.cam_http"),
    ] {
        let (mut socket, _) = next_request(&listener).await;
        assert!(relay.status().link == Link::Connecting, "{answer}");
        socket.write_all(answer.as_bytes()).await.unwrap();
        drop(socket);
        let status = wait_for(&mut changes, "backoff", |s| s.link == Link::Backoff).await;
        assert_eq!(status.error, Some(code), "{answer}");
    }
    let (mut socket, _) = next_request(&listener).await;
    socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
    socket.write_all(PART).await.unwrap();
    assert_eq!(streaming(&mut changes).await.error, None);
}

/// Endless data without a picture must not keep the relay "connecting" for ever.
#[tokio::test]
async fn flood_without_frames_ends() {
    let (listener, port) = listen().await;
    let relay = spawn(port, &config(|t| t.frame_watchdog = ms(300)));
    let mut changes = relay.changes();
    let (mut socket, _) = next_request(&listener).await;
    socket.write_all(STREAM_HEAD.as_bytes()).await.unwrap();
    let flood = tokio::spawn(async move { while socket.write_all(&[0; 4096]).await.is_ok() {} });
    let status = wait_for(&mut changes, "watchdog", |s| s.link == Link::Backoff).await;
    assert_eq!(status.error, Some("err.cam_timeout"));
    timeout(DEADLINE, flood).await.expect("still open").unwrap();
}

/// A dead address: nobody listens.
#[tokio::test]
async fn unreachable_phone() {
    let (listener, port) = listen().await;
    drop(listener);
    let relay = spawn(port, &config(|_| {}));
    let mut changes = relay.changes();
    let status = wait_for(&mut changes, "backoff", |s| s.link == Link::Backoff).await;
    assert_eq!(status.error, Some("err.cam_timeout"));
}
