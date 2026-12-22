//! Who may do what: tokens, screen pairing, the GM PIN and GM sessions (docs/CONTRACT.md §2).

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use argon2::password_hash::Error as HashError;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;
use rand::{Rng, RngExt};
use sha2::{Digest, Sha256};
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;

use crate::config::{Config, Timings};
use crate::error::{ActionResult, err};
use crate::storage::{DeviceRow, GmSessionRow, Storage};
use crate::time::Wall;
use crate::wire::{Lang, LoginFailures, PAIR_ALPHABET, PinBody, ViewName};

pub const COOKIE_DEVICE: &str = "aui_dev";
pub const COOKIE_GM: &str = "aui_gm";

const MAX_PENDING: usize = 8;
const STARTS_PER_MINUTE: usize = 10;
const CODE_TRIES: usize = 50;
const USER_AGENT_CHARS: usize = 120;
const DEFAULT_MAX_FPS: u8 = 15;

pub(crate) const MINUTE: Duration = Duration::from_secs(60);
const FAILURES_PER_MINUTE: usize = 5;
const FAILURE_WINDOW: Duration = Duration::from_secs(600);
const FAILURES_TO_LOCK: usize = 10;
const LOCK_TIME: Duration = Duration::from_secs(300);

// ---------------------------------------------------------------- tokens and hints

/// A cookie value: 32 random bytes, base64url. Only its `hash_token` is ever stored.
pub fn new_token() -> String {
    BASE64_URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

/// SHA-256, hex.
pub fn hash_token(token: &str) -> String {
    hex(&Sha256::digest(token))
}

/// What the GM reads next to a pairing code or a session.
pub fn hint_from_user_agent(ua: &str) -> &'static str {
    let has = |text: &str| ua.contains(text);
    if has("Android") {
        // Sony TVs give their model name only.
        if has("TV") || has("BRAVIA") {
            "Android TV"
        } else {
            "Android phone"
        }
    } else if ["Tizen", "Web0S", "webOS", "SmartTV", "SMART-TV"]
        .into_iter()
        .any(has)
    {
        "Smart TV"
    } else if has("Windows") {
        "Windows PC"
    } else if has("iPhone") {
        "iPhone"
    } else if has("Macintosh") {
        "Mac"
    } else if has("Linux") {
        "Linux PC"
    } else {
        "Browser"
    }
}

fn new_id() -> String {
    hex(&random_bytes::<8>())
}

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    os_rng().fill_bytes(&mut bytes);
    bytes
}

fn os_rng() -> UnwrapErr<SysRng> {
    UnwrapErr(SysRng)
}

pub(crate) fn random_letters(len: usize, rng: &mut impl Rng) -> String {
    let letters = PAIR_ALPHABET.as_bytes();
    (0..len)
        .map(|_| char::from(letters[rng.random_range(0..letters.len())]))
        .collect()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn cut_user_agent(ua: &str) -> String {
    ua.chars().take(USER_AGENT_CHARS).collect()
}

// ---------------------------------------------------------------- pairing

/// A screen that waits for the GM. No `Debug`: the token hash must not reach a log.
#[derive(Clone)]
pub struct Pending {
    pub code: String,
    pub token_hash: String,
    pub address: IpAddr,
    pub user_agent: String,
    pub created: Instant,
    pub expires: Instant,
}

pub enum StartOutcome {
    /// The window is closed, or the GM rejected this screen.
    Closed,
    Pending(Pending),
    Full,
    RateLimited,
}

/// The pairing window and the screens waiting in it.
pub struct PairingBook {
    ttl: Duration,
    window_max: Duration,
    window_until: Option<Instant>,
    pending: Vec<Pending>,
    /// Token hash and address of each rejected screen, until the window closes.
    rejected: Vec<(String, IpAddr)>,
    /// The counted `start` calls of the last minute.
    starts: VecDeque<(Instant, IpAddr)>,
}

impl PairingBook {
    fn new(timings: &Timings) -> PairingBook {
        PairingBook {
            ttl: timings.pairing_ttl,
            window_max: timings.pairing_window_max,
            window_until: None,
            pending: Vec::new(),
            rejected: Vec::new(),
            starts: VecDeque::new(),
        }
    }

    /// Opens the window, or moves the end of an open one.
    pub fn open_window(&mut self, seconds: u64, now: Instant) {
        // An ended window may still hold its requests until the next `expire`.
        if self.window_until(now).is_none() {
            self.close_window();
        }
        self.window_until = Some(now + Duration::from_secs(seconds).min(self.window_max));
    }

    pub fn close_window(&mut self) {
        self.window_until = None;
        self.pending.clear();
        self.rejected.clear();
    }

    /// `None` when the window is closed.
    pub fn window_until(&self, now: Instant) -> Option<Instant> {
        self.window_until.filter(|until| *until > now)
    }

    /// Finds the request of `token_hash`, or creates one for `new_hash`: a cookie that is not known
    /// here may be a copy of a revoked screen's.
    pub fn start(
        &mut self,
        token_hash: &str,
        new_hash: &str,
        address: IpAddr,
        user_agent: &str,
        now: Instant,
        rng: &mut impl Rng,
    ) -> StartOutcome {
        let rejected = |(hash, ip): &(String, IpAddr)| hash == token_hash || *ip == address;
        // Before the rate limit: a page that gets this answer asks again every 3 s.
        if self.window_until(now).is_none() || self.rejected.iter().any(rejected) {
            return StartOutcome::Closed;
        }
        forget_old(&mut self.starts, MINUTE, now);
        if count_recent(&self.starts, address, now) >= STARTS_PER_MINUTE {
            return StartOutcome::RateLimited;
        }
        self.starts.push_back((now, address));

        self.pending
            .retain(|p| p.expires > now && (p.token_hash == token_hash || p.address != address));
        let expires = now + self.ttl;
        let user_agent = cut_user_agent(user_agent);
        if let Some(known) = self.pending.iter_mut().find(|p| p.token_hash == token_hash) {
            known.address = address;
            known.user_agent = user_agent;
            known.expires = expires;
            return StartOutcome::Pending(known.clone());
        }
        if self.pending.len() >= MAX_PENDING {
            return StartOutcome::Full;
        }
        let Some(code) = (0..CODE_TRIES)
            .map(|_| random_letters(4, rng))
            .find(|code| self.by_code(code).is_none())
        else {
            return StartOutcome::Full;
        };
        let pending = Pending {
            code,
            token_hash: new_hash.to_owned(),
            address,
            user_agent,
            created: now,
            expires,
        };
        self.pending.push(pending.clone());
        StartOutcome::Pending(pending)
    }

    /// Renews the code of a screen that is still connected.
    pub fn keep_alive(&mut self, token_hash: &str, now: Instant) {
        let mut pending = self.pending.iter_mut();
        if let Some(known) = pending.find(|p| p.token_hash == token_hash && p.expires > now) {
            known.expires = now + self.ttl;
        }
    }

    pub fn by_code(&self, code: &str) -> Option<&Pending> {
        self.pending.iter().find(|p| p.code == code)
    }

    /// Removes and returns a request; the screen may start again.
    pub fn take(&mut self, code: &str) -> Option<Pending> {
        let index = self.pending.iter().position(|p| p.code == code)?;
        Some(self.pending.remove(index))
    }

    /// Removes a request and keeps its cookie and address out until the window closes.
    pub fn reject(&mut self, code: &str) -> bool {
        let taken = self.take(code);
        let found = taken.is_some();
        self.rejected
            .extend(taken.map(|pending| (pending.token_hash, pending.address)));
        found
    }

    /// Closes an ended window and drops expired codes. True when anything changed.
    pub fn expire(&mut self, now: Instant) -> bool {
        if self.window_until.is_some_and(|until| until <= now) {
            self.close_window();
            return true;
        }
        let before = self.pending.len();
        self.pending.retain(|p| p.expires > now);
        self.pending.len() != before
    }

    /// Oldest first.
    pub fn pending(&self) -> Vec<Pending> {
        self.pending.clone()
    }
}

// ---------------------------------------------------------------- login limits

/// Counts wrong PINs, per address and overall.
#[derive(Default)]
pub struct LoginLimiter {
    failures: VecDeque<(Instant, IpAddr)>,
    locked_until: Option<Instant>,
}

impl LoginLimiter {
    pub fn check(&self, ip: IpAddr, now: Instant) -> ActionResult<()> {
        if self.locked_until(now).is_some() {
            return Err(err("err.login_locked"));
        }
        if count_recent(&self.failures, ip, now) >= FAILURES_PER_MINUTE {
            return Err(err("err.rate_limited"));
        }
        Ok(())
    }

    pub fn fail(&mut self, ip: IpAddr, now: Instant) {
        forget_old(&mut self.failures, FAILURE_WINDOW, now);
        self.failures.push_back((now, ip));
        if self.failures.len() >= FAILURES_TO_LOCK {
            self.locked_until = Some(now + LOCK_TIME);
        }
    }

    /// `None` when login is not locked.
    pub fn locked_until(&self, now: Instant) -> Option<Instant> {
        self.locked_until.filter(|until| *until > now)
    }

    /// The failures of the last ten minutes.
    pub fn snapshot(&self, wall: &Wall, now: Instant) -> LoginFailures {
        let mut recent = self.failures.clone();
        forget_old(&mut recent, FAILURE_WINDOW, now);
        let mut addresses = Vec::new();
        for (_, ip) in &recent {
            let address = ip.to_string();
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        LoginFailures {
            count: recent.len() as u32,
            last_at: recent.back().map(|(at, _)| wall.ms_at(*at)),
            addresses,
            locked_until: self.locked_until(now).map(|until| wall.ms_at(until)),
        }
    }
}

pub(crate) fn forget_old(events: &mut VecDeque<(Instant, IpAddr)>, age: Duration, now: Instant) {
    events.retain(|(at, _)| now.duration_since(*at) < age);
}

/// How many events of the last minute came from `ip`.
pub(crate) fn count_recent(
    events: &VecDeque<(Instant, IpAddr)>,
    ip: IpAddr,
    now: Instant,
) -> usize {
    let recent = |(at, from): &&(Instant, IpAddr)| *from == ip && now.duration_since(*at) < MINUTE;
    events.iter().filter(recent).count()
}

// ---------------------------------------------------------------- the service

type PinLock = OwnedMutexGuard<()>;

pub struct Auth {
    /// Keep this locked from the `device_for_token` check to the `start` call. Otherwise an
    /// approval in between leaves a paired screen waiting for a second one.
    pub pairing: Mutex<PairingBook>,
    limiter: Mutex<LoginLimiter>,
    /// Held while a PIN is checked or changed: parallel guesses cannot pass the limiter
    /// together, and a login cannot slip in between a PIN change and the end of old sessions.
    /// Owned guards, so that `blocking` can keep it until a hash is done.
    pin_lock: Arc<tokio::sync::Mutex<()>>,
    /// `Some` when there was no PIN at the start.
    setup_token: Option<String>,
    storage: Arc<Storage>,
    config: Arc<Config>,
    wall: Wall,
}

impl Auth {
    /// Without a PIN, creates the setup token, writes it to the data folder and logs it.
    pub fn new(storage: Arc<Storage>, config: Arc<Config>, wall: Wall) -> Auth {
        let path = setup_token_path(&config);
        let setup_token = if storage.get_pin_hash().is_some() {
            delete_setup_token(&path);
            None
        } else {
            let token = random_letters(8, &mut os_rng());
            std::fs::create_dir_all(&config.data_dir)
                .and_then(|()| std::fs::write(&path, &token))
                .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));
            tracing::info!("no GM PIN yet, setup token: {token}");
            Some(token)
        };
        Auth {
            pairing: Mutex::new(PairingBook::new(&config.timings)),
            limiter: Mutex::default(),
            pin_lock: Arc::default(),
            setup_token,
            storage,
            config,
            wall,
        }
    }

    /// The paired device that holds this cookie.
    pub fn device_for_token(&self, token: Option<&str>) -> Option<DeviceRow> {
        self.storage.device_by_token_hash(&hash_token(token?))
    }

    /// The GM session of this cookie, unless it has ended.
    pub fn gm_session_for_token(&self, token: Option<&str>) -> Option<GmSessionRow> {
        self.storage
            .gm_session(&hash_token(token?), self.now_seconds())
    }

    /// Sets the first PIN and logs in. Returns the cookie token and the session.
    pub async fn setup_pin(
        &self,
        pin: &str,
        setup_token: &str,
        address: IpAddr,
        user_agent: &str,
    ) -> ActionResult<(String, GmSessionRow)> {
        let pin = checked_pin(pin)?;
        let pin_lock = self.pin_lock.clone().lock_owned().await;
        if self.storage.get_pin_hash().is_some() {
            return Err(err("err.pin_exists"));
        }
        // Comparing hashes takes the same time however much of a guess is right.
        let right = self
            .setup_token()
            .is_some_and(|token| hash_token(&token) == hash_token(setup_token));
        if !right {
            return Err(err("err.bad_setup_token"));
        }
        let (_pin_lock, hash) = blocking(pin_lock, move || hash_pin(&pin)).await;
        // `aui-server set-pin` is another process, which `pin_lock` does not hold back.
        if !self.storage.set_pin_hash_if_absent(&hash) {
            return Err(err("err.pin_exists"));
        }
        delete_setup_token(&setup_token_path(&self.config));
        Ok(self.new_session(address, user_agent))
    }

    /// Returns the cookie token and the session.
    pub async fn login(
        &self,
        pin: &str,
        address: IpAddr,
        user_agent: &str,
    ) -> ActionResult<(String, GmSessionRow)> {
        let pin = checked_pin(pin)?;
        let pin_lock = self.pin_lock.clone().lock_owned().await;
        let _pin_lock = self.check_pin(pin_lock, pin, address).await?;
        Ok(self.new_session(address, user_agent))
    }

    pub fn logout(&self, session_id: &str) {
        self.storage.delete_gm_session(session_id);
    }

    /// Ends every other session and returns their ids. A wrong `old` counts as a failed login.
    pub async fn change_pin(
        &self,
        session_id: &str,
        old: &str,
        new: &str,
    ) -> ActionResult<Vec<String>> {
        let (old, new) = (checked_pin(old)?, checked_pin(new)?);
        let pin_lock = self.pin_lock.clone().lock_owned().await;
        let sessions = self.storage.list_gm_sessions(self.now_seconds());
        let address = sessions
            .iter()
            .find(|session| session.id == session_id)
            .and_then(|session| session.address.parse().ok())
            .ok_or_else(|| err("err.forbidden"))?;
        let pin_lock = self.check_pin(pin_lock, old, address).await?;
        let (_pin_lock, hash) = blocking(pin_lock, move || hash_pin(&new)).await;
        self.storage.set_pin_hash(&hash);
        Ok(self.storage.delete_gm_sessions_except(session_id))
    }

    /// Turns a waiting screen into a device, which keeps the cookie it got at `start`.
    /// A screen that is paired already stays as it is.
    pub fn approve(
        &self,
        code: &str,
        view: ViewName,
        name: Option<&str>,
    ) -> ActionResult<DeviceRow> {
        let mut book = lock(&self.pairing);
        let now = Instant::now();
        if book.window_until(now).is_none() {
            return Err(err("err.pairing_closed"));
        }
        book.expire(now);
        let pending = book.take(code).ok_or_else(|| err("err.unknown_code"))?;
        if let Some(device) = self.storage.device_by_token_hash(&pending.token_hash) {
            return Ok(device);
        }
        let address = Some(pending.address.to_string());
        let device = DeviceRow {
            id: new_id(),
            token_hash: pending.token_hash,
            name: name.map_or_else(|| self.default_name(view), str::to_owned),
            view,
            max_fps: DEFAULT_MAX_FPS,
            low_motion: false,
            created_at: self.now_seconds(),
            last_seen_at: self.now_seconds(),
            address: address.clone(),
            approved_address: address,
        };
        self.storage.add_device(&device);
        Ok(device)
    }

    pub fn login_failures(&self) -> LoginFailures {
        lock(&self.limiter).snapshot(&self.wall, Instant::now())
    }

    /// `None` once a PIN is set, also when `reset_pin` set it from another process.
    pub fn setup_token(&self) -> Option<String> {
        let token = self.setup_token.clone();
        token.filter(|_| self.storage.get_pin_hash().is_none())
    }

    /// Hands the lock back when the PIN is right.
    async fn check_pin(
        &self,
        pin_lock: PinLock,
        pin: String,
        address: IpAddr,
    ) -> ActionResult<PinLock> {
        lock(&self.limiter).check(address, Instant::now())?;
        let Some(hash) = self.storage.get_pin_hash() else {
            return Err(err("err.pin_wrong"));
        };
        let (pin_lock, right) = blocking(pin_lock, move || pin_matches(&pin, &hash)).await;
        if right {
            return Ok(pin_lock);
        }
        lock(&self.limiter).fail(address, Instant::now());
        Err(err("err.pin_wrong"))
    }

    fn new_session(&self, address: IpAddr, user_agent: &str) -> (String, GmSessionRow) {
        let token = new_token();
        let now = self.now_seconds();
        let session = GmSessionRow {
            id: new_id(),
            token_hash: hash_token(&token),
            expires_at: now + self.config.timings.gm_session_ttl.as_secs_f64(),
            last_seen_at: now,
            address: address.to_string(),
            user_agent: cut_user_agent(user_agent),
        };
        self.storage.delete_expired_gm_sessions(now);
        self.storage.add_gm_session(&session);
        (token, session)
    }

    /// "Security station 2" for the second security screen, or the next number that is free.
    fn default_name(&self, view: ViewName) -> String {
        // The `view_*` strings of frontend/src/i18n/*/common.json.
        let label = match (self.storage.get_settings().lang, view) {
            (Lang::En, ViewName::Security) => "Security station",
            (Lang::En, ViewName::Spectator) => "Spectator wall",
            (Lang::En, ViewName::Comms) => "Comms station",
            (Lang::En, ViewName::Emergency) => "Emergency button",
            (Lang::Hu, ViewName::Security) => "Biztonsági pult",
            (Lang::Hu, ViewName::Spectator) => "Nézői fal",
            (Lang::Hu, ViewName::Comms) => "Kommunikációs pult",
            (Lang::Hu, ViewName::Emergency) => "Vészgomb",
        };
        let devices = self.storage.list_devices();
        let mut number = 1 + devices.iter().filter(|device| device.view == view).count();
        loop {
            let name = format!("{label} {number}");
            if devices.iter().all(|device| device.name != name) {
                return name;
            }
            number += 1;
        }
    }

    /// Storage keeps wall-clock epoch seconds.
    fn now_seconds(&self) -> f64 {
        self.wall.ms() as f64 / 1000.0
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `err.bad_request` unless the PIN is 6 to 8 digits.
fn checked_pin(pin: &str) -> ActionResult<String> {
    let body = PinBody { pin: pin.into() };
    body.validate()?;
    Ok(body.pin)
}

fn hash_pin(pin: &str) -> String {
    let hash = Argon2::default().hash_password(pin.as_bytes());
    hash.expect("hashing a PIN failed").to_string()
}

fn pin_matches(pin: &str, hash: &str) -> bool {
    match Argon2::default().verify_password(pin.as_bytes(), hash) {
        Ok(()) => true,
        Err(HashError::PasswordInvalid) => false,
        Err(error) => panic!("the stored PIN hash is not valid: {error}"),
    }
}

/// Runs argon2 off the async threads. The work owns the lock, so a caller that goes away does not
/// let the next hash start before this one is done.
async fn blocking<T: Send + 'static>(
    pin_lock: PinLock,
    work: impl FnOnce() -> T + Send + 'static,
) -> (PinLock, T) {
    let result = tokio::task::spawn_blocking(move || (pin_lock, work())).await;
    result.expect("PIN hashing panicked")
}

/// For `aui-server set-pin`: sets the PIN, whether or not there is one, and ends every GM session.
/// Hashes on the calling thread.
pub fn reset_pin(storage: &Storage, pin: &str) -> ActionResult<()> {
    let pin = checked_pin(pin)?;
    storage.set_pin_hash(&hash_pin(&pin));
    // No session has an empty id.
    storage.delete_gm_sessions_except("");
    Ok(())
}

fn setup_token_path(config: &Config) -> PathBuf {
    config.data_dir.join("setup-token")
}

fn delete_setup_token(path: &Path) {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            tracing::warn!("cannot delete {}: {error}", path.display());
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;

    const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";

    fn ip(last: u8) -> IpAddr {
        Ipv4Addr::new(192, 168, 1, last).into()
    }

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    mod pairing {
        use super::*;

        struct Book {
            book: PairingBook,
            rng: StdRng,
        }

        impl Book {
            fn new() -> Book {
                Book {
                    book: PairingBook::new(&Timings::default()),
                    rng: StdRng::seed_from_u64(1),
                }
            }

            fn open(now: Instant) -> Book {
                let mut book = Book::new();
                book.book.open_window(300, now);
                book
            }

            fn start(&mut self, cookie: &str, address: IpAddr, now: Instant) -> StartOutcome {
                self.book
                    .start(cookie, cookie, address, UA, now, &mut self.rng)
            }

            #[track_caller]
            fn pending(&mut self, cookie: &str, address: IpAddr, now: Instant) -> Pending {
                match self.start(cookie, address, now) {
                    StartOutcome::Pending(pending) => pending,
                    _ => panic!("{cookie} is not pending"),
                }
            }

            #[track_caller]
            fn closed(&mut self, cookie: &str, address: IpAddr, now: Instant) {
                let outcome = self.start(cookie, address, now);
                assert!(matches!(outcome, StartOutcome::Closed), "{cookie}");
            }
        }

        #[test]
        fn closed_by_default() {
            let now = Instant::now();
            let mut book = Book::new();
            // A waiting page asks every 3 s, so this answer never runs into the rate limit.
            for _ in 0..30 {
                book.closed("a", ip(1), now);
            }
            assert_eq!(book.book.window_until(now), None);
        }

        #[test]
        fn code_shape_and_reuse() {
            let now = Instant::now();
            let mut book = Book::open(now);
            let first = book.pending("a", ip(1), now);
            assert_eq!(first.code.len(), 4);
            assert!(first.code.chars().all(|c| PAIR_ALPHABET.contains(c)));
            assert_eq!(first.expires, now + secs(600));

            // The same screen from a new address keeps its code.
            let again = book.pending("a", ip(2), now + secs(1));
            assert_eq!(again.code, first.code);
            assert_eq!(again.address, ip(2));
            assert_eq!(again.expires, now + secs(601));
            assert_eq!(book.book.pending().len(), 1);
            assert_eq!(book.book.by_code(&first.code).unwrap().token_hash, "a");
        }

        #[test]
        fn cap_eight() {
            let now = Instant::now();
            let mut book = Book::open(now);
            for n in 1..=8 {
                book.pending(&format!("cookie-{n}"), ip(n), now);
            }
            assert!(matches!(book.start("i", ip(9), now), StartOutcome::Full));
            assert_eq!(book.book.pending().len(), 8);
            let mut codes: Vec<_> = book.book.pending().into_iter().map(|p| p.code).collect();
            codes.sort();
            codes.dedup();
            assert_eq!(codes.len(), 8);
        }

        #[test]
        fn same_ip_replaces() {
            let now = Instant::now();
            let mut book = Book::open(now);
            book.pending("a", ip(1), now);
            book.pending("b", ip(1), now);
            assert_eq!(book.book.pending().len(), 1);
            assert_eq!(book.book.pending()[0].token_hash, "b");
        }

        #[test]
        fn second_screen_from_same_ip_after_approval() {
            let now = Instant::now();
            let mut book = Book::open(now);
            let code = book.pending("a", ip(1), now).code;
            assert_eq!(book.book.take(&code).unwrap().token_hash, "a");
            assert!(book.book.take(&code).is_none());
            book.pending("b", ip(1), now);
        }

        #[test]
        fn reject_blocks_until_window_closes() {
            let now = Instant::now();
            let mut book = Book::open(now);
            let code = book.pending("a", ip(1), now).code;
            assert!(book.book.reject(&code));
            assert!(!book.book.reject(&code));
            assert!(book.book.pending().is_empty());
            book.closed("a", ip(1), now);
            book.closed("a", ip(2), now);
            book.closed("b", ip(1), now);
            book.pending("b", ip(2), now);

            // Extending the open window is not closing it.
            book.book.open_window(300, now + secs(200));
            book.closed("a", ip(1), now + secs(200));

            book.book.close_window();
            book.book.open_window(300, now + secs(201));
            book.pending("a", ip(1), now + secs(201));
        }

        #[test]
        fn reopening_an_ended_window_starts_afresh() {
            let now = Instant::now();
            let mut book = Book::open(now);
            let code = book.pending("a", ip(1), now).code;
            book.pending("b", ip(2), now);
            book.book.reject(&code);
            // The window ended, and `expire` has not run yet.
            book.book.open_window(300, now + secs(300));
            assert!(book.book.pending().is_empty());
            book.pending("a", ip(1), now + secs(300));
        }

        /// Keeps the window open past the life of a code; it is 300 s long at most.
        fn hold_open(book: &mut PairingBook, now: Instant) {
            for seconds in [200, 400, 600] {
                book.open_window(300, now + secs(seconds));
            }
        }

        #[test]
        fn expires_without_keep_alive() {
            let now = Instant::now();
            let mut book = Book::open(now);
            book.pending("a", ip(1), now);
            hold_open(&mut book.book, now);
            assert!(!book.book.expire(now + secs(599)));
            assert_eq!(book.book.pending().len(), 1);
            assert!(book.book.expire(now + secs(600)));
            assert!(book.book.pending().is_empty());
            assert!(!book.book.expire(now + secs(600)));
        }

        #[test]
        fn keep_alive_renews() {
            let now = Instant::now();
            let mut book = Book::open(now);
            book.pending("a", ip(1), now);
            book.pending("b", ip(2), now);
            hold_open(&mut book.book, now);
            book.book.keep_alive("a", now + secs(500));
            assert!(book.book.expire(now + secs(600)));
            // Too late for a code that has expired.
            book.book.keep_alive("b", now + secs(600));
            let pending = book.book.pending();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].token_hash, "a");
            assert_eq!(pending[0].expires, now + secs(1100));
        }

        #[test]
        fn window_closes_itself() {
            let now = Instant::now();
            let mut book = Book::open(now);
            book.pending("a", ip(1), now);
            let until = book.book.window_until(now).unwrap();
            assert_eq!(until, now + secs(300));
            assert!(!book.book.expire(until - secs(1)));
            assert_eq!(book.book.window_until(until), None);
            book.closed("b", ip(2), until);
            assert!(book.book.expire(until));
            assert!(book.book.pending().is_empty());
            assert!(!book.book.expire(until));
        }

        #[test]
        fn window_length_is_capped() {
            let now = Instant::now();
            let mut book = Book::new();
            book.book.open_window(9_999, now);
            assert_eq!(book.book.window_until(now), Some(now + secs(300)));
        }

        #[test]
        fn rate_limit() {
            let now = Instant::now();
            let mut book = Book::open(now);
            for n in 0..10 {
                book.pending("a", ip(1), now + secs(n));
            }
            let eleventh = book.start("a", ip(1), now + secs(10));
            assert!(matches!(eleventh, StartOutcome::RateLimited));
            book.pending("b", ip(2), now + secs(10));
            book.pending("a", ip(1), now + secs(60));
        }

        #[test]
        fn user_agent_is_cut() {
            let now = Instant::now();
            let mut book = Book::open(now);
            let long = "é".repeat(200);
            book.book.start("a", "a", ip(1), &long, now, &mut book.rng);
            assert_eq!(book.book.pending()[0].user_agent, "é".repeat(120));
        }
    }

    mod limiter {
        use super::*;

        #[test]
        fn per_ip() {
            let now = Instant::now();
            let mut limiter = LoginLimiter::default();
            for n in 0..5 {
                assert_eq!(limiter.check(ip(1), now + secs(n)), Ok(()));
                limiter.fail(ip(1), now + secs(n));
            }
            let limited = Err(err("err.rate_limited"));
            assert_eq!(limiter.check(ip(1), now + secs(5)), limited);
            assert_eq!(limiter.check(ip(2), now + secs(5)), Ok(()));
            assert_eq!(limiter.check(ip(1), now + secs(59)), limited);
            assert_eq!(limiter.check(ip(1), now + secs(60)), Ok(()));
        }

        #[test]
        fn global_lock() {
            let now = Instant::now();
            let mut limiter = LoginLimiter::default();
            for n in 0..10 {
                assert_eq!(limiter.locked_until(now + secs(50 * n)), None);
                limiter.fail(ip(n as u8), now + secs(50 * n));
            }
            let last = now + secs(450);
            let end = last + secs(300);
            assert_eq!(limiter.locked_until(last), Some(end));
            for address in [ip(1), ip(99)] {
                let locked = Err(err("err.login_locked"));
                assert_eq!(limiter.check(address, last), locked);
                assert_eq!(limiter.check(address, end - secs(1)), locked);
                assert_eq!(limiter.check(address, end), Ok(()));
            }
            assert_eq!(limiter.locked_until(end), None);
        }

        #[test]
        fn slow_failures_do_not_lock() {
            let now = Instant::now();
            let mut limiter = LoginLimiter::default();
            for n in 0..30 {
                limiter.fail(ip(1), now + secs(67 * n));
                assert_eq!(limiter.locked_until(now + secs(67 * n)), None);
            }
        }

        #[test]
        fn snapshot() {
            let wall = Wall::new();
            let now = Instant::now();
            let mut limiter = LoginLimiter::default();
            let none = LoginFailures {
                count: 0,
                last_at: None,
                addresses: vec![],
                locked_until: None,
            };
            assert_eq!(limiter.snapshot(&wall, now), none);
            for n in 0..10 {
                limiter.fail(ip(1 + n % 2), now);
            }
            let expected = LoginFailures {
                count: 10,
                last_at: Some(wall.ms_at(now)),
                addresses: vec!["192.168.1.1".into(), "192.168.1.2".into()],
                locked_until: Some(wall.ms_at(now + secs(300))),
            };
            assert_eq!(limiter.snapshot(&wall, now), expected);
            assert_eq!(limiter.snapshot(&wall, now + secs(600)), none);
        }
    }

    mod auth {
        use std::path::PathBuf;

        use super::*;
        use crate::wire::SetSettings;

        const PIN: &str = "123456";

        /// An `Auth` on its own data folder, which is removed at the end.
        struct TestAuth {
            auth: Auth,
            dir: PathBuf,
        }

        impl std::ops::Deref for TestAuth {
            type Target = Auth;

            fn deref(&self) -> &Auth {
                &self.auth
            }
        }

        impl Drop for TestAuth {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }

        fn test_auth(test: &str) -> TestAuth {
            let dir = std::env::temp_dir().join(format!("aui-auth-{test}-{}", std::process::id()));
            let auth = open(&dir, memory(), Timings::default());
            TestAuth { auth, dir }
        }

        fn memory() -> Arc<Storage> {
            Arc::new(Storage::open(Path::new(":memory:")).unwrap())
        }

        fn open(dir: &Path, storage: Arc<Storage>, timings: Timings) -> Auth {
            let config = Config {
                timings,
                ..Config::for_test(dir)
            };
            Auth::new(storage, Arc::new(config), Wall::new())
        }

        impl TestAuth {
            fn token_file(&self) -> PathBuf {
                self.dir.join("setup-token")
            }

            /// Sets the PIN and returns the GM's cookie token and session.
            async fn set_up(&self) -> (String, GmSessionRow) {
                let token = self.setup_token().unwrap();
                self.setup_pin(PIN, &token, ip(1), UA).await.unwrap()
            }

            fn start(&self, cookie: &str, address: IpAddr) -> String {
                let hash = hash_token(cookie);
                let now = Instant::now();
                let mut book = self.pairing.lock().unwrap();
                match book.start(&hash, &hash, address, UA, now, &mut rand::rng()) {
                    StartOutcome::Pending(pending) => pending.code,
                    _ => panic!("not pending"),
                }
            }
        }

        #[tokio::test]
        async fn setup_token_created() {
            let auth = test_auth("token");
            let token = auth.setup_token().unwrap();
            assert_eq!(token.len(), 8);
            assert!(token.chars().all(|c| PAIR_ALPHABET.contains(c)));
            assert_eq!(std::fs::read_to_string(auth.token_file()).unwrap(), token);
        }

        #[tokio::test]
        async fn no_setup_token_with_a_pin() {
            let auth = test_auth("has-pin");
            assert!(auth.token_file().exists());
            let storage = memory();
            storage.set_pin_hash("hash");
            // A file left by an earlier start goes away as well.
            let restarted = open(&auth.dir, storage, Timings::default());
            assert_eq!(restarted.setup_token(), None);
            assert!(!auth.token_file().exists());
        }

        #[tokio::test]
        async fn setup_rules() {
            let auth = test_auth("setup");
            let token = auth.setup_token().unwrap();
            let wrong = auth.setup_pin(PIN, "AAAAAAAA", ip(1), UA).await;
            assert_eq!(wrong.unwrap_err(), err("err.bad_setup_token"));
            let short = auth.setup_pin("12345", &token, ip(1), UA).await;
            assert_eq!(short.unwrap_err(), err("err.bad_request"));
            assert!(auth.token_file().exists());

            let (cookie, session) = auth.setup_pin(PIN, &token, ip(1), UA).await.unwrap();
            assert_eq!(auth.gm_session_for_token(Some(&cookie)), Some(session));
            let hash = auth.storage.get_pin_hash().unwrap();
            assert!(hash.starts_with("$argon2id$"));
            assert_eq!(auth.setup_token(), None);
            assert!(!auth.token_file().exists());

            let second = auth.setup_pin("654321", &token, ip(1), UA).await;
            assert_eq!(second.unwrap_err(), err("err.pin_exists"));
            auth.login(PIN, ip(1), UA).await.unwrap();
        }

        #[tokio::test]
        async fn setup_is_atomic() {
            let auth = test_auth("atomic");
            let token = auth.setup_token().unwrap();
            let (a, b) = tokio::join!(
                auth.setup_pin(PIN, &token, ip(1), UA),
                auth.setup_pin("654321", &token, ip(2), UA),
            );
            assert_eq!([&a, &b].iter().filter(|result| result.is_ok()).count(), 1);
            let refused = a.err().or(b.err()).unwrap();
            assert_eq!(refused, err("err.pin_exists"));
        }

        #[tokio::test]
        async fn login_rules() {
            let auth = test_auth("login");
            // No PIN yet: nobody gets in.
            let early = auth.login(PIN, ip(1), UA).await;
            assert_eq!(early.unwrap_err(), err("err.pin_wrong"));
            auth.set_up().await;

            let wrong = auth.login("654321", ip(2), UA).await;
            assert_eq!(wrong.unwrap_err(), err("err.pin_wrong"));
            assert_eq!(auth.login_failures().count, 1);
            assert_eq!(auth.login_failures().addresses, ["192.168.1.2"]);

            let (cookie, session) = auth.login(PIN, ip(2), UA).await.unwrap();
            assert_eq!(session.address, "192.168.1.2");
            assert_eq!(session.user_agent, UA);
            assert_eq!(session.token_hash, hash_token(&cookie));
            assert_eq!(session.expires_at - session.last_seen_at, 86_400.0);
            assert_eq!(auth.gm_session_for_token(Some(&cookie)), Some(session));
            assert_eq!(auth.gm_session_for_token(Some("other")), None);
            assert_eq!(auth.gm_session_for_token(None), None);
        }

        #[tokio::test]
        async fn malformed_pin_never_reaches_argon2() {
            let auth = test_auth("malformed");
            // Verifying against this would panic.
            auth.storage.set_pin_hash("not a PHC string");
            for pin in ["12345", "123456789", "12345a", "１２３４５６", ""] {
                let refused = auth.login(pin, ip(1), UA).await;
                assert_eq!(refused.unwrap_err(), err("err.bad_request"), "{pin}");
            }
            assert_eq!(auth.login_failures().count, 0);
        }

        #[tokio::test]
        async fn limiter_comes_before_argon2() {
            let auth = test_auth("limited");
            auth.storage.set_pin_hash("not a PHC string");
            for _ in 0..5 {
                lock(&auth.limiter).fail(ip(1), Instant::now());
            }
            let refused = auth.login(PIN, ip(1), UA).await;
            assert_eq!(refused.unwrap_err(), err("err.rate_limited"));
        }

        #[tokio::test]
        async fn parallel_guesses_do_not_pass_the_limiter() {
            let auth = test_auth("parallel");
            auth.set_up().await;
            let guess = || auth.login("654321", ip(2), UA);
            let (a, b, c, d, e, f, g) = tokio::join!(
                guess(),
                guess(),
                guess(),
                guess(),
                guess(),
                guess(),
                guess()
            );
            let codes = [a, b, c, d, e, f, g].map(|result| result.unwrap_err().code);
            let wrong = codes.iter().filter(|code| **code == "err.pin_wrong");
            assert_eq!(wrong.count(), 5, "{codes:?}");
        }

        #[tokio::test]
        async fn change_pin_ends_other_sessions() {
            let auth = test_auth("change");
            let (_, other) = auth.set_up().await;
            let (cookie, session) = auth.login(PIN, ip(1), UA).await.unwrap();
            let (other_cookie, another) = auth.login(PIN, ip(2), UA).await.unwrap();

            let wrong = auth.change_pin(&session.id, "654321", "111111").await;
            assert_eq!(wrong.unwrap_err(), err("err.pin_wrong"));
            assert_eq!(auth.login_failures().count, 1);
            let short = auth.change_pin(&session.id, PIN, "12345").await;
            assert_eq!(short.unwrap_err(), err("err.bad_request"));
            let unknown = auth.change_pin("nope", PIN, "654321").await;
            assert_eq!(unknown.unwrap_err(), err("err.forbidden"));

            let mut ended = auth.change_pin(&session.id, PIN, "654321").await.unwrap();
            ended.sort();
            let mut expected = [other.id, another.id];
            expected.sort();
            assert_eq!(ended, expected);
            assert_eq!(auth.gm_session_for_token(Some(&other_cookie)), None);
            assert_eq!(auth.gm_session_for_token(Some(&cookie)), Some(session));
            let old = auth.login(PIN, ip(1), UA).await;
            assert_eq!(old.unwrap_err(), err("err.pin_wrong"));
            auth.login("654321", ip(1), UA).await.unwrap();
        }

        #[tokio::test]
        async fn reset_pin_rules() {
            let auth = test_auth("reset");
            let bad = reset_pin(&auth.storage, "12345");
            assert_eq!(bad.unwrap_err(), err("err.bad_request"));
            assert!(auth.setup_token().is_some());

            // The first PIN may come from the other process as well.
            reset_pin(&auth.storage, PIN).unwrap();
            assert_eq!(auth.setup_token(), None);
            let (cookie, session) = auth.login(PIN, ip(1), UA).await.unwrap();

            assert!(reset_pin(&auth.storage, "12345a").is_err());
            assert_eq!(auth.gm_session_for_token(Some(&cookie)), Some(session));

            reset_pin(&auth.storage, "654321").unwrap();
            assert_eq!(auth.gm_session_for_token(Some(&cookie)), None);
            let old = auth.login(PIN, ip(1), UA).await;
            assert_eq!(old.unwrap_err(), err("err.pin_wrong"));
            auth.login("654321", ip(1), UA).await.unwrap();
        }

        #[tokio::test]
        async fn logout_and_expiry_end_a_session() {
            let auth = test_auth("logout");
            let (cookie, session) = auth.set_up().await;
            auth.logout(&session.id);
            assert_eq!(auth.gm_session_for_token(Some(&cookie)), None);

            let timings = Timings {
                gm_session_ttl: Duration::ZERO,
                ..Timings::default()
            };
            let auth = open(&auth.dir, auth.storage.clone(), timings);
            let (cookie, _) = auth.login(PIN, ip(1), UA).await.unwrap();
            assert_eq!(auth.gm_session_for_token(Some(&cookie)), None);
        }

        #[tokio::test]
        async fn approve_names() {
            let auth = test_auth("approve");
            let approve = |code: &str, view, name| auth.approve(code, view, name);
            let closed = approve("ACDE", ViewName::Security, None);
            assert_eq!(closed.unwrap_err(), err("err.pairing_closed"));
            lock(&auth.pairing).open_window(300, Instant::now());

            let cookie = new_token();
            let code = auth.start(&cookie, ip(1));
            assert_eq!(auth.device_for_token(Some(&cookie)), None);
            let first = approve(&code, ViewName::Security, None).unwrap();
            assert_eq!(first.name, "Security station 1");
            assert_eq!(first.view, ViewName::Security);
            assert_eq!(first.max_fps, 15);
            assert_eq!(first.address.as_deref(), Some("192.168.1.1"));
            assert_eq!(first.approved_address, first.address);
            assert_eq!(auth.device_for_token(Some(&cookie)), Some(first.clone()));
            assert_eq!(auth.device_for_token(None), None);
            let again = approve(&code, ViewName::Security, None);
            assert_eq!(again.unwrap_err(), err("err.unknown_code"));

            let next = |address, view, name| {
                let code = auth.start(&new_token(), address);
                approve(&code, view, name).unwrap().name
            };
            assert_eq!(next(ip(1), ViewName::Security, None), "Security station 2");
            assert_eq!(next(ip(2), ViewName::Spectator, None), "Spectator wall 1");
            assert_eq!(next(ip(3), ViewName::Comms, None), "Comms station 1");
            assert_eq!(next(ip(4), ViewName::Emergency, None), "Emergency button 1");
            assert_eq!(next(ip(5), ViewName::Comms, Some("Hall")), "Hall");

            // One of two is left, but it holds the name that comes next.
            auth.storage.delete_device(&first.id);
            assert_eq!(next(ip(6), ViewName::Security, None), "Security station 3");
        }

        #[tokio::test]
        async fn approve_names_in_hungarian() {
            let auth = test_auth("approve-hu");
            auth.storage.update_settings(&SetSettings {
                lang: Some(Lang::Hu),
                volume: None,
                cams_enabled: None,
                torch_blink: None,
            });
            lock(&auth.pairing).open_window(300, Instant::now());
            let code = auth.start(&new_token(), ip(1));
            let device = auth.approve(&code, ViewName::Security, None).unwrap();
            assert_eq!(device.name, "Biztonsági pult 1");
        }

        #[tokio::test]
        async fn approve_same_cookie_twice() {
            let auth = test_auth("approve-twice");
            lock(&auth.pairing).open_window(300, Instant::now());
            let cookie = new_token();
            let code = auth.start(&cookie, ip(1));
            let first = auth.approve(&code, ViewName::Security, None).unwrap();

            // What a handler does that looked the cookie up just before the approval.
            let code = auth.start(&cookie, ip(1));
            let second = auth.approve(&code, ViewName::Comms, Some("Hall"));
            assert_eq!(second.unwrap(), first);
            assert_eq!(auth.storage.list_devices(), [first]);
            assert!(lock(&auth.pairing).pending().is_empty());
        }

        #[test]
        fn dropped_login_keeps_the_lock() {
            // One blocking thread, which the test can occupy: a hash then waits in the queue.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .max_blocking_threads(1)
                .build()
                .unwrap();
            runtime.block_on(async {
                let auth = Arc::new(test_auth("dropped"));
                auth.set_up().await;
                let (release, wait) = std::sync::mpsc::channel::<()>();
                let blocker = tokio::task::spawn_blocking(move || wait.recv());

                let caller = auth.clone();
                let login = tokio::spawn(async move { caller.login(PIN, ip(1), UA).await });
                while auth.pin_lock.try_lock().is_ok() {
                    tokio::task::yield_now().await;
                }
                login.abort();
                assert!(login.await.unwrap_err().is_cancelled());
                assert!(
                    auth.pin_lock.try_lock().is_err(),
                    "its hash has not run yet"
                );

                release.send(()).unwrap();
                blocker.await.unwrap().unwrap();
                // The lock is free again once the hash is done.
                auth.login(PIN, ip(1), UA).await.unwrap();
            });
        }

        #[test]
        fn hints() {
            for (user_agent, hint) in [
                (
                    "Mozilla/5.0 (Linux; Android 9; BRAVIA 4K UR2) AppleWebKit/537.36 Chrome/120.0",
                    "Android TV",
                ),
                (
                    "Mozilla/5.0 (Linux; Android 12; Android TV) AppleWebKit/537.36 Chrome/120.0",
                    "Android TV",
                ),
                (
                    "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/130.0 Mobile",
                    "Android phone",
                ),
                (UA, "Windows PC"),
                (
                    "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15",
                    "iPhone",
                ),
                (
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
                    "Mac",
                ),
                (
                    "Mozilla/5.0 (X11; Linux x86_64; rv:130.0) Gecko/20100101 Firefox/130.0",
                    "Linux PC",
                ),
                (
                    "Mozilla/5.0 (SMART-TV; Linux; Tizen 6.0) AppleWebKit/537.36 TV Safari/537.36",
                    "Smart TV",
                ),
                (
                    "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 Chrome/94.0 Safari/537.36",
                    "Smart TV",
                ),
                ("curl/8.0", "Browser"),
                ("", "Browser"),
            ] {
                assert_eq!(hint_from_user_agent(user_agent), hint, "{user_agent}");
            }
        }

        #[test]
        fn tokens() {
            let token = new_token();
            assert_eq!(token.len(), 43);
            assert!(
                token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            );
            assert_ne!(token, new_token());
            assert_eq!(
                hash_token("abc"),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
        }
    }
}
