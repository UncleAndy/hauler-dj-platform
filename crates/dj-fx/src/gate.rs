//! The gate unit: Airwindows `Gatelope`.
//!
//! Its knobs, read from the source: `A` is the threshold (`threshold = A^2`), `B` and `C` are the treble and bass decays,
//! `D` is a slow attack, `E` is the mix. A gate is supposed to shut, so the mix is opened fully and the platform's one
//! knob moves the threshold.
//!
//! The earlier version was ours: an envelope follower and a floor comparison. This one is the library's, whose measured
//! behaviour is a forty-decibel difference between a loud signal and a quiet one at the same setting.

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

/// The threshold either side of the knob: shut tight at rest, wide open at full travel.
const THRESHOLD_FROM: f32 = 0.02;
const THRESHOLD_TO: f32 = 0.70;
/// Decays and attack: the library's middles, left as they ship.
const TREBLE_DECAY: f32 = 0.50;
const BASS_DECAY: f32 = 0.50;
const SLOW_ATTACK: f32 = 0.30;

/// A gate.
pub struct Gate {
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    left: Vec<f32>,
    right: Vec<f32>,
    seen_signal: bool,
}

impl std::fmt::Debug for Gate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Gate")
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            effect: AirwindowsEffect::gatelope(48_000.0),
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
        let threshold = THRESHOLD_FROM + (THRESHOLD_TO - THRESHOLD_FROM) * travel;
        // The library squares its first knob, so the knob is the square root of the threshold it means.
        self.effect
            .set_parameter(0, threshold.sqrt().clamp(0.0, 1.0));
        self.effect.set_parameter(1, TREBLE_DECAY);
        self.effect.set_parameter(2, BASS_DECAY);
        self.effect.set_parameter(3, SLOW_ATTACK);
        // A gate that mixes dry back in is not a gate.
        self.effect.set_parameter(4, 1.0);
    }
}

impl FxUnit for Gate {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::gatelope(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::gatelope(self.rate as f64);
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
