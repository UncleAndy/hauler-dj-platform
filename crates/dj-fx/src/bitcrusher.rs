//! Bitcrusher: fewer bits of amplitude and a sample-and-hold on the time axis.
//!
//! Both halves are what Zölzer calls *sound degradation* (*DAFX*): quantising the amplitude to a coarse grid, and
//! holding each sample for several frames — the second is what folds the spectrum back and gives the sound its
//! metallic edge. There is no filter here on purpose: the aliasing is the effect.
//!
//! The knob drives both together, and its law is written here so the sound is predictable. The knob is signed: the
//! centre is the deck as it is — sixteen bits and a hold of one frame, the signal bit for bit — and each side of it
//! is its own effect. The positive travel falls to six bits and twelve held frames; the negative one stops at eight
//! bits and leaves the frames alone, a gritty signal rather than rubble. The two are one control because a crusher is
//! one idea — coarser steps in
//! level *and* in time.

use crate::FxUnit;
use crate::smooth::OnePole;

/// The quantiser at each end of the knob: sixteen bits is the signal, four is rubble.
const BITS_FROM: f32 = 16.0;
const BITS_TO: f32 = 6.0;
/// The floor on the other side of the centre: eight bits with the frames left alone — a gritty signal, not rubble.
const BITS_LOFI: f32 = 8.0;
/// How long each sample is held at the far end of the knob.
const HOLD_MAX: f32 = 12.0;

/// Amplitude quantiser with sample-and-hold.
#[derive(Debug, Clone)]
pub struct Bitcrusher {
    amount: f32,
    /// Smoothed, so a hand on the knob steps the sound instead of clicking.
    level: OnePole,
    hold: OnePole,
    counter: usize,
    held: [f32; 2],
}

impl Default for Bitcrusher {
    fn default() -> Self {
        Self::new()
    }
}

impl Bitcrusher {
    pub fn new() -> Self {
        Self {
            amount: 0.0,
            level: OnePole::new(),
            hold: OnePole::new(),
            counter: 0,
            held: [0.0; 2],
        }
    }

    pub fn set_amount(&mut self, amount: f32) {
        self.amount = if amount.is_finite() {
            amount.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }

    /// How much of the effect, 0 … 1: the distance from the centre, whichever way the knob is turned.
    fn travel(&self) -> f32 {
        self.amount.abs()
    }

    /// How long each sample is held: only the crush side touches the time axis, the lo-fi side leaves the frames alone.
    fn hold_for(&self) -> f32 {
        if self.amount < 0.0 {
            1.0
        } else {
            // The frames stay alone until the far end of the travel: holding early is what turned the crusher into a squeal.
            1.0 + (HOLD_MAX - 1.0) * self.travel() * self.travel()
        }
    }

    /// The quantum a signal in −1 … 1 is rounded to, from the bits in force.
    fn quantum(amount: f32) -> f32 {
        let travel = amount.abs().clamp(0.0, 1.0);
        let end = if amount < 0.0 { BITS_LOFI } else { BITS_TO };
        // The bits fall first and gently; t**0.75 keeps the middle of the travel musical instead of already coarse.
        let bits = BITS_FROM + (end - BITS_FROM) * travel.powf(0.75);
        // Two units across the full scale, `bits` steps in each: the step is 2 / 2^bits.
        2.0f32.powf(1.0 - bits)
    }
}

impl FxUnit for Bitcrusher {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        let rate = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        };
        self.level.set_time(rate, 0.010);
        self.level.reset(self.travel());
        self.hold.set_time(rate, 0.010);
        self.hold.reset(self.hold_for());
        self.counter = 0;
        self.held = [0.0; 2];
    }

    fn reset(&mut self) {
        self.counter = 0;
        self.held = [0.0; 2];
        self.level.reset(self.travel());
        self.hold.reset(self.hold_for());
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        self.level.advance(self.travel(), frames);
        self.hold.advance(self.hold_for(), frames);
        // A knob at zero is the effect switched out by the hand, not "the effect at its finest": sixteen bits still
        // round a signal that was never quantised, and the deck must come back untouched (owner's report, 21.11).
        if self.level.value() <= 0.0005 {
            out[..samples].copy_from_slice(&input[..samples]);
            self.counter = 0;
            return;
        }
        let quantum = Self::quantum(self.level.value());
        let hold = (self.hold.value().round() as usize).max(1);

        for frame in 0..samples / 2 {
            if self.counter == 0 {
                for channel in 0..2 {
                    let sample = input[frame * 2 + channel];
                    // Round to the grid, then keep the value inside full scale: a crusher must not clip, the mixer's
                    // limiter is the only thing allowed to touch the master.
                    self.held[channel] = (sample / quantum)
                        .round()
                        .clamp(-1.0 / quantum, 1.0 / quantum)
                        * quantum;
                }
            }
            out[frame * 2] = self.held[0];
            out[frame * 2 + 1] = self.held[1];
            self.counter += 1;
            if self.counter >= hold {
                self.counter = 0;
            }
        }
    }
}
