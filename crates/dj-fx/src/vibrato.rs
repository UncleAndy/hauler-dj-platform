//! The vibrato unit: Airwindows `Vibrato`.
//!
//! Its five knobs, read from the source: `A` is the speed (`speed = pow(0.1+A, 6)` radians per sample), `B` the depth
//! (`depth = (pow(B,3)/sqrt(speed))*4` in samples), `C` and `D` a second, slower sweep and its depth, and `E` the mix
//! (`wet = 2E-1`, so half is dry and one is fully wet).
//!
//! The platform keeps the movement it always had — five and a fifth hertz, two and a half milliseconds deep — and works
//! out `A` and `B` from those numbers backwards. The knob is the mix, and a little of the second sweep is left in so the
//! movement does not sound like a machine.
//!
//! Measured on the library before wiring: the signal stays a copy of itself and the pitch wanders (182 cents at knob
//! 0.25), which is what a vibrato is.

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

/// The movement this unit has always had.
const RATE_HZ: f32 = 5.2;
const DEPTH_SECONDS: f32 = 0.0025;
/// The second sweep: slow and shallow, so the pitch drifts a little rather than marching.
const SECOND_RATE: f32 = 0.10;
const SECOND_DEPTH: f32 = 0.05;

/// The `A` that gives `hertz` at this rate.
fn speed_knob(hertz: f32, sample_rate: f32) -> f32 {
    let speed = std::f32::consts::TAU * hertz / sample_rate;
    (speed.powf(1.0 / 6.0) - 0.1).clamp(0.0, 1.0)
}

/// The `B` that gives a swing of `seconds` at this rate, from `depth = (pow(B,3)/sqrt(speed))*4` samples.
fn depth_knob(seconds: f32, sample_rate: f32) -> f32 {
    let speed = std::f32::consts::TAU * RATE_HZ / sample_rate;
    let samples = seconds * sample_rate;
    ((samples * speed.sqrt() / 4.0).max(0.0))
        .powf(1.0 / 3.0)
        .clamp(0.0, 1.0)
}

/// A vibrato.
pub struct Vibrato {
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    left: Vec<f32>,
    right: Vec<f32>,
    seen_signal: bool,
}

impl std::fmt::Debug for Vibrato {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Vibrato")
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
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
            effect: AirwindowsEffect::vibrato(48_000.0),
            left: Vec::new(),
            right: Vec::new(),
            seen_signal: false,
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

    fn apply(&mut self) {
        let travel = self.travel();
        self.effect.set_parameter(0, speed_knob(RATE_HZ, self.rate));
        self.effect
            .set_parameter(1, depth_knob(DEPTH_SECONDS, self.rate));
        self.effect.set_parameter(2, SECOND_RATE);
        self.effect.set_parameter(3, SECOND_DEPTH);
        // Half is dry, one is fully wet: the knob travels between them.
        self.effect.set_parameter(4, 0.5 + 0.5 * travel);
    }
}

impl FxUnit for Vibrato {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::vibrato(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::vibrato(self.rate as f64);
        self.apply();
        self.seen_signal = false;
        for sample in &mut self.left {
            *sample = 0.0;
        }
        for sample in &mut self.right {
            *sample = 0.0;
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 || frames == 0 {
            return;
        }
        let frames = samples / 2;
        if self.left.len() < frames {
            self.left.resize(frames, 0.0);
            self.right.resize(frames, 0.0);
        }
        self.apply();
        for frame in 0..frames {
            self.left[frame] = input[frame * 2];
            self.right[frame] = input[frame * 2 + 1];
            if input[frame * 2].abs() > 1.0e-6 || input[frame * 2 + 1].abs() > 1.0e-6 {
                self.seen_signal = true;
            }
        }
        self.effect.process(&mut self.left, &mut self.right, frames);
        for frame in 0..frames {
            let left = if self.seen_signal {
                dj_dsp::flush_denormal(self.left[frame])
            } else {
                0.0
            };
            let right = if self.seen_signal {
                dj_dsp::flush_denormal(self.right[frame])
            } else {
                0.0
            };
            out[frame * 2] = left;
            out[frame * 2 + 1] = right;
        }
    }
}
