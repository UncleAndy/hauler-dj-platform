//! A single-producer, single-consumer ring of stereo frames.
//!
//! The producer is the audio callback and is never allowed to wait: a push that does not fit is
//! counted and dropped, because a gap in a recording is a smaller fault than a gap in the sound.
//! Both ends work through `&self` and atomics, so the callback and the writer can hold the same ring
//! without a lock and without the callback ever owning it.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// A lock-free ring of stereo frames.
#[derive(Debug)]
pub struct Ring {
    slots: Box<[AtomicU32]>,
    /// Frames the ring can hold; one slot stays empty so that full and empty cannot look the same.
    capacity: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
    dropped: AtomicU64,
}

impl Ring {
    /// A ring for `frames` stereo frames, rounded up to a power of two.
    #[must_use]
    pub fn new(frames: usize) -> Arc<Self> {
        let wanted = frames.max(64).next_power_of_two();
        let slots: Vec<AtomicU32> = (0..wanted * 2).map(|_| AtomicU32::new(0)).collect();
        Arc::new(Self {
            slots: slots.into_boxed_slice(),
            capacity: wanted - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
        })
    }

    /// Frames the ring can hold.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Frames waiting to be read.
    #[must_use]
    pub fn fill(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail) & self.capacity
    }

    /// Frames the producer had to drop.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Push one frame. False means the ring was full and the frame was dropped and counted.
    pub fn push(&self, left: f32, right: f32) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let next = (head + 1) & (self.capacity);
        if next == self.tail.load(Ordering::Acquire) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        self.slots[head * 2].store(left.to_bits(), Ordering::Relaxed);
        self.slots[head * 2 + 1].store(right.to_bits(), Ordering::Relaxed);
        self.head.store(next, Ordering::Release);
        true
    }

    /// Take one frame, or nothing when the ring is empty.
    pub fn pop(&self) -> Option<(f32, f32)> {
        let tail = self.tail.load(Ordering::Relaxed);
        if tail == self.head.load(Ordering::Acquire) {
            return None;
        }
        let left = f32::from_bits(self.slots[tail * 2].load(Ordering::Relaxed));
        let right = f32::from_bits(self.slots[tail * 2 + 1].load(Ordering::Relaxed));
        self.tail
            .store((tail + 1) & self.capacity, Ordering::Release);
        Some((left, right))
    }
}

#[cfg(test)]
mod tests {
    use super::Ring;

    #[test]
    fn what_goes_in_comes_out_in_order() {
        let ring = Ring::new(64);
        for frame in 0..16 {
            assert!(ring.push(frame as f32, -(frame as f32)));
        }
        for frame in 0..16 {
            let (left, right) = ring.pop().expect("a pushed frame");
            assert_eq!(left, frame as f32);
            assert_eq!(right, -(frame as f32));
        }
        assert!(ring.pop().is_none());
    }

    #[test]
    fn a_full_ring_drops_and_says_so() {
        let ring = Ring::new(64);
        let capacity = ring.capacity();
        for _ in 0..capacity {
            assert!(ring.push(0.5, 0.5));
        }
        assert!(!ring.push(0.5, 0.5));
        assert_eq!(ring.dropped(), 1);
        assert_eq!(ring.fill(), capacity);
    }

    #[test]
    fn the_ring_wraps_without_losing_the_order() {
        let ring = Ring::new(64);
        let capacity = ring.capacity();
        for _ in 0..capacity {
            ring.push(1.0, 1.0);
        }
        for _ in 0..capacity {
            ring.pop();
        }
        for frame in 0..8 {
            assert!(ring.push(9.0 + frame as f32, 0.0));
        }
        for frame in 0..8 {
            let (left, _) = ring.pop().expect("a wrapped frame");
            assert_eq!(left, 9.0 + frame as f32);
        }
    }
}
