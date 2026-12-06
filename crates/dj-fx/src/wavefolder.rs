//! Wavefolder: instead of clipping what is too loud, the signal is folded back on itself.
//!
//! The fold is a triangle wave of the input (Serge-style folding, as described in Zölzer's *DAFX* non-linear chapter):
//! `x` is scaled, wrapped into `[−1, 1]` by reflection, and scaled back. Where a clipper flattens, a folder adds
//! harmonics that climb as the knob turns, which is why it is a musical effect and not a fault.

use crate::FxUnit;
use crate::smooth::OnePole;

/// How hard the signal is pushed before folding at the far end of the knob.
const FOLD_FROM: f32 = 1.0;
const FOLD_TO: f32 = 8.0;
const SMOOTH_SECONDS: f32 = 0.020;

/// Folds the signal back on itself.
#[derive(Debug, Clone)]
pub struct Wavefolder {
    rate: f32,
    amount: f32,
    gain: OnePole,
    wet: f32,
}

impl Default for Wavefolder {
    fn default() -> Self {
        Self::new()
    }
}

impl Wavefolder {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            gain: OnePole::new(),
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

    fn fold_gain(&self) -> f32 {
        FOLD_FROM + (FOLD_TO - FOLD_FROM) * self.travel()
    }

    /// Reflect a value into `[−1, 1]`: the triangle wave that gives the effect its name.
    fn fold(value: f32) -> f32 {
        // Period four in the reflected coordinate, so the triangle is `abs(2·((x+1)/4 − floor((x+1)/4 + 0.5))·2 − 1)`.
        let phase = (value + 1.0) * 0.25;
        let wrapped = phase - (phase + 0.5).floor();
        4.0 * wrapped.abs() - 1.0
    }
}

impl FxUnit for Wavefolder {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.gain.set_time(self.rate, SMOOTH_SECONDS);
        self.gain.reset(self.fold_gain());
        self.wet = 0.0;
    }

    fn reset(&mut self) {
        self.gain.reset(self.fold_gain());
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let target = self.fold_gain();
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            let gain = self.gain.process(target);
            let left = Self::fold(input[frame * 2] * gain);
            let right = Self::fold(input[frame * 2 + 1] * gain);
            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + right * self.wet;
        }
        self.wet = wet_target;
    }
}
