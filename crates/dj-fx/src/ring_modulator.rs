//! The ring modulator: Airwindows `RingModulator`.
//!
//! Its knobs, read from the source: `A` and `B` are the phase increments of the two carriers (`incL = pow(A,5) /
//! overallscale`, and likewise for the right side), `C` is the soar, `D` is the mix (`wet = pow(D,2)`).
//!
//! The platform's knob used to sweep a carrier from ninety hertz to eighteen hundred. That range is kept: the knob is
//! turned into hertz, and the hertz into the library's quartic-root increment.
//!
//! Measured before wiring: with the knob anywhere the output is not a copy of the input (0.77 to 0.81 at the best lag)
//! and the pitch tears into sidebands (four to five and a half thousand cents of wander), which is a ring modulator.

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

const CARRIER_FROM_HZ: f32 = 90.0;
const CARRIER_TO_HZ: f32 = 1_800.0;
/// The soar's middle: the library's own setting between a clean tone and a rough one.
const SOAR: f32 = 0.30;

/// The `A` that gives a carrier of `hertz` at this sample rate.
fn carrier_knob(hertz: f32, sample_rate: f32) -> f32 {
    let overallscale = sample_rate / 44_100.0;
    let increment = hertz * std::f32::consts::TAU / sample_rate * overallscale;
    increment.max(0.0).powf(0.2).clamp(0.0, 1.0)
}

/// A ring modulator.
pub struct RingModulator {
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    left: Vec<f32>,
    right: Vec<f32>,
    seen_signal: bool,
}

impl std::fmt::Debug for RingModulator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RingModulator")
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
}

impl Default for RingModulator {
    fn default() -> Self {
        Self::new()
    }
}

impl RingModulator {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            effect: AirwindowsEffect::ringmodulator(48_000.0),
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

    /// The carrier the knob asks for: the same sweep the unit always had, in hertz.
    fn carrier_hz(&self) -> f32 {
        let share = self.travel();
        CARRIER_FROM_HZ * (CARRIER_TO_HZ / CARRIER_FROM_HZ).powf(share)
    }

    fn apply(&mut self) {
        let knob = carrier_knob(self.carrier_hz(), self.rate);
        self.effect.set_parameter(0, knob);
        self.effect.set_parameter(1, knob);
        self.effect.set_parameter(2, SOAR);
        // The library squares its mix knob, so the knob here is the square root of how much ring is asked for.
        self.effect.set_parameter(3, self.travel().sqrt());
    }
}

impl FxUnit for RingModulator {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::ringmodulator(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::ringmodulator(self.rate as f64);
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
