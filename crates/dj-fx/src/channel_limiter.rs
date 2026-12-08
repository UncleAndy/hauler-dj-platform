//! Channel limiter: a ceiling for this deck alone, so one track cannot take the whole mix with it.
//!
//! A peak limiter with an instantaneous attack and a slow release (the shape the master limiter already uses): the gain
//! is pulled down the moment the signal would cross the ceiling and comes back up over tens of milliseconds. It has no
//! look-ahead on purpose — the deck's own limiter is a guard, not a mastering tool, and the master's look-ahead limiter
//! is where a prediction belongs.

use crate::FxUnit;

/// The ceiling at the ends of the knob: a decibel below full scale, then well down.
const CEILING_FROM_DB: f32 = -1.0;
const CEILING_TO_DB: f32 = -12.0;
/// How fast the gain comes back after a peak.
const RELEASE_SECONDS: f32 = 0.080;

fn coefficient(seconds: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * rate).max(1.0)).exp()
}

/// A peak limiter with no look-ahead.
#[derive(Debug, Clone)]
pub struct ChannelLimiter {
    rate: f32,
    amount: f32,
    release: f32,
    gain: f32,
}

impl Default for ChannelLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl ChannelLimiter {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            release: coefficient(RELEASE_SECONDS, 48_000.0),
            gain: 1.0,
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

    fn ceiling(&self) -> f32 {
        let db = CEILING_FROM_DB + (CEILING_TO_DB - CEILING_FROM_DB) * self.travel();
        10f32.powf(db / 20.0)
    }
}

impl FxUnit for ChannelLimiter {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.release = coefficient(RELEASE_SECONDS, self.rate);
        self.reset();
    }

    fn reset(&mut self) {
        self.gain = 1.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let ceiling = self.ceiling();

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            // The gain is what is wanted for this sample: the ceiling divided by the input peak. Dividing by the
            // *limited* peak instead made the limiter chase itself and let 0.61 through a ceiling of 0.25.
            let peak = left.abs().max(right.abs()).max(1.0e-9);
            let wanted = if peak * self.gain > ceiling {
                ceiling / peak
            } else {
                1.0
            };
            if wanted < self.gain {
                // Down at once: a limiter that waits is a limiter that lets the peak through.
                self.gain = wanted;
            } else {
                self.gain += (1.0 - self.gain) * self.release;
            }
            out[frame * 2] = left * self.gain;
            out[frame * 2 + 1] = right * self.gain;
        }
    }
}
