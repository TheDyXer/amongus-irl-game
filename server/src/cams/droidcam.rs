//! Control calls to a DroidCam phone. Best effort: many of them need the paid app, and the paths change.

use std::time::Duration;

use reqwest::{Client, Method, Response, StatusCode, Url};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_BODY: usize = 16 << 10;
const MAX_NAME: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorchOutcome {
    Ok,
    ProRequired,
    Unsupported,
    /// Nobody knows whether the torch changed.
    Timeout,
}

pub async fn phone_name(client: &Client, host: &str, port: u16) -> Option<String> {
    let body = get(client, host, port, "/v1/phone/name").await?;
    let text = String::from_utf8_lossy(&body);
    let line = text.trim().lines().next()?;
    let printable = line.chars().filter(|c| !c.is_control());
    let name: String = printable.take(MAX_NAME).collect();
    (!name.is_empty()).then_some(name)
}

/// `(level, charging)`
pub async fn battery(client: &Client, host: &str, port: u16) -> Option<(u8, bool)> {
    let info = get_json(client, host, port, "/v1/phone/battery_info").await?;
    let level = info["level"]
        .as_f64()
        .filter(|l| (0.0..=100.0).contains(l))?;
    let charging = info["amps"].as_f64().is_some_and(|amps| amps > 0.0);
    Some((level as u8, charging))
}

pub async fn torch_toggle(client: &Client, host: &str, port: u16) -> TorchOutcome {
    let url = phone_url(host, port, "/v1/camera/torch_toggle");
    match call(client, Method::PUT, url).await {
        Some((status, _)) if status.is_success() => TorchOutcome::Ok,
        Some((status, _)) if status.as_u16() == 550 => TorchOutcome::ProRequired,
        Some((status, _)) if status.is_client_error() => TorchOutcome::Unsupported,
        _ => TorchOutcome::Timeout,
    }
}

/// `led_on` is what DroidCam's own web page reads: negative means "no torch". Not yet seen on a
/// real phone (Phase 1 gate).
pub async fn torch_state(client: &Client, host: &str, port: u16) -> Option<bool> {
    let info = get_json(client, host, port, "/v1/camera/info").await?;
    let led = info["led_on"].as_i64().filter(|led| *led >= 0)?;
    Some(led > 0)
}

pub fn video_url(host: &str, port: u16, size: &str) -> Url {
    phone_url(host, port, &format!("/video/{size}"))
}

/// A bad host stays `invalid`, a name that never resolves.
fn phone_url(host: &str, port: u16, path: &str) -> Url {
    let mut url = Url::parse("http://invalid").expect("a valid URL");
    let _ = url.set_host(Some(host));
    let _ = url.set_port(Some(port));
    url.set_path(path);
    url
}

async fn get_json(client: &Client, host: &str, port: u16, path: &str) -> Option<Value> {
    serde_json::from_slice(&get(client, host, port, path).await?).ok()
}

async fn get(client: &Client, host: &str, port: u16, path: &str) -> Option<Vec<u8>> {
    let (status, body) = call(client, Method::GET, phone_url(host, port, path)).await?;
    (status == StatusCode::OK).then_some(body)
}

/// The status and at most `MAX_BODY` bytes; a body that breaks off is cut short.
async fn call(client: &Client, method: Method, url: Url) -> Option<(StatusCode, Vec<u8>)> {
    let request = client.request(method, url).timeout(TIMEOUT);
    let mut response = request.send().await.ok()?;
    let mut body = Vec::new();
    read_capped(&mut response, MAX_BODY, &mut body).await;
    Some((response.status(), body))
}

/// Fills the caller's `body`, so the bytes survive when the caller stops waiting.
pub(super) async fn read_capped(response: &mut Response, max: usize, body: &mut Vec<u8>) {
    while body.len() < max
        && let Ok(Some(chunk)) = response.chunk().await
    {
        body.extend_from_slice(&chunk);
    }
    body.truncate(max);
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr};

    use fake_droidcam::{FakeDroidCam, Options, Torch};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::Instant;

    use super::*;

    const LOCALHOST: &str = "127.0.0.1";

    async fn fake(torch: Torch) -> FakeDroidCam {
        let options = Options {
            name: "Cam phone".into(),
            torch,
            ..Options::default()
        };
        let any_port = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        FakeDroidCam::start(options, any_port, false).await
    }

    /// Answers every request with the same bytes.
    async fn raw(answer: Vec<u8>) -> u16 {
        let listener = TcpListener::bind((LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 4096]).await;
                let _ = socket.write_all(&answer).await;
            }
        });
        port
    }

    #[tokio::test]
    async fn battery_and_torch() {
        let client = reqwest::Client::new();
        let phone = fake(Torch::Ready).await;
        let port = phone.port();
        let name = phone_name(&client, LOCALHOST, port).await;
        assert_eq!(name.as_deref(), Some("Cam phone"));
        assert_eq!(battery(&client, LOCALHOST, port).await, Some((80, true)));

        assert_eq!(torch_state(&client, LOCALHOST, port).await, Some(false));
        let outcome = torch_toggle(&client, LOCALHOST, port).await;
        assert_eq!(outcome, TorchOutcome::Ok);
        assert!(phone.torch_on());
        assert_eq!(phone.torch_toggles(), 1);
        assert_eq!(torch_state(&client, LOCALHOST, port).await, Some(true));

        for (torch, expected) in [
            (Torch::Pro, TorchOutcome::ProRequired),
            (Torch::None, TorchOutcome::Unsupported),
        ] {
            let phone = fake(torch).await;
            let outcome = torch_toggle(&client, LOCALHOST, phone.port()).await;
            assert_eq!(outcome, expected);
            assert_eq!(phone.torch_toggles(), 0);
            assert_eq!(torch_state(&client, LOCALHOST, phone.port()).await, None);
        }
    }

    #[tokio::test]
    async fn timeout_does_not_panic() {
        let listener = TcpListener::bind((LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let silent = tokio::spawn(async move {
            let mut open = Vec::new();
            loop {
                open.push(listener.accept().await.unwrap());
            }
        });
        let started = Instant::now();
        let outcome = torch_toggle(&reqwest::Client::new(), LOCALHOST, port).await;
        assert_eq!(outcome, TorchOutcome::Timeout);
        assert!(started.elapsed() < Duration::from_secs(3));
        silent.abort();
    }

    #[tokio::test]
    async fn bad_answers_are_none() {
        let client = reqwest::Client::new();
        for answer in [
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nnot json",
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"level\":900}",
            "HTTP/1.1 500 Oops\r\nConnection: close\r\n\r\n{\"level\":80,\"led_on\":1}",
            "nonsense",
        ] {
            let port = raw(answer.into()).await;
            assert_eq!(battery(&client, LOCALHOST, port).await, None, "{answer}");
            assert_eq!(torch_state(&client, LOCALHOST, port).await, None);
        }

        // A name is one short line; the rest of a big answer is not read.
        let mut answer = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n A\tphone\nsecond".to_vec();
        answer.resize(1 << 20, b'x');
        let port = raw(answer).await;
        let name = phone_name(&client, LOCALHOST, port).await;
        assert_eq!(name.as_deref(), Some("Aphone"));
        let port = raw(format!("HTTP/1.1 200 OK\r\n\r\n{}", "é".repeat(99)).into()).await;
        let name = phone_name(&client, LOCALHOST, port).await;
        assert_eq!(name, Some("é".repeat(32)));
        let port = raw(b"HTTP/1.1 200 OK\r\n\r\n\x01\x02".to_vec()).await;
        assert_eq!(phone_name(&client, LOCALHOST, port).await, None);
    }

    #[test]
    fn video_url_is_built_safely() {
        let url = video_url("192.168.1.20", 4747, "640x480");
        assert_eq!(url.as_str(), "http://192.168.1.20:4747/video/640x480");
        let url = video_url("no host/evil", 4747, "a?b#c");
        assert_eq!(url.as_str(), "http://invalid:4747/video/a%3Fb%23c");
    }
}
