//! The camera frames of one page (docs/CONTRACT.md §5): when which slot is sent, `/ws/cams`, and the
//! debug stream.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket};
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use futures_util::stream::{self, SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until, timeout};

use super::{
    Conn, ConnInfo, Hello, Hub, Line, MALFORMED, MESSAGES_PER_SECOND, NOT_ALLOWED,
    NOT_AUTHENTICATED, OVER_LIMIT, Rate, Role,
};
use crate::Ctx;
use crate::cams::buffer::Frame;
use crate::storage::DeviceRow;
use crate::wire::{CamSub, CamsHeartbeat, HbTag, ViewName, pack_frame};

/// A frame this old is not sent any more.
const STALE: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------- the pacer

pub struct FrameMeta {
    pub r#gen: u16,
    pub seq: u32,
    /// When it arrived from the phone.
    pub t: Instant,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// The slot, 1 to 4.
    Send(u8),
    /// There is a new frame, but it is too early for it.
    SleepUntil(Instant),
    /// Nothing to send before there is a new frame.
    Idle,
}

struct Lane {
    subscribed: bool,
    next_due: Instant,
    /// `gen` and `seq` of the last frame sent.
    sent: Option<(u16, u32)>,
}

/// Decides which slot is sent next. Every slot has its own rate.
pub struct Pacer {
    lanes: [Lane; 4],
    /// What the page asked for.
    fps: u32,
    /// Between two frames of a slot, as of the last `next`.
    interval: Duration,
    /// The slot that was sent last.
    last: u8,
}

impl Pacer {
    pub fn new(now: Instant) -> Pacer {
        Pacer {
            lanes: [(); 4].map(|()| Lane {
                subscribed: false,
                next_due: now,
                sent: None,
            }),
            fps: 0,
            interval: Duration::ZERO,
            last: 4,
        }
    }

    /// The newest frame of each of these slots is due at once.
    pub fn set_sub(&mut self, slots: &[u8], fps: u32, now: Instant) {
        self.fps = fps;
        for (slot, lane) in (1..).zip(&mut self.lanes) {
            lane.subscribed = slots.contains(&slot);
            lane.next_due = now;
        }
    }

    /// `effective_fps` is what each slot may get at this moment; it is never more than the page
    /// asked for.
    pub fn next(
        &mut self,
        now: Instant,
        effective_fps: f32,
        latest: &[Option<FrameMeta>; 4],
    ) -> Decision {
        let fps = f64::from(effective_fps).min(self.fps.into());
        if fps <= 0.0 {
            return Decision::Idle;
        }
        self.interval = Duration::from_secs_f64(1.0 / fps);
        let mut earliest: Option<Instant> = None;
        // In turn, beginning after the last one.
        for step in 0..4 {
            let slot = (self.last + step) % 4 + 1;
            let index = usize::from(slot) - 1;
            let lane = &self.lanes[index];
            let Some(frame) = latest[index].as_ref().filter(|_| lane.subscribed) else {
                continue;
            };
            let sent = lane.sent == Some((frame.r#gen, frame.seq));
            if sent || now.duration_since(frame.t) >= STALE {
                continue;
            }
            if lane.next_due <= now {
                return Decision::Send(slot);
            }
            earliest = Some(earliest.map_or(lane.next_due, |at| at.min(lane.next_due)));
        }
        earliest.map_or(Decision::Idle, Decision::SleepUntil)
    }

    /// After `next` said `Send`.
    pub fn sent(&mut self, slot: u8, meta: &FrameMeta, now: Instant) {
        self.last = slot;
        let lane = &mut self.lanes[usize::from(slot) - 1];
        lane.sent = Some((meta.r#gen, meta.seq));
        lane.next_due += self.interval;
        // More than one interval behind: start over instead of catching up.
        if lane.next_due < now {
            lane.next_due = now + self.interval;
        }
    }
}

// ---------------------------------------------------------------- `/ws/cams`

/// The close code for a socket that has no right to the cameras.
pub(super) fn refusal(info: &ConnInfo, device: Option<&DeviceRow>) -> Option<u16> {
    match (info.role, device.map(|device| device.view)) {
        (Role::Gm, _) | (Role::Device, Some(ViewName::Security | ViewName::Spectator)) => None,
        (Role::Anon, _) => Some(NOT_AUTHENTICATED),
        _ => Some(NOT_ALLOWED),
    }
}

impl Hub {
    /// Runs one `/ws/cams` connection.
    pub async fn serve_cams(self: Arc<Self>, ctx: Ctx, ws: WebSocket, hello: Hello) {
        let (mut sink, mut stream) = ws.split();
        let line = self.register(&ctx, hello, true);
        let (wanted, subs) = watch::channel(None);
        // Side by side, so that a blocked send holds up neither the end nor a new `sub`.
        let code = tokio::select! {
            biased;
            code = line.ended() => code,
            code = read(&mut stream, wanted) => code,
            () = self.send_frames(&line, &mut sink, subs) => None,
        };
        if let Some(code) = code {
            self.close(&line, sink, stream, code).await;
        }
    }

    /// Sends until the connection breaks or the client does not take anything for too long.
    async fn send_frames(
        &self,
        line: &Line,
        sink: &mut SplitSink<WebSocket, Message>,
        mut subs: watch::Receiver<Option<CamSub>>,
    ) {
        let timings = &self.config.timings;
        let mut frames = [1, 2, 3, 4].map(|slot| line.app.cams.buffer(slot).subscribe());
        let mut pacer = Pacer::new(Instant::now());
        let mut next_hb = Instant::now() + timings.cams_hb;
        loop {
            let now = Instant::now();
            if subs.has_changed().unwrap_or(false)
                && let Some(sub) = &*subs.borrow_and_update()
            {
                pacer.set_sub(&sub.slots, sub.fps, now);
            }
            // Only the newest ones, looked up for every send: nothing ever waits in a queue.
            let latest = frames.each_ref().map(|frame| frame.borrow().clone());
            let metas = latest.each_ref().map(|frame| frame.as_ref().map(meta));
            let message = if next_hb <= now {
                next_hb = now + timings.cams_hb;
                let (t, now) = (HbTag::Hb, self.wall.ms());
                let text = serde_json::to_string(&CamsHeartbeat { t, now });
                Message::text(text.expect("a heartbeat is always valid JSON"))
            } else {
                match pacer.next(now, self.frame_rate(line), &metas) {
                    Decision::Send(slot) => {
                        let frame = latest[usize::from(slot) - 1].as_ref();
                        let frame = frame.expect("the pacer picks a slot that has a frame");
                        pacer.sent(slot, &meta(frame), now);
                        let age = now.duration_since(frame.t).as_millis();
                        let age = u32::try_from(age).unwrap_or(u32::MAX);
                        pack_frame(slot, frame.r#gen, frame.seq, age, &frame.jpeg).into()
                    }
                    Decision::SleepUntil(due) => {
                        news(due.min(next_hb), &mut frames, &mut subs).await;
                        continue;
                    }
                    Decision::Idle => {
                        news(next_hb, &mut frames, &mut subs).await;
                        continue;
                    }
                }
            };
            let sent = timeout(timings.blocked_send, sink.send(message));
            if !matches!(sent.await, Ok(Ok(()))) {
                return;
            }
        }
    }

    /// How many frames a second each slot of this socket may get at this moment.
    fn frame_rate(&self, line: &Line) -> f32 {
        let state = self.state();
        let conn = state.conns.iter().find(|conn| conn.info.id == line.id);
        let Some(conn) = conn.filter(|conn| conn.is_live() && state.cams_enabled) else {
            return 0.0;
        };
        if conn.info.role == Role::Gm {
            return f32::INFINITY;
        }
        // The monitors show something else. The GM still sees the cameras.
        if line.app.game.blocks_watching() {
            return 0.0;
        }
        let Some(device) = &conn.device else {
            return 0.0;
        };
        // The station says so on its `/ws`.
        let uses =
            |page: &Conn| page.using.is_some() && page.info.device_id.as_ref() == Some(&device.id);
        if device.view == ViewName::Security && !state.conns.iter().any(uses) {
            return 0.0;
        }
        device.max_fps.into()
    }
}

fn meta(frame: &Frame) -> FrameMeta {
    FrameMeta {
        r#gen: frame.r#gen,
        seq: frame.seq,
        t: frame.t,
    }
}

/// Waits for a new frame in any slot or a new `sub`, at most until `until`. A right that comes back
/// is no news of its own: the next frame is soon enough.
async fn news(
    until: Instant,
    frames: &mut [watch::Receiver<Option<Frame>>; 4],
    subs: &mut watch::Receiver<Option<CamSub>>,
) {
    let [one, two, three, four] = frames;
    tokio::select! {
        () = sleep_until(until) => {}
        // Still unread for the caller.
        _ = subs.changed() => subs.mark_changed(),
        _ = one.changed() => {}
        _ = two.changed() => {}
        _ = three.changed() => {}
        _ = four.changed() => {}
    }
}

/// Reads until the client goes (`None`) or has to be closed.
async fn read(
    stream: &mut SplitStream<WebSocket>,
    wanted: watch::Sender<Option<CamSub>>,
) -> Option<u16> {
    let mut rate = Rate::default();
    loop {
        let message = stream.next().await?.ok()?;
        if !rate.allows(MESSAGES_PER_SECOND, Instant::now()) {
            return Some(OVER_LIMIT);
        }
        let text = match message {
            Message::Text(text) => text,
            Message::Binary(_) => return Some(MALFORMED),
            // The library answers them.
            Message::Ping(_) | Message::Pong(_) | Message::Close(_) => continue,
        };
        // serde would take the fields as a list, too.
        let object = text.trim_start().starts_with('{');
        match serde_json::from_str::<CamSub>(&text) {
            Ok(sub) if object && sub.validate().is_ok() => wanted.send_replace(Some(sub)),
            _ => return Some(MALFORMED),
        };
    }
}

// ---------------------------------------------------------------- the debug stream

/// The frames of one slot as MJPEG, for as long as the GM session lasts and the hub is open.
pub(crate) fn debug_stream(ctx: &Ctx, slot: u8, gm_token: String) -> Response {
    let closed = ctx.hub.state().closed.subscribe();
    let mut frames = ctx.cams.buffer(slot).subscribe();
    // The picture that is there already.
    frames.mark_changed();
    let parts = stream::unfold(
        (frames, closed, ctx.auth.clone(), gm_token),
        |(mut frames, mut closed, auth, token)| async {
            loop {
                tokio::select! {
                    _ = closed.wait_for(Option::is_some) => return None,
                    changed = frames.changed() => changed.ok()?,
                }
                let Some(frame) = frames.borrow_and_update().clone() else {
                    continue;
                };
                auth.gm_session_for_token(Some(&token))?;
                let head = format!(
                    "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                    frame.jpeg.len()
                );
                let part = [head.as_bytes(), &frame.jpeg, b"\r\n"].concat();
                return Some((Ok::<_, Infallible>(part), (frames, closed, auth, token)));
            }
        },
    );
    let content_type = "multipart/x-mixed-replace; boundary=frame";
    ([(CONTENT_TYPE, content_type)], Body::from_stream(parts)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    mod pacer {
        use std::time::Duration;

        use super::*;

        const ALL: [u8; 4] = [1, 2, 3, 4];

        fn ms(n: u64) -> Duration {
            Duration::from_millis(n)
        }

        /// The same frame number in every slot, received at `t`.
        fn frames(seq: u32, t: Instant) -> [Option<FrameMeta>; 4] {
            [(); 4].map(|()| Some(FrameMeta { r#gen: 1, seq, t }))
        }

        /// Asks once, and sends what it says.
        fn step(
            pacer: &mut Pacer,
            now: Instant,
            fps: f32,
            latest: &[Option<FrameMeta>; 4],
        ) -> Decision {
            let decision = pacer.next(now, fps, latest);
            if let Decision::Send(slot) = decision {
                let meta = latest[usize::from(slot) - 1].as_ref().unwrap();
                pacer.sent(slot, meta, now);
            }
            decision
        }

        /// When one slot is sent within `time`, if it has a new frame every millisecond.
        fn sent_within(time: u64, fps: f32) -> Vec<u64> {
            let start = Instant::now();
            let mut pacer = Pacer::new(start);
            pacer.set_sub(&[1], 30, start);
            let send = |at: &u64| {
                let now = start + ms(*at);
                let latest = frames(u32::try_from(*at).unwrap(), now);
                step(&mut pacer, now, fps, &latest) == Decision::Send(1)
            };
            (0..time).filter(send).collect()
        }

        #[test]
        fn deadline_pacing() {
            let sent = sent_within(2000, 15.0);
            assert_eq!(sent.len(), 30, "{sent:?}");
            assert!(sent.windows(2).all(|w| w[1] - w[0] >= 66), "{sent:?}");
            // Never more than the page asked for.
            assert_eq!(sent_within(2000, 60.0).len(), 60);
        }

        #[test]
        fn sleeps_until_the_next_one_is_due() {
            let now = Instant::now();
            let mut pacer = Pacer::new(now);
            pacer.set_sub(&[1], 30, now);
            assert_eq!(
                step(&mut pacer, now, 10.0, &frames(1, now)),
                Decision::Send(1)
            );
            let due = now + ms(100);
            let next = frames(2, now);
            assert_eq!(
                step(&mut pacer, now, 10.0, &next),
                Decision::SleepUntil(due)
            );
            assert_eq!(step(&mut pacer, due, 10.0, &next), Decision::Send(1));
        }

        #[test]
        fn resync_when_behind() {
            let start = Instant::now();
            let mut pacer = Pacer::new(start);
            pacer.set_sub(&[1], 30, start);
            step(&mut pacer, start, 15.0, &frames(1, start));
            let mut sent = 0;
            for at in 1000..1060 {
                let now = start + ms(at);
                let latest = frames(u32::try_from(at).unwrap(), now);
                sent += u32::from(step(&mut pacer, now, 15.0, &latest) == Decision::Send(1));
            }
            assert_eq!(sent, 1);
        }

        #[test]
        fn round_robin() {
            let start = Instant::now();
            let mut pacer = Pacer::new(start);
            // Twice the same slot is once.
            pacer.set_sub(&[4, 2, 1, 3, 2], 30, start);
            // Each send takes as long as the wait between two frames, so every slot is always due.
            let mut sent = Vec::new();
            for turn in 0..40 {
                let now = start + ms(u64::from(turn) * 40);
                match step(&mut pacer, now, 30.0, &frames(turn, now)) {
                    Decision::Send(slot) => sent.push(slot),
                    other => panic!("{other:?}"),
                }
            }
            for round in sent.chunks(4) {
                let mut round = round.to_vec();
                round.sort_unstable();
                assert_eq!(round, ALL, "{sent:?}");
            }
        }

        #[test]
        fn never_twice() {
            let start = Instant::now();
            let mut pacer = Pacer::new(start);
            pacer.set_sub(&[1], 30, start);
            let mut latest = frames(7, start);
            assert_eq!(step(&mut pacer, start, 30.0, &latest), Decision::Send(1));
            let later = start + ms(500);
            assert_eq!(step(&mut pacer, later, 30.0, &latest), Decision::Idle);
            pacer.set_sub(&[1], 30, later);
            assert_eq!(step(&mut pacer, later, 30.0, &latest), Decision::Idle);
            // The same number in the next generation is another frame.
            latest[0].as_mut().unwrap().r#gen = 2;
            assert_eq!(step(&mut pacer, later, 30.0, &latest), Decision::Send(1));
        }

        #[test]
        fn never_stale() {
            let start = Instant::now();
            let latest = frames(1, start);
            let mut pacer = Pacer::new(start);
            pacer.set_sub(&ALL, 30, start);
            let stale = start + ms(2000);
            assert_eq!(pacer.next(stale, 30.0, &latest), Decision::Idle);
            let fresh = start + ms(1999);
            assert!(matches!(
                pacer.next(fresh, 30.0, &latest),
                Decision::Send(_)
            ));
        }

        #[test]
        fn immediate_on_sub() {
            let start = Instant::now();
            let mut pacer = Pacer::new(start);
            let latest = frames(1, start);
            assert_eq!(step(&mut pacer, start, 1.0, &latest), Decision::Idle);
            pacer.set_sub(&[2], 1, start);
            assert_eq!(step(&mut pacer, start, 1.0, &latest), Decision::Send(2));
            // The next one of slot 2 would be due in a second.
            let now = start + ms(100);
            let latest = frames(2, now);
            assert!(matches!(
                step(&mut pacer, now, 1.0, &latest),
                Decision::SleepUntil(_)
            ));
            pacer.set_sub(&[2, 3], 1, now);
            let both = [(); 2].map(|()| step(&mut pacer, now, 1.0, &latest));
            assert_eq!(both, [Decision::Send(3), Decision::Send(2)]);
        }

        #[test]
        fn nothing_to_send() {
            let now = Instant::now();
            let mut pacer = Pacer::new(now);
            pacer.set_sub(&ALL, 30, now);
            for fps in [0.0, -1.0] {
                assert_eq!(pacer.next(now, fps, &frames(1, now)), Decision::Idle);
            }
            let empty = [(); 4].map(|()| None);
            assert_eq!(pacer.next(now, 30.0, &empty), Decision::Idle);
            pacer.set_sub(&[], 30, now);
            assert_eq!(pacer.next(now, 30.0, &frames(1, now)), Decision::Idle);
        }
    }
}
