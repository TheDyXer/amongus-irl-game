//! The newest frame of one camera slot.

use std::sync::{Mutex, PoisonError};

use bytes::Bytes;
use tokio::sync::watch;
use tokio::time::Instant;

#[derive(Clone)]
pub struct Frame {
    pub jpeg: Bytes,
    pub seq: u32,
    pub r#gen: u16,
    /// When the frame arrived from the phone.
    pub t: Instant,
}

/// One per slot for the whole process. Readers only ever see the newest frame.
pub struct FrameBuffer {
    slot: u8,
    /// `seq` and `gen`. Held while sending, so frames and generations stay in order.
    counters: Mutex<(u32, u16)>,
    latest: watch::Sender<Option<Frame>>,
}

impl FrameBuffer {
    pub fn new(slot: u8) -> FrameBuffer {
        FrameBuffer {
            slot,
            counters: Mutex::default(),
            latest: watch::Sender::new(None),
        }
    }

    pub fn slot(&self) -> u8 {
        self.slot
    }

    pub fn r#gen(&self) -> u16 {
        self.counters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .1
    }

    /// Never blocks: an unread frame is overwritten.
    pub fn publish(&self, jpeg: Bytes) {
        let mut counters = self.counters.lock().unwrap_or_else(PoisonError::into_inner);
        counters.0 = counters.0.wrapping_add(1);
        let (seq, r#gen) = *counters;
        let t = Instant::now();
        self.latest.send_replace(Some(Frame {
            jpeg,
            seq,
            r#gen,
            t,
        }));
    }

    /// The slot now shows something else: forgets the last frame and wakes the subscribers.
    pub fn bump_gen(&self) {
        let mut counters = self.counters.lock().unwrap_or_else(PoisonError::into_inner);
        counters.1 = counters.1.wrapping_add(1);
        self.latest.send_replace(None);
    }

    pub fn latest(&self) -> Option<Frame> {
        self.latest.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Option<Frame>> {
        self.latest.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(n: u8) -> Bytes {
        Bytes::copy_from_slice(&[0xFF, 0xD8, n, 0xFF, 0xD9])
    }

    #[test]
    fn seq_never_resets() {
        let buffer = FrameBuffer::new(2);
        assert_eq!(buffer.slot(), 2);
        assert!(buffer.latest().is_none());

        buffer.publish(jpeg(1));
        let first = buffer.latest().unwrap();
        assert_eq!((first.seq, first.r#gen), (1, 0));
        assert_eq!(first.jpeg, jpeg(1));

        buffer.bump_gen();
        assert!(buffer.latest().is_none());
        assert_eq!(buffer.r#gen(), 1);

        buffer.publish(jpeg(2));
        let second = buffer.latest().unwrap();
        assert_eq!((second.seq, second.r#gen), (2, 1));
    }

    #[test]
    fn subscriber_sees_latest_only() {
        let buffer = FrameBuffer::new(1);
        let mut frames = buffer.subscribe();
        for n in 0..10 {
            buffer.publish(jpeg(n));
        }
        assert!(frames.has_changed().unwrap());
        assert_eq!(frames.borrow_and_update().as_ref().unwrap().seq, 10);
        assert!(!frames.has_changed().unwrap());

        // A cleared slot wakes the subscriber too.
        buffer.bump_gen();
        assert!(frames.has_changed().unwrap());
        assert!(frames.borrow_and_update().is_none());
    }
}
