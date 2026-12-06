//! Compressor: the loud parts come down, so the deck sits in the mix instead of on top of it.
//!
//! A peak detector with separate attack and release, a threshold and a ratio (Zölzer, *DAFX*, the dynamics chapter;
//! the same shape as the mixer's channel compressor). The knob decides how much gain is taken off above the threshold,
//! and the makeup gain is deliberately not applied: a compressor that also makes things louder hides whether it is
//! working, and the fader is right there.

use crate::FxUnit;

/// The threshold: fixed, because one knob cannot mean both "where" and "how much" without becoming two knobs.
const THRESHOLD_DB: f32 = -18.0;
/// The ratio at the ends of the knob: gentle, then firm.
const RATIO_FROM: f32 = 1.5;
const RATIO_TO: f32 = 8.0;
/// Attack and release of the detector, in seconds.
const ATTACK_SECONDS: f32 = 0.003;
const RELEASE_SECONDS: f32 = 0.120;

fn coefficient(seconds: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * rate).max(1.0)).exp()
}

/// A peak compressor.
#[derive(Debug, Clone)]
pub struct Compressor {
    rate: f32,
    amount: f32,
    attack: f32,
    release: f32,
    envelope: f32,
    wet: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Self::new()
    }
}

impl Compressor {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            attack: coefficient(ATTACK_SECONDS, 48_000.0),
            release: coefficient(RELEASE_SECONDS, 48_000.0),
            envelope: 0.0,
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

    fn ratio(&self) -> f32 {
        RATIO_FROM + (RATIO_TO - RATIO_FROM) * self.travel()
    }
}

impl FxUnit for Compressor {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.attack = coefficient(ATTACK_SECONDS, self.rate);
        self.release = coefficient(RELEASE_SECONDS, self.rate);
        self.reset();
    }

    fn reset(&mut self) {
        self.envelope = 0.0;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let threshold = 10f32.powf(THRESHOLD_DB / 20.0);
        let ratio = self.ratio();
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let peak = left.abs().max(right.abs());
            // The detector follows a peak up quickly and lets it go slowly: the classic asymmetry, and the reason a
            // compressor breathes instead of chattering.
            let coeff = if peak > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope += (peak - self.envelope) * coeff;

            let gain = if self.envelope > threshold && self.envelope > 1.0e-6 {
                // Above the threshold the level is divided by the ratio, in the linear domain: `p^((1−r)/r)`.
                (self.envelope / threshold).powf((1.0 - ratio) / ratio)
            } else {
                1.0
            };

            self.wet += wet_step;
            out[frame * 2] = left * (1.0 - self.wet) + left * gain * self.wet;
            out[frame * 2 + 1] = right * (1.0 - self.wet) + right * gain * self.wet;
        }
        self.wet = wet_target;
    }
}
