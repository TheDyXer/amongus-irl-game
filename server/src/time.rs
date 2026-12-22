//! Wall-clock time for stored and wire timestamps; everything else uses `Instant`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::time::Instant;

/// The system clock and the monotonic clock, read together once at start.
#[derive(Debug, Clone)]
pub struct Wall {
    epoch: Duration,
    start: Instant,
}

impl Wall {
    #[allow(
        clippy::new_without_default,
        reason = "a default that reads the clock would mislead"
    )]
    pub fn new() -> Wall {
        Wall {
            epoch: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("the system clock is before 1970"),
            start: Instant::now(),
        }
    }

    /// Now, in epoch milliseconds.
    pub fn ms(&self) -> u64 {
        self.ms_at(Instant::now())
    }

    /// `t` in epoch milliseconds; `t` may lie before the start.
    pub fn ms_at(&self, t: Instant) -> u64 {
        let after = t.saturating_duration_since(self.start);
        let before = self.start.saturating_duration_since(t);
        (self.epoch + after).saturating_sub(before).as_millis() as u64
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn ms_at_is_monotonic() {
        let wall = Wall::new();
        let t = Instant::now();
        assert_eq!(
            wall.ms_at(t + Duration::from_millis(1500)) - wall.ms_at(t),
            1500
        );
    }

    #[test]
    fn ms_at_before_start() {
        let t = Instant::now();
        let later = t + Duration::from_millis(1500);
        let wall = Wall {
            epoch: Duration::from_secs(1_000),
            start: later,
        };
        assert_eq!(wall.ms_at(later), 1_000_000);
        assert_eq!(wall.ms_at(t), 998_500);
    }

    #[test]
    fn ms_is_the_system_clock() {
        let system = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        assert!(Wall::new().ms().abs_diff(system.as_millis() as u64) < 1_000);
    }
}
