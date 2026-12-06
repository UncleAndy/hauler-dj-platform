//! Chorus: the deck is delayed by a few milliseconds and that delay wanders, so the copy detunes against the original.
//!
//! Two modulated taps a quarter of an LFO cycle apart, one per channel (Zölzer, *DAFX*, the modulation chapter): the
//! movement is what makes a chorus a chorus, and the offset is what makes it wide instead of mono. The read is
//! interpolated — a tap that jumps between samples is a click, not a chorus.

use crate::FxUnit;
use crate::delay::DelayLine;

/// The tap's resting length and how far the LFO moves it.
const BASE_SECONDS: f32 = 0.012;
const DEPTH_SECONDS: f32 = 0.005;
/// The LFO: slow enough to hear as movement, not as vibrato.
const RATE_HZ: f32 = 0.35;
/// Room for the longest tap plus the movement.
const BUFFER_SECONDS: f32 = 0.05;

/// A stereo chorus.
#[derive(Debug, Clone)]
pub struct Chorus {
    rate: f32,
    amount: f32,
    delay: DelayLine,
    phase: f32,
    wet: f32,
}

impl Default for Chorus {
    fn default() -> Self {
        Self::new()
    }
}

impl Chorus {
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

impl FxUnit for Chorus {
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
            let left_wobble = (self.phase * std::f32::consts::TAU).sin();
            // A quarter of a cycle apart, so the two sides move against each other and the image widens.
            let right_wobble = ((self.phase + 0.25).fract() * std::f32::consts::TAU).sin();
            let delayed_left = self
                .delay
                .read_back_fractional(base + depth * left_wobble, 0);
            let delayed_right = self
                .delay
                .read_back_fractional(base + depth * right_wobble, 1);
            self.delay.push(left, right);
            self.wet += wet_step;
            out[frame * 2] = left * (1.0 - self.wet) + delayed_left * self.wet;
            out[frame * 2 + 1] = right * (1.0 - self.wet) + delayed_right * self.wet;
        }
        self.wet = wet_target;
    }
}
