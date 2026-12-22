//! What both listeners answer over plain HTTP, and who may ask (docs/CONTRACT.md §1–§3).

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::PoisonError;
use std::time::Duration;

use axum::body::Body;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Extension, Query, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN, SET_COOKIE, USER_AGENT,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tokio::time::Instant;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::timeout::TimeoutLayer;

use crate::Ctx;
use crate::auth::{COOKIE_DEVICE, COOKIE_GM, Pending, StartOutcome, hash_token, new_token};
use crate::config::Config;
use crate::error::{ActionError, ActionResult, err};
use crate::game::{Cmd, Game};
use crate::hub::cams::debug_stream;
use crate::hub::{Hello, Scope, Want, resolve};
use crate::players::COOKIE_PLAYER;
use crate::storage::{DeviceRow, GmSessionRow};
use crate::views::waiting;
use crate::wire::{
    ColorTaken, GmStatus, Health, JoinBody, PairState, PairStatus, PinBody, PlayerMe, PublicInfo,
    PushKey, PushSub, RelinkBody, SetupBody, is_token,
};

const YEAR_SECONDS: u64 = 365 * 24 * 60 * 60;
/// How long a player's cookie lasts: longer than any party.
const PLAYER_SECONDS: u64 = 12 * 60 * 60;
/// Of a POST body and of a WebSocket message.
const MAX_BODY: usize = 64 * 1024;
/// From the head of a request to the head of its answer. Whoever sends half a body would hold the
/// connection for good. A WebSocket and the video are answered at once.
const MAX_WAIT: Duration = Duration::from_secs(10);
const INDEX: &str = "index.html";
const SERVICE_WORKER: &str = "sw.js";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listener {
    Lan,
    /// Reached through the tunnel.
    Public,
}

// ---------------------------------------------------------------- routers

/// Everything.
pub fn lan_router(ctx: Ctx) -> Router {
    let routes = Router::new()
        .route("/api/health", get(health))
        .route("/api/public", get(public_info))
        .route("/api/pair/start", post(pair_start))
        .route("/api/pair/status", get(pair_status))
        .route("/api/gm/status", get(gm_status))
        .route("/api/gm/setup", post(gm_setup))
        .route("/api/gm/login", post(gm_login))
        .route("/api/gm/logout", post(gm_logout))
        .merge(player_routes())
        .route("/ws/cams", get(ws_cams))
        .route("/cam/{file}", get(cam));
    guarded(routes, Listener::Lan, ctx.clone())
        .fallback(spa)
        .with_state(ctx)
}

/// Only what players need. A list of its own, so that a new LAN route never shows up here.
pub fn public_router(ctx: Ctx) -> Router {
    let to_play = async || (StatusCode::FOUND, [(LOCATION, "/play")]);
    let routes = Router::new()
        .route("/api/health", get(health))
        .route("/api/public", get(public_info))
        .route("/", get(to_play))
        .route("/join", get(spa))
        .route("/play", get(spa))
        .route("/b/{*rest}", get(spa))
        .route("/t/{*rest}", get(spa))
        .merge(player_routes());
    guarded(routes, Listener::Public, ctx.clone())
        .fallback(spa_file)
        .with_state(ctx)
}

/// What the phones of the players need, the same on both listeners.
fn player_routes() -> Router<Ctx> {
    Router::new()
        .route("/api/join", post(join))
        .route("/api/player/me", get(player_me))
        .route("/api/player/relink", post(relink))
        .route("/api/push/key", get(push_key))
        .route("/api/push/subscribe", post(push_subscribe))
        // On the public listener only `?as=player`.
        .route("/ws", get(ws))
}

/// Puts the request rules in front of `routes`. Routes that are added later do not get them.
fn guarded(routes: Router<Ctx>, listener: Listener, ctx: Ctx) -> Router<Ctx> {
    routes
        .method_not_allowed_fallback(async || refusal(StatusCode::METHOD_NOT_ALLOWED))
        .route_layer(from_fn_with_state((listener, ctx), guard))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(Extension(listener))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            MAX_WAIT,
        ))
}

// ---------------------------------------------------------------- who may ask

/// The origin and content type of every request that can change something.
async fn guard(
    State((listener, ctx)): State<(Listener, Ctx)>,
    request: Request,
    next: Next,
) -> Response {
    // Not `HEAD` either: it is a `GET` without the body.
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        let headers = request.headers();
        let (host, origin) = (text(headers, HOST), text(headers, ORIGIN));
        if !check_origin(listener, host, origin, &ctx.config) {
            return err("err.bad_origin").into_response();
        }
        if !is_json(headers) {
            return err("err.bad_request").into_response();
        }
    }
    next.run(request).await
}

/// Whether a page of this server sent the request.
pub fn check_origin(
    listener: Listener,
    host: Option<&str>,
    origin: Option<&str>,
    config: &Config,
) -> bool {
    let Some(origin) = origin else { return false };
    if config.allowed_origins.iter().any(|known| known == origin) {
        return true;
    }
    match listener {
        Listener::Public => origin == config.public_url,
        // The name counts as well: a foreign name can point to this machine (DNS rebinding).
        Listener::Lan => host.is_some_and(|host| {
            origin.strip_prefix("http://") == Some(host) && is_own_name(host, config)
        }),
    }
}

fn is_own_name(host: &str, config: &Config) -> bool {
    let name = host.rsplit_once(':').map_or(host, |(name, _port)| name);
    let private = |ip: Ipv4Addr| ip.is_private() || ip == Ipv4Addr::LOCALHOST;
    let mut allowed = config.allowed_hosts.iter();
    name == "localhost"
        || name.parse().is_ok_and(private)
        || allowed.any(|known| known.eq_ignore_ascii_case(name))
}

/// Only cloudflared reaches the public listener, so its header is true there. On the LAN anybody
/// can send one.
pub fn client_address(listener: Listener, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    let forwarded = match listener {
        Listener::Lan => None,
        Listener::Public => text(headers, HeaderName::from_static("cf-connecting-ip")),
    };
    let address = forwarded.and_then(|ip| ip.parse().ok());
    address.unwrap_or(peer.ip()).to_canonical()
}

/// `None` as well when the header is not plain ASCII.
fn text(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name)?.to_str().ok()
}

fn is_json(headers: &HeaderMap) -> bool {
    let value = text(headers, CONTENT_TYPE).unwrap_or_default();
    let essence = value.split(';').next().unwrap_or_default().trim();
    essence.eq_ignore_ascii_case("application/json")
}

// ---------------------------------------------------------------- answers

/// `{"detail": "err.*"}` with the status that belongs to the code.
impl IntoResponse for ActionError {
    fn into_response(self) -> Response {
        let status = match self.code {
            "err.pin_wrong" => StatusCode::UNAUTHORIZED,
            "err.bad_origin"
            | "err.bad_setup_token"
            | "err.forbidden"
            | "err.bad_join_code"
            | "err.bad_short_code"
            | "err.bad_ticket" => StatusCode::FORBIDDEN,
            "err.pairing_full" | "err.pin_exists" | "err.name_taken" | "err.color_taken"
            | "err.lobby_full" | "err.game_running" => StatusCode::CONFLICT,
            "err.name_invalid" | "err.bad_push_endpoint" => StatusCode::UNPROCESSABLE_ENTITY,
            "err.login_locked" | "err.rate_limited" => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::BAD_REQUEST,
        };
        (status, Json(json!({ "detail": self.code }))).into_response()
    }
}

/// For a wrong path or method. The contract has no code of its own for these.
fn refusal(status: StatusCode) -> Response {
    (status, Json(json!({ "detail": "err.bad_request" }))).into_response()
}

/// No valid cookie for the cameras, the player's socket or web push. The contract has no code of
/// its own for this.
fn unauthenticated() -> Response {
    let detail = json!({ "detail": "err.forbidden" });
    (StatusCode::UNAUTHORIZED, Json(detail)).into_response()
}

type JsonBody<T> = Result<Json<T>, JsonRejection>;

/// The text of a rejection quotes the body, so it goes nowhere.
fn parsed<T>(body: JsonBody<T>) -> ActionResult<T> {
    let Json(body) = body.map_err(|_| err("err.bad_request"))?;
    Ok(body)
}

// ---------------------------------------------------------------- cookies

/// `None` when the cookie is missing or cannot be one of our tokens.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let lines = headers.get_all(COOKIE).into_iter();
    let mut pairs = lines
        .filter_map(|line| line.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|pair| pair.trim().split_once('='));
    let (_, token) = pairs.find(|(key, _)| *key == name)?;
    is_token(token).then_some(token)
}

/// Not `Secure`: these cookies belong to the LAN listener, which is plain http.
fn device_cookie(token: &str) -> String {
    format!("{COOKIE_DEVICE}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={YEAR_SECONDS}")
}

/// The public listener is behind https. On the LAN a browser would throw a `Secure` cookie away.
fn player_cookie(listener: Listener, token: &str) -> String {
    let secure = match listener {
        Listener::Lan => "",
        Listener::Public => "; Secure",
    };
    let attributes = format!("HttpOnly; SameSite=Lax; Path=/; Max-Age={PLAYER_SECONDS}{secure}");
    format!("{COOKIE_PLAYER}={token}; {attributes}")
}

fn gm_cookie(token: &str, max_age: u64) -> String {
    format!("{COOKIE_GM}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}")
}

// ---------------------------------------------------------------- open endpoints

async fn health(State(ctx): State<Ctx>) -> Json<Health> {
    Json(Health {
        ok: true,
        version: ctx.config.version.into(),
    })
}

async fn public_info(State(ctx): State<Ctx>) -> Json<PublicInfo> {
    let settings = ctx.storage.get_settings();
    Json(PublicInfo {
        lang: settings.lang,
        volume: settings.volume,
    })
}

// ---------------------------------------------------------------- pairing

async fn pair_start(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> ActionResult<impl IntoResponse> {
    let mut token = cookie(&headers, COOKIE_DEVICE).map_or_else(new_token, str::to_owned);
    let address = client_address(Listener::Lan, peer, &headers);
    let user_agent = text(&headers, USER_AGENT).unwrap_or_default();
    // Locked across the check and the start, see `Auth::pairing`.
    let book = ctx.auth.pairing.lock();
    let mut book = book.unwrap_or_else(PoisonError::into_inner);
    let status = if let Some(device) = ctx.auth.device_for_token(Some(&token)) {
        paired(device)
    } else {
        let (hash, fresh) = (hash_token(&token), new_token());
        let (new_hash, now) = (hash_token(&fresh), Instant::now());
        match book.start(&hash, &new_hash, address, user_agent, now, &mut rand::rng()) {
            StartOutcome::Closed => pair_state(PairState::Closed),
            StartOutcome::Pending(request) => {
                if request.token_hash == new_hash {
                    token = fresh;
                }
                // The screen as well: its socket may be open already.
                ctx.hub.notify(Scope::All);
                pending(&ctx, &request)
            }
            StartOutcome::Full => return Err(err("err.pairing_full")),
            StartOutcome::RateLimited => return Err(err("err.rate_limited")),
        }
    };
    // Sent every time, so the year starts again while the screen is in use.
    Ok(([(SET_COOKIE, device_cookie(&token))], Json(status)))
}

async fn pair_status(State(ctx): State<Ctx>, headers: HeaderMap) -> Json<PairStatus> {
    let token = cookie(&headers, COOKIE_DEVICE);
    let now = Instant::now();
    let book = ctx.auth.pairing.lock();
    let book = book.unwrap_or_else(PoisonError::into_inner);
    if let Some(device) = ctx.auth.device_for_token(token) {
        return Json(paired(device));
    }
    let request = token.and_then(|token| waiting(&book, &hash_token(token), now));
    Json(match request {
        Some(request) => pending(&ctx, &request),
        None => pair_state(PairState::Closed),
    })
}

fn pair_state(status: PairState) -> PairStatus {
    PairStatus {
        status,
        code: None,
        expires_at: None,
        view: None,
        name: None,
    }
}

fn pending(ctx: &Ctx, request: &Pending) -> PairStatus {
    PairStatus {
        code: Some(request.code.clone()),
        expires_at: Some(ctx.wall.ms_at(request.expires)),
        ..pair_state(PairState::Pending)
    }
}

fn paired(device: DeviceRow) -> PairStatus {
    PairStatus {
        view: Some(device.view),
        name: Some(device.name),
        ..pair_state(PairState::Paired)
    }
}

// ---------------------------------------------------------------- game master

async fn gm_status(State(ctx): State<Ctx>, headers: HeaderMap) -> Json<GmStatus> {
    let session = ctx.auth.gm_session_for_token(cookie(&headers, COOKIE_GM));
    Json(GmStatus {
        pin_set: ctx.storage.get_pin_hash().is_some(),
        logged_in: session.is_some(),
        locked_until: ctx.auth.login_failures().locked_until,
        lang: ctx.storage.get_settings().lang,
    })
}

async fn gm_setup(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: JsonBody<SetupBody>,
) -> ActionResult<impl IntoResponse> {
    let body = parsed(body)?;
    body.validate()?;
    let address = client_address(Listener::Lan, peer, &headers);
    let user_agent = text(&headers, USER_AGENT).unwrap_or_default();
    let session = ctx
        .auth
        .setup_pin(&body.pin, &body.setup_token, address, user_agent);
    logged_in(&ctx, session.await)
}

async fn gm_login(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: JsonBody<PinBody>,
) -> ActionResult<impl IntoResponse> {
    let body = parsed(body)?;
    let address = client_address(Listener::Lan, peer, &headers);
    let user_agent = text(&headers, USER_AGENT).unwrap_or_default();
    let session = ctx.auth.login(&body.pin, address, user_agent).await;
    logged_in(&ctx, session)
}

fn logged_in(
    ctx: &Ctx,
    session: ActionResult<(String, GmSessionRow)>,
) -> ActionResult<impl IntoResponse + use<>> {
    // Also after a wrong PIN: the GM page lists the failures.
    ctx.hub.notify(Scope::Gm);
    let (token, _) = session?;
    let cookie = gm_cookie(&token, ctx.config.timings.gm_session_ttl.as_secs());
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]))
}

async fn gm_logout(State(ctx): State<Ctx>, headers: HeaderMap) -> ActionResult<impl IntoResponse> {
    let session = ctx.auth.gm_session_for_token(cookie(&headers, COOKIE_GM));
    let session = session.ok_or_else(|| err("err.forbidden"))?;
    ctx.auth.logout(&session.id);
    ctx.hub.reauth_gm(&[session.id]);
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, gm_cookie("", 0))]))
}

// ---------------------------------------------------------------- players

async fn join(
    State(ctx): State<Ctx>,
    Extension(listener): Extension<Listener>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: JsonBody<JoinBody>,
) -> ActionResult<Response> {
    // A second tap on the button must not make a second player.
    let known = cookie(&headers, COOKIE_PLAYER);
    if ctx.players.player_for_token(known).is_some() {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let body = parsed(body)?;
    body.validate()?;
    let address = client_address(listener, peer, &headers);
    let token = match ctx.players.join(&ctx, &body, address) {
        // The code was right: only then the game looks at the colour.
        Err(ActionError { code, .. }) if code == "err.color_taken" => {
            let refused = ColorTaken {
                detail: code.into(),
                free_colors: ctx.game.read(Game::free_colors),
            };
            return Ok((StatusCode::CONFLICT, Json(refused)).into_response());
        }
        joined => joined?,
    };
    let cookie = player_cookie(listener, &token);
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]).into_response())
}

async fn player_me(State(ctx): State<Ctx>, headers: HeaderMap) -> Json<PlayerMe> {
    let player = ctx
        .players
        .player_for_token(cookie(&headers, COOKIE_PLAYER));
    Json(PlayerMe {
        joined: player.is_some(),
    })
}

async fn relink(
    State(ctx): State<Ctx>,
    Extension(listener): Extension<Listener>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: JsonBody<RelinkBody>,
) -> ActionResult<impl IntoResponse> {
    let body = parsed(body)?;
    body.validate()?;
    let had = ctx
        .players
        .player_for_token(cookie(&headers, COOKIE_PLAYER));
    let token = match (&body.short_code, &body.ticket) {
        (Some(short_code), None) => {
            let address = client_address(listener, peer, &headers);
            ctx.players.relink(&ctx, short_code, address)?
        }
        (None, Some(ticket)) => ctx.players.relink_with_ticket(&ctx, ticket)?,
        _ => return Err(err("err.bad_request")),
    };
    // Whoever had this browser before must not get push messages on it any more.
    let has = ctx.players.player_for_token(Some(&token));
    if let Some(id) = had
        && Some(&id) != has.as_ref()
    {
        ctx.push.forget(&id);
        let _ = ctx.game.apply(&ctx, Cmd::SetPush { id, on: false });
    }
    let cookie = player_cookie(listener, &token);
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]))
}

async fn push_key(State(ctx): State<Ctx>, headers: HeaderMap) -> Response {
    let player = cookie(&headers, COOKIE_PLAYER);
    if ctx.players.player_for_token(player).is_none() {
        return unauthenticated();
    }
    match ctx.push.public_key() {
        Some(key) => Json(PushKey { key }).into_response(),
        None => refusal(StatusCode::NOT_FOUND),
    }
}

async fn push_subscribe(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    body: JsonBody<PushSub>,
) -> ActionResult<Response> {
    let token = cookie(&headers, COOKIE_PLAYER);
    let (Some(token), Some(id)) = (token, ctx.players.player_for_token(token)) else {
        return Ok(unauthenticated());
    };
    if ctx.push.public_key().is_none() {
        return Ok(refusal(StatusCode::NOT_FOUND));
    }
    let body = parsed(body)?;
    body.validate()?;
    if !ctx.players.may_subscribe(&id) {
        return Err(err("err.rate_limited"));
    }
    ctx.push.subscribe(&id, &hash_token(token), &body)?;
    ctx.game.apply(&ctx, Cmd::SetPush { id, on: true })?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---------------------------------------------------------------- sockets

#[derive(Deserialize)]
struct WsQuery {
    r#as: Want,
}

type WsParams = Result<Query<WsQuery>, QueryRejection>;
type Upgrade = Result<WebSocketUpgrade, WebSocketUpgradeRejection>;

async fn ws(
    State(ctx): State<Ctx>,
    Extension(listener): Extension<Listener>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    query: WsParams,
    headers: HeaderMap,
    upgrade: Upgrade,
) -> ActionResult<Response> {
    let of_player = matches!(&query, Ok(Query(query)) if query.r#as == Want::Player);
    if listener == Listener::Public && !of_player {
        return Ok(refusal(StatusCode::NOT_FOUND));
    }
    let hello = hello(&ctx, listener, peer, query, &headers)?;
    let token = hello.player_token.as_deref();
    if of_player && ctx.players.player_for_token(token).is_none() {
        return Ok(unauthenticated());
    }
    let upgrade = admitted(&ctx, &hello, upgrade)?;
    Ok(upgrade.on_upgrade(move |socket| ctx.hub.clone().serve_state(ctx, socket, hello)))
}

async fn ws_cams(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    query: WsParams,
    headers: HeaderMap,
    upgrade: Upgrade,
) -> ActionResult<Response> {
    let hello = hello(&ctx, Listener::Lan, peer, query, &headers)?;
    let (device, gm) = (hello.device_token.as_deref(), hello.gm_token.as_deref());
    let known = match hello.want {
        Want::Player => false,
        Want::Device => ctx.auth.device_for_token(device).is_some(),
        Want::Gm => ctx.auth.gm_session_for_token(gm).is_some(),
    };
    if !known {
        return Ok(unauthenticated());
    }
    let upgrade = admitted(&ctx, &hello, upgrade)?;
    Ok(upgrade.on_upgrade(move |socket| ctx.hub.clone().serve_cams(ctx, socket, hello)))
}

/// The origin first: the guard lets every `GET` through.
fn hello(
    ctx: &Ctx,
    listener: Listener,
    peer: SocketAddr,
    query: WsParams,
    headers: &HeaderMap,
) -> ActionResult<Hello> {
    let (host, origin) = (text(headers, HOST), text(headers, ORIGIN));
    if !check_origin(listener, host, origin, &ctx.config) {
        return Err(err("err.bad_origin"));
    }
    let Query(WsQuery { r#as: want }) = query.map_err(|_| err("err.bad_request"))?;
    let user_agent = text(headers, USER_AGENT).unwrap_or_default();
    Ok(Hello {
        want,
        device_token: cookie(headers, COOKIE_DEVICE).map(str::to_owned),
        gm_token: cookie(headers, COOKIE_GM).map(str::to_owned),
        player_token: cookie(headers, COOKIE_PLAYER).map(str::to_owned),
        address: client_address(listener, peer, headers),
        user_agent: user_agent.chars().take(120).collect(),
    })
}

fn admitted(ctx: &Ctx, hello: &Hello, upgrade: Upgrade) -> ActionResult<WebSocketUpgrade> {
    let upgrade = upgrade.map_err(|_| err("err.bad_request"))?;
    let (info, _) = resolve(ctx, 0, hello);
    let player = info.player_id.as_deref();
    let has_room =
        ctx.hub.admit(info.address, info.role) && player.is_none_or(|id| ctx.hub.admit_player(id));
    if !has_room {
        return Err(err("err.rate_limited"));
    }
    // The frame as well: a message is measured only when its frame is complete.
    Ok(upgrade.max_message_size(MAX_BODY).max_frame_size(MAX_BODY))
}

/// `/cam/{slot}.mjpg`. The router cannot match a part of a name, hence the whole path.
async fn cam(State(ctx): State<Ctx>, uri: Uri, headers: HeaderMap) -> Response {
    let file = uri.path().strip_prefix("/cam/");
    let slot = file.and_then(|file| file.strip_suffix(".mjpg")?.parse().ok());
    let Some(slot @ 1..=4) = slot else {
        return refusal(StatusCode::NOT_FOUND);
    };
    let token = cookie(&headers, COOKIE_GM);
    match token.filter(|token| ctx.auth.gm_session_for_token(Some(token)).is_some()) {
        Some(token) => debug_stream(&ctx, slot, token.to_owned()),
        None => unauthenticated(),
    }
}

// ---------------------------------------------------------------- the front end

/// The file with this name, or the page, which reads the path itself.
async fn spa(State(ctx): State<Ctx>, request: Request) -> Response {
    let first = request.uri().path().split('/').nth(1);
    if matches!(first, Some("api" | "ws" | "cam")) {
        return refusal(StatusCode::NOT_FOUND);
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return refusal(StatusCode::METHOD_NOT_ALLOWED);
    }
    let (parts, _) = request.into_parts();
    let file = Request::from_parts(parts.clone(), Body::empty());
    let file = spa_file(State(ctx.clone()), file).await;
    if file.status() != StatusCode::NOT_FOUND {
        return file;
    }
    let mut index = ServeFile::new(ctx.config.static_dir.join(INDEX));
    let request = Request::from_parts(parts, Body::empty());
    fresh(served(index.try_call(request).await))
}

/// The file with this name and nothing else.
async fn spa_file(State(ctx): State<Ctx>, request: Request) -> Response {
    let name = request.uri().path().trim_start_matches('/');
    let is_page_or_worker = [INDEX, SERVICE_WORKER].contains(&name);
    // Keeps to the folder: `ServeDir` refuses a path that leads out of it.
    let mut files = ServeDir::new(&ctx.config.static_dir).append_index_html_on_directories(false);
    let response = served(files.try_call(request).await);
    match response.status() {
        // Not 405: a path that is not on the list does not exist, whatever the method.
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => refusal(StatusCode::NOT_FOUND),
        _ if is_page_or_worker => fresh(response),
        _ => response,
    }
}

/// The browser asks again every time, so a screen gets a new build with its next load.
fn fresh(mut page: Response) -> Response {
    let no_cache = HeaderValue::from_static("no-cache");
    page.headers_mut().insert(CACHE_CONTROL, no_cache);
    page
}

fn served(result: io::Result<impl IntoResponse>) -> Response {
    use io::ErrorKind::{InvalidFilename, InvalidInput, NotADirectory, NotFound, PermissionDenied};
    match result {
        Ok(response) => response.into_response(),
        // No such file. Linux has an error of its own for a name that is too long, Windows says
        // "permission denied" when a folder is opened as a file, and a NUL is "invalid input".
        Err(error)
            if matches!(
                error.kind(),
                NotFound | NotADirectory | PermissionDenied | InvalidFilename | InvalidInput
            ) =>
        {
            refusal(StatusCode::NOT_FOUND)
        }
        Err(error) => {
            tracing::warn!("cannot read a static file: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    mod origin {
        use super::*;

        #[test]
        fn lan_table() {
            let mut config = Config::for_test(Path::new("unused"));
            config.public_url = "https://game.example".into();
            config.allowed_hosts = vec!["party.home".into()];
            config.allowed_origins = vec!["http://127.0.0.1:5173".into()];
            let own = "192.168.1.220:8740";
            for (host, origin, expected) in [
                (Some(own), Some("http://192.168.1.220:8740"), true),
                (Some("localhost:8740"), Some("http://localhost:8740"), true),
                (Some("127.0.0.1:8740"), Some("http://127.0.0.1:8740"), true),
                (Some("192.168.1.220"), Some("http://192.168.1.220"), true),
                (Some(own), Some("http://evil:8000"), false),
                (Some(own), None, false),
                (Some(own), Some("null"), false),
                (Some(own), Some("https://192.168.1.220:8740"), false),
                (Some(own), Some("http://192.168.1.220:8741"), false),
                (Some(own), Some("https://game.example"), false),
                (None, Some("http://192.168.1.220:8740"), false),
                (Some("example.com"), Some("http://example.com"), false),
                (Some("203.0.113.5"), Some("http://203.0.113.5"), false),
                (
                    Some("192.168.1.220.example.com"),
                    Some("http://192.168.1.220.example.com"),
                    false,
                ),
                (Some("party.home:80"), Some("http://party.home:80"), true),
                (Some(own), Some("http://127.0.0.1:5173"), true),
            ] {
                let got = check_origin(Listener::Lan, host, origin, &config);
                assert_eq!(got, expected, "{host:?} {origin:?}");
            }
        }

        #[test]
        fn public_table() {
            let mut config = Config::for_test(Path::new("unused"));
            config.public_url = "https://game.example".into();
            config.allowed_hosts = vec!["party.home".into()];
            config.allowed_origins = vec!["http://127.0.0.1:5173".into()];
            for (host, origin, expected) in [
                ("game.example", Some("https://game.example"), true),
                ("127.0.0.1:8741", Some("https://game.example"), true),
                ("game.example", Some("http://127.0.0.1:5173"), true),
                ("game.example", Some("http://game.example"), false),
                ("game.example", Some("https://game.example:444"), false),
                ("game.example", Some("https://game.example.org"), false),
                ("game.example", None, false),
                (
                    "192.168.1.220:8741",
                    Some("http://192.168.1.220:8741"),
                    false,
                ),
                ("party.home", Some("http://party.home"), false),
            ] {
                let got = check_origin(Listener::Public, Some(host), origin, &config);
                assert_eq!(got, expected, "{host} {origin:?}");
            }
        }
    }

    mod address {
        use super::*;

        const VISITOR: &str = "192.168.1.77";

        fn from(listener: Listener, peer: &str, forwarded: Option<&str>) -> String {
            let mut headers = HeaderMap::new();
            if let Some(value) = forwarded {
                headers.insert("CF-Connecting-IP", value.parse().unwrap());
            }
            client_address(listener, peer.parse().unwrap(), &headers).to_string()
        }

        #[test]
        fn public_uses_cf_header() {
            let public = |forwarded| from(Listener::Public, "127.0.0.1:5000", forwarded);
            assert_eq!(public(Some(VISITOR)), VISITOR);
            assert_eq!(public(Some("2001:db8::1")), "2001:db8::1");
            assert_eq!(public(None), "127.0.0.1");
            assert_eq!(public(Some("not an address")), "127.0.0.1");
        }

        #[test]
        fn lan_ignores_cf_header() {
            let lan = |peer| from(Listener::Lan, peer, Some(VISITOR));
            assert_eq!(lan("192.168.1.5:5000"), "192.168.1.5");
            // How an IPv6 socket names an IPv4 peer.
            assert_eq!(lan("[::ffff:192.168.1.5]:5000"), "192.168.1.5");
        }
    }
}
