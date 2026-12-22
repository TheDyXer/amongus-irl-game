//! Finds the phones on the LAN over mDNS.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, instance_name_unescaped};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until, timeout_at};

use super::manager::CamManager;
use crate::BoxErr;
use crate::config::{Config, RelayMode};

const REAL_SERVICE: &str = "_droidcamobs._tcp.local.";
const FAKE_SERVICE: &str = "_auifakecam._tcp.local.";
const REQUERY: Duration = Duration::from_secs(30);
/// CONTRACT §9.
const MAX_NAME: usize = 32;

/// `(id, name, host, port)`; `None` when the phone has no address on the LAN. `taken` are the
/// names of the other phones.
pub fn phone_from_service(
    instance: &str,
    addresses: &[Ipv4Addr],
    port: u16,
    lan_cidr: (Ipv4Addr, u8),
    taken: &[String],
) -> Option<(String, String, Ipv4Addr, u16)> {
    let host = addresses.iter().find(|ip| in_lan(**ip, lan_cidr))?;
    if instance.is_empty() || port == 0 {
        return None;
    }
    let name = unique_name(instance, taken);
    Some((phone_id(instance), name, *host, port))
}

fn phone_id(instance: &str) -> String {
    format!("mdns:{instance}")
}

/// `name`, or `name #2`, `name #3`, … when it is taken; one line that is not too long.
pub(super) fn unique_name(name: &str, taken: &[String]) -> String {
    let with = |suffix: &str| -> String {
        let printable = name.chars().filter(|c| !c.is_control());
        let short = printable.take(MAX_NAME - suffix.len());
        short.chain(suffix.chars()).collect()
    };
    let mut unique = with("");
    let mut n = 2;
    while taken.contains(&unique) {
        unique = with(&format!(" #{n}"));
        n += 1;
    }
    unique
}

pub(super) fn in_lan(ip: Ipv4Addr, (base, bits): (Ipv4Addr, u8)) -> bool {
    let host_bits = 32 - u32::from(bits);
    let network = |ip: Ipv4Addr| u32::from(ip).checked_shr(host_bits);
    network(ip) == network(base)
}

/// Runs until `stop` or until it is dropped. With `RelayMode::Off` it does nothing.
pub struct Discovery {
    /// The set ends its task when it is dropped.
    running: Option<(ServiceDaemon, JoinSet<()>)>,
}

impl Discovery {
    pub fn start(cams: Arc<CamManager>, config: Arc<Config>) -> Result<Discovery, BoxErr> {
        let service_type = match config.relay_mode {
            RelayMode::Real => REAL_SERVICE,
            RelayMode::Fake => FAKE_SERVICE,
            RelayMode::Off => return Ok(Discovery { running: None }),
        };
        let daemon = ServiceDaemon::new()?;
        let mut task = JoinSet::new();
        task.spawn(browse(daemon.clone(), service_type, cams, config));
        Ok(Discovery {
            running: Some((daemon, task)),
        })
    }

    pub async fn stop(self) {
        let Some((daemon, task)) = self.running else {
            return;
        };
        drop(task);
        if let Ok(done) = daemon.shutdown() {
            let _ = done.recv_async().await;
        }
    }
}

async fn browse(
    daemon: ServiceDaemon,
    service_type: &str,
    cams: Arc<CamManager>,
    config: Arc<Config>,
) {
    loop {
        // Asked again all the time, not only while a phone is missing: a new `browse` also repeats
        // the services that are still known, and that keeps their phones online.
        let next = Instant::now() + REQUERY;
        match daemon.browse(service_type) {
            Ok(events) => {
                let listen = async {
                    while let Ok(event) = events.recv_async().await {
                        handle(event, &cams, &config);
                    }
                };
                let _ = timeout_at(next, listen).await;
            }
            Err(error) => tracing::warn!(%error, "mDNS browse failed"),
        }
        sleep_until(next).await;
    }
}

fn handle(event: ServiceEvent, cams: &CamManager, config: &Config) {
    match event {
        ServiceEvent::ServiceResolved(service) => resolved(&service, cams, config),
        ServiceEvent::ServiceRemoved(_, fullname) => {
            cams.phone_gone(&phone_id(&instance_name_unescaped(&fullname)));
        }
        _ => {}
    }
}

fn resolved(service: &ResolvedService, cams: &CamManager, config: &Config) {
    let instance = instance_name_unescaped(&service.fullname);
    let id = phone_id(&instance);
    let mut addresses: Vec<Ipv4Addr> = service.get_addresses_v4().into_iter().collect();
    addresses.sort();
    let mut taken = Vec::new();
    for phone in cams.phones() {
        if phone.id != id {
            taken.push(phone.name);
        } else if let Ok(current) = phone.host.parse::<Ipv4Addr>() {
            // An address that is still advertised stays.
            addresses.sort_by_key(|ip| *ip != current);
        }
    }
    let found = phone_from_service(&instance, &addresses, service.port, config.lan_cidr, &taken);
    if let Some((id, name, host, port)) = found {
        cams.phone_seen(&id, &name, host, port);
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::path::Path;

    use mdns_sd::ServiceInfo;

    use super::*;
    use crate::storage::Storage;
    use crate::time::Wall;

    const LAN: (Ipv4Addr, u8) = (Ipv4Addr::new(192, 168, 1, 0), 24);
    const OUTSIDE: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 7);
    const INSIDE: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 57);

    #[test]
    fn phone_from_service() {
        let found = |instance, addresses: &[Ipv4Addr], port, taken: &[&str]| {
            let taken: Vec<String> = taken.iter().map(|name| name.to_string()).collect();
            super::phone_from_service(instance, addresses, port, LAN, &taken)
        };
        let phone = |name: &str| Some(("mdns:Pixel".into(), name.into(), INSIDE, 4747));
        assert_eq!(found("Pixel", &[INSIDE], 4747, &[]), phone("Pixel"));
        let taken = ["Pixel"];
        assert_eq!(found("Pixel", &[INSIDE], 4747, &taken), phone("Pixel #2"));
        let taken = ["Pixel #2", "Pixel"];
        assert_eq!(found("Pixel", &[INSIDE], 4747, &taken), phone("Pixel #3"));

        assert_eq!(found("Pixel", &[OUTSIDE], 4747, &[]), None);
        assert_eq!(found("Pixel", &[], 4747, &[]), None);
        assert_eq!(
            found("Pixel", &[OUTSIDE, INSIDE], 4747, &[]),
            phone("Pixel")
        );
        assert_eq!(found("Pixel", &[INSIDE], 0, &[]), None);
        assert_eq!(found("", &[INSIDE], 4747, &[]), None);
    }

    /// The name goes to the GM page, the id must stay exact.
    #[test]
    fn long_names_are_cut() {
        let instance = "é".repeat(31) + "\nxy";
        let found = |taken: &[String]| {
            let found = super::phone_from_service(&instance, &[INSIDE], 4747, LAN, taken);
            let (id, name, ..) = found.unwrap();
            assert_eq!(id, format!("mdns:{instance}"));
            name
        };
        let first = found(&[]);
        assert_eq!(first, "é".repeat(31) + "x");
        assert_eq!(found(&[first]), "é".repeat(29) + " #2");
    }

    #[tokio::test]
    async fn announced_address_stays() {
        let config = Config::for_test(Path::new("unused"));
        let storage = Arc::new(Storage::open(Path::new(":memory:")).unwrap());
        let (change, notice) = (Box::new(|_| {}), Box::new(|_, _| {}));
        let cams = CamManager::new(
            storage,
            Arc::new(config.clone()),
            Wall::new(),
            change,
            notice,
        );
        let announce = |last_bytes: &[u8]| {
            let ips = last_bytes.iter().map(|n| Ipv4Addr::new(192, 168, 1, *n));
            let ips: Vec<IpAddr> = ips.map(IpAddr::from).collect();
            let no_txt: &[(&str, &str)] = &[];
            let service = ServiceInfo::new(REAL_SERVICE, "P. 1", "p.local.", &ips[..], 1, no_txt);
            let service = Box::new(service.unwrap().as_resolved_service());
            handle(ServiceEvent::ServiceResolved(service), &cams, &config);
            let phone = cams.phones().remove(0);
            assert_eq!((phone.id.as_str(), phone.online), ("mdns:P. 1", true));
            phone.host
        };
        assert_eq!(announce(&[57]), "192.168.1.57");
        assert_eq!(announce(&[20, 57, 90]), "192.168.1.57");
        assert_eq!(announce(&[90]), "192.168.1.90");

        let name = format!("P\\. 1.{REAL_SERVICE}");
        let gone = ServiceEvent::ServiceRemoved(REAL_SERVICE.into(), name);
        handle(gone, &cams, &config);
        assert!(!cams.phones()[0].online);
    }

    #[test]
    fn lan() {
        assert!(in_lan(INSIDE, LAN));
        assert!(!in_lan(OUTSIDE, LAN));
        // The base may be any address of the network.
        assert!(in_lan(INSIDE, (Ipv4Addr::new(192, 168, 1, 99), 24)));
        assert!(!in_lan(INSIDE, (Ipv4Addr::new(192, 168, 1, 128), 25)));
        assert!(in_lan(OUTSIDE, (INSIDE, 0)));
        assert!(!in_lan(OUTSIDE, (INSIDE, 32)));
    }
}
