//! Which phone is in which slot, and everything that runs for it: the relay, the light, the
//! battery polling (docs/CONTRACT.md §6).

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use reqwest::{Client, redirect};
use tokio::sync::{OwnedMutexGuard, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};

use super::buffer::FrameBuffer;
use super::discovery::{in_lan, unique_name};
use super::droidcam;
use super::relay::{CLOSE_GRACE, Link, PhoneRelay};
use super::signal::{Signal, SignalState, derive_signal};
use super::torch::Torch;
use crate::config::{Config, RelayMode};
use crate::error::{ActionResult, err};
use crate::storage::{PhoneRow, Storage};
use crate::time::Wall;
use crate::wire::{
    Battery, CamSlot, CamTile, KnownPhone, LinkState, PhoneRef, TileStatus, TorchCapability,
    TorchState,
};

/// A phone counts as online this long after mDNS last saw it.
const ONLINE: Duration = Duration::from_secs(120);
/// How long the end waits for the lights to go off.
const STOP_LIGHTS: Duration = Duration::from_secs(2);
/// How long the end waits for a command that is under way.
const STOP_COMMAND: Duration = Duration::from_secs(3);
/// More than a toggle under way plus the one that switches off, with 2 s for each.
const CLOSE_LIGHTS: Duration = Duration::from_secs(5);

/// Phones that mDNS found and nobody uses. Anybody on the LAN can announce names.
const MAX_DISCOVERED: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// What the screens show.
    Tiles,
    /// What only the GM sees. Frame rate and frame times change all the time and do not count.
    Gm,
}

pub type OnChange = Box<dyn Fn(ChangeKind) + Send + Sync>;
/// Gets the `gm.notice.*` code and its parameters.
pub type OnNotice = Box<dyn Fn(&'static str, Vec<(&'static str, String)>) + Send + Sync>;

type Endpoint = (String, u16);
type Notices = Vec<(&'static str, Vec<(&'static str, String)>)>;

pub struct CamManager {
    storage: Arc<Storage>,
    config: Arc<Config>,
    wall: Wall,
    on_change: OnChange,
    on_notice: OnNotice,
    /// For every control call to every phone.
    client: Client,
    buffers: [Arc<FrameBuffer>; 4],
    /// Held by a command until the relays it ends are closed, and after a move until the old
    /// address is free.
    commands: Arc<tokio::sync::Mutex<()>>,
    state: Mutex<State>,
    me: Weak<CamManager>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    New,
    Running,
    /// Nothing starts any more, and commands do nothing.
    Stopped,
}

struct State {
    phase: Phase,
    enabled: bool,
    torch_blink: bool,
    watching: bool,
    ticker: Option<JoinHandle<()>>,
    phones: Vec<Phone>,
    /// The warning about `MAX_DISCOVERED` is in the log.
    told_full: bool,
    slots: [Slot; 4],
    /// What the last `refresh` saw.
    told: (Vec<CamTile>, Vec<CamSlot>, Vec<KnownPhone>),
}

struct Slot {
    phone: Option<String>,
    room: String,
    signal: SignalState,
    last_frame: Option<Instant>,
}

struct Phone {
    row: PhoneRow,
    /// The newest address from mDNS, until `move_phones` may use it.
    next: Option<Endpoint>,
    /// By mDNS; `None` when it says that the phone is gone.
    seen: Option<Instant>,
    /// By mDNS or by a frame.
    last_seen: Option<Instant>,
    battery: Option<Battery>,
    /// While the phone is in a slot.
    run: Option<Run>,
}

struct Run {
    torch: Torch,
    endpoint: watch::Sender<Endpoint>,
    /// While the cameras are on.
    relay: Option<PhoneRelay>,
    /// Test the light when the phone answers for the first time.
    probe: bool,
    streamed: bool,
    told_busy: bool,
    /// Ends when dropped.
    polling: JoinSet<()>,
}

/// What a command still has to wait for: first the lights, then the video.
#[derive(Default)]
struct Closing {
    lights: Vec<oneshot::Receiver<()>>,
    relays: Vec<PhoneRelay>,
}

impl State {
    fn blink(&self) -> bool {
        self.phase == Phase::Running && self.enabled && self.watching && self.torch_blink
    }

    fn phone(&mut self, id: &str) -> Option<&mut Phone> {
        self.phones.iter_mut().find(|phone| phone.row.id == id)
    }

    fn slot_of(&self, id: &str) -> Option<usize> {
        let holds = |slot: &Slot| slot.phone.as_deref() == Some(id);
        self.slots.iter().position(holds)
    }

    /// How many phones count for `MAX_DISCOVERED`.
    fn discovered(&self) -> usize {
        let counts = |p: &&Phone| !p.row.manual && self.slot_of(&p.row.id).is_none();
        self.phones.iter().filter(counts).count()
    }

    /// The discovered phone that can go first: one without an address, else the one unseen for
    /// longest. `None` when all of them are online or in a slot.
    fn most_stale(&self) -> Option<usize> {
        let phones = self.phones.iter().enumerate();
        phones
            .filter(|(_, p)| !p.row.manual && !p.is_online() && self.slot_of(&p.row.id).is_none())
            .min_by_key(|(_, p)| (!p.row.host.is_empty(), p.last_seen))
            .map(|(index, _)| index)
    }

    /// The phone in the slot.
    fn phone_in(&mut self, index: usize) -> Option<&mut Phone> {
        let id = self.slots[index].phone.clone()?;
        self.phone(&id)
    }
}

impl Phone {
    fn new(row: PhoneRow) -> Phone {
        Phone {
            row,
            next: None,
            seen: None,
            last_seen: None,
            battery: None,
            run: None,
        }
    }

    fn endpoint(&self) -> Endpoint {
        (self.row.host.clone(), self.row.port)
    }

    fn relay(&self) -> Option<&PhoneRelay> {
        self.run.as_ref()?.relay.as_ref()
    }

    fn is_streaming(&self) -> bool {
        self.relay()
            .is_some_and(|relay| relay.status().link == Link::Streaming)
    }

    fn is_online(&self) -> bool {
        self.is_streaming() || self.seen.is_some_and(|seen| seen.elapsed() < ONLINE)
    }

    fn saw(&mut self) {
        self.seen = Some(Instant::now());
        self.last_seen = self.seen;
    }
}

impl CamManager {
    /// The callbacks run without the manager's lock; they must not block.
    pub fn new(
        storage: Arc<Storage>,
        config: Arc<Config>,
        wall: Wall,
        on_change: OnChange,
        on_notice: OnNotice,
    ) -> Arc<CamManager> {
        let settings = storage.get_settings();
        let phones: Vec<Phone> = storage.list_phones().into_iter().map(Phone::new).collect();
        let mut rows = storage.list_slots().into_iter();
        let slots = std::array::from_fn(|_| {
            let row = rows.next().expect("storage has four slots");
            Slot {
                phone: row.phone_id,
                room: row.room,
                signal: SignalState::offline(Instant::now()),
                last_frame: None,
            }
        });
        let client = Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            // The phones speak plain HTTP: no need for the certificates of the system.
            .tls_certs_only([])
            .build()
            .expect("a client without certificates always builds");
        Arc::new_cyclic(|me| CamManager {
            storage,
            config,
            wall,
            on_change,
            on_notice,
            client,
            buffers: [1, 2, 3, 4].map(|slot| Arc::new(FrameBuffer::new(slot))),
            commands: Arc::default(),
            state: Mutex::new(State {
                phase: Phase::New,
                enabled: settings.cams_enabled,
                torch_blink: settings.torch_blink,
                watching: false,
                ticker: None,
                phones,
                told_full: false,
                slots,
                told: Default::default(),
            }),
            me: me.clone(),
        })
    }

    /// Brings back the stored slots.
    pub async fn start(self: &Arc<Self>) {
        let _guard = self.commands.lock().await;
        let me = self.me.clone();
        let mut ticks = interval(self.config.timings.status_tick);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let ticker = tokio::spawn(async move {
            loop {
                ticks.tick().await;
                let Some(cams) = me.upgrade() else { return };
                cams.refresh();
            }
        });
        let mut state = self.state();
        state.phase = Phase::Running;
        if let Some(old) = state.ticker.replace(ticker) {
            old.abort();
        }
        // No test of the light: this may be a restart in a running game.
        self.run_phones(&mut state, false);
        drop(state);
        self.refresh();
    }

    /// Lights off, then the relays; takes about 3 s at most. Commands that wait or come later do
    /// nothing.
    pub async fn stop(&self) {
        let start = Instant::now();
        let mut closing = Closing::default();
        {
            let mut state = self.state();
            state.phase = Phase::Stopped;
            if let Some(ticker) = state.ticker.take() {
                ticker.abort();
            }
            // Before the wait for the lock, so no light depends on another phone.
            for run in state.phones.iter().filter_map(|p| p.run.as_ref()) {
                closing.lights.push(run.torch.off());
            }
        }
        // Without the lock after that time: the process ends anyway.
        let guard = timeout(STOP_COMMAND, self.commands.clone().lock_owned()).await;
        for phone in &mut self.state().phones {
            closing
                .relays
                .extend(phone.run.take().and_then(|run| run.relay));
        }
        let lights = STOP_LIGHTS.saturating_sub(start.elapsed());
        closing.finish(lights, guard).await;
    }

    /// The lock for a command; `None` after `stop`.
    async fn command(&self) -> Option<OwnedMutexGuard<()>> {
        if self.state().phase == Phase::Stopped {
            return None;
        }
        let guard = self.commands.clone().lock_owned().await;
        (self.state().phase != Phase::Stopped).then_some(guard)
    }

    // ------------------------------------------------------------ commands

    pub async fn assign(&self, slot: u8, phone_id: &str) -> ActionResult<()> {
        let index = index(slot)?;
        let Some(guard) = self.command().await else {
            return Ok(());
        };
        let mut closing = Closing::default();
        {
            let mut state = self.state();
            if state.phone(phone_id).is_none() {
                return Err(err("err.unknown_phone"));
            }
            let old = state.slot_of(phone_id);
            if old == Some(index) {
                return Ok(());
            }
            if let Some(old) = old {
                self.empty_slot(&mut state, old);
            }
            if let Some(displaced) = self.empty_slot(&mut state, index) {
                closing.add(state.phone(&displaced).and_then(|phone| phone.run.take()));
            }
            self.reset_slot(&mut state, index);
            let target = &mut state.slots[index];
            target.phone = Some(phone_id.to_owned());
            self.storage.save_slot(slot, Some(phone_id), &target.room);
            self.run_phones(&mut state, true);
        }
        self.refresh();
        closing.finish(CLOSE_LIGHTS, guard).await;
        Ok(())
    }

    pub async fn unassign(&self, slot: u8) -> ActionResult<()> {
        let index = index(slot)?;
        let Some(guard) = self.command().await else {
            return Ok(());
        };
        let mut closing = Closing::default();
        {
            let mut state = self.state();
            let id = self.empty_slot(&mut state, index);
            let id = id.ok_or_else(|| err("err.slot_empty"))?;
            closing.add(state.phone(&id).and_then(|phone| phone.run.take()));
        }
        self.refresh();
        closing.finish(CLOSE_LIGHTS, guard).await;
        Ok(())
    }

    pub async fn set_room(&self, slot: u8, room: &str) -> ActionResult<()> {
        let index = index(slot)?;
        {
            let mut state = self.state();
            let target = &mut state.slots[index];
            target.room = room.to_owned();
            self.storage.save_slot(slot, target.phone.as_deref(), room);
        }
        self.refresh();
        Ok(())
    }

    /// Returns the phone's id; a phone that is known at this address keeps the one it has.
    pub async fn add_manual(
        &self,
        host: &str,
        port: u16,
        slot: Option<u8>,
    ) -> ActionResult<String> {
        slot.map(index).transpose()?;
        let endpoint = (self.check_host(host)?.to_string(), port);
        let id = {
            let mut state = self.state();
            let known = |phone: &&Phone| {
                phone.endpoint() == endpoint || phone.next.as_ref() == Some(&endpoint)
            };
            match state.phones.iter().find(known) {
                Some(phone) => phone.row.id.clone(),
                None => {
                    let (host, port) = endpoint;
                    let row = PhoneRow {
                        id: format!("ip:{host}:{port}"),
                        // Until the phone tells its name.
                        name: format!("{host}:{port}"),
                        host,
                        port,
                        manual: true,
                    };
                    self.storage.upsert_phone(&row);
                    let id = row.id.clone();
                    state.phones.push(Phone::new(row));
                    id
                }
            }
        };
        match slot {
            Some(slot) => self.assign(slot, &id).await?,
            None => self.refresh(),
        }
        Ok(id)
    }

    pub async fn forget(&self, phone_id: &str) -> ActionResult<()> {
        let Some(guard) = self.command().await else {
            return Ok(());
        };
        let mut closing = Closing::default();
        {
            let mut state = self.state();
            if let Some(index) = state.slot_of(phone_id) {
                self.empty_slot(&mut state, index);
            }
            let known = state.phones.iter().position(|p| p.row.id == phone_id);
            let known = known.ok_or_else(|| err("err.unknown_phone"))?;
            closing.add(self.remove_phone(&mut state, known).run);
        }
        self.refresh();
        closing.finish(CLOSE_LIGHTS, guard).await;
        Ok(())
    }

    pub async fn test_torch(&self, slot: u8) -> ActionResult<()> {
        self.with_torch(slot, Torch::test)
    }

    pub async fn torch_fix(&self, slot: u8) -> ActionResult<()> {
        self.with_torch(slot, Torch::fix)
    }

    fn with_torch(&self, slot: u8, call: impl Fn(&Torch)) -> ActionResult<()> {
        let index = index(slot)?;
        let mut state = self.state();
        let running = state.phase == Phase::Running;
        let phone = state.phone_in(index).ok_or_else(|| err("err.slot_empty"))?;
        if let Some(run) = phone.run.as_ref().filter(|_| running) {
            call(&run.torch);
        }
        Ok(())
    }

    /// Does not store the setting.
    pub async fn set_enabled(&self, enabled: bool) {
        let Some(guard) = self.command().await else {
            return;
        };
        let mut closing = Closing::default();
        {
            let mut state = self.state();
            if state.enabled == enabled {
                return;
            }
            state.enabled = enabled;
            for index in 0..state.slots.len() {
                if state.slots[index].phone.is_some() {
                    self.reset_slot(&mut state, index);
                }
            }
            if enabled {
                self.run_phones(&mut state, false);
            } else {
                for run in state.phones.iter_mut().filter_map(|p| p.run.as_mut()) {
                    closing.lights.push(run.torch.off());
                    closing.relays.extend(run.relay.take());
                    run.told_busy = false;
                }
            }
        }
        self.refresh();
        closing.finish(CLOSE_LIGHTS, guard).await;
    }

    /// Does not store the setting.
    pub fn set_torch_blink(&self, on: bool) {
        self.change_blink(|state| state.torch_blink = on);
    }

    pub fn set_watching(&self, watching: bool) {
        self.change_blink(|state| state.watching = watching);
    }

    fn change_blink(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.state();
        change(&mut state);
        let blink = state.blink();
        for run in state.phones.iter().filter_map(|p| p.run.as_ref()) {
            run.torch.blink(blink);
        }
    }

    // ------------------------------------------------------------ discovery inputs

    /// A live stream is never interrupted: a new address waits until the stream ends.
    pub fn phone_seen(&self, phone_id: &str, name: &str, host: Ipv4Addr, port: u16) {
        let endpoint = (host.to_string(), port);
        {
            let mut state = self.state();
            let known = state.phone(phone_id).is_some();
            let other = |p: &Phone| p.row.id != phone_id && p.endpoint() == endpoint;
            let mut holder = state.phones.iter().position(other);
            if let Some(holder) = holder {
                let assigned = state.slot_of(&state.phones[holder].row.id).is_some();
                let holder = &mut state.phones[holder];
                if assigned || (holder.row.manual && !known) {
                    // The same phone, added by hand or renamed since. Two entries with one address
                    // would be two video connections.
                    // shortcut: a different phone that got this address stays hidden until the
                    // slot is emptied; stop the old relay here if that ever happens.
                    holder.saw();
                    drop(state);
                    self.refresh();
                    return;
                }
            }
            if !known && state.discovered() >= MAX_DISCOVERED {
                let Some(stale) = state.most_stale() else {
                    if !state.told_full {
                        state.told_full = true;
                        tracing::warn!("too many camera phones on the LAN: new ones are ignored");
                    }
                    return;
                };
                self.remove_phone(&mut state, stale);
                // It may have been this one, and the others have moved up.
                holder = state.phones.iter().position(other);
            }
            // The router gave the address of a phone that is away to this one.
            if let Some(holder) = holder {
                if state.phones[holder].row.manual {
                    // Added by hand it was only an address, so nothing is left of it.
                    self.remove_phone(&mut state, holder);
                } else {
                    let holder = &mut state.phones[holder];
                    holder.row.host.clear();
                    holder.seen = None;
                    self.storage.upsert_phone(&holder.row);
                }
            }
            // The newest announcement wins: two phones must never wait for one address.
            for phone in &mut state.phones {
                phone.next.take_if(|next| *next == endpoint);
            }
            match state.phone(phone_id) {
                None => {
                    let row = PhoneRow {
                        id: phone_id.to_owned(),
                        name: name.to_owned(),
                        host: endpoint.0,
                        port,
                        manual: false,
                    };
                    self.storage.upsert_phone(&row);
                    let mut phone = Phone::new(row);
                    phone.saw();
                    state.phones.push(phone);
                }
                Some(phone) => {
                    phone.saw();
                    if phone.row.name != name {
                        phone.row.name = name.to_owned();
                        self.storage.upsert_phone(&phone.row);
                    }
                    phone.next = (phone.endpoint() != endpoint).then_some(endpoint);
                }
            }
        }
        self.refresh();
    }

    /// Only the online mark changes: mDNS is often wrong about this.
    pub fn phone_gone(&self, phone_id: &str) {
        if let Some(phone) = self.state().phone(phone_id) {
            phone.seen = None;
        }
        self.refresh();
    }

    // ------------------------------------------------------------ read side

    /// Slot order; empty while the cameras are off.
    pub fn tiles(&self) -> Vec<CamTile> {
        self.tiles_of(&self.state())
    }

    /// Always four, slot order.
    pub fn slots(&self) -> Vec<CamSlot> {
        self.slots_of(&mut self.state())
    }

    pub fn phones(&self) -> Vec<KnownPhone> {
        self.phones_of(&self.state())
    }

    /// Panics when `slot` is not 1 to 4.
    pub fn buffer(&self, slot: u8) -> Arc<FrameBuffer> {
        self.buffers[usize::from(slot) - 1].clone()
    }

    fn tiles_of(&self, state: &State) -> Vec<CamTile> {
        let slots = state.slots.iter().zip(&self.buffers);
        slots
            .filter(|(slot, _)| state.enabled && slot.phone.is_some())
            .filter_map(|(slot, buffer)| {
                let status = match slot.signal.signal {
                    Signal::Live => TileStatus::Live,
                    Signal::Lost => TileStatus::Lost,
                    Signal::Offline => return None,
                };
                Some(CamTile {
                    slot: buffer.slot(),
                    r#gen: buffer.r#gen(),
                    room: slot.room.to_uppercase(),
                    status,
                })
            })
            .collect()
    }

    fn slots_of(&self, state: &mut State) -> Vec<CamSlot> {
        let slot = |index: usize| {
            let enabled = state.enabled;
            let phone = state.phone_in(index).map(|phone| &*phone);
            let status = phone.and_then(Phone::relay).map(PhoneRelay::status);
            let torch = phone.and_then(|p| p.run.as_ref()).map(|r| r.torch.view());
            let link = match (&phone, &status) {
                (None, _) => LinkState::Idle,
                _ if !enabled => LinkState::Disabled,
                (_, None) => LinkState::Connecting,
                (_, Some(status)) => match status.link {
                    Link::Connecting => LinkState::Connecting,
                    Link::Streaming => LinkState::Streaming,
                    Link::Busy => LinkState::Busy,
                    Link::Backoff => LinkState::Backoff,
                },
            };
            let torch_state = torch.map_or(TorchState::Off, |torch| torch.state);
            let torch_error = (torch_state == TorchState::Unknown).then_some("err.torch_unknown");
            let error = status.as_ref().and_then(|status| status.error);
            let phone_ref = phone.map(|phone| PhoneRef {
                id: phone.row.id.clone(),
                name: phone.row.name.clone(),
                host: phone.row.host.clone(),
                port: phone.row.port,
                manual: phone.row.manual,
            });
            let battery = phone.and_then(|phone| phone.battery.clone());
            let last_frame = status.as_ref().and_then(|status| status.last_frame);
            CamSlot {
                slot: self.buffers[index].slot(),
                r#gen: self.buffers[index].r#gen(),
                room: state.slots[index].room.clone(),
                phone: phone_ref,
                link,
                signal: state.slots[index].signal.signal,
                // To 0.5, so the view does not change with every small step.
                fps: status.map_or(0.0, |status| (status.fps * 2.0).round() / 2.0),
                last_frame_at: last_frame.map(|at| self.wall.ms_at(at)),
                battery,
                torch: torch.map_or(TorchCapability::Unknown, |torch| torch.capability),
                torch_state,
                error_code: error.or(torch_error).map(str::to_owned),
            }
        };
        (0..4).map(slot).collect()
    }

    fn phones_of(&self, state: &State) -> Vec<KnownPhone> {
        let known = |phone: &Phone| KnownPhone {
            id: phone.row.id.clone(),
            name: phone.row.name.clone(),
            host: phone.row.host.clone(),
            port: phone.row.port,
            manual: phone.row.manual,
            online: phone.is_online(),
            slot: state.slot_of(&phone.row.id).map(|i| self.buffers[i].slot()),
            last_seen_at: phone.last_seen.map(|at| self.wall.ms_at(at)),
        };
        state.phones.iter().map(known).collect()
    }

    // ------------------------------------------------------------ inside

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Looks at every phone and tells what changed since the last time. Runs on every tick and
    /// after every command.
    fn refresh(&self) {
        let now = Instant::now();
        let mut notices = Notices::new();
        let mut state = self.state();
        if state.phase == Phase::Stopped {
            return;
        }
        // A command that runs may still be closing the relay that has the new address.
        if let Ok(guard) = self.commands.clone().try_lock_owned()
            && self.move_phones(&mut state, &mut notices)
        {
            // The old addresses are not free yet.
            tokio::spawn(async move {
                sleep(CLOSE_GRACE).await;
                drop(guard);
            });
        }
        for index in 0..state.slots.len() {
            let slot = &mut state.slots[index];
            let frame = self.buffers[index].latest().map(|frame| frame.t);
            let new = frame.filter(|_| frame != slot.last_frame);
            slot.last_frame = frame;
            slot.signal = derive_signal(&slot.signal, new.as_slice(), now, &self.config.timings);
            if let Some(phone) = state.phone_in(index) {
                self.check_phone(phone, index, &mut notices);
            }
        }

        let tiles = self.tiles_of(&state);
        let mut slots = self.slots_of(&mut state);
        for slot in &mut slots {
            (slot.fps, slot.last_frame_at) = (0.0, None);
        }
        let mut phones = self.phones_of(&state);
        for phone in &mut phones {
            phone.last_seen_at = None;
        }
        let tiles_changed = state.told.0 != tiles;
        let gm_changed = state.told.1 != slots || state.told.2 != phones;
        state.told = (tiles, slots, phones);
        drop(state);

        for (code, params) in notices {
            (self.on_notice)(code, params);
        }
        if tiles_changed {
            (self.on_change)(ChangeKind::Tiles);
        }
        if gm_changed {
            (self.on_change)(ChangeKind::Gm);
        }
    }

    /// Reacts to what the relay of an assigned phone did.
    fn check_phone(&self, phone: &mut Phone, index: usize, notices: &mut Notices) {
        let Some(status) = phone.relay().map(PhoneRelay::status) else {
            return;
        };
        phone.last_seen = phone.last_seen.max(status.last_frame);
        let row = &phone.row;
        let Some(run) = &mut phone.run else { return };
        match status.link {
            Link::Busy if !run.told_busy => {
                run.told_busy = true;
                let slot = self.buffers[index].slot().to_string();
                notices.push(("gm.notice.cam_busy", vec![("slot", slot)]));
            }
            Link::Streaming => {
                run.told_busy = false;
                if !run.streamed {
                    run.streamed = true;
                    run.torch.ready(run.probe);
                    run.polling.spawn(poll(
                        self.me.clone(),
                        self.client.clone(),
                        row.id.clone(),
                        run.endpoint.subscribe(),
                        // mDNS already gave the name, made unique.
                        row.manual,
                        self.config.timings.battery_poll,
                    ));
                }
            }
            _ => {}
        }
    }

    /// Gives the phones their new address, except those in the middle of a stream. True when a
    /// relay moved.
    fn move_phones(&self, state: &mut State, notices: &mut Notices) -> bool {
        let State { phones, slots, .. } = state;
        let mut relay_moved = false;
        for phone in phones {
            let Some(endpoint) = phone.next.take() else {
                continue;
            };
            if let Some(relay) = phone.relay() {
                if !relay.retarget_unless_live(endpoint.0.clone(), endpoint.1) {
                    phone.next = Some(endpoint);
                    continue;
                }
                relay_moved = true;
            }
            (phone.row.host, phone.row.port) = endpoint.clone();
            self.storage.upsert_phone(&phone.row);
            if let Some(run) = &phone.run {
                run.endpoint.send_replace(endpoint.clone());
            }
            let holds = |slot: &Slot| slot.phone.as_ref() == Some(&phone.row.id);
            if let Some(index) = slots.iter().position(holds) {
                let slot = self.buffers[index].slot().to_string();
                let params = vec![("slot", slot), ("host", endpoint.0)];
                notices.push(("gm.notice.cam_moved", params));
            }
        }
        relay_moved
    }

    /// Starts what is missing for the phones in slots, and points every relay at its slot.
    fn run_phones(&self, state: &mut State, probe: bool) {
        if state.phase != Phase::Running {
            return;
        }
        let blink = state.blink();
        let enabled = state.enabled;
        for (index, buffer) in self.buffers.iter().enumerate() {
            let Some(phone) = state.phone_in(index) else {
                continue;
            };
            let endpoint = phone.endpoint();
            let run = phone.run.get_or_insert_with(|| {
                let sender = watch::Sender::new(endpoint.clone());
                Run {
                    torch: Torch::spawn(
                        phone.row.id.clone(),
                        sender.subscribe(),
                        self.client.clone(),
                        self.storage.clone(),
                        self.config.timings.torch_period,
                    ),
                    endpoint: sender,
                    relay: None,
                    probe,
                    streamed: false,
                    told_busy: false,
                    polling: JoinSet::new(),
                }
            });
            run.torch.blink(blink);
            if enabled {
                let relay = run.relay.get_or_insert_with(|| {
                    let (host, port) = endpoint;
                    PhoneRelay::spawn(phone.row.id.clone(), host, port, self.config.clone())
                });
                relay.bind(Some(buffer.clone()));
            }
        }
    }

    /// Forgets a phone that is in no slot.
    fn remove_phone(&self, state: &mut State, index: usize) -> Phone {
        let phone = state.phones.remove(index);
        self.storage.delete_phone(&phone.row.id);
        phone
    }

    /// Takes the phone out of the slot and returns its id. The phone itself runs on.
    fn empty_slot(&self, state: &mut State, index: usize) -> Option<String> {
        state.slots[index].phone.as_ref()?;
        self.reset_slot(state, index);
        let slot = &mut state.slots[index];
        let number = self.buffers[index].slot();
        self.storage.save_slot(number, None, &slot.room);
        slot.phone.take()
    }

    /// The slot starts over with a new generation: no picture, no tile until the signal is good.
    fn reset_slot(&self, state: &mut State, index: usize) {
        if let Some(relay) = state.phone_in(index).and_then(|phone| phone.relay()) {
            relay.bind(None);
        }
        self.buffers[index].bump_gen();
        let slot = &mut state.slots[index];
        slot.signal = SignalState::offline(Instant::now());
        slot.last_frame = None;
    }

    fn check_host(&self, host: &str) -> ActionResult<Ipv4Addr> {
        let bad = || err("err.bad_host");
        let ip: Ipv4Addr = host.parse().map_err(|_| bad())?;
        // Fake phones run on this machine.
        if self.config.relay_mode != RelayMode::Real && ip == Ipv4Addr::LOCALHOST {
            return Ok(ip);
        }
        let lan = self.config.lan_cidr;
        let gateway = first_host(lan);
        let refused = !in_lan(ip, lan)
            || ip.is_loopback()
            || ip.is_link_local()
            || ip == gateway
            || Some(ip) == own_address(gateway);
        if refused { Err(bad()) } else { Ok(ip) }
    }

    fn learn_name(&self, phone_id: &str, name: &str) {
        let mut state = self.state();
        let others = state.phones.iter().filter(|p| p.row.id != phone_id);
        let taken: Vec<String> = others.map(|p| p.row.name.clone()).collect();
        if let Some(phone) = state.phone(phone_id) {
            phone.row.name = unique_name(name, &taken);
            self.storage.upsert_phone(&phone.row);
        }
    }
}

impl Closing {
    fn add(&mut self, run: Option<Run>) {
        if let Some(run) = run {
            self.lights.push(run.torch.off());
            self.relays.extend(run.relay);
        }
    }

    /// In a task of its own, so it goes on and keeps the lock when the caller is dropped.
    async fn finish(self, lights: Duration, commands: impl Send + 'static) {
        if self.lights.is_empty() {
            return;
        }
        let closing = tokio::spawn(async move {
            let all = async {
                for light in self.lights {
                    let _ = light.await;
                }
            };
            let _ = timeout(lights, all).await;
            for relay in self.relays {
                relay.stop().await;
            }
            drop(commands);
        });
        let _ = closing.await;
    }
}

/// Asks the phone for its name once and for its battery again and again.
async fn poll(
    cams: Weak<CamManager>,
    client: Client,
    phone_id: String,
    endpoint: watch::Receiver<Endpoint>,
    ask_name: bool,
    every: Duration,
) {
    if ask_name {
        let (host, port) = endpoint.borrow().clone();
        let name = droidcam::phone_name(&client, &host, port).await;
        if let (Some(name), Some(cams)) = (name, cams.upgrade()) {
            cams.learn_name(&phone_id, &name);
        }
    }
    loop {
        let (host, port) = endpoint.borrow().clone();
        let battery = droidcam::battery(&client, &host, port).await;
        let Some(cams) = cams.upgrade() else { return };
        if let Some(phone) = cams.state().phone(&phone_id) {
            phone.battery = battery.map(|(level, charging)| Battery {
                level,
                charging,
                at: cams.wall.ms(),
            });
        }
        drop(cams);
        sleep(every).await;
    }
}

fn index(slot: u8) -> ActionResult<usize> {
    if (1..=4).contains(&slot) {
        Ok(usize::from(slot) - 1)
    } else {
        Err(err("err.bad_request"))
    }
}

/// Where home routers are.
pub(crate) fn first_host((base, bits): (Ipv4Addr, u8)) -> Ipv4Addr {
    let hosts = u32::MAX.checked_shr(u32::from(bits)).unwrap_or(0);
    Ipv4Addr::from((u32::from(base) & !hosts) | 1)
}

/// The address this machine uses to reach `target`. Connecting a UDP socket sends nothing.
pub(crate) fn own_address(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((target, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// Whatever a command waits for, the process must be able to end.
    #[tokio::test]
    async fn stop_does_not_wait_for_ever() {
        let cams = CamManager::new(
            Arc::new(Storage::open(Path::new(":memory:")).unwrap()),
            Arc::new(Config::for_test(Path::new("unused"))),
            Wall::new(),
            Box::new(|_| {}),
            Box::new(|_, _| {}),
        );
        cams.start().await;
        let _command = cams.commands.lock().await;
        let stopped = timeout(Duration::from_secs(5), cams.stop()).await;
        assert!(stopped.is_ok());
        // Later commands do not even wait for the lock.
        let late = timeout(Duration::from_secs(5), cams.set_enabled(false)).await;
        assert!(late.is_ok());
    }
}
