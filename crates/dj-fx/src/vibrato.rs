//! Vibrato: the pitch moves, and the movement is a delay that keeps changing its length.
//!
//! A short delay read by a modulating head (J. O. Smith, *Physical Audio Signal Processing*): shortening the delay
//! raises the pitch, lengthening it lowers it, and the LFO is what makes the head move. Unlike the chorus there is no dry
//! signal mixed in at full depth — a vibrato is the signal itself, detuned.

use crate::FxUnit;
use crate::delay::DelayLine;

/// The tap's resting length and how far the LFO moves it.
const BASE_SECONDS: f32 = 0.004;
const DEPTH_SECONDS: f32 = 0.0025;
const RATE_HZ: f32 = 5.2;
const BUFFER_SECONDS: f32 = 0.02;

/// A pitch vibrato.
#[derive(Debug, Clone)]
pub struct Vibrato {
    rate: f32,
    amount: f32,
    delay: DelayLine,
    phase: f32,
    wet: f32,
}

impl Default for Vibrato {
    fn default() -> Self {
        Self::new()
    }
}

impl Vibrato {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            delay: DelayLine::with_capacity(1),
            phase: 0.0,
            wet: 0.0,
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

impl FxUnit for Vibrato {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.delay.prepare(sample_rate, BUFFER_SECONDS);
        self.reset();
    }

    fn reset(&mut self) {
        self.delay.clear();
        self.phase = 0.0;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let base = BASE_SECONDS * self.rate;
        let depth = DEPTH_SECONDS * self.rate;
        let phase_step = RATE_HZ / self.rate;

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            self.phase = (self.phase + phase_step).fract();
            let wobble = (self.phase * std::f32::consts::TAU).sin();
            let tap = (base + depth * wobble).max(1.0);
            let delayed_left = self.delay.read_back_fractional(tap, 0);
            let delayed_right = self.delay.read_back_fractional(tap, 1);
            self.delay.push(left, right);
            self.wet += wet_step;
            out[frame * 2] = left * (1.0 - self.wet) + delayed_left * self.wet;
            out[frame * 2 + 1] = right * (1.0 - self.wet) + delayed_right * self.wet;
        }
        self.wet = wet_target;
    }
}
