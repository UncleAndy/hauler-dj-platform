//! The drive unit: Airwindows `Drive`.
//!
//! Its knobs, read from the source: `A` is the drive (`driveone = (A*2)^2`), `B` a low-pass on the way in, `C` the output
//! trim, `D` the mix. The platform's one knob is the drive, and the mix is opened fully — a drive that leaks the clean
//! signal is a blend, not a drive.
//!
//! Measured, `PurestDrive` turned out not to have a drive amount on its first knob (its second harmonic stayed at 0.00135
//! across the whole range). `Drive` does: the law is quadratic in the knob by construction.

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

/// The tone knob and the output trim: the library's middles.
const TONE: f32 = 0.50;
const OUTPUT: f32 = 0.50;

fn apply(effect: &mut AirwindowsEffect, travel: f32) {
    effect.set_parameter(0, travel.clamp(0.0, 1.0));
    effect.set_parameter(1, TONE);
    effect.set_parameter(2, OUTPUT);
    effect.set_parameter(3, 1.0);
}

/// A drive.
pub struct Drive {
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    left: Vec<f32>,
    right: Vec<f32>,
    seen_signal: bool,
}

impl std::fmt::Debug for Drive {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Drive")
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
}

impl Default for Drive {
    fn default() -> Self {
        Self::new()
    }
}

impl Drive {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            effect: AirwindowsEffect::drive(48_000.0),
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
        apply(&mut self.effect, travel);
    }
}

impl FxUnit for Drive {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::drive(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::drive(self.rate as f64);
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
