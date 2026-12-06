//! Auto-pan: the deck walks between the speakers, and the knob decides how far it walks.
//!
//! An equal-power pan driven by a slow LFO (Zölzer, *DAFX*): `cos` and `sin` of a quarter turn, so the total power stays
//! where it was while the image moves. The middle of the knob is the deck in the middle of the room — at depth 0 both
//! channels are unity and the effect is not there at all.

use crate::FxUnit;
use crate::smooth::equal_power;

/// The LFO's rate: a walk, not a wobble.
const RATE_HZ: f32 = 0.35;

/// A stereo auto-pan.
#[derive(Debug, Clone)]
pub struct AutoPan {
    rate: f32,
    amount: f32,
    phase: f32,
}

impl Default for AutoPan {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoPan {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            phase: 0.0,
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

impl FxUnit for AutoPan {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.reset();
    }

    fn reset(&mut self) {
        self.phase = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let depth = self.travel();
        let phase_step = RATE_HZ / self.rate;

        for frame in 0..samples / 2 {
            self.phase = (self.phase + phase_step).fract();
            let wave = 0.5 + 0.5 * (self.phase * std::f32::consts::TAU).sin();
            let (left_gain, right_gain) = equal_power(wave);
            // The depth blends the walked position with the untouched centre: a half-way knob keeps both sides audible.
            let left = 1.0 - depth + depth * left_gain;
            let right = 1.0 - depth + depth * right_gain;
            out[frame * 2] = input[frame * 2] * left;
            out[frame * 2 + 1] = input[frame * 2 + 1] * right;
        }
    }
}
