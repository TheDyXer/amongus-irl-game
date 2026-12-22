//! A running server for one test, and who talks to it (docs/CONTRACT.md §13).

#![allow(dead_code, reason = "each test file uses only a part")]

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aui_server::auth::{COOKIE_DEVICE, COOKIE_GM, hash_token, new_token};
use aui_server::config::{Config, Timings};
use aui_server::push::PushSender;
use aui_server::storage::DeviceRow;
use aui_server::wire::{GmGame, ViewName};
use aui_server::{BoxErr, Ctx, build_with, lan_router, public_router, shutdown};
use axum::Router;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use fake_droidcam::{FakeDroidCam, Options};
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{CONTENT_TYPE, ORIGIN, SET_COOKIE};
use reqwest::{Client, RequestBuilder, Response, redirect};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use tokio_tungstenite::tungstenite::{self, ClientRequestBuilder, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, client_async, connect_async};
use web_push_native::p256::SecretKey;
use web_push_native::p256::elliptic_curve::Generate;

pub const PIN: &str = "123456";

/// For one answer. Only a broken server reaches it.
const DEADLINE: Duration = Duration::from_secs(20);

const ANY_PORT: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 0);

pub struct TestApp {
    pub ctx: Ctx,
    pub lan: SocketAddr,
    pub public: SocketAddr,
    pub client: Client,
    /// What would have gone to the push services.
    pub push: Arc<FakePush>,
    /// Both listeners; they close when this is dropped.
    servers: JoinSet<()>,
}

pub async fn test_app() -> TestApp {
    test_app_with(|_| {}).await
}

/// `change` gets the timings of `Config::for_test`.
pub async fn test_app_with(change: impl FnOnce(&mut Timings)) -> TestApp {
    let lan_listener = TcpListener::bind(ANY_PORT).await.unwrap();
    let public_listener = TcpListener::bind(ANY_PORT).await.unwrap();
    let lan = lan_listener.local_addr().unwrap();

    // No other running test has this port, so the folder is free as well. It is emptied here and
    // not at the end, because Windows keeps the open database.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("app-{}", lan.port()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    let mut config = Config::for_test(&dir);
    config.video_size = "64x48".into();
    config.vapid_subject = "mailto:admin@example.org".into();
    change(&mut config.timings);
    serve_app(config, lan_listener, public_listener).await
}

async fn serve_app(
    mut config: Config,
    lan_listener: TcpListener,
    public_listener: TcpListener,
) -> TestApp {
    let lan = lan_listener.local_addr().unwrap();
    let public = public_listener.local_addr().unwrap();
    config.public_url = format!("http://{public}");
    let push = Arc::new(FakePush::default());
    let ctx = build_with(config, Some(push.clone())).await.unwrap();

    let mut servers = JoinSet::new();
    servers.spawn(serve(lan_listener, lan_router(ctx.clone())));
    servers.spawn(serve(public_listener, public_router(ctx.clone())));
    let client = Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(DEADLINE)
        .build()
        .unwrap();
    TestApp {
        ctx,
        lan,
        public,
        client,
        push,
        servers,
    }
}

async fn serve(listener: TcpListener, router: Router) {
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service).await.unwrap();
}

impl TestApp {
    /// On the LAN listener.
    pub fn get(&self, path: &str) -> RequestBuilder {
        self.client.get(format!("http://{}{path}", self.lan))
    }

    /// JSON to the LAN listener, from a page of this server.
    pub fn post(&self, path: &str, body: &str) -> RequestBuilder {
        let request = self.client.post(format!("http://{}{path}", self.lan));
        request
            .header(ORIGIN, format!("http://{}", self.lan))
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_owned())
    }

    /// Like `post`, to the public listener.
    pub fn post_public(&self, path: &str, body: &Value) -> RequestBuilder {
        let request = self.client.post(format!("http://{}{path}", self.public));
        request
            .header(ORIGIN, &self.ctx.config.public_url)
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string())
    }

    /// Stops the server and starts another one on the same data.
    pub async fn restart(self) -> TestApp {
        self.restart_with(|_| {}).await
    }

    /// `change` runs while the server is off.
    pub async fn restart_with(mut self, change: impl FnOnce(&mut Config)) -> TestApp {
        shutdown(&self.ctx).await;
        self.servers.shutdown().await;
        let mut config = Config::clone(&self.ctx.config);
        change(&mut config);
        // The same port, because the data folder is named after it.
        let address = self.lan;
        drop(self);
        let lan = TcpListener::bind(address).await.unwrap();
        let public = TcpListener::bind(ANY_PORT).await.unwrap();
        serve_app(config, lan, public).await
    }

    /// What the GM sees of the game.
    pub fn game(&self) -> GmGame {
        self.ctx.game.read(|game| game.gm_game("", &|_| false))
    }

    pub fn join_body(&self, name: &str, color: &str) -> Value {
        json!({"code": self.game().join_code, "name": name, "color": color})
    }

    /// Joins and opens the socket, both on the public listener.
    pub async fn player(&self, name: &str, color: &str) -> Player {
        let body = self.join_body(name, color);
        let response = self.post_public("/api/join", &body).send().await.unwrap();
        assert_eq!(response.status(), 204, "{name}");
        self.player_again(player_cookie(&response)).await
    }

    /// Opens the page of a player who has joined.
    pub async fn player_again(&self, cookie: String) -> Player {
        let page = self.player_page(&cookie).await;
        let id = page.view["me"]["id"].as_str().unwrap().to_owned();
        Player { page, id, cookie }
    }

    /// The page of a player who has joined.
    pub async fn player_page(&self, cookie: &str) -> Page {
        Page::new(self.ws_public("/ws?as=player", cookie).await.unwrap()).await
    }

    /// The token of the badge with this number.
    pub fn badge_token(&self, number: u8) -> String {
        let game = self.game();
        let badge = game.badges.iter().find(|badge| badge.number == number);
        let url = &badge.unwrap().url;
        url.rsplit('/').next().unwrap().to_owned()
    }

    /// Logs in as the GM and returns the `Cookie` header. The first call sets `PIN`.
    pub async fn gm_session(&self) -> String {
        let auth = &self.ctx.auth;
        let address = Ipv4Addr::LOCALHOST.into();
        let session = match auth.setup_token() {
            Some(setup_token) => auth.setup_pin(PIN, &setup_token, address, "test").await,
            None => auth.login(PIN, address, "test").await,
        };
        let (token, _) = session.unwrap();
        format!("{COOKIE_GM}={token}")
    }

    /// A paired screen and its `Cookie` header. Does not touch the pairing window.
    pub fn paired_device(&self, view: ViewName) -> (DeviceRow, String) {
        let token = new_token();
        let now = self.ctx.wall.ms() as f64 / 1000.0;
        let address = Some(Ipv4Addr::LOCALHOST.to_string());
        let device = DeviceRow {
            id: hash_token(&new_token())[..16].to_owned(),
            token_hash: hash_token(&token),
            name: "Test screen".into(),
            view,
            max_fps: 15,
            low_motion: false,
            created_at: now,
            last_seen_at: now,
            address: address.clone(),
            approved_address: address,
        };
        self.ctx.storage.add_device(&device);
        (device, format!("{COOKIE_DEVICE}={token}"))
    }

    /// Opens `/ws?as=<role>` on the LAN listener, with the right `Origin`. `cookie` is a whole
    /// `Cookie` header; an empty one is not sent.
    pub async fn ws(&self, role: &str, cookie: &str) -> Result<Ws, tungstenite::Error> {
        let origin = format!("http://{}", self.lan);
        self.ws_from(&origin, role, cookie).await
    }

    /// Like `ws`, from a page of `origin`.
    pub async fn ws_from(
        &self,
        origin: &str,
        role: &str,
        cookie: &str,
    ) -> Result<Ws, tungstenite::Error> {
        self.connect(origin, &format!("/ws?as={role}"), cookie)
            .await
    }

    /// Like `ws`, but `/ws/cams`.
    pub async fn ws_cams(&self, role: &str, cookie: &str) -> Result<Ws, tungstenite::Error> {
        let origin = format!("http://{}", self.lan);
        self.connect(&origin, &format!("/ws/cams?as={role}"), cookie)
            .await
    }

    /// Like `ws`, from another address of this machine.
    pub async fn ws_at(
        &self,
        address: [u8; 4],
        role: &str,
        cookie: &str,
    ) -> Result<Ws, tungstenite::Error> {
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind((address, 0).into()).unwrap();
        let stream = timeout(DEADLINE, socket.connect(self.lan)).await;
        let stream = MaybeTlsStream::Plain(stream.expect("no connection").unwrap());
        let origin = format!("http://{}", self.lan);
        let request = handshake(self.lan, &origin, &format!("/ws?as={role}"), cookie);
        let answer = timeout(DEADLINE, client_async(request, stream)).await;
        Ok(answer.expect("no answer to the handshake")?.0)
    }

    pub async fn connect(
        &self,
        origin: &str,
        path: &str,
        cookie: &str,
    ) -> Result<Ws, tungstenite::Error> {
        open_ws(handshake(self.lan, origin, path, cookie)).await
    }

    /// Opens `path` on the public listener, with the right `Origin`.
    pub async fn ws_public(&self, path: &str, cookie: &str) -> Result<Ws, tungstenite::Error> {
        let origin = &self.ctx.config.public_url;
        open_ws(handshake(self.public, origin, path, cookie)).await
    }
}

pub fn handshake(
    address: SocketAddr,
    origin: &str,
    path: &str,
    cookie: &str,
) -> ClientRequestBuilder {
    let uri = format!("ws://{address}{path}").parse().unwrap();
    let request = ClientRequestBuilder::new(uri).with_header("Origin", origin);
    if cookie.is_empty() {
        return request;
    }
    request.with_header("Cookie", cookie)
}

pub async fn open_ws(request: ClientRequestBuilder) -> Result<Ws, tungstenite::Error> {
    let answer = timeout(DEADLINE, connect_async(request)).await;
    Ok(answer.expect("no answer to the handshake")?.0)
}

/// The `Cookie` header that a browser would send after this answer.
pub fn player_cookie(response: &Response) -> String {
    let cookie = response.headers()[SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with("aui_player="), "{cookie}");
    cookie.split(';').next().unwrap().to_owned()
}

/// A player with an open page.
pub struct Player {
    pub page: Page,
    pub id: String,
    pub cookie: String,
}

/// An open `/ws` page that sorts what it gets, because a game sends views and events all the time.
pub struct Page {
    pub ws: Ws,
    /// The last one it got.
    pub view: Value,
    /// Every message, at most `MAX_MESSAGES`.
    pub seen: Vec<Value>,
    /// The events and errors that no test has asked for yet.
    others: VecDeque<Value>,
}

/// Of one page in one test. More would be a server that does not stop talking.
const MAX_MESSAGES: usize = 1000;

impl Page {
    /// Waits for the first view.
    pub async fn new(ws: Ws) -> Page {
        let mut page = Page {
            ws,
            view: Value::Null,
            seen: Vec::new(),
            others: VecDeque::new(),
        };
        page.until("first view", |view| !view.is_null()).await;
        page
    }

    /// Takes in one message. `Err` is the end: the close code, or `None` when the connection just
    /// broke.
    async fn read(&mut self) -> Result<(), Option<u16>> {
        let message = timeout(DEADLINE, self.ws.next()).await;
        let text = match message.expect("no message and no close") {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Close(frame))) => return Err(frame.map(|frame| frame.code.into())),
            Some(Ok(other)) => panic!("{other:?}"),
            Some(Err(_)) | None => return Err(None),
        };
        let message: Value = serde_json::from_str(&text).unwrap();
        assert!(self.seen.len() < MAX_MESSAGES, "a flood of messages");
        self.seen.push(message.clone());
        if message["t"] == "state" {
            self.view = message["v"].clone();
        } else {
            self.others.push_back(message);
        }
        Ok(())
    }

    /// Waits until the last view is as wanted.
    pub async fn until(&mut self, what: &str, is_it: impl Fn(&Value) -> bool) {
        let start = Instant::now();
        while !is_it(&self.view) {
            assert!(start.elapsed() < DEADLINE, "never {what}: {}", self.view);
            if let Err(code) = self.read().await {
                panic!("closed with {code:?} before {what}: {}", self.view);
            }
        }
    }

    /// The first message like this that no test has asked for yet, or else the next one.
    async fn other(&mut self, what: &str, is_it: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            if let Some(index) = self.others.iter().position(&is_it) {
                return self.others.remove(index).unwrap();
            }
            assert!(start.elapsed() < DEADLINE, "never {what}");
            if let Err(code) = self.read().await {
                panic!("closed with {code:?} before {what}");
            }
        }
    }

    /// The first event of this type that no test has asked for yet.
    pub async fn event(&mut self, name: &str) -> Value {
        let mut event = self.other(name, |m| m["e"]["type"] == name).await;
        event["e"].take()
    }

    pub async fn act(&mut self, action: Value) {
        let message = json!({"t": "act", "id": "r", "a": action}).to_string();
        self.ws.send(Message::text(message)).await.unwrap();
    }

    /// Sends an action that must be refused, and returns the code.
    pub async fn refused(&mut self, action: Value) -> String {
        self.act(action).await;
        let error = self.other("an error", |m| m["t"] == "error").await;
        error["code"].as_str().unwrap().to_owned()
    }

    /// Scans a badge and returns the event with the result.
    pub async fn scan(&mut self, token: &str) -> Value {
        self.act(json!({"type": "scan", "token": token})).await;
        self.event("scan_result").await
    }

    /// Waits for the end; the close code, or `None` when the connection just broke.
    pub async fn end(&mut self) -> Option<u16> {
        loop {
            // It ends: `read` takes in only so many messages.
            if let Err(code) = self.read().await {
                return code;
            }
        }
    }
}

/// Stands in for the push services.
pub struct FakePush {
    /// `None` never answers.
    pub answer: Mutex<Option<StatusCode>>,
    pub got: Mutex<Vec<Request<Vec<u8>>>>,
}

impl Default for FakePush {
    fn default() -> FakePush {
        FakePush {
            answer: Mutex::new(Some(StatusCode::CREATED)),
            got: Mutex::default(),
        }
    }
}

impl PushSender for FakePush {
    fn send(&self, request: Request<Vec<u8>>) -> BoxFuture<'static, Result<StatusCode, BoxErr>> {
        self.got.lock().unwrap().push(request);
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move {
            match answer {
                Some(status) => Ok(status),
                None => std::future::pending().await,
            }
        })
    }
}

impl FakePush {
    /// Waits for this many messages, takes them and makes sure that no other comes.
    pub async fn take(&self, count: usize) -> Vec<Request<Vec<u8>>> {
        let start = Instant::now();
        while self.got.lock().unwrap().len() < count {
            assert!(start.elapsed() < DEADLINE, "never {count} messages");
            sleep(Duration::from_millis(10)).await;
        }
        sleep(Duration::from_millis(200)).await;
        let got = std::mem::take(&mut *self.got.lock().unwrap());
        assert_eq!(got.len(), count);
        got
    }
}

/// The browser of a phone that has allowed push messages.
pub struct PushPhone {
    secret: SecretKey,
    auth: [u8; 16],
    pub endpoint: String,
}

impl PushPhone {
    pub fn new(name: &str) -> PushPhone {
        PushPhone {
            secret: SecretKey::generate(),
            auth: *b"sixteen bytes ok",
            endpoint: format!("https://fcm.googleapis.com/fcm/send/{name}"),
        }
    }

    /// The body of `POST /api/push/subscribe`.
    pub fn sub(&self) -> Value {
        let key = self.secret.public_key().to_sec1_bytes();
        json!({
            "endpoint": self.endpoint,
            "p256dh": BASE64_URL_SAFE_NO_PAD.encode(key),
            "auth": BASE64_URL_SAFE_NO_PAD.encode(self.auth),
        })
    }

    /// What the service worker gets; the message must be for this phone.
    pub fn open(&self, message: &Request<Vec<u8>>) -> Value {
        assert_eq!(message.uri().to_string(), self.endpoint);
        let body = message.body().clone();
        let text = web_push_native::decrypt(body, &self.secret, &self.auth).unwrap();
        serde_json::from_slice(&text).unwrap()
    }
}

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub async fn fake_cam(name: &str) -> FakeDroidCam {
    let options = Options {
        name: name.into(),
        ..Options::default()
    };
    FakeDroidCam::start(options, ANY_PORT.into(), false).await
}
