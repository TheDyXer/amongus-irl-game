//! Is a camera live? A pure function of when its frames arrived (docs/CONTRACT.md §6, "Status model").

use std::time::Duration;

use tokio::time::Instant;

use crate::config::Timings;
// Shown to the GM, so the wire type is the only definition.
pub use crate::wire::Signal;

#[derive(Debug, Clone)]
pub struct SignalState {
    pub signal: Signal,
    since: Instant,
    /// First and last frame of the current run: frames without a hole longer than half of `live`.
    run: Option<(Instant, Instant)>,
}

impl SignalState {
    /// Where every newly assigned phone starts.
    pub fn offline(now: Instant) -> SignalState {
        SignalState {
            signal: Signal::Offline,
            since: now,
            run: None,
        }
    }
}

/// `last_frames` are the frames since the call that gave `prev`, oldest first.
pub fn derive_signal(
    prev: &SignalState,
    last_frames: &[Instant],
    now: Instant,
    t: &Timings,
) -> SignalState {
    let half = t.live / 2;
    let mut run = prev.run;
    for &frame in last_frames {
        run = match run {
            Some((first, last)) if frame.saturating_duration_since(last) <= half => {
                Some((first, frame))
            }
            _ => Some((frame, frame)),
        };
    }
    let by_age = match run.map(|(_, last)| now.saturating_duration_since(last)) {
        Some(age) if age < t.live => Signal::Live,
        Some(age) if age <= t.live + t.lost_grace => Signal::Lost,
        _ => Signal::Offline,
    };
    let steady = run.map_or(Duration::ZERO, |(first, last)| last - first);
    let signal = match (prev.signal, by_age) {
        (Signal::Lost, Signal::Live) => {
            // Two frames close together, and lost for long enough.
            if !steady.is_zero() && now.saturating_duration_since(prev.since) >= half {
                Signal::Live
            } else {
                Signal::Lost
            }
        }
        (Signal::Offline, Signal::Live) if steady >= t.live => Signal::Live,
        (Signal::Offline, _) => Signal::Offline,
        (_, by_age) => by_age,
    };
    let since = if signal == prev.signal {
        prev.since
    } else {
        now
    };
    SignalState { signal, since, run }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Feeds frames at `frames` (ms after `start`) with a check at each one, then checks at `at`.
    fn after(state: &SignalState, start: Instant, frames: &[u64], at: u64) -> SignalState {
        let t = Timings::default();
        let mut state = state.clone();
        for frame in frames {
            let now = start + ms(*frame);
            state = derive_signal(&state, &[now], now, &t);
        }
        derive_signal(&state, &[], start + ms(at), &t)
    }

    /// Live, with the last frame at 3000 ms.
    fn live(start: Instant) -> SignalState {
        let frames: Vec<u64> = (0..=12).map(|n| n * 250).collect();
        let state = after(&SignalState::offline(start), start, &frames, 3000);
        assert_eq!(state.signal, Signal::Live);
        state
    }

    #[test]
    fn table() {
        let start = Instant::now();
        let state = live(start);
        for (age, expected) in [
            (0, Signal::Live),
            (1999, Signal::Live),
            (2000, Signal::Lost),
            (12_000, Signal::Lost),
            (12_001, Signal::Offline),
        ] {
            let state = after(&state, start, &[], 3000 + age);
            assert_eq!(state.signal, expected, "age {age} ms");
        }
    }

    #[test]
    fn hysteresis() {
        let start = Instant::now();
        let lost = after(&live(start), start, &[], 5000);
        assert_eq!(lost.signal, Signal::Lost);

        // One frame is not enough, and neither are two that are far apart.
        let state = after(&lost, start, &[6500], 6500);
        assert_eq!(state.signal, Signal::Lost);
        let state = after(&state, start, &[7501], 7501);
        assert_eq!(state.signal, Signal::Lost);
        let state = after(&state, start, &[8000], 8000);
        assert_eq!(state.signal, Signal::Live);

        // Lost for at least 1 s, however good the frames are.
        let state = after(&lost, start, &[5100, 5200, 5900], 5999);
        assert_eq!(state.signal, Signal::Lost);
        assert_eq!(after(&state, start, &[], 6000).signal, Signal::Live);

        // Offline until 2 s of steady frames; a hole starts them over.
        let offline = after(&lost, start, &[], 20_000);
        assert_eq!(offline.signal, Signal::Offline);
        let steady = [20_000, 20_500, 21_000, 21_500, 21_999];
        let state = after(&offline, start, &steady, 21_999);
        assert_eq!(state.signal, Signal::Offline);
        assert_eq!(after(&state, start, &[22_000], 22_000).signal, Signal::Live);
        let hole = [20_000, 20_500, 21_600, 22_500];
        let state = after(&offline, start, &hole, 22_500);
        assert_eq!(state.signal, Signal::Offline);
        // Frames that stop before the end never show as lost.
        assert_eq!(after(&state, start, &[], 25_000).signal, Signal::Offline);
    }

    /// Several frames between two checks count one by one.
    #[test]
    fn frames_in_one_batch() {
        let start = Instant::now();
        let frames: Vec<Instant> = (0..=8).map(|n| start + ms(n * 250)).collect();
        let offline = SignalState::offline(start);
        let state = derive_signal(&offline, &frames, start + ms(2000), &Timings::default());
        assert_eq!(state.signal, Signal::Live);
    }
}
