//! A phone running DroidCam, for tests and development without a phone.

use std::convert::Infallible;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header::CONTENT_TYPE};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, put};
use futures_util::stream;
use image::codecs::jpeg::JpegEncoder;
use image::{Rgb, RgbImage};
use mdns_sd::{ServiceDaemon, ServiceInfo};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};

const BUSY_PAGE: &str = "<html><body class=\"droidcam_busy\">DroidCam is Busy</body></html>";
const JPEG_QUALITY: u8 = 75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Torch {
    Ready,
    /// The free app: control calls answer 550.
    Pro,
    /// An app or phone without the torch call: 404.
    None,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub name: String,
    pub fps: u32,
    pub torch: Torch,
    pub battery: u8,
    pub service_type: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            name: "Fake DroidCam".into(),
            fps: 15,
            torch: Torch::Ready,
            battery: 80,
            // Not the real type, so a running server never takes a fake for a phone.
            service_type: "_auifakecam._tcp.local.".into(),
        }
    }
}

#[derive(Default)]
struct Now {
    busy: bool,
    stalled: bool,
    silent: bool,
    stopping: bool,
    torch_on: bool,
    torch_toggles: u32,
    video_clients: u32,
    open_streams: u32,
    max_open_streams: u32,
}

struct Phone {
    options: Options,
    now: Mutex<Now>,
    stop: Notify,
}

impl Phone {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds a request back for as long as the phone is silent.
    async fn hear(&self) {
        while self.now().silent {
            sleep(Duration::from_millis(5)).await;
        }
    }
}

pub struct FakeDroidCam {
    phone: Arc<Phone>,
    port: u16,
    server: JoinHandle<()>,
    mdns: Option<ServiceDaemon>,
}

impl FakeDroidCam {
    /// Panics when the port is taken or mDNS cannot start.
    pub async fn start(options: Options, addr: SocketAddr, mdns: bool) -> FakeDroidCam {
        let listener = TcpListener::bind(addr).await.expect("the port is free");
        let addr = listener.local_addr().expect("a bound address");
        let mdns = mdns.then(|| advertise(&options, addr));
        let phone = Arc::new(Phone {
            options,
            now: Mutex::default(),
            stop: Notify::new(),
        });
        let router = Router::new()
            .route("/video/{size}", get(video))
            .route("/v1/phone/name", get(name))
            .route("/v1/phone/battery_info", get(battery_info))
            .route("/v1/camera/info", get(camera_info))
            .route("/v1/camera/torch_toggle", put(torch_toggle))
            .with_state(phone.clone());
        let stopped = phone.clone();
        let server = tokio::spawn(async move {
            let server = axum::serve(listener, router)
                .with_graceful_shutdown(async move { stopped.stop.notified().await });
            let _ = server.await;
        });
        FakeDroidCam {
            phone,
            port: addr.port(),
            server,
            mdns,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Ends the streams and frees the port.
    pub async fn stop(mut self) {
        self.phone.now().stopping = true;
        self.phone.stop.notify_one();
        // A client that no longer reads would hold the server open.
        if timeout(Duration::from_secs(2), &mut self.server)
            .await
            .is_err()
        {
            self.server.abort();
        }
        if let Some(mdns) = self.mdns.take()
            && let Ok(done) = mdns.shutdown()
        {
            let _ = done.recv_async().await;
        }
    }

    /// Another app has the video: every new client gets the busy page. An open stream goes on.
    pub fn set_busy(&self, on: bool) {
        self.phone.now().busy = on;
    }

    /// Streams stay open but send nothing.
    pub fn set_stalled(&self, on: bool) {
        self.phone.now().stalled = on;
    }

    /// New video and torch requests get no answer. An open stream goes on.
    pub fn set_silent(&self, on: bool) {
        self.phone.now().silent = on;
    }

    pub fn torch_on(&self) -> bool {
        self.phone.now().torch_on
    }

    pub fn torch_toggles(&self) -> u32 {
        self.phone.now().torch_toggles
    }

    /// Video streams served since the start, without the busy answers.
    pub fn video_clients(&self) -> u32 {
        self.phone.now().video_clients
    }

    /// The most video clients at the same moment. A client that comes while a stream is open
    /// counts, although it only gets the busy page: otherwise this could never exceed 1.
    pub fn max_concurrent_video_clients(&self) -> u32 {
        self.phone.now().max_open_streams
    }
}

fn advertise(options: &Options, addr: SocketAddr) -> ServiceDaemon {
    let host = format!("fake-droidcam-{}.local.", addr.port());
    let (kind, name, port) = (&options.service_type, &options.name, addr.port());
    let no_txt: &[(&str, &str)] = &[];
    let service = if addr.ip().is_unspecified() {
        ServiceInfo::new(kind, name, &host, (), port, no_txt).map(ServiceInfo::enable_addr_auto)
    } else {
        ServiceInfo::new(kind, name, &host, addr.ip(), port, no_txt)
    };
    let daemon = ServiceDaemon::new().expect("mDNS starts");
    let registered = daemon.register(service.expect("a valid mDNS service"));
    registered.expect("a valid mDNS name");
    daemon
}

async fn name(State(phone): State<Arc<Phone>>) -> String {
    phone.options.name.clone()
}

fn json(body: String) -> Response {
    ([(CONTENT_TYPE, "text/json")], body).into_response()
}

async fn battery_info(State(phone): State<Arc<Phone>>) -> Response {
    let level = phone.options.battery;
    json(format!(r#"{{"level":{level},"amps":0.5}}"#))
}

/// What the free app answers to the paid calls.
fn pro_only() -> Response {
    let status = StatusCode::from_u16(550).expect("a valid status");
    status.into_response()
}

/// `led_on` is the field DroidCam's own web page reads; negative means "no torch".
async fn camera_info(State(phone): State<Arc<Phone>>) -> Response {
    let led = match phone.options.torch {
        Torch::Pro => return pro_only(),
        Torch::None => -1,
        Torch::Ready => i32::from(phone.now().torch_on),
    };
    json(format!(r#"{{"active":0,"led_on":{led}}}"#))
}

async fn torch_toggle(State(phone): State<Arc<Phone>>) -> Response {
    phone.hear().await;
    match phone.options.torch {
        Torch::Pro => return pro_only(),
        Torch::None => return StatusCode::NOT_FOUND.into_response(),
        Torch::Ready => {}
    }
    let mut now = phone.now();
    now.torch_on = !now.torch_on;
    now.torch_toggles += 1;
    StatusCode::OK.into_response()
}

/// An open stream; it counts until the client is gone.
struct OpenStream(Arc<Phone>);

impl Drop for OpenStream {
    fn drop(&mut self) {
        self.0.now().open_streams -= 1;
    }
}

async fn video(State(phone): State<Arc<Phone>>, Path(size): Path<String>) -> Response {
    let Some((width, height)) = parse_size(&size) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    {
        let mut now = phone.now();
        let taken = now.open_streams > 0;
        if taken || !now.busy {
            now.max_open_streams = now.max_open_streams.max(now.open_streams + 1);
        }
        if taken || now.busy {
            return Html(BUSY_PAGE).into_response();
        }
        now.open_streams += 1;
        now.video_clients += 1;
    }
    let open = OpenStream(phone.clone());
    phone.hear().await;
    let mut ticks = interval(Duration::from_secs(1) / phone.options.fps.max(1));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let start = (open, ticks, 0);
    let parts = stream::unfold(start, move |(open, mut ticks, count)| async move {
        loop {
            ticks.tick().await;
            let (stopping, stalled) = {
                let now = open.0.now();
                (now.stopping, now.stalled)
            };
            if stopping {
                return None;
            }
            if !stalled {
                break;
            }
        }
        let part = part(&frame(&open.0.options.name, width, height, count));
        Some((Ok::<_, Infallible>(part), (open, ticks, count + 1)))
    });
    let content_type = "multipart/x-mixed-replace; boundary=--dcmjpeg";
    ([(CONTENT_TYPE, content_type)], Body::from_stream(parts)).into_response()
}

fn parse_size(size: &str) -> Option<(u32, u32)> {
    let (width, height) = size.split_once('x')?;
    let side = |text: &str| text.parse().ok().filter(|n| (16..=1920).contains(n));
    Some((side(width)?, side(height)?))
}

fn part(jpeg: &[u8]) -> Vec<u8> {
    let head = format!(
        "--dcmjpeg\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
        jpeg.len()
    );
    [head.as_bytes(), jpeg, b"\r\n"].concat()
}

/// A background colour from the name, so phones are easy to tell apart, and a moving white block.
fn frame(name: &str, width: u32, height: u32, count: u32) -> Vec<u8> {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    let [r, g, b, ..] = hasher.finish().to_le_bytes();
    let background = Rgb([r / 2, g / 2, b / 2]);
    let block = height / 4;
    let left = count.wrapping_mul(width / 40 + 1) % width;
    let picture = RgbImage::from_fn(width, height, |x, y| {
        let inside = (left..left + block).contains(&x) && (block..2 * block).contains(&y);
        if inside { Rgb([255; 3]) } else { background }
    });
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .encode_image(&picture)
        .expect("a small RGB picture always encodes");
    jpeg
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::*;

    /// Stalled, so no failing write can tell the fake that the client is gone.
    #[tokio::test]
    async fn closed_socket_frees_the_slot() {
        let addr = SocketAddr::from(([127, 0, 0, 1], 0));
        let fake = FakeDroidCam::start(Options::default(), addr, false).await;
        fake.set_stalled(true);
        let mut client = TcpStream::connect(("127.0.0.1", fake.port()))
            .await
            .unwrap();
        let request = b"GET /video/64x48 HTTP/1.1\r\nHost: x\r\n\r\n";
        client.write_all(request).await.unwrap();
        assert_ne!(client.read(&mut [0; 1024]).await.unwrap(), 0);
        assert_eq!(fake.phone.now().open_streams, 1);

        drop(client);
        let freed = async {
            while fake.phone.now().open_streams > 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        timeout(Duration::from_secs(10), freed)
            .await
            .expect("the slot is free");
    }
}
