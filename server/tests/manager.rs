//! The camera manager against fake phones, in real time.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aui_server::cams::droidcam::{TorchOutcome, torch_toggle, video_url};
use aui_server::cams::manager::{CamManager, ChangeKind};
use aui_server::config::{Config, RelayMode, Timings};
use aui_server::error::err;
use aui_server::storage::Storage;
use aui_server::time::Wall;
use aui_server::wire::{CamSlot, CamTile, LinkState, TileStatus, TorchCapability, TorchState};
use fake_droidcam::{FakeDroidCam, Options, Torch};
use tokio::time::{Instant, sleep};

const LOCALHOST: &str = "127.0.0.1";
/// Far more than any wait here needs; only a broken manager reaches it.
const DEADLINE: Duration = Duration::from_secs(20);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Patient timeouts, so a slow machine never looks like a dead phone.
fn config(change: impl FnOnce(&mut Timings)) -> Config {
    let mut config = Config::for_test(Path::new("unused"));
    config.video_size = "64x48".into();
    config.timings.cam_connect_timeout = DEADLINE;
    config.timings.cam_read_timeout = DEADLINE;
    config.timings.frame_watchdog = DEADLINE;
    change(&mut config.timings);
    config
}

async fn fake_with(torch: Torch) -> FakeDroidCam {
    let any_port = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let options = Options {
        torch,
        ..Options::default()
    };
    FakeDroidCam::start(options, any_port, false).await
}

async fn fake() -> FakeDroidCam {
    fake_with(Torch::Ready).await
}

type Notices = Arc<Mutex<Vec<(&'static str, Vec<(&'static str, String)>)>>>;

struct Rig {
    cams: Arc<CamManager>,
    storage: Arc<Storage>,
    tile_changes: Arc<AtomicU32>,
    notices: Notices,
}

impl Rig {
    async fn start(config: Config) -> Rig {
        let storage = Storage::open(Path::new(":memory:")).unwrap();
        Rig::on(Arc::new(storage), config).await
    }

    async fn on(storage: Arc<Storage>, config: Config) -> Rig {
        let tile_changes = Arc::new(AtomicU32::new(0));
        let notices = Notices::default();
        let (count, list) = (tile_changes.clone(), notices.clone());
        let cams = CamManager::new(
            storage.clone(),
            Arc::new(config),
            Wall::new(),
            Box::new(move |kind| {
                if matches!(kind, ChangeKind::Tiles) {
                    count.fetch_add(1, Ordering::SeqCst);
                }
            }),
            Box::new(move |code, params| list.lock().unwrap().push((code, params))),
        );
        cams.start().await;
        Rig {
            cams,
            storage,
            tile_changes,
            notices,
        }
    }

    /// Adds the fake by hand, puts it into the slot and waits for its tile.
    async fn live(&self, slot: u8, phone: &FakeDroidCam) -> String {
        let added = self.cams.add_manual(LOCALHOST, phone.port(), Some(slot));
        let id = added.await.unwrap();
        self.tile(slot).await;
        id
    }

    async fn tile(&self, slot: u8) {
        let live = |tile: &CamTile| tile.slot == slot && tile.status == TileStatus::Live;
        until("live tile", || self.cams.tiles().iter().any(live)).await;
    }

    fn slot(&self, slot: u8) -> CamSlot {
        self.cams.slots()[usize::from(slot) - 1].clone()
    }

    /// Waits for the test of the light that follows an assignment.
    async fn probed(&self, slot: u8, phone: &FakeDroidCam) {
        until("probe", || {
            let slot = self.slot(slot);
            phone.torch_toggles() == 2
                && slot.torch == TorchCapability::Ready
                && slot.torch_state == TorchState::Off
        })
        .await;
    }
}

async fn until(what: &str, is_it: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_it() {
        assert!(start.elapsed() < DEADLINE, "no {what}");
        sleep(ms(10)).await;
    }
}

/// Waits until the phone would give its video to somebody else.
async fn video_is_free(phone: &FakeDroidCam) {
    let start = Instant::now();
    loop {
        let url = video_url(LOCALHOST, phone.port(), "64x48");
        let answer = reqwest::get(url).await.unwrap();
        let kind = answer.headers()["content-type"].to_str().unwrap();
        if kind.starts_with("multipart/") {
            return;
        }
        assert!(start.elapsed() < DEADLINE, "the video is still taken");
        sleep(ms(20)).await;
    }
}

#[tokio::test]
async fn assign_shows_tile() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    rig.cams.set_room(1, "Kitchen").await.unwrap();
    assert_eq!(rig.slot(1).link, LinkState::Idle);

    let id = rig.live(1, &phone).await;
    let tile = CamTile {
        slot: 1,
        r#gen: rig.cams.buffer(1).r#gen(),
        room: "KITCHEN".into(),
        status: TileStatus::Live,
    };
    assert_eq!(rig.cams.tiles(), [tile]);
    let slot = rig.slot(1);
    assert_eq!(slot.link, LinkState::Streaming);
    assert_eq!((slot.room.as_str(), slot.error_code), ("Kitchen", None));
    assert!(slot.last_frame_at.is_some());

    // A phone added by hand learns its name and battery from the phone.
    until("name and battery", || {
        let slot = rig.slot(1);
        slot.phone.unwrap().name == "Fake DroidCam" && slot.battery.is_some_and(|b| b.level == 80)
    })
    .await;
    let known = &rig.cams.phones()[0];
    assert_eq!((&known.id, known.slot), (&id, Some(1)));
    assert!(known.online && known.manual && known.last_seen_at.is_some());
    assert_eq!(rig.storage.list_phones()[0].name, "Fake DroidCam");
}

#[tokio::test]
async fn bad_commands() {
    let rig = Rig::start(config(|_| {})).await;
    let cams = &rig.cams;
    let unknown = Err(err("err.unknown_phone"));
    assert_eq!(cams.assign(1, "ip:nobody").await, unknown);
    assert_eq!(cams.forget("ip:nobody").await, unknown);
    let empty = Err(err("err.slot_empty"));
    assert_eq!(cams.unassign(4).await, empty);
    assert_eq!(cams.test_torch(4).await, empty);
    assert_eq!(cams.torch_fix(4).await, empty);
    let bad = Err(err("err.bad_request"));
    for slot in [0, 5] {
        assert_eq!(cams.unassign(slot).await, bad);
        assert_eq!(cams.set_room(slot, "").await, bad);
        let added = cams.add_manual(LOCALHOST, 4747, Some(slot)).await;
        assert_eq!(added.unwrap_err(), err("err.bad_request"));
    }
    assert!(cams.phones().is_empty());
}

#[tokio::test]
async fn move_rebinds() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    let id = rig.live(1, &phone).await;
    let (one, two) = (rig.cams.buffer(1), rig.cams.buffer(2));
    let before = (one.r#gen(), two.r#gen());

    rig.cams.assign(2, &id).await.unwrap();
    assert!(one.r#gen() != before.0 && two.r#gen() != before.1);
    assert!(rig.cams.tiles().is_empty());
    assert!(one.latest().is_none());
    rig.tile(2).await;
    assert_eq!(rig.cams.tiles().len(), 1);
    assert_eq!(phone.video_clients(), 1);
    let slots = rig.storage.list_slots();
    assert_eq!((&slots[0].phone_id, &slots[1].phone_id), (&None, &Some(id)));
}

#[tokio::test]
async fn assign_replaces_the_phone_in_the_slot() {
    let (first, second) = (fake().await, fake().await);
    let rig = Rig::start(config(|_| {})).await;
    rig.live(1, &first).await;
    let id = rig.live(1, &second).await;
    assert_eq!(rig.slot(1).phone.unwrap().id, id);
    assert_eq!(rig.cams.phones()[0].slot, None);
    video_is_free(&first).await;
    assert_eq!(second.max_concurrent_video_clients(), 1);
}

#[tokio::test]
async fn unassign_removes_tile_at_once() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    rig.live(1, &phone).await;
    let before = rig.cams.buffer(1).r#gen();
    let (done, ()) = tokio::join!(rig.cams.unassign(1), async {
        // The phone is still being let go.
        assert!(rig.cams.tiles().is_empty());
        assert_eq!(rig.slot(1).link, LinkState::Idle);
        assert_ne!(rig.cams.buffer(1).r#gen(), before);
    });
    done.unwrap();
    assert!(!phone.torch_on());
    video_is_free(&phone).await;
}

#[tokio::test]
async fn disable_and_enable() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    rig.live(1, &phone).await;
    rig.probed(1, &phone).await;
    rig.cams.set_watching(true);
    until("blinking", || phone.torch_toggles() > 3).await;

    rig.cams.set_enabled(false).await;
    assert!(rig.cams.tiles().is_empty());
    assert_eq!(rig.slot(1).link, LinkState::Disabled);
    assert!(!phone.torch_on());
    let toggles = phone.torch_toggles();
    video_is_free(&phone).await;
    sleep(ms(300)).await;
    assert_eq!(phone.torch_toggles(), toggles);
    assert!(rig.cams.tiles().is_empty());

    let before = rig.cams.buffer(1).r#gen();
    rig.cams.set_enabled(true).await;
    assert_ne!(rig.cams.buffer(1).r#gen(), before);
    rig.tile(1).await;
    until("blinking again", || phone.torch_toggles() > toggles).await;
}

#[tokio::test]
async fn manual_host_rules() {
    let real = |lan_cidr| {
        let mut config = config(|_| {});
        config.relay_mode = RelayMode::Real;
        config.lan_cidr = lan_cidr;
        config
    };
    let bad = err("err.bad_host");
    let lan = (Ipv4Addr::new(192, 168, 1, 0), 24);
    let rig = Rig::start(real(lan)).await;
    for host in [
        "8.8.8.8",
        "127.0.0.1",
        "169.254.1.1",
        "192.168.1.1",
        "phone.local",
        "",
    ] {
        let added = rig.cams.add_manual(host, 4747, None).await;
        assert_eq!(added.unwrap_err(), bad, "{host}");
    }
    // The other rules hold also when the network itself is a strange one.
    for (network, host) in [
        ([127, 0, 0, 0], "127.0.0.9"),
        ([169, 254, 0, 0], "169.254.0.9"),
    ] {
        let rig = Rig::start(real((network.into(), 16))).await;
        let added = rig.cams.add_manual(host, 4747, None).await;
        assert_eq!(added.unwrap_err(), bad, "{host}");
    }

    // The server's own address, on a machine that has one. No packet is sent.
    let probe = UdpSocket::bind("0.0.0.0:0").unwrap();
    let route = probe
        .connect("192.0.2.1:9")
        .and_then(|()| probe.local_addr());
    if let Ok(SocketAddr::V4(own)) = route {
        let own = *own.ip();
        let rig = Rig::start(real((own, 24))).await;
        let added = rig.cams.add_manual(&own.to_string(), 4747, None).await;
        assert_eq!(added.unwrap_err(), bad);
        let [a, b, c, d] = own.octets();
        let other = Ipv4Addr::new(a, b, c, if d == 57 { 58 } else { 57 }).to_string();
        let id = rig.cams.add_manual(&other, 4747, None).await.unwrap();
        assert_eq!(id, format!("ip:{other}:4747"));
    }

    // For fake phones this machine is allowed as well, and nothing else.
    for relay_mode in [RelayMode::Fake, RelayMode::Off] {
        let mut config = real(lan);
        config.relay_mode = relay_mode;
        let rig = Rig::start(config).await;
        for host in ["8.8.8.8", "127.0.0.2", "169.254.1.1", "192.168.1.1"] {
            let added = rig.cams.add_manual(host, 4747, None).await;
            assert_eq!(added.unwrap_err(), bad, "{host}");
        }
        let id = rig.cams.add_manual(LOCALHOST, 4747, None).await.unwrap();
        assert_eq!(id, "ip:127.0.0.1:4747");
    }
}

#[tokio::test]
async fn endpoint_dedupe() {
    let rig = Rig::start(config(|_| {})).await;
    let cams = &rig.cams;
    let localhost = Ipv4Addr::LOCALHOST;
    cams.phone_seen("mdns:Pixel", "Pixel", localhost, 4747);
    let id = cams.add_manual(LOCALHOST, 4747, None).await.unwrap();
    assert_eq!(id, "mdns:Pixel");
    assert_eq!(cams.phones().len(), 1);

    // The other way round: the phone added by hand announces itself later.
    let id = cams.add_manual(LOCALHOST, 4748, None).await.unwrap();
    assert!(!cams.phones()[1].online);
    cams.phone_seen("mdns:Moto", "Moto", localhost, 4748);
    assert_eq!(cams.phones().len(), 2);
    assert_eq!(cams.phones()[1].id, id);
    assert!(cams.phones()[1].online);
}

/// A phone that is gone loses its address to a new one, but not while it is in a slot.
#[tokio::test]
async fn one_phone_per_address() {
    let rig = Rig::start(config(|_| {})).await;
    let cams = &rig.cams;
    let localhost = Ipv4Addr::LOCALHOST;
    cams.phone_seen("mdns:Old", "Old", localhost, 4747);
    cams.phone_seen("mdns:New", "New", localhost, 4747);
    let phones = cams.phones();
    assert_eq!((phones[0].host.as_str(), phones[0].online), ("", false));
    assert_eq!(phones[1].host, LOCALHOST);

    cams.assign(1, "mdns:New").await.unwrap();
    cams.phone_seen("mdns:Newer", "Newer", localhost, 4747);
    assert_eq!(cams.phones().len(), 2);
    assert_eq!(cams.phones()[1].host, LOCALHOST);
}

#[tokio::test]
async fn forget_unassigns_first() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    let id = rig.live(3, &phone).await;
    rig.cams.forget(&id).await.unwrap();
    assert!(rig.cams.tiles().is_empty() && rig.cams.phones().is_empty());
    assert_eq!(rig.slot(3).phone, None);
    assert!(rig.storage.list_phones().is_empty());
    assert_eq!(rig.storage.list_slots()[2].phone_id, None);
    video_is_free(&phone).await;
}

#[tokio::test]
async fn tiles_change_notified_once() {
    let live = ms(1500);
    let phone = fake().await;
    let rig = Rig::start(config(|t| {
        t.live = live;
        t.lost_grace = ms(500);
    }))
    .await;
    rig.live(1, &phone).await;

    // A machine that stands still for this long makes frames look old; then nothing is proven.
    let mut slowest = Duration::ZERO;
    let start = Instant::now();
    while start.elapsed() < live * 3 {
        let step = Instant::now();
        sleep(ms(10)).await;
        slowest = slowest.max(step.elapsed());
    }
    let changes = rig.tile_changes.load(Ordering::SeqCst);
    assert!(changes == 1 || slowest > live / 3, "{changes} changes");

    // Lost, then gone.
    phone.set_stalled(true);
    until("empty monitor", || rig.cams.tiles().is_empty()).await;
    let changes = rig.tile_changes.load(Ordering::SeqCst) - changes;
    assert!((1..=2).contains(&changes), "{changes} changes");
    assert_eq!(rig.slot(1).link, LinkState::Streaming);
}

#[tokio::test]
async fn busy_phone_gives_one_notice() {
    let phone = fake().await;
    phone.set_busy(true);
    let rig = Rig::start(config(|t| t.busy_retry = ms(20))).await;
    let added = rig.cams.add_manual(LOCALHOST, phone.port(), Some(2));
    added.await.unwrap();
    until("busy", || rig.slot(2).link == LinkState::Busy).await;
    assert_eq!(rig.slot(2).error_code.as_deref(), Some("err.cam_busy"));
    sleep(ms(300)).await;
    let notice = ("gm.notice.cam_busy", vec![("slot", "2".to_owned())]);
    assert_eq!(rig.notices.lock().unwrap().len(), 1);
    // Cameras off and on again: that is news again.
    rig.cams.set_enabled(false).await;
    rig.cams.set_enabled(true).await;
    until("second notice", || rig.notices.lock().unwrap().len() == 2).await;
    assert!(rig.notices.lock().unwrap().iter().all(|n| *n == notice));
    phone.set_busy(false);
    rig.tile(2).await;
}

#[tokio::test]
async fn torch_probe_at_assign() {
    for (torch, expected) in [
        (Torch::Ready, TorchCapability::Ready),
        (Torch::Pro, TorchCapability::ProRequired),
        (Torch::None, TorchCapability::Unsupported),
    ] {
        let phone = fake_with(torch).await;
        let rig = Rig::start(config(|_| {})).await;
        let added = rig.cams.add_manual(LOCALHOST, phone.port(), Some(1));
        added.await.unwrap();
        until("answer", || rig.slot(1).torch == expected).await;
        if torch == Torch::Ready {
            rig.probed(1, &phone).await;
        }
        assert!(!phone.torch_on());
        assert_eq!(rig.slot(1).torch_state, TorchState::Off);
    }
}

#[tokio::test]
async fn torch_blinks_while_watching_and_ends_off() {
    let phone = fake().await;
    let period = ms(50);
    let rig = Rig::start(config(|t| t.torch_period = period)).await;
    rig.live(1, &phone).await;
    rig.probed(1, &phone).await;

    let start = Instant::now();
    rig.cams.set_watching(true);
    sleep(ms(400)).await;
    until("blinking", || phone.torch_toggles() >= 2 + 3).await;
    rig.cams.set_watching(false);
    let watched = start.elapsed();

    // The end: at most the toggle under way and the one that switches it off, then silence.
    let mut toggles = phone.torch_toggles();
    let limit = toggles + 2;
    loop {
        sleep(period * 8).await;
        let now = phone.torch_toggles();
        assert!(now <= limit, "it goes on blinking");
        if now == toggles && !phone.torch_on() {
            break;
        }
        toggles = now;
        assert!(start.elapsed() < DEADLINE, "the light stays on");
    }
    // One per period, one at the start, one at the end.
    let most = watched.as_millis() / period.as_millis() + 2;
    assert!(u128::from(toggles - 2) <= most, "{toggles} in {watched:?}");

    // Switched off in the settings: watching does not blink.
    rig.cams.set_torch_blink(false);
    rig.cams.set_watching(true);
    sleep(period * 5).await;
    assert_eq!(phone.torch_toggles(), toggles);
}

#[tokio::test]
async fn torch_test_and_fix() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    rig.live(1, &phone).await;
    rig.probed(1, &phone).await;
    rig.cams.test_torch(1).await.unwrap();
    until("test", || phone.torch_toggles() == 4).await;
    assert!(!phone.torch_on());

    // Somebody switched it on at the phone; one toggle repairs that.
    let client = reqwest::Client::new();
    let outcome = torch_toggle(&client, LOCALHOST, phone.port()).await;
    assert_eq!(outcome, TorchOutcome::Ok);
    rig.cams.torch_fix(1).await.unwrap();
    until("fix", || phone.torch_toggles() == 6).await;
    assert!(!phone.torch_on());
    assert_eq!(rig.slot(1).torch_state, TorchState::Off);
}

#[tokio::test]
async fn restart_restores() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    rig.cams.set_room(2, "Hall").await.unwrap();
    let id = rig.live(2, &phone).await;
    rig.probed(2, &phone).await;
    rig.cams.stop().await;

    // As after a crash: the light is on and the flag says so.
    let client = reqwest::Client::new();
    let outcome = torch_toggle(&client, LOCALHOST, phone.port()).await;
    assert_eq!(outcome, TorchOutcome::Ok);
    rig.storage.set_torch_on(&id, true);

    let rig = Rig::on(rig.storage.clone(), config(|_| {})).await;
    assert_eq!(rig.slot(2).phone.unwrap().id, id);
    rig.tile(2).await;
    assert_eq!(rig.cams.tiles()[0].room, "HALL");
    until("light off", || !phone.torch_on()).await;
    until("flag off", || !rig.storage.get_torch_on(&id)).await;
    // Only the repair: a restart in a running game does not test the light again.
    sleep(ms(400)).await;
    assert_eq!(phone.torch_toggles(), 4);
    assert_eq!(phone.max_concurrent_video_clients(), 1);
}

#[tokio::test]
async fn address_change_waits_for_reconnect() {
    let (old, new) = (fake().await, fake().await);
    let rig = Rig::start(config(|_| {})).await;
    let seen = |phone: &FakeDroidCam| {
        let port = phone.port();
        rig.cams
            .phone_seen("mdns:Pixel", "Pixel", Ipv4Addr::LOCALHOST, port);
    };
    seen(&old);
    rig.cams.assign(1, "mdns:Pixel").await.unwrap();
    rig.tile(1).await;

    seen(&new);
    let buffer = rig.cams.buffer(1);
    let seq = buffer.latest().unwrap().seq;
    until("new frames", || buffer.latest().unwrap().seq > seq + 5).await;
    assert_eq!((old.video_clients(), new.video_clients()), (1, 0));
    assert_eq!(rig.cams.phones()[0].port, old.port());
    assert!(rig.notices.lock().unwrap().is_empty());

    old.stop().await;
    until("stream from the new address", || {
        new.video_clients() == 1 && rig.slot(1).link == LinkState::Streaming
    })
    .await;
    seen(&new);
    let params = vec![("slot", "1".to_owned()), ("host", LOCALHOST.to_owned())];
    let expected = [("gm.notice.cam_moved", params)];
    assert_eq!(*rig.notices.lock().unwrap(), expected);
    assert_eq!(rig.cams.phones()[0].port, new.port());
    assert_eq!(rig.storage.list_phones()[0].port, new.port());
    // The name of the service is the name; the phone is not asked for another one.
    assert_eq!(rig.cams.phones()[0].name, "Pixel");
}

/// Two phones announce one address, the first while it still streams from its old one. The newest
/// announcement wins, so the first never becomes a second video client there.
#[tokio::test]
async fn waiting_address_goes_to_the_newest_phone() {
    let (old, new) = (fake().await, fake().await);
    let rig = Rig::start(config(|_| {})).await;
    let seen = |id: &str, port| rig.cams.phone_seen(id, id, Ipv4Addr::LOCALHOST, port);
    seen("mdns:Pixel", old.port());
    rig.cams.assign(1, "mdns:Pixel").await.unwrap();
    rig.tile(1).await;
    seen("mdns:Pixel", new.port());
    seen("mdns:Moto", new.port());
    rig.cams.assign(2, "mdns:Moto").await.unwrap();
    rig.tile(2).await;

    let old_port = old.port();
    old.stop().await;
    until("lost phone", || rig.slot(1).link == LinkState::Backoff).await;
    sleep(ms(500)).await;
    assert_eq!(rig.cams.phones()[0].port, old_port);
    assert_eq!(new.max_concurrent_video_clients(), 1);
}

/// The stream that a new address waits for can also end because the cameras go off.
#[tokio::test]
async fn waiting_address_is_used_after_cams_off() {
    let (old, new) = (fake().await, fake().await);
    let rig = Rig::start(config(|_| {})).await;
    let seen = |port| {
        let cams = &rig.cams;
        cams.phone_seen("mdns:Pixel", "Pixel", Ipv4Addr::LOCALHOST, port);
    };
    seen(old.port());
    rig.cams.assign(1, "mdns:Pixel").await.unwrap();
    rig.tile(1).await;
    seen(new.port());
    rig.cams.set_enabled(false).await;
    until("new address", || rig.cams.phones()[0].port == new.port()).await;
    rig.cams.set_enabled(true).await;
    rig.tile(1).await;
    assert_eq!((old.video_clients(), new.video_clients()), (1, 1));
}

/// A phone that gets the address of a phone that is just being let go waits for the end of that.
#[tokio::test]
async fn address_is_not_used_before_it_is_free() {
    let phone = fake().await;
    // One try, then nothing until there is a new address.
    let rig = Rig::start(config(|t| t.backoff = vec![DEADLINE * 9])).await;
    let seen = |id: &str, port| rig.cams.phone_seen(id, id, Ipv4Addr::LOCALHOST, port);
    seen("mdns:Pixel", phone.port());
    rig.cams.assign(1, "mdns:Pixel").await.unwrap();
    rig.tile(1).await;
    rig.probed(1, &phone).await;
    let gone = fake().await;
    seen("mdns:Moto", gone.port());
    gone.stop().await;
    rig.cams.assign(2, "mdns:Moto").await.unwrap();
    until("dead address", || rig.slot(2).link == LinkState::Backoff).await;

    // The test of the light takes 300 ms, and the video closes only after it.
    rig.cams.test_torch(1).await.unwrap();
    until("test", || phone.torch_on()).await;
    let (done, ()) = tokio::join!(rig.cams.unassign(1), async {
        seen("mdns:Moto", phone.port());
    });
    done.unwrap();
    rig.tile(2).await;
    assert_eq!(phone.max_concurrent_video_clients(), 1);
    assert_eq!(phone.video_clients(), 2);
}

/// The phone moves while its relay has no picture yet from the old address, and another phone gets
/// that address at once.
async fn move_before_the_first_frame(hang: impl Fn(&FakeDroidCam, bool)) {
    let (old, new) = (fake().await, fake().await);
    let rig = Rig::start(config(|_| {})).await;
    let seen = |id: &str, port| rig.cams.phone_seen(id, id, Ipv4Addr::LOCALHOST, port);
    hang(&old, true);
    seen("mdns:Pixel", old.port());
    rig.cams.assign(1, "mdns:Pixel").await.unwrap();
    until("attempt", || old.video_clients() == 1).await;
    sleep(ms(50)).await;

    seen("mdns:Pixel", new.port());
    seen("mdns:Moto", old.port());
    rig.cams.assign(2, "mdns:Moto").await.unwrap();
    sleep(ms(300)).await;
    assert_eq!(old.max_concurrent_video_clients(), 1);
    rig.tile(1).await;
    hang(&old, false);
    rig.tile(2).await;
    assert_eq!((old.video_clients(), new.video_clients()), (2, 1));
    assert_eq!(old.max_concurrent_video_clients(), 1);
    assert_eq!(rig.cams.phones()[1].port, old.port());
}

#[tokio::test]
async fn move_before_the_answer() {
    move_before_the_first_frame(FakeDroidCam::set_silent).await;
}

#[tokio::test]
async fn move_between_answer_and_first_frame() {
    move_before_the_first_frame(FakeDroidCam::set_stalled).await;
}

/// An address that was once added by hand belongs to the phone that announces it now.
#[tokio::test]
async fn stale_manual_entry_gives_up_its_address() {
    let (gone, phone) = (fake().await, fake().await);
    let rig = Rig::start(config(|_| {})).await;
    let cams = &rig.cams;
    let added = cams.add_manual(LOCALHOST, phone.port(), None).await;
    let manual = added.unwrap();
    let seen = |port| cams.phone_seen("mdns:Pixel", "Pixel", Ipv4Addr::LOCALHOST, port);
    seen(gone.port());
    gone.stop().await;
    cams.assign(1, "mdns:Pixel").await.unwrap();

    seen(phone.port());
    rig.tile(1).await;
    // The two entries became one, so there is still one phone per address.
    assert!(cams.phones().iter().all(|known| known.id != manual));
    assert_eq!(rig.storage.list_phones().len(), 1);
    let added = cams.add_manual(LOCALHOST, phone.port(), None).await;
    assert_eq!(added.unwrap(), "mdns:Pixel");
    assert_eq!(phone.max_concurrent_video_clients(), 1);
}

/// Three phones do not answer, and a command waits for each of them.
#[tokio::test]
async fn stop_is_bounded() {
    let phones = [fake().await, fake().await, fake().await, fake().await];
    // So slow that a light that is on stays on.
    let rig = Rig::start(config(|t| t.torch_period = DEADLINE * 9)).await;
    for (slot, phone) in (1..).zip(&phones) {
        rig.live(slot, phone).await;
        rig.probed(slot, phone).await;
    }
    let cams = &rig.cams;
    cams.set_watching(true);
    until("lights", || phones.iter().all(|phone| phone.torch_on())).await;
    let [silent @ .., healthy] = &phones;
    silent.iter().for_each(|phone| phone.set_silent(true));

    let start = Instant::now();
    let (.., dark, stopped) = tokio::join!(
        cams.unassign(1),
        cams.unassign(2),
        cams.unassign(3),
        async {
            until("dark phone", || !healthy.torch_on()).await;
            start.elapsed()
        },
        async {
            cams.stop().await;
            start.elapsed()
        },
    );
    // A call without an answer takes 2 s; the light of the healthy phone waits for none of them.
    assert!(dark < Duration::from_secs(2), "dark after {dark:?}");
    assert!(stopped < Duration::from_secs(5), "stopped in {stopped:?}");

    // Nothing starts any more, and no light goes on.
    let toggles = healthy.torch_toggles();
    cams.set_watching(true);
    cams.test_torch(4).await.unwrap();
    cams.set_enabled(false).await;
    cams.set_enabled(true).await;
    video_is_free(healthy).await;
    sleep(ms(300)).await;
    assert_eq!(healthy.torch_toggles(), toggles);
    video_is_free(healthy).await;
}

/// Anybody on the LAN can announce names, so the list must not grow for ever.
#[tokio::test]
async fn discovered_phones_are_capped() {
    let rig = Rig::start(config(|_| {})).await;
    let cams = &rig.cams;
    let seen = |n: u16| cams.phone_seen(&format!("mdns:{n}"), "x", Ipv4Addr::LOCALHOST, 9000 + n);
    cams.add_manual(LOCALHOST, 4747, None).await.unwrap();
    (0..40).for_each(seen);
    assert_eq!(cams.phones().len(), 1 + 32);
    assert_eq!(rig.storage.list_phones().len(), 1 + 32);
    // Known ones are still followed, and one in a slot makes room.
    seen(3);
    cams.assign(1, "mdns:3").await.unwrap();
    (40..50).for_each(seen);
    assert_eq!(cams.phones().len(), 1 + 32 + 1);
    assert_eq!(cams.phones()[33].id, "mdns:40");
}

/// Phones that are away give their place to new ones, or old names would keep it for ever.
#[tokio::test]
async fn full_list_drops_a_phone_that_is_away() {
    let rig = Rig::start(config(|_| {})).await;
    let cams = &rig.cams;
    let id = |n: u16| format!("mdns:{n}");
    let seen = |n: u16| cams.phone_seen(&id(n), "x", Ipv4Addr::LOCALHOST, 9000 + n);
    let known = |n: u16| cams.phones().iter().any(|phone| phone.id == id(n));
    let manual = cams.add_manual(LOCALHOST, 4747, None).await.unwrap();
    seen(100);
    cams.assign(1, &id(100)).await.unwrap();
    (0..32).for_each(seen);
    seen(0);
    [100, 0, 1, 2].iter().for_each(|n| cams.phone_gone(&id(*n)));

    // The one unseen for longest.
    seen(40);
    assert!(known(40) && !known(1));
    // First of all one that has lost its address, although it was seen last.
    cams.phone_seen(&id(5), "x", Ipv4Addr::LOCALHOST, 9000);
    seen(41);
    assert!(known(41) && !known(0));
    seen(42);
    assert!(known(42) && !known(2));
    // The others are online, in a slot or added by hand.
    seen(43);
    assert!(!known(43) && known(100));
    assert!(cams.phones().iter().any(|phone| phone.id == manual));
    assert_eq!(cams.phones().len(), 2 + 32);
    let stored: Vec<String> = rig
        .storage
        .list_phones()
        .into_iter()
        .map(|p| p.id)
        .collect();
    let listed: Vec<String> = cams.phones().into_iter().map(|p| p.id).collect();
    assert_eq!(stored, listed);
}

#[tokio::test]
async fn gone_only_flips_online() {
    let phone = fake().await;
    let rig = Rig::start(config(|_| {})).await;
    let cams = &rig.cams;
    cams.phone_seen("mdns:Pixel", "Pixel", Ipv4Addr::LOCALHOST, phone.port());
    assert!(cams.phones()[0].online);
    cams.phone_gone("mdns:Pixel");
    let known = cams.phones().remove(0);
    assert!(!known.online && known.last_seen_at.is_some());

    // While it streams it is online, whatever mDNS says.
    cams.assign(1, "mdns:Pixel").await.unwrap();
    rig.tile(1).await;
    cams.phone_gone("mdns:Pixel");
    let seq = cams.buffer(1).latest().unwrap().seq;
    until("new frames", || {
        cams.buffer(1).latest().unwrap().seq > seq + 5
    })
    .await;
    assert!(cams.phones()[0].online);
    assert_eq!(cams.tiles().len(), 1);
    assert_eq!(phone.video_clients(), 1);
}
