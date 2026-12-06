//! Sub-octave: a square wave locked to half the deck's frequency, which is how an octaver has always been built.
//!
//! The zero crossings of the input drive a flip-flop that changes state on every *second* crossing (the frequency-divider
//! octaver: a comparator and a divider, as in the classic pedal circuits and as Zölzer describes under non-linear pitch
//! effects). The square is low-passed before it is mixed, because a raw square at half the frequency is a buzz rather
//! than a sub. The sub is mono on purpose: a sub-octave that is panned is a mixing mistake, and both channels carry the
//! same bass.
//!
//! The knob is the mix: the centre is the deck untouched, the ends are all sub.

use crate::FxUnit;

/// The low-pass on the square: high enough to keep the fundamental of a bass line, low enough to take the buzz off.
const SMOOTH_HZ: f32 = 900.0;
/// The sub sits this far below the dry signal: a sub is felt, and one as loud as the deck is a mistake.
const SUB_LEVEL: f32 = 0.7;
/// How fast the sub lets go of the deck: a divider left alone keeps a latched square, and a latched square is a step of
/// direct current in the middle of a silence (measured: 0.7 out of silence).
const ATTACK_SECONDS: f32 = 0.002;
const RELEASE_SECONDS: f32 = 0.030;

/// A zero-crossing sub-octave.
#[derive(Debug, Clone)]
pub struct Octaver {
    rate: f32,
    amount: f32,
    positive: bool,
    crossings: u32,
    square: f32,
    smooth: f32,
    coefficient: f32,
    /// The level the square is allowed to speak at: no deck, no sub.
    envelope: f32,
    attack: f32,
    release: f32,
}

impl Default for Octaver {
    fn default() -> Self {
        Self::new()
    }
}

impl Octaver {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            positive: false,
            crossings: 0,
            square: 1.0,
            smooth: 0.0,
            coefficient: 1.0,
            envelope: 0.0,
            attack: 1.0,
            release: 1.0,
        }
    }

    pub fn set_amount(&mut self, amount: f32) {
        if amount.is_finite() {
            self.amount = amount.clamp(-1.0, 1.0);
        }
    }

    fn travel(&self) -> f32 {
        self.amount.abs()
    }
}

impl FxUnit for Octaver {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.coefficient = 1.0 - (-std::f32::consts::TAU * SMOOTH_HZ / self.rate).exp();
        self.attack = 1.0 - (-1.0 / (ATTACK_SECONDS * self.rate)).exp();
        self.release = 1.0 - (-1.0 / (RELEASE_SECONDS * self.rate)).exp();
        self.reset();
    }

    fn reset(&mut self) {
        self.positive = false;
        self.crossings = 0;
        self.square = 1.0;
        self.smooth = 0.0;
        self.envelope = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let mix = self.travel();

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let mono = 0.5 * (left + right);

            // A crossing of zero, counted; the divider flips on every second one, so the square's period is twice the
            // deck's and its frequency half.
            let now_positive = mono >= 0.0;
            if now_positive != self.positive && mono != 0.0 {
                self.positive = now_positive;
                self.crossings += 1;
                if self.crossings % 2 == 0 {
                    self.square = -self.square;
                }
            }

            self.smooth = dj_dsp::flush_denormal(self.smooth + (self.square - self.smooth) * self.coefficient);
            let level = mono.abs();
            let coefficient = if level > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope = dj_dsp::flush_denormal(self.envelope + (level - self.envelope) * coefficient);
            let sub = self.smooth * SUB_LEVEL * (self.envelope * 4.0).min(1.0);

            out[frame * 2] = left * (1.0 - mix) + sub * mix;
            out[frame * 2 + 1] = right * (1.0 - mix) + sub * mix;
        }
    }
}
