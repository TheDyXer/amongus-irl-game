//! Web push to the players' phones (docs/CONTRACT-PHASE2.md §5): one that is locked or in a pocket
//! still tells of a kill and a meeting.
//!
//! The keys of the players, the addresses of their subscriptions and the private VAPID key are
//! secrets: none of them goes into a log or an error.

use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderValue, Request, StatusCode, Uri};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use futures_util::future::BoxFuture;
use reqwest::{Client, Url, redirect};
use serde_json::json;
use tokio::sync::Semaphore;
use tokio::time::timeout;
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair};
use web_push_native::p256::PublicKey;
use web_push_native::{Auth, WebPushBuilder};

use crate::BoxErr;
use crate::error::{ActionResult, err};
use crate::game::PushKind;
use crate::storage::Storage;
use crate::wire::{Lang, PushSub};

const VAPID_KEY: &str = "vapid";
const HOSTS: [&str; 2] = ["fcm.googleapis.com", "web.push.apple.com"];
const HOST_ENDINGS: [&str; 2] = [".push.services.mozilla.com", ".notify.windows.com"];
/// How long a push service keeps a message for a phone that is not reachable.
const TTL_SECONDS: u64 = 30;
/// For one message, from the connection to the answer.
const LIMIT: Duration = Duration::from_secs(10);

/// At the same time: a full lobby's 15 for a meeting and the up to 14 kills that land with it.
const MAX_SENDING: usize = 32;

/// How a message leaves the server. The tests bring their own, so none of them reaches a push
/// service.
pub trait PushSender: Send + Sync {
    /// The status of the answer.
    fn send(&self, request: Request<Vec<u8>>) -> BoxFuture<'static, Result<StatusCode, BoxErr>>;
}

pub struct HttpSender(Client);

impl HttpSender {
    /// Fails when the system has no certificates to check the push services with.
    pub fn new() -> reqwest::Result<HttpSender> {
        let client = Client::builder()
            .no_proxy()
            .https_only(true)
            // An answer must not send the server to any other address.
            .redirect(redirect::Policy::none())
            .build()?;
        Ok(HttpSender(client))
    }
}

impl PushSender for HttpSender {
    fn send(&self, request: Request<Vec<u8>>) -> BoxFuture<'static, Result<StatusCode, BoxErr>> {
        let client = self.0.clone();
        Box::pin(async move {
            // The errors are logged, and the address is as good as a key.
            let request = request.try_into().map_err(reqwest::Error::without_url)?;
            let answer = client.execute(request).await;
            Ok(answer.map_err(reqwest::Error::without_url)?.status())
        })
    }
}

pub struct Push {
    storage: Arc<Storage>,
    /// `None` when push is off.
    vapid: Option<Arc<Vapid>>,
    slots: Arc<Semaphore>,
}

/// Who the push services see as the sender, and the way to them.
struct Vapid {
    keys: ES256KeyPair,
    subject: String,
    sender: Arc<dyn PushSender>,
}

impl Push {
    /// Off when `subject` is empty.
    pub fn new(storage: Arc<Storage>, subject: String, sender: Arc<dyn PushSender>) -> Push {
        if subject.is_empty() {
            return Push::off(storage);
        }
        let vapid = Vapid {
            keys: saved_keys(&storage),
            subject,
            sender,
        };
        Push {
            vapid: Some(Arc::new(vapid)),
            ..Push::off(storage)
        }
    }

    /// Sends nothing and makes no key.
    pub fn off(storage: Arc<Storage>) -> Push {
        Push {
            storage,
            vapid: None,
            slots: Arc::new(Semaphore::new(MAX_SENDING)),
        }
    }

    /// The key that a page subscribes with, base64url. `None` when push is off.
    pub fn public_key(&self) -> Option<String> {
        let key = self.vapid.as_ref()?.keys.public_key();
        Some(BASE64_URL_SAFE_NO_PAD.encode(key.public_key().to_bytes_uncompressed()))
    }

    /// Takes the place of the player's subscription before. `token_hash` is the session that asks:
    /// it may have moved to another phone since the request came in.
    pub fn subscribe(&self, player: &str, token_hash: &str, sub: &PushSub) -> ActionResult<()> {
        if message_to(sub).is_none() {
            return Err(err("err.bad_push_endpoint"));
        }
        if !self.storage.save_push_sub(player, token_hash, sub) {
            return Err(err("err.forbidden"));
        }
        Ok(())
    }

    pub fn forget(&self, player: &str) {
        self.storage.delete_push_sub(player);
    }

    /// Returns at once; whatever goes wrong is only logged.
    pub fn send(&self, player: &str, kind: PushKind, lang: Lang) {
        let Some(vapid) = self.vapid.clone() else {
            return;
        };
        let Some(sub) = self.storage.push_sub(player) else {
            return;
        };
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            tracing::warn!("a push message is dropped: too many are on their way");
            return;
        };
        let storage = self.storage.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let Some(request) = vapid.request(&sub, kind, lang) else {
                tracing::warn!("a push message could not be made");
                return;
            };
            match timeout(LIMIT, vapid.sender.send(request)).await {
                Ok(Ok(status)) if status.is_success() => {}
                // The browser has ended the subscription.
                Ok(Ok(StatusCode::NOT_FOUND | StatusCode::GONE)) => {
                    storage.delete_push_endpoint(&sub.endpoint);
                }
                Ok(Ok(status)) => tracing::warn!(%status, "a push service refused a message"),
                Ok(Err(error)) => tracing::warn!("a push message was not sent: {error}"),
                Err(_) => tracing::warn!("a push service did not answer in time"),
            }
        });
    }
}

impl Vapid {
    fn request(&self, sub: &PushSub, kind: PushKind, lang: Lang) -> Option<Request<Vec<u8>>> {
        let t = match kind {
            PushKind::Killed => "killed",
            PushKind::Meeting => "meeting",
        };
        let payload = json!({ "t": t, "lang": lang }).to_string();
        let message = message_to(sub)?.with_vapid(&self.keys, &self.subject);
        let mut request = message.build(payload).ok()?;
        let headers = request.headers_mut();
        // Not through the builder: that would end the signature after 30 s as well, too early for
        // a clock that is a little off.
        headers.insert("ttl", TTL_SECONDS.into());
        headers.insert("urgency", HeaderValue::from_static("high"));
        Some(request)
    }
}

/// The key pair of this server. Made only once: a new one would end every subscription.
fn saved_keys(storage: &Storage) -> ES256KeyPair {
    let saved = storage.get_json::<String>(VAPID_KEY);
    let saved = saved.and_then(|text| BASE64_URL_SAFE_NO_PAD.decode(text).ok());
    let saved = saved.and_then(|bytes| ES256KeyPair::from_bytes(&bytes).ok());
    saved.unwrap_or_else(|| {
        let keys = ES256KeyPair::generate();
        let text = BASE64_URL_SAFE_NO_PAD.encode(keys.to_bytes());
        storage.set_json(VAPID_KEY, &text);
        keys
    })
}

/// `None` when the endpoint is not allowed or a key is not one. Asked before a subscription is
/// saved and again before every message.
fn message_to(sub: &PushSub) -> Option<WebPushBuilder> {
    let endpoint: Uri = sub.endpoint.parse().ok()?;
    // The text that the HTTP client will read, which need not be the one that came in.
    if !endpoint_allowed(&endpoint.to_string()) {
        return None;
    }
    let bytes = |text: &str| BASE64_URL_SAFE_NO_PAD.decode(text).ok();
    let key = PublicKey::from_sec1_bytes(&bytes(&sub.p256dh)?).ok()?;
    let auth = Auth::try_from(bytes(&sub.auth)?).ok()?;
    Some(WebPushBuilder::new(endpoint, key, auth))
}

/// Whether this is the https address of a known push service. The server sends nothing anywhere
/// else, whatever a player's page asks for.
pub fn endpoint_allowed(endpoint: &str) -> bool {
    // The parser of the HTTP client, so that both see the same host.
    let Ok(url) = Url::parse(endpoint) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    let known = HOSTS.contains(&host) || HOST_ENDINGS.iter().any(|end| host.ends_with(end));
    let no_login = url.username().is_empty() && url.password().is_none();
    // `port` is `None` for 443.
    known && url.scheme() == "https" && no_login && url.port().is_none()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::config::Config;

    struct Nowhere;

    impl PushSender for Nowhere {
        fn send(&self, _: Request<Vec<u8>>) -> BoxFuture<'static, Result<StatusCode, BoxErr>> {
            unreachable!("nothing is sent here")
        }
    }

    #[test]
    fn endpoint_allowed_table() {
        for (endpoint, expected) in [
            ("https://fcm.googleapis.com/fcm/send/x", true),
            ("https://updates.push.services.mozilla.com/x", true),
            ("https://web.push.apple.com/x", true),
            ("https://db5.notify.windows.com/w/?token=x", true),
            ("https://fcm.googleapis.com:443/x", true),
            ("https://FCM.googleapis.com/x", true),
            ("http://fcm.googleapis.com/x", false),
            ("https://evil.example/x", false),
            ("https://fcm.googleapis.com.evil.example/x", false),
            ("https://evilfcm.googleapis.com/x", false),
            ("https://evilpush.services.mozilla.com/x", false),
            ("https://push.services.mozilla.com/x", false),
            ("https://notify.windows.com.evil.example/x", false),
            ("https://fcm.googleapis.com:8443/x", false),
            ("https://someone@fcm.googleapis.com/x", false),
            ("https://:secret@fcm.googleapis.com/x", false),
            ("https://fcm.googleapis.com@evil.example/x", false),
            ("https://evil.example/https://fcm.googleapis.com/x", false),
            ("https://evil.example#fcm.googleapis.com", false),
            ("https://192.0.2.1/x", false),
            ("fcm.googleapis.com/x", false),
            ("", false),
        ] {
            assert_eq!(endpoint_allowed(endpoint), expected, "{endpoint}");
        }
    }

    /// Fails before any connection, and the error does not give the address away.
    #[tokio::test]
    async fn only_https_is_sent() {
        let request = Request::post("http://127.0.0.1:9/secret").body(Vec::new());
        let sending = HttpSender::new().unwrap().send(request.unwrap());
        let error = timeout(LIMIT, sending).await.unwrap().unwrap_err();
        assert!(!error.to_string().contains("secret"), "{error}");
        let error = error.downcast::<reqwest::Error>().unwrap();
        assert!(error.is_builder());
    }

    /// What `build` does when `HttpSender` cannot be made.
    #[tokio::test]
    async fn server_starts_without_a_sender() {
        let dir = std::env::temp_dir().join(format!("aui-no-sender-{}", std::process::id()));
        let mut config = Config::for_test(&dir);
        config.vapid_subject = "mailto:admin@example.org".into();
        let app = crate::build_with(config, None).await.unwrap();
        assert_eq!(app.push.public_key(), None);
        assert_eq!(app.storage.get_json::<String>(VAPID_KEY), None);
        crate::shutdown(&app).await;
        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn vapid_key_is_stable() {
        let storage = Arc::new(Storage::open(Path::new(":memory:")).unwrap());
        let start = |subject: &str| Push::new(storage.clone(), subject.into(), Arc::new(Nowhere));
        // Without a contact push is off, and no key is made.
        assert_eq!(start("").public_key(), None);
        assert_eq!(storage.get_json::<String>("vapid"), None);

        let key = start("mailto:admin@example.org").public_key().unwrap();
        let bytes = BASE64_URL_SAFE_NO_PAD.decode(&key).unwrap();
        // An uncompressed point, as `pushManager.subscribe` wants it.
        assert_eq!((bytes.len(), bytes[0]), (65, 4));
        let again = start("https://example.org/contact").public_key();
        assert_eq!(again.as_ref(), Some(&key));
    }
}
