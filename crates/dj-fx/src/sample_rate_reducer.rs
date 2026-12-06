//! Sample-rate reducer: the deck is sampled at a rate far below the one it is played at, and the steps are the sound.
//!
//! A sample-and-hold per channel, stepped down by an integer factor (Zölzer, *DAFX*, the bit and rate reduction section).
//! No smoothing of the steps: the staircase *is* the effect, and smoothing it would turn a lo-fi effect into a muffled
//! one. The hold is per channel so the two sides do not drift apart.

use crate::FxUnit;

/// The rate at the far end of the knob, as a fraction of the deck's own: one sample in twenty-four is kept.
const HOLD_FROM: usize = 1;
const HOLD_TO: usize = 24;

/// A sample-and-hold reducer.
#[derive(Debug, Clone)]
pub struct SampleRateReducer {
    amount: f32,
    hold: usize,
    /// How many samples the current held value has already served.
    served: usize,
    held: [f32; 2],
    wet: f32,
}

impl Default for SampleRateReducer {
    fn default() -> Self {
        Self::new()
    }
}

impl SampleRateReducer {
    pub fn new() -> Self {
        Self {
            amount: 0.0,
            hold: HOLD_FROM,
            served: 0,
            held: [0.0; 2],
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

    fn hold_frames(&self) -> usize {
        let span = (HOLD_TO - HOLD_FROM) as f32;
        HOLD_FROM + (span * self.travel()) as usize
    }
}

impl FxUnit for SampleRateReducer {
    fn prepare(&mut self, _sample_rate: f32, _max_frames: usize) {
        self.reset();
    }

    fn reset(&mut self) {
        self.hold = self.hold_frames().max(1);
        self.served = 0;
        self.held = [0.0; 2];
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        self.hold = self.hold_frames().max(1);
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            if self.served == 0 {
                self.held[0] = input[frame * 2];
                self.held[1] = input[frame * 2 + 1];
            }
            self.served += 1;
            if self.served >= self.hold {
                self.served = 0;
            }
            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + self.held[0] * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + self.held[1] * self.wet;
        }
        self.wet = wet_target;
    }
}
