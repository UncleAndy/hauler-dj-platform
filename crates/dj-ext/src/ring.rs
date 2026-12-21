//! A single-producer, single-consumer ring of stereo frames.
//!
//! The producer is the audio callback and never waits: a full ring drops and counts a frame.
//! The OSC worker drains it off the audio thread. Both ends work through `&self` and atomics,
//! so the callback never takes a lock or owns the allocation.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// A lock-free ring of stereo frames.
#[derive(Debug)]
pub struct Ring {
    slots: Box<[AtomicU32]>,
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

    /// Push one stereo frame. False means the ring was full and the frame was dropped.
    pub fn push(&self, left: f32, right: f32) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let next = (head + 1) & self.capacity;
        if next == self.tail.load(Ordering::Acquire) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        self.slots[head * 2].store(left.to_bits(), Ordering::Relaxed);
        self.slots[head * 2 + 1].store(right.to_bits(), Ordering::Relaxed);
        self.head.store(next, Ordering::Release);
        true
    }

    /// Take one stereo frame, or `None` when the ring is empty.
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
