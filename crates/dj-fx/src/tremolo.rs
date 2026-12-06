//! Tremolo: the level moves up and down, and the knob decides how deep.
//!
//! A sine LFO on the gain (Zölzer, *DAFX*, amplitude modulation): at the bottom of the knob the deck is untouched, at the
//! top the level falls to silence between the peaks. Both channels move together on purpose — a tremolo that alternates
//! is a pan, and that is a different effect with its own slot.

use crate::FxUnit;

/// The LFO's rate: fast enough to be heard as movement, slow enough not to become a ring modulator.
const RATE_HZ: f32 = 4.5;

/// A level tremolo.
#[derive(Debug, Clone)]
pub struct Tremolo {
    rate: f32,
    amount: f32,
    phase: f32,
}

impl Default for Tremolo {
    fn default() -> Self {
        Self::new()
    }
}

impl Tremolo {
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

impl FxUnit for Tremolo {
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
            // At depth 1 the gain runs 0 … 1; at depth 0 it is 1 all the way, which is the deck itself.
            let gain = 1.0 - depth * (1.0 - wave);
            out[frame * 2] = input[frame * 2] * gain;
            out[frame * 2 + 1] = input[frame * 2 + 1] * gain;
        }
    }
}
