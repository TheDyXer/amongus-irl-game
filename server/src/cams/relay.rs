//! The one video connection to a phone, kept alive for as long as the phone is assigned.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, Response, StatusCode, Url, redirect};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout_at};

use super::buffer::FrameBuffer;
use super::droidcam::{read_capped, video_url};
use super::mjpeg::{MjpegParser, is_busy_page, is_mjpeg, parse_boundary};
use crate::config::Config;

const MAX_PAGE: usize = 4 << 10;
const FPS_WINDOW: Duration = Duration::from_secs(1);
/// How long a socket may take to close after its request or stream was dropped.
pub(super) const CLOSE_GRACE: Duration = Duration::from_millis(50);

/// `host:port` of a phone.
type Endpoint = (String, u16);

/// When our own last stream to each endpoint ended. Process-wide, because a phone may still hold
/// the stream of a relay that was stopped just before this one started.
static ENDED_STREAMS: Mutex<BTreeMap<Endpoint, Instant>> = Mutex::new(BTreeMap::new());

/// Notes the end of a stream, also when the relay is stopped in the middle of it.
struct OwnStream(Endpoint);

impl Drop for OwnStream {
    fn drop(&mut self) {
        let mut ended = ENDED_STREAMS.lock().unwrap_or_else(PoisonError::into_inner);
        ended.insert(self.0.clone(), Instant::now());
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Connecting,
    Streaming,
    Busy,
    Backoff,
}

#[derive(Debug, Clone)]
pub struct RelayStatus {
    pub link: Link,
    /// The last problem; it stays while the relay connects again.
    pub error: Option<&'static str>,
    pub fps: f32,
    pub last_frame: Option<Instant>,
}

struct Shared {
    status: watch::Sender<RelayStatus>,
    output: Mutex<Option<Arc<FrameBuffer>>>,
}

/// One per endpoint. Dropping it stops the relay too, but only `stop` waits for the end.
pub struct PhoneRelay {
    shared: Arc<Shared>,
    target: watch::Sender<Endpoint>,
    task: JoinHandle<()>,
}

impl PhoneRelay {
    pub fn spawn(phone_id: String, host: String, port: u16, config: Arc<Config>) -> PhoneRelay {
        let shared = Arc::new(Shared {
            status: watch::Sender::new(RelayStatus {
                link: Link::Connecting,
                error: None,
                fps: 0.0,
                last_frame: None,
            }),
            output: Mutex::default(),
        });
        let (target, target_changes) = watch::channel((host, port));
        let client = Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .connect_timeout(config.timings.cam_connect_timeout)
            .read_timeout(config.timings.cam_read_timeout)
            // The phones speak plain HTTP: no need for the certificates of the system.
            .tls_certs_only([])
            .build()
            .expect("a client without certificates always builds");
        let connection = Connection {
            phone_id,
            config,
            client,
            shared: shared.clone(),
            target: target_changes,
            failures: 0,
            last_stream: None,
        };
        PhoneRelay {
            shared,
            target,
            task: tokio::spawn(connection.run()),
        }
    }

    /// Re-points the output without reconnecting. After this returns, the old buffer gets no more frames.
    pub fn bind(&self, buffer: Option<Arc<FrameBuffer>>) {
        *self
            .shared
            .output
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = buffer;
    }

    /// A live stream is left alone; a relay that waits or still connects tries the new address now.
    pub fn retarget(&self, host: String, port: u16) {
        let new = (host, port);
        self.target.send_if_modified(|target| {
            let changed = *target != new;
            *target = new;
            changed
        });
    }

    /// Like `retarget`, but during a live stream it changes nothing and returns false. After true
    /// the old address is free within `CLOSE_GRACE`.
    pub(super) fn retarget_unless_live(&self, host: String, port: u16) -> bool {
        let new = (host, port);
        let mut idle = false;
        self.target.send_if_modified(|target| {
            // Under the lock of the target, which a stream also holds while it goes live.
            idle = self.shared.status.borrow().link != Link::Streaming;
            let changed = idle && *target != new;
            if changed {
                *target = new;
            }
            changed
        });
        idle
    }

    /// The stream is closed when this returns.
    pub async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
        // shortcut: reqwest closes the socket from a background task that cannot be awaited, so this
        // is a wait and no proof; own the connection (hyper) if phones report busy after a restart.
        sleep(CLOSE_GRACE).await;
    }

    pub fn status(&self) -> RelayStatus {
        self.shared.status.borrow().clone()
    }

    /// Wakes when the link, the error or the measured frame rate changes, not on every frame.
    pub fn changes(&self) -> watch::Receiver<RelayStatus> {
        self.shared.status.subscribe()
    }
}

impl Drop for PhoneRelay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Why a connection ended.
enum End {
    Busy,
    Failed(&'static str),
    /// The phone got a new address before its first frame.
    Moved,
}

struct Connection {
    phone_id: String,
    config: Arc<Config>,
    client: Client,
    shared: Arc<Shared>,
    target: watch::Receiver<Endpoint>,
    /// Failed connections since the last good stream.
    failures: usize,
    /// When this relay's last stream ended, at whatever address the phone had then.
    last_stream: Option<Instant>,
}

impl Connection {
    async fn run(mut self) {
        let timings = self.config.timings.clone();
        loop {
            let endpoint = self.target.borrow().clone();
            let wait = match self.stream(&endpoint).await {
                End::Busy => {
                    let window = timings.self_busy_window;
                    let ended = ENDED_STREAMS.lock().unwrap_or_else(PoisonError::into_inner);
                    let last_stream = self.last_stream.max(ended.get(&endpoint).copied());
                    drop(ended);
                    if last_stream.is_some_and(|at| at.elapsed() < window) {
                        // The phone has not noticed yet that our own stream is over.
                        self.set_link(Link::Connecting, Some("err.cam_releasing"));
                    } else {
                        self.set_link(Link::Busy, Some("err.cam_busy"));
                    }
                    timings.busy_retry
                }
                End::Failed(code) => {
                    self.set_link(Link::Backoff, Some(code));
                    let step = self.failures.min(timings.backoff.len().saturating_sub(1));
                    self.failures += 1;
                    let wait = timings.backoff.get(step).copied();
                    wait.unwrap_or(Duration::from_secs(1))
                }
                End::Moved => {
                    // The next address may be the one just left.
                    sleep(CLOSE_GRACE).await;
                    continue;
                }
            };
            tokio::select! {
                () = sleep(wait) => {}
                // Not `changed()`: away and back again is the endpoint that just failed.
                _ = self.target.wait_for(|target| *target != endpoint) => {}
            }
        }
    }

    /// One connection from start to end. It is closed when this returns.
    async fn stream(&mut self, endpoint: &Endpoint) -> End {
        let (link, error) = {
            let status = self.shared.status.borrow();
            (status.link.clone(), status.error)
        };
        // "Busy" stays until the phone answers something else: the GM alert must not flicker.
        if link == Link::Backoff {
            self.set_link(Link::Connecting, error);
        }

        let url = video_url(&endpoint.0, endpoint.1, &self.config.video_size);
        let opened = tokio::select! {
            opened = open(&self.client, url, self.config.timings.cam_read_timeout) => opened,
            Ok(_) = self.target.wait_for(|target| target != endpoint) => Err(End::Moved),
        };
        let (response, parser) = match opened {
            Ok(opened) => opened,
            Err(end) => return end,
        };
        let own_stream = OwnStream(endpoint.clone());
        let end = self.relay_frames(endpoint, response, parser).await;
        drop(own_stream);
        self.last_stream = Some(Instant::now());
        end
    }

    async fn relay_frames(
        &mut self,
        endpoint: &Endpoint,
        mut response: Response,
        mut parser: MjpegParser,
    ) -> End {
        let timings = self.config.timings.clone();
        // Contract: 10 s of frames, which is the longest wait; that keeps it testable.
        let good_after = timings.backoff.last().copied().unwrap_or_default();
        let mut deadline = Instant::now() + timings.frame_watchdog;
        let mut first_frame = None;
        let mut fps_since = Instant::now();
        let mut fps_frames = 0;
        loop {
            let chunk = tokio::select! {
                chunk = timeout_at(deadline, response.chunk()) => chunk,
                Ok(_) = self.target.wait_for(|target| target != endpoint),
                    if first_frame.is_none() => return End::Moved,
            };
            let chunk = match chunk {
                Ok(Ok(Some(chunk))) => chunk,
                Err(_) => return End::Failed("err.cam_timeout"),
                Ok(Err(error)) if error.is_timeout() => return End::Failed("err.cam_timeout"),
                Ok(_) => return End::Failed("err.cam_bad_stream"),
            };
            let now = Instant::now();
            for jpeg in parser.feed(&chunk) {
                deadline = now + timings.frame_watchdog;
                if first_frame.is_none() {
                    // Live from here on. The lock makes `retarget_unless_live` come before or after.
                    let target = self.target.borrow();
                    if *target != *endpoint {
                        return End::Moved;
                    }
                    self.set_link(Link::Streaming, None);
                }
                if now - *first_frame.get_or_insert(now) >= good_after {
                    self.failures = 0;
                }
                fps_frames += 1;
                let elapsed = now - fps_since;
                let fps =
                    (elapsed >= FPS_WINDOW).then(|| fps_frames as f32 / elapsed.as_secs_f32());
                if fps.is_some() {
                    (fps_since, fps_frames) = (now, 0);
                }
                self.publish(jpeg, now, fps);
            }
            // `timeout_at` never fires while data without a picture keeps coming.
            if now >= deadline {
                return End::Failed("err.cam_timeout");
            }
        }
    }

    fn publish(&self, jpeg: Bytes, now: Instant, fps: Option<f32>) {
        // Published under the lock, so `bind` can promise that the old buffer is left alone.
        let output = self
            .shared
            .output
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(buffer) = output.as_ref() {
            buffer.publish(jpeg);
        }
        drop(output);
        self.shared.status.send_if_modified(|status| {
            status.last_frame = Some(now);
            status.fps = fps.unwrap_or(status.fps);
            fps.is_some()
        });
    }

    fn set_link(&self, link: Link, error: Option<&'static str>) {
        self.shared.status.send_if_modified(|status| {
            if status.link == link && status.error == error {
                return false;
            }
            tracing::info!(phone = ?self.phone_id, ?link, error, "camera link");
            status.link = link;
            status.error = error;
            status.fps = 0.0;
            true
        });
    }
}

/// Asks for the video. An answer that is something else gives the reason.
async fn open(
    client: &Client,
    url: Url,
    read_timeout: Duration,
) -> Result<(Response, MjpegParser), End> {
    let mut response = match client.get(url).send().await {
        Ok(response) => response,
        Err(error) if error.is_timeout() || error.is_connect() => {
            return Err(End::Failed("err.cam_timeout"));
        }
        Err(_) => return Err(End::Failed("err.cam_http")),
    };
    let ok = response.status() == StatusCode::OK;
    let header = response.headers().get(CONTENT_TYPE);
    let content_type = header.and_then(|value| value.to_str().ok());
    let content_type = content_type.unwrap_or_default().to_owned();
    if ok && is_mjpeg(&content_type) {
        let parser = MjpegParser::new(parse_boundary(&content_type));
        return Ok((response, parser));
    }
    let deadline = Instant::now() + read_timeout;
    let mut page = Vec::new();
    // On a timeout the bytes so far count: the phone may leave the connection open.
    let _ = timeout_at(deadline, read_capped(&mut response, MAX_PAGE, &mut page)).await;
    Err(if is_busy_page(&content_type, &page) {
        End::Busy
    } else if ok {
        End::Failed("err.cam_bad_stream")
    } else {
        End::Failed("err.cam_http")
    })
}
