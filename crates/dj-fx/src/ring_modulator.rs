//! Ring modulator: the deck is multiplied by a carrier, and the sum and difference tones are the sound.
//!
//! The carrier is a sine whose frequency rises with the knob (Zölzer, *DAFX*, the ring modulation section). At full depth
//! the dry signal is gone — this is a modulator, not a detune — so a hand turning the knob hears the deck dissolve into
//! its sidebands.

use crate::FxUnit;

/// The carrier at the ends of the knob.
const CARRIER_FROM_HZ: f32 = 90.0;
const CARRIER_TO_HZ: f32 = 1_800.0;

/// A sine ring modulator.
#[derive(Debug, Clone)]
pub struct RingModulator {
    rate: f32,
    amount: f32,
    phase: f32,
    wet: f32,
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

    fn carrier_hz(&self) -> f32 {
        CARRIER_FROM_HZ * (CARRIER_TO_HZ / CARRIER_FROM_HZ).powf(self.travel())
    }
}

impl FxUnit for RingModulator {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.reset();
    }

    fn reset(&mut self) {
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
        let phase_step = self.carrier_hz() / self.rate;

        for frame in 0..samples / 2 {
            self.phase = (self.phase + phase_step).fract();
            let carrier = (self.phase * std::f32::consts::TAU).sin();
            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + input[frame * 2] * carrier * self.wet;
            out[frame * 2 + 1] =
                input[frame * 2 + 1] * (1.0 - self.wet) + input[frame * 2 + 1] * carrier * self.wet;
        }
        self.wet = wet_target;
    }
}
