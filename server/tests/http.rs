//! Both listeners over real sockets.

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use aui_server::auth::StartOutcome;
use aui_server::shutdown;
use aui_server::wire::{Lang, SetSettings, TorchCapability, ViewName};
use common::{PIN, TestApp, test_app};
use reqwest::header::{
    CACHE_CONTROL, CONTENT_TYPE, COOKIE, ETAG, HOST, IF_NONE_MATCH, LOCATION, ORIGIN, SET_COOKIE,
};
use reqwest::{Method, RequestBuilder, Response};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep, timeout};

const POSTS: [&str; 4] = [
    "/api/pair/start",
    "/api/gm/setup",
    "/api/gm/login",
    "/api/gm/logout",
];

async fn send(request: RequestBuilder) -> Response {
    request.send().await.unwrap()
}

/// Status and JSON body; `null` when there is no body.
async fn answer(request: RequestBuilder) -> (u16, Value) {
    let response = send(request).await;
    let status = response.status().as_u16();
    let body = response.bytes().await.unwrap();
    if body.is_empty() {
        return (status, Value::Null);
    }
    (status, serde_json::from_slice(&body).unwrap())
}

fn detail(code: &str) -> Value {
    json!({ "detail": code })
}

/// The whole `Set-Cookie` header and the part that a browser sends back.
fn set_cookie(response: &Response) -> (String, String) {
    let whole = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    let pair = whole.split(';').next().unwrap().to_owned();
    (whole, pair)
}

fn login(app: &TestApp, pin: &str) -> RequestBuilder {
    app.post("/api/gm/login", &json!({ "pin": pin }).to_string())
}

fn write_static(app: &TestApp) {
    let dir = &app.ctx.config.static_dir;
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("index.html"), "<title>index</title>").unwrap();
    std::fs::write(dir.join("assets/app.js"), "let a;").unwrap();
    std::fs::write(dir.join("sw.js"), "let b;").unwrap();
}

/// Sends the path as it is; an HTTP client would tidy it up first.
async fn raw_get(address: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}

#[tokio::test]
async fn health_and_public() {
    let app = test_app().await;
    let health = json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") });
    assert_eq!(answer(app.get("/api/health")).await, (200, health));
    let public = json!({ "lang": "en", "volume": 70 });
    assert_eq!(answer(app.get("/api/public")).await, (200, public));

    app.ctx.storage.update_settings(&SetSettings {
        lang: Some(Lang::Hu),
        volume: Some(5),
        cams_enabled: None,
        torch_blink: None,
    });
    let public = json!({ "lang": "hu", "volume": 5 });
    assert_eq!(answer(app.get("/api/public")).await, (200, public));
}

#[tokio::test]
async fn post_rules() {
    let app = test_app().await;
    let gm = app.gm_session().await;
    let own = format!("http://{}", app.lan);
    let post = |path: &str| {
        let request = app.client.post(format!("{own}{path}"));
        request.header(COOKIE, &gm).body("{}")
    };
    for path in POSTS {
        let json = |request: RequestBuilder| request.header(CONTENT_TYPE, "application/json");
        for request in [
            json(post(path)),
            json(post(path)).header(ORIGIN, "http://evil:8000"),
            json(post(path)).header(ORIGIN, "null"),
            // A foreign name that points to this machine.
            json(post(path))
                .header(HOST, "evil:8000")
                .header(ORIGIN, "http://evil:8000"),
        ] {
            let bad_origin = (403, detail("err.bad_origin"));
            assert_eq!(answer(request).await, bad_origin, "{path}");
        }
        for request in [
            post(path),
            post(path).header(CONTENT_TYPE, "text/plain"),
            post(path).header(CONTENT_TYPE, "text/plain; application/json"),
        ] {
            let bad_request = (400, detail("err.bad_request"));
            let request = request.header(ORIGIN, &own);
            assert_eq!(answer(request).await, bad_request, "{path}");
        }
    }
    // The session is still there: no refused logout did anything.
    let status = answer(app.get("/api/gm/status").header(COOKIE, &gm)).await;
    assert_eq!(status.1["logged_in"], true);

    let public = app
        .client
        .post(format!("http://{}/api/health", app.public))
        .header(CONTENT_TYPE, "application/json");
    let from = |origin: &str| public.try_clone().unwrap().header(ORIGIN, origin);
    let (own_status, _) = answer(from(&app.ctx.config.public_url)).await;
    assert_eq!(own_status, 405);
    assert_eq!(answer(from(&own)).await, (403, detail("err.bad_origin")));
}

#[tokio::test]
async fn bad_bodies() {
    let app = test_app().await;
    // Right but for its size: without the limit it would be a wrong PIN.
    let huge = format!("{}{}", r#"{"pin":"654321"}"#, " ".repeat(70_000));
    for body in [
        "",
        "secret-text",
        r#"{"pin":"secret-text"#,
        r#"{"pin":123456}"#,
        r#"{"pin":"12345"}"#,
        r#"{"pin":"123456","more":1}"#,
        &huge,
    ] {
        let got = answer(app.post("/api/gm/login", body)).await;
        assert_eq!(got, (400, detail("err.bad_request")));
    }
    let (status, body) = answer(app.get("/api/gm/login")).await;
    assert_eq!((status, body), (405, detail("err.bad_request")));
}

/// Whoever sends only a part of a request does not hold its place for long.
#[tokio::test]
async fn half_a_body_is_not_waited_for() {
    let app = test_app().await;
    let own = format!("http://{}", app.lan);
    let half = async |address: SocketAddr, origin: &str, path: &str| {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: {origin}\r\n\
             Content-Type: application/json\r\nContent-Length: 100\r\n\r\n{{"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut answer = String::new();
        // Until the server closes.
        let read = timeout(Duration::from_secs(15), stream.read_to_string(&mut answer));
        read.await.expect("still open").unwrap();
        assert!(answer.starts_with("HTTP/1.1 408 "), "{path}: {answer}");
    };
    let public = &app.ctx.config.public_url;
    tokio::join!(
        half(app.public, public, "/api/join"),
        half(app.public, public, "/api/player/relink"),
        half(app.public, public, "/api/push/subscribe"),
        half(app.lan, &own, "/api/gm/login"),
    );
}

#[tokio::test]
async fn pair_start_closed() {
    let app = test_app().await;
    let response = send(app.post("/api/pair/start", "{}")).await;
    assert_eq!(response.status(), 200);
    let (whole, pair) = set_cookie(&response);
    assert!(pair.starts_with("aui_dev="), "{whole}");
    let attributes: Vec<&str> = whole.split("; ").skip(1).collect();
    let expected = ["HttpOnly", "SameSite=Lax", "Path=/", "Max-Age=31536000"];
    assert_eq!(attributes, expected);
    let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(body["status"], "closed");

    // The screen keeps its cookie, unless it is not one of ours.
    let again = app.post("/api/pair/start", "{}").header(COOKIE, &pair);
    assert_eq!(set_cookie(&send(again).await).1, pair);
    for foreign in ["aui_dev=", "aui_dev=short"] {
        let request = app.post("/api/pair/start", "{}").header(COOKIE, foreign);
        let (_, new) = set_cookie(&send(request).await);
        assert_eq!(new.len(), pair.len(), "{new}");
        assert_ne!(new, pair);
    }
}

#[tokio::test]
async fn pairing() {
    let app = test_app().await;
    let open = |app: &TestApp| {
        let mut book = app.ctx.auth.pairing.lock().unwrap();
        book.open_window(60, Instant::now());
    };
    open(&app);
    let response = send(app.post("/api/pair/start", "{}")).await;
    let (_, cookie) = set_cookie(&response);
    let started: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(started["status"], "pending");
    let code = started["code"].as_str().unwrap().to_owned();
    let expires_in = started["expires_at"].as_u64().unwrap() - app.ctx.wall.ms();
    assert!((590_000..=600_000).contains(&expires_in), "{expires_in}");

    let status = |cookie: &str| app.get("/api/pair/status").header(COOKIE, cookie);
    assert_eq!(answer(status(&cookie)).await, (200, started));
    // Asking for the status starts nothing.
    let stranger = send(app.get("/api/pair/status")).await;
    assert!(!stranger.headers().contains_key(SET_COOKIE));
    let stranger = answer(status("aui_dev=stranger")).await;
    assert_eq!(stranger.1["status"], "closed");
    assert_eq!(app.ctx.auth.pairing.lock().unwrap().pending().len(), 1);

    let approved = app
        .ctx
        .auth
        .approve(&code, ViewName::Spectator, Some("Wall"));
    approved.unwrap();
    let start = app.post("/api/pair/start", "{}").header(COOKIE, &cookie);
    for request in [start, status(&cookie)] {
        let (_, body) = answer(request).await;
        assert_eq!(body["status"], "paired");
        assert_eq!(body["view"], "spectator");
        assert_eq!(body["name"], "Wall");
    }

    app.ctx.auth.pairing.lock().unwrap().close_window();
    let (_, body) = answer(status("aui_dev=stranger")).await;
    assert_eq!(body["status"], "closed");
}

#[tokio::test]
async fn pairing_limits() {
    let app = test_app().await;
    {
        let mut book = app.ctx.auth.pairing.lock().unwrap();
        let now = Instant::now();
        book.open_window(60, now);
        for n in 1..=8 {
            let address = Ipv4Addr::new(192, 168, 1, n).into();
            let cookie = format!("cookie-{n}");
            let started = book.start(&cookie, &cookie, address, "test", now, &mut rand::rng());
            assert!(matches!(started, StartOutcome::Pending(_)));
        }
    }
    let start = || answer(app.post("/api/pair/start", "{}"));
    for _ in 0..10 {
        assert_eq!(start().await, (409, detail("err.pairing_full")));
    }
    assert_eq!(start().await, (429, detail("err.rate_limited")));
}

#[tokio::test]
async fn gm_flow() {
    let app = test_app().await;
    let status = |cookie: &str| answer(app.get("/api/gm/status").header(COOKIE, cookie));
    let first = json!({ "pin_set": false, "logged_in": false, "locked_until": null, "lang": "en" });
    assert_eq!(status("a=b").await, (200, first));

    let setup = |token: &str| {
        let body = json!({ "pin": PIN, "setup_token": token });
        app.post("/api/gm/setup", &body.to_string())
    };
    let token = app.ctx.auth.setup_token().unwrap();
    let wrong = if token == "AAAAAAAA" {
        "CCCCCCCC"
    } else {
        "AAAAAAAA"
    };
    let refused = answer(setup(wrong)).await;
    assert_eq!(refused, (403, detail("err.bad_setup_token")));
    let response = send(setup(&token)).await;
    assert_eq!(response.status(), 204);
    let (whole, cookie) = set_cookie(&response);
    assert!(cookie.starts_with("aui_gm="), "{whole}");
    let attributes: Vec<&str> = whole.split("; ").skip(1).collect();
    let expected = ["HttpOnly", "SameSite=Strict", "Path=/", "Max-Age=86400"];
    assert_eq!(attributes, expected);
    let again = answer(setup(&token)).await;
    assert_eq!(again, (409, detail("err.pin_exists")));

    // Next to another cookie, as a browser sends it.
    let (_, now) = status(&format!("aui_dev=x; {cookie}")).await;
    assert_eq!(
        (&now["pin_set"], &now["logged_in"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(status("aui_gm=x").await.1["logged_in"], false);

    let logout = || app.post("/api/gm/logout", "{}");
    let stranger = answer(logout()).await;
    assert_eq!(stranger, (403, detail("err.forbidden")));
    let response = send(logout().header(COOKIE, &cookie)).await;
    assert_eq!(response.status(), 204);
    let (whole, _) = set_cookie(&response);
    assert!(
        whole.starts_with("aui_gm=;") && whole.ends_with("Max-Age=0"),
        "{whole}"
    );
    assert_eq!(status(&cookie).await.1["logged_in"], false);

    let response = send(login(&app, PIN)).await;
    assert_eq!(response.status(), 204);
    let (_, cookie) = set_cookie(&response);
    assert_eq!(status(&cookie).await.1["logged_in"], true);
}

#[tokio::test]
async fn login_errors() {
    let app = test_app().await;
    app.gm_session().await;
    for n in 0..5 {
        // The LAN listener does not believe a client about its address.
        let request = login(&app, "654321").header("CF-Connecting-IP", format!("192.168.1.{n}"));
        assert_eq!(answer(request).await, (401, detail("err.pin_wrong")));
    }
    let sixth = answer(login(&app, "654321")).await;
    assert_eq!(sixth, (429, detail("err.rate_limited")));
    assert_eq!(app.ctx.auth.login_failures().addresses, ["127.0.0.1"]);
}

#[tokio::test]
async fn static_fallback() {
    let app = test_app().await;
    write_static(&app);
    let text = async |path: &str| {
        let response = send(app.get(path)).await;
        let status = response.status().as_u16();
        (status, response.text().await.unwrap())
    };
    let index = (200, "<title>index</title>".to_owned());
    for path in ["/", "/gm", "/gm/anything", "/join", "/apix", "/assets"] {
        assert_eq!(text(path).await, index, "{path}");
    }
    assert_eq!(text("/assets/app.js").await, (200, "let a;".into()));
    let page = send(app.get("/gm")).await;
    assert_eq!(page.headers()[CONTENT_TYPE], "text/html");
    for address in [app.lan, app.public] {
        // Known to the browser or not, the page is asked for every time.
        for path in ["/play", "/index.html", "/sw.js"] {
            let page = || app.client.get(format!("http://{address}{path}"));
            let fresh = send(page()).await;
            let known = page().header(IF_NONE_MATCH, &fresh.headers()[ETAG]);
            let known = send(known).await;
            assert_eq!(
                (fresh.status().as_u16(), known.status().as_u16()),
                (200, 304)
            );
            for response in [fresh, known] {
                assert_eq!(response.headers()[CACHE_CONTROL], "no-cache", "{path}");
            }
        }
        let script = app.client.get(format!("http://{address}/assets/app.js"));
        let script = send(script).await;
        assert!(!script.headers().contains_key(CACHE_CONTROL));
    }

    // Longer than a file name may be: no such file, so the page here and 404 for the public.
    let long = format!("/{}", "a".repeat(300));
    assert_eq!(text(&long).await, index);
    let public = app.client.get(format!("http://{}{long}", app.public));
    assert_eq!(answer(public).await, (404, detail("err.bad_request")));
    // Nor can a file name hold these.
    for odd in ["/%00", "/a%00b.js", "/assets/%00", "/%0a", "/a%3Ab%7C"] {
        let lan = raw_get(app.lan, odd).await;
        assert!(lan.starts_with("HTTP/1.1 200 "), "{odd}: {lan}");
        assert!(lan.ends_with(&index.1), "{odd}: {lan}");
        let public = raw_get(app.public, odd).await;
        assert!(public.starts_with("HTTP/1.1 404 "), "{odd}: {public}");
    }
    let wrong_method = answer(app.post("/gm", "{}")).await;
    assert_eq!(wrong_method, (405, detail("err.bad_request")));

    for path in ["/api", "/api/", "/api/nope", "/ws/x", "/cam", "/cam/x"] {
        let got = answer(app.get(path)).await;
        assert_eq!(got, (404, detail("err.bad_request")), "{path}");
    }

    // The setup token lies next to the static folder.
    let secret = app.ctx.auth.setup_token().unwrap();
    for up in ["/../", "/..%2f", "/%2e%2e/", "/..%5c", "/assets/../../"] {
        for address in [app.lan, app.public] {
            let got = raw_get(address, &format!("{up}setup-token")).await;
            assert!(got.starts_with("HTTP/1.1 "), "{got}");
            assert!(!got.contains(&secret), "{up}");
        }
    }
}

#[tokio::test]
async fn public_allow_list() {
    let app = test_app().await;
    write_static(&app);
    let gm = app.gm_session().await;
    let hosts = [app.public.to_string(), app.lan.to_string(), "x".into()];
    for host in &hosts {
        let request = |method: Method, path: &str| {
            let url = format!("http://{}{path}", app.public);
            app.client.request(method, url).header(HOST, host)
        };
        for path in [
            "/gm",
            "/gm/x",
            "/api/gm/status",
            "/api/pair/start",
            "/api/pair/status",
            "/api/nope",
            "/cam/1.mjpg",
            "/ws/cams",
            "/ws?as=gm",
            "/assets",
            "/b",
            "/nope.js",
            // Other spellings of what is not on the list.
            "//gm",
            "/gm/",
            "/GM",
            "/%67m",
            "/Api/gm/status",
            "//api/gm/status",
            "/api%2Fgm%2Fstatus",
        ] {
            let got = answer(request(Method::GET, path).header(COOKIE, &gm)).await;
            assert_eq!(got, (404, detail("err.bad_request")), "{path} {host}");
        }
        for path in POSTS {
            let post = request(Method::POST, path)
                .header(ORIGIN, &app.ctx.config.public_url)
                .header(CONTENT_TYPE, "application/json")
                .body("{}");
            assert_eq!(answer(post).await.0, 404, "{path} {host}");
        }
        assert_eq!(answer(request(Method::POST, "/gm")).await.0, 404);

        let root = send(request(Method::GET, "/")).await;
        assert_eq!(root.status(), 302);
        assert_eq!(root.headers()[LOCATION], "/play");
        for path in ["/join", "/play", "/b/x", "/t/x"] {
            let page = send(request(Method::GET, path)).await;
            assert_eq!(page.status(), 200, "{path}");
            assert_eq!(page.text().await.unwrap(), "<title>index</title>");
        }
        let script = send(request(Method::GET, "/assets/app.js")).await;
        assert_eq!(script.text().await.unwrap(), "let a;");
        assert_eq!(answer(request(Method::GET, "/api/health")).await.0, 200);
        assert_eq!(answer(request(Method::GET, "/api/public")).await.0, 200);
    }
}

#[tokio::test]
async fn shutdown_is_bounded() {
    let app = test_app().await;
    let phone = common::fake_cam("Phone").await;
    let host = Ipv4Addr::LOCALHOST.to_string();
    let added = app.ctx.cams.add_manual(&host, phone.port(), Some(1)).await;
    added.unwrap();
    let ready = async {
        while app.ctx.cams.slots()[0].torch != TorchCapability::Ready {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(20), ready).await.unwrap();

    // From here on the phone answers nothing, and the light is on its way.
    phone.set_silent(true);
    app.ctx.cams.test_torch(1).await.unwrap();
    let start = Instant::now();
    shutdown(&app.ctx).await;
    let took = start.elapsed();
    assert!(
        took > Duration::from_secs(1),
        "nothing was hanging: {took:?}"
    );
    assert!(took < Duration::from_secs(6), "{took:?}");
    // A second call has nothing left to do.
    shutdown(&app.ctx).await;
    phone.set_silent(false);
    phone.stop().await;
}
