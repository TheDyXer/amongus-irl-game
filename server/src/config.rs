//! Runtime configuration from `AUI_*` environment variables (docs/CONTRACT.md §1, §10).

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

// The mode is shown to the GM, so the wire type is the only definition.
pub use crate::wire::RelayMode;

#[derive(Debug, Clone)]
pub struct Timings {
    pub cam_connect_timeout: Duration,
    pub cam_read_timeout: Duration,
    /// No complete JPEG for this long: close the stream and reconnect.
    pub frame_watchdog: Duration,
    /// A frame younger than this means the camera is live.
    pub live: Duration,
    /// How long after `live` a silent camera stays "lost" before it is offline.
    pub lost_grace: Duration,
    pub busy_retry: Duration,
    /// A busy answer this soon after our own stream is our own doing.
    pub self_busy_window: Duration,
    /// Waits between reconnects; the last one repeats.
    pub backoff: Vec<Duration>,
    pub battery_poll: Duration,
    pub torch_period: Duration,
    pub coalesce: Duration,
    pub gm_tick: Duration,
    pub status_tick: Duration,
    pub pairing_ttl: Duration,
    pub pairing_window_max: Duration,
    pub use_timeout: Duration,
    pub ws_ping_timeout: Duration,
    pub anon_idle: Duration,
    pub watch_off_debounce: Duration,
    pub blocked_send: Duration,
    pub cams_hb: Duration,
    pub gm_session_ttl: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        let secs = Duration::from_secs;
        let ms = Duration::from_millis;
        Self {
            cam_connect_timeout: secs(3),
            cam_read_timeout: secs(5),
            frame_watchdog: secs(5),
            live: secs(2),
            lost_grace: secs(10),
            busy_retry: secs(2),
            self_busy_window: secs(30),
            backoff: [1, 2, 4, 8, 10].map(secs).to_vec(),
            battery_poll: secs(60),
            torch_period: ms(500),
            coalesce: ms(50),
            gm_tick: secs(1),
            status_tick: ms(250),
            pairing_ttl: secs(600),
            pairing_window_max: secs(300),
            use_timeout: secs(75),
            ws_ping_timeout: secs(45),
            anon_idle: secs(30),
            watch_off_debounce: secs(1),
            blocked_send: secs(10),
            cams_hb: secs(5),
            gm_session_ttl: secs(24 * 60 * 60),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub data_dir: PathBuf,
    pub static_dir: PathBuf,
    pub lan_bind: SocketAddr,
    /// `None` when the public listener is off.
    pub public_bind: Option<SocketAddr>,
    pub public_url: String,
    /// Shown to the GM; empty means "work out the LAN address".
    pub public_address: String,
    pub relay_mode: RelayMode,
    pub lan_cidr: (Ipv4Addr, u8),
    pub allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    /// Whom the push services can write to; empty means that push is off.
    pub vapid_subject: String,
    pub video_size: String,
    pub version: &'static str,
    pub timings: Timings,
}

impl Config {
    /// `get` looks a variable up by name. An error names the variable that is missing or wrong.
    pub fn from_vars(get: &dyn Fn(&str) -> Option<String>) -> Result<Config, String> {
        // Blank counts as unset: compose passes an undefined variable on as "".
        let var = |name: &str| {
            get(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let required = |name: &str| var(name).ok_or_else(|| format!("{name} is not set"));
        let list = |name: &str| -> Vec<String> {
            let value = var(name).unwrap_or_default();
            let entries = value.split(',').map(str::trim);
            entries.filter(|e| !e.is_empty()).map(Into::into).collect()
        };
        let or_default =
            |name: &str, default: &str| var(name).unwrap_or_else(|| default.to_owned());

        let lan_bind = or_default("AUI_LAN_BIND", "0.0.0.0:8740");
        let public_bind = or_default("AUI_PUBLIC_BIND", "127.0.0.1:8741");
        let relay_mode = or_default("AUI_RELAY_MODE", "fake");
        let lan_cidr = or_default("AUI_LAN_CIDR", "192.168.1.0/24");
        let video_size = or_default("AUI_VIDEO_SIZE", "640x480");
        let vapid_subject = var("AUI_VAPID_SUBJECT").unwrap_or_default();
        Ok(Config {
            data_dir: required("AUI_DATA_DIR")?.into(),
            static_dir: required("AUI_STATIC_DIR")?.into(),
            lan_bind: lan_bind
                .parse()
                .map_err(|_| bad("AUI_LAN_BIND", &lan_bind, "an ip:port"))?,
            public_bind: parse_public_bind(&public_bind)
                .ok_or_else(|| bad("AUI_PUBLIC_BIND", &public_bind, "a loopback ip:port or off"))?,
            // Compared with the `Origin` header, which never ends in a slash.
            public_url: or_default("AUI_PUBLIC_URL", "http://127.0.0.1:8741")
                .trim_end_matches('/')
                .to_owned(),
            public_address: var("AUI_PUBLIC_ADDRESS").unwrap_or_default(),
            relay_mode: match relay_mode.as_str() {
                "real" => RelayMode::Real,
                "fake" => RelayMode::Fake,
                "off" => RelayMode::Off,
                _ => return Err(bad("AUI_RELAY_MODE", &relay_mode, "real, fake or off")),
            },
            lan_cidr: parse_cidr(&lan_cidr)
                .ok_or_else(|| bad("AUI_LAN_CIDR", &lan_cidr, "like 192.168.1.0/24"))?,
            allowed_hosts: list("AUI_ALLOWED_HOSTS"),
            allowed_origins: list("AUI_ALLOWED_ORIGINS"),
            vapid_subject: if vapid_subject.is_empty() || is_contact(&vapid_subject) {
                vapid_subject
            } else {
                let expected = "like mailto:admin@example.org or https://example.org";
                return Err(bad("AUI_VAPID_SUBJECT", &vapid_subject, expected));
            },
            video_size: if is_video_size(&video_size) {
                video_size
            } else {
                return Err(bad("AUI_VIDEO_SIZE", &video_size, "like 640x480"));
            },
            version: env!("CARGO_PKG_VERSION"),
            timings: Timings::default(),
        })
    }

    pub fn from_env() -> Result<Config, String> {
        Self::from_vars(&|name| std::env::var(name).ok())
    }

    /// No discovery, free ports on loopback, and short camera and socket timings.
    pub fn for_test(dir: &Path) -> Config {
        let secs = Duration::from_secs;
        let ms = Duration::from_millis;
        let any_port = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let base = Self::from_vars(&|name| name.ends_with("_DIR").then(|| "set below".into()))
            .expect("the defaults are valid");
        Config {
            data_dir: dir.to_owned(),
            static_dir: dir.join("static"),
            lan_bind: any_port,
            public_bind: Some(any_port),
            relay_mode: RelayMode::Off,
            timings: Timings {
                cam_connect_timeout: ms(500),
                cam_read_timeout: ms(500),
                frame_watchdog: ms(500),
                live: ms(500),
                lost_grace: secs(1),
                busy_retry: ms(100),
                self_busy_window: secs(1),
                backoff: [50, 100, 200].map(ms).to_vec(),
                battery_poll: secs(1),
                torch_period: ms(50),
                coalesce: ms(20),
                gm_tick: ms(100),
                status_tick: ms(50),
                use_timeout: secs(2),
                ws_ping_timeout: secs(2),
                anon_idle: secs(1),
                watch_off_debounce: ms(100),
                blocked_send: secs(1),
                cams_hb: ms(200),
                // Pairing and the 24-hour GM session keep their real lengths.
                ..Timings::default()
            },
            ..base
        }
    }
}

fn bad(name: &str, value: &str, expected: &str) -> String {
    format!("{name}: \"{value}\" is not valid, expected {expected}")
}

/// Outer `None`: not valid. Only loopback, because this listener trusts `CF-Connecting-IP`.
fn parse_public_bind(text: &str) -> Option<Option<SocketAddr>> {
    if text == "off" {
        return Some(None);
    }
    let bind: SocketAddr = text.parse().ok()?;
    bind.ip().is_loopback().then_some(Some(bind))
}

fn parse_cidr(text: &str) -> Option<(Ipv4Addr, u8)> {
    let (address, bits) = text.split_once('/')?;
    let bits = bits.parse().ok().filter(|bits| *bits <= 32)?;
    Some((address.parse().ok()?, bits))
}

fn is_contact(text: &str) -> bool {
    text.starts_with("mailto:") || text.starts_with("https://")
}

fn is_video_size(text: &str) -> bool {
    text.split_once('x')
        .is_some_and(|(w, h)| w.parse::<u16>().is_ok() && h.parse::<u16>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `from_vars` with the two required variables plus `extra`.
    fn load(extra: &[(&str, &str)]) -> Result<Config, String> {
        let mut vars = vec![("AUI_DATA_DIR", "data"), ("AUI_STATIC_DIR", "static")];
        vars.extend(extra);
        Config::from_vars(&|name| {
            let found = vars.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn defaults() {
        let config = load(&[]).unwrap();
        assert_eq!(config.data_dir, Path::new("data"));
        assert_eq!(config.static_dir, Path::new("static"));
        assert_eq!(config.lan_bind, "0.0.0.0:8740".parse().unwrap());
        assert_eq!(config.public_bind, Some("127.0.0.1:8741".parse().unwrap()));
        assert_eq!(config.public_url, "http://127.0.0.1:8741");
        assert_eq!(config.public_address, "");
        assert_eq!(config.relay_mode, RelayMode::Fake);
        assert_eq!(config.lan_cidr, (Ipv4Addr::new(192, 168, 1, 0), 24));
        assert!(config.allowed_hosts.is_empty());
        assert!(config.allowed_origins.is_empty());
        assert_eq!(config.vapid_subject, "");
        assert_eq!(config.video_size, "640x480");
        assert_eq!(config.timings.gm_session_ttl, Duration::from_secs(86_400));
    }

    #[test]
    fn values_override_defaults() {
        let config = load(&[
            ("AUI_LAN_BIND", "127.0.0.1:9000"),
            ("AUI_PUBLIC_BIND", "127.0.0.1:9001"),
            ("AUI_PUBLIC_URL", "https://game.example/"),
            ("AUI_PUBLIC_ADDRESS", "192.168.1.5:8740"),
            ("AUI_RELAY_MODE", "real"),
            ("AUI_LAN_CIDR", "192.168.1.128/25"),
            ("AUI_VAPID_SUBJECT", "mailto:admin@example.org"),
            ("AUI_VIDEO_SIZE", "1280x720"),
        ])
        .unwrap();
        assert_eq!(config.lan_bind, "127.0.0.1:9000".parse().unwrap());
        assert_eq!(config.public_bind, Some("127.0.0.1:9001".parse().unwrap()));
        // Compared with the `Origin` header, which never ends in a slash.
        assert_eq!(config.public_url, "https://game.example");
        assert_eq!(config.public_address, "192.168.1.5:8740");
        assert_eq!(config.relay_mode, RelayMode::Real);
        assert_eq!(config.lan_cidr, (Ipv4Addr::new(192, 168, 1, 128), 25));
        assert_eq!(config.vapid_subject, "mailto:admin@example.org");
        assert_eq!(config.video_size, "1280x720");
    }

    #[test]
    fn public_off() {
        let config = load(&[("AUI_PUBLIC_BIND", "off")]).unwrap();
        assert_eq!(config.public_bind, None);
    }

    #[test]
    fn bad_value_names_variable() {
        for (name, value) in [
            ("AUI_LAN_CIDR", "nonsense"),
            ("AUI_LAN_CIDR", "192.168.1.0/33"),
            ("AUI_LAN_BIND", "8740"),
            ("AUI_PUBLIC_BIND", "no"),
            // The public listener trusts CF-Connecting-IP, so it must stay on loopback.
            ("AUI_PUBLIC_BIND", "0.0.0.0:8741"),
            ("AUI_RELAY_MODE", "Real"),
            ("AUI_VIDEO_SIZE", "big"),
            ("AUI_VAPID_SUBJECT", "admin@example.org"),
            ("AUI_VAPID_SUBJECT", "http://example.org"),
        ] {
            let error = load(&[(name, value)]).unwrap_err();
            assert!(error.contains(name), "{name}={value}: {error}");
        }
        let error = Config::from_vars(&|_| None).unwrap_err();
        assert!(error.contains("AUI_DATA_DIR"), "{error}");
    }

    #[test]
    fn blank_is_unset() {
        let config = load(&[("AUI_LAN_BIND", ""), ("AUI_ALLOWED_HOSTS", " ")]).unwrap();
        assert_eq!(config.lan_bind, "0.0.0.0:8740".parse().unwrap());
        assert!(config.allowed_hosts.is_empty());
    }

    #[test]
    fn lists() {
        let config = load(&[("AUI_ALLOWED_HOSTS", "a.example, b.example")]).unwrap();
        assert_eq!(config.allowed_hosts, ["a.example", "b.example"]);
    }

    #[test]
    fn test_config() {
        let config = Config::for_test(Path::new("some-dir"));
        assert_eq!(config.data_dir, Path::new("some-dir"));
        assert_eq!(config.relay_mode, RelayMode::Off);
        assert_eq!(config.lan_bind, "127.0.0.1:0".parse().unwrap());
        assert_eq!(config.public_bind, Some("127.0.0.1:0".parse().unwrap()));
        assert_eq!(config.timings.gm_session_ttl, Duration::from_secs(86_400));
        assert!(config.timings.frame_watchdog < Duration::from_secs(1));
    }
}
