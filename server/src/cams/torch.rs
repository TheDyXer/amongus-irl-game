//! The phone's flashlight, the "someone is watching" light. One task per assigned phone.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep, sleep_until};

use super::droidcam::{TorchOutcome, torch_toggle};
use crate::storage::Storage;
use crate::wire::{TorchCapability, TorchState};

/// How long the light stays on in a test.
const TEST_FLASH: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TorchView {
    pub capability: TorchCapability,
    pub state: TorchState,
}

enum Intent {
    Ready { probe: bool },
    Blink(bool),
    Test,
    Fix,
    ForceOff(oneshot::Sender<()>),
}

/// Handle of the task. When it is dropped, the task switches the light off and ends.
pub struct Torch {
    intents: mpsc::UnboundedSender<Intent>,
    view: watch::Receiver<TorchView>,
}

impl Torch {
    /// Leaves the phone alone until `ready`, except for `test`, `fix` and `off`.
    pub fn spawn(
        phone_id: String,
        endpoint: watch::Receiver<(String, u16)>,
        client: Client,
        storage: Arc<Storage>,
        period: Duration,
    ) -> Torch {
        let state = if storage.get_torch_on(&phone_id) {
            TorchState::On
        } else {
            TorchState::Off
        };
        let (intents, queue) = mpsc::unbounded_channel();
        let (view_tx, view) = watch::channel(TorchView {
            capability: TorchCapability::Unknown,
            state,
        });
        let actor = Actor {
            phone_id,
            endpoint,
            client,
            storage,
            period,
            view: view_tx,
        };
        tokio::spawn(actor.run(queue));
        Torch { intents, view }
    }

    /// The phone answers: a light left on goes off now, and `probe` finds out whether there is one.
    pub fn ready(&self, probe: bool) {
        self.send(Intent::Ready { probe });
    }

    pub fn blink(&self, on: bool) {
        self.send(Intent::Blink(on));
    }

    /// On and off once; ignored while blinking or when something else is asked for right after it.
    pub fn test(&self) {
        self.send(Intent::Test);
    }

    /// One toggle, for a light that is in the wrong state; several quick calls count as one.
    pub fn fix(&self) {
        self.send(Intent::Fix);
    }

    /// Ends the blinking. The receiver wakes when the light is off or nothing more can be done.
    pub fn off(&self) -> oneshot::Receiver<()> {
        let (done, off) = oneshot::channel();
        self.send(Intent::ForceOff(done));
        off
    }

    pub fn view(&self) -> TorchView {
        *self.view.borrow()
    }

    fn send(&self, intent: Intent) {
        // Fails only when the task is gone, together with the runtime.
        let _ = self.intents.send(intent);
    }
}

struct Actor {
    phone_id: String,
    endpoint: watch::Receiver<(String, u16)>,
    client: Client,
    storage: Arc<Storage>,
    period: Duration,
    view: watch::Sender<TorchView>,
}

impl Actor {
    async fn run(self, mut intents: mpsc::UnboundedReceiver<Intent>) {
        let mut ready = false;
        let mut blink = false;
        let mut next = Instant::now();
        loop {
            let view = *self.view.borrow();
            let usable = matches!(
                view.capability,
                TorchCapability::Unknown | TorchCapability::Ready
            );
            let blinking = ready && blink && usable && view.state != TorchState::Unknown;
            // Toggles run outside of the `select!`, so one that is under way always finishes.
            let intent = tokio::select! {
                biased;
                intent = intents.recv() => intent,
                () = sleep_until(next), if blinking => {
                    next = Instant::now() + self.period;
                    self.toggle().await;
                    continue;
                }
            };
            match intent {
                None => {
                    self.switch_off().await;
                    return;
                }
                Some(Intent::Ready { probe }) => {
                    ready = true;
                    // Blinking finds out by itself.
                    if !blink && self.switch_off().await && probe {
                        self.flash().await;
                    }
                }
                Some(Intent::Blink(on)) => {
                    if on && !blink {
                        next = Instant::now();
                    }
                    blink = on;
                    if !blink && ready {
                        self.switch_off().await;
                    }
                }
                // Clicks that pile up on a slow phone must not hold back `ForceOff`.
                Some(Intent::Test | Intent::Fix) if !intents.is_empty() => {}
                Some(Intent::Test) => {
                    if !blinking {
                        self.switch_off().await;
                        self.flash().await;
                    }
                }
                Some(Intent::Fix) => {
                    // The light is the opposite of what we think, so the toggle makes us right.
                    let on = self.view.borrow().state == TorchState::On;
                    self.switch(on).await;
                }
                Some(Intent::ForceOff(done)) => {
                    blink = false;
                    self.switch_off().await;
                    let _ = done.send(());
                }
            }
        }
    }

    async fn flash(&self) {
        if self.switch(true).await {
            sleep(TEST_FLASH).await;
            self.switch(false).await;
        }
    }

    async fn toggle(&self) {
        let on = self.view.borrow().state == TorchState::On;
        self.switch(!on).await;
    }

    /// Does nothing when the light is off already or its state is unknown. False when it failed
    /// or nobody knows.
    async fn switch_off(&self) -> bool {
        let state = self.view.borrow().state;
        match state {
            TorchState::Off => true,
            TorchState::On => self.switch(false).await,
            TorchState::Unknown => false,
        }
    }

    /// Sends one toggle, after which the light is expected to be `on`.
    async fn switch(&self, on: bool) -> bool {
        let before = self.storage.get_torch_on(&self.phone_id);
        if on {
            // Noted first: a crash in between must not leave a light on that nobody knows of.
            self.store(true);
        }
        let (host, port) = self.endpoint.borrow().clone();
        let outcome = torch_toggle(&self.client, &host, port).await;
        let capability = match outcome {
            TorchOutcome::Ok => TorchCapability::Ready,
            TorchOutcome::ProRequired => TorchCapability::ProRequired,
            TorchOutcome::Unsupported => TorchCapability::Unsupported,
            TorchOutcome::Timeout => self.view.borrow().capability,
        };
        let state = match outcome {
            TorchOutcome::Ok if on => TorchState::On,
            TorchOutcome::Timeout => TorchState::Unknown,
            _ => TorchState::Off,
        };
        // Without an answer most likely nothing changed.
        self.store(match state {
            TorchState::Unknown => before,
            state => state == TorchState::On,
        });
        self.view.send_replace(TorchView { capability, state });
        outcome == TorchOutcome::Ok
    }

    fn store(&self, on: bool) {
        if self.storage.get_torch_on(&self.phone_id) != on {
            self.storage.set_torch_on(&self.phone_id, on);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    use super::*;

    const DEADLINE: Duration = Duration::from_secs(20);
    const PERIOD: Duration = Duration::from_millis(50);

    /// Never answers the first request, answers 200 to the others. Returns the port and the count.
    async fn phone() -> (u16, Arc<AtomicU32>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(AtomicU32::new(0));
        let count = requests.clone();
        tokio::spawn(async move {
            let mut open = Vec::new();
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 4096]).await;
                if count.fetch_add(1, Ordering::SeqCst) > 0 {
                    let answer =
                        b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
                    let _ = socket.write_all(answer).await;
                } else {
                    open.push(socket);
                }
            }
        });
        (port, requests)
    }

    async fn state(torch: &Torch, expected: TorchState) {
        let mut view = torch.view.clone();
        let found = timeout(DEADLINE, view.wait_for(|view| view.state == expected)).await;
        found
            .unwrap_or_else(|_| panic!("never {expected:?}"))
            .unwrap();
    }

    #[tokio::test]
    async fn unknown_after_timeout() {
        for repair in [Torch::test, Torch::fix] {
            let (port, requests) = phone().await;
            let storage = Arc::new(Storage::open(Path::new(":memory:")).unwrap());
            let (_endpoint, endpoint) = watch::channel(("127.0.0.1".into(), port));
            let client = Client::new();
            let torch = Torch::spawn("p".into(), endpoint, client, storage.clone(), PERIOD);
            torch.ready(false);
            torch.blink(true);
            state(&torch, TorchState::Unknown).await;
            assert_eq!(torch.view().capability, TorchCapability::Unknown);
            // The light was off before, and most likely it still is.
            assert!(!storage.get_torch_on("p"));

            // Left alone from here on, also when the blinking ends.
            sleep(PERIOD * 5).await;
            torch.blink(false);
            torch.off().await.unwrap();
            assert_eq!(requests.load(Ordering::SeqCst), 1);

            repair(&torch);
            state(&torch, TorchState::Off).await;
            assert_eq!(torch.view().capability, TorchCapability::Ready);
            torch.off().await.unwrap();
            assert!(!storage.get_torch_on("p"));
        }
    }

    /// Clicks on a phone that does not answer must not pile up before the end.
    #[tokio::test]
    async fn queued_clicks_do_not_delay_off() {
        let (port, requests) = phone().await;
        let storage = Arc::new(Storage::open(Path::new(":memory:")).unwrap());
        let (_endpoint, endpoint) = watch::channel(("127.0.0.1".into(), port));
        let torch = Torch::spawn("p".into(), endpoint, Client::new(), storage, PERIOD);
        torch.test();
        while requests.load(Ordering::SeqCst) == 0 {
            sleep(Duration::from_millis(5)).await;
        }
        for click in [Torch::test, Torch::fix, Torch::test] {
            click(&torch);
        }
        torch.off().await.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 1);
    }

    /// The light is noted before it goes on, so a crash cannot leave it on unnoticed.
    #[tokio::test]
    async fn stored_flag_follows_the_light() {
        let (port, requests) = phone().await;
        requests.store(1, Ordering::SeqCst); // answers from the start
        let storage = Arc::new(Storage::open(Path::new(":memory:")).unwrap());
        let (_endpoint, endpoint) = watch::channel(("127.0.0.1".into(), port));
        // So slow that the light stays on until `off`.
        let period = DEADLINE;
        let torch = Torch::spawn("p".into(), endpoint, Client::new(), storage.clone(), period);
        torch.blink(true);
        torch.ready(false);
        state(&torch, TorchState::On).await;
        assert!(storage.get_torch_on("p"));
        torch.off().await.unwrap();
        assert_eq!(torch.view().state, TorchState::Off);
        assert!(!storage.get_torch_on("p"));
        assert_eq!(requests.load(Ordering::SeqCst), 3);
    }
}
