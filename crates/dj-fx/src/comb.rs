//! Comb: a short delay fed back on itself, which is a pitch-coloured filter rather than an echo.
//!
//! The delay is short enough (1.5 ms … 12 ms) that the repeats fuse with the signal: what the ear hears is a comb of
//! notches that moves with the knob (J. O. Smith, *Physical Audio Signal Processing*, the comb-filter section). The
//! feedback is bounded well below unity so the effect colours the deck instead of running away.

use crate::FxUnit;
use crate::delay::DelayLine;

const SHORT_SECONDS: f32 = 0.0015;
const LONG_SECONDS: f32 = 0.012;
const FEEDBACK_FROM: f32 = 0.35;
const FEEDBACK_TO: f32 = 0.82;
/// Room for the longest delay plus a block.
const BUFFER_SECONDS: f32 = 0.05;

/// A feedback comb whose pitch follows the knob.
#[derive(Debug, Clone)]
pub struct Comb {
    rate: f32,
    amount: f32,
    delay: DelayLine,
    tap: usize,
    wet: f32,
    feedback: f32,
}

impl Default for Comb {
    fn default() -> Self {
        Self::new()
    }
}

impl Comb {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            delay: DelayLine::with_capacity(1),
            tap: 1,
            wet: 0.0,
            feedback: FEEDBACK_FROM,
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

    fn tap_frames(&self) -> usize {
        let seconds = SHORT_SECONDS
            + (LONG_SECONDS - SHORT_SECONDS)
                * (if self.amount < 0.0 {
                    1.0 - self.travel()
                } else {
                    self.travel()
                });
        (seconds * self.rate) as usize
    }
}

impl FxUnit for Comb {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.delay.prepare(sample_rate, BUFFER_SECONDS);
        self.tap = self.tap_frames();
        self.wet = 0.0;
        self.feedback = FEEDBACK_FROM;
    }

    fn reset(&mut self) {
        self.delay.clear();
        self.wet = 0.0;
        self.feedback = FEEDBACK_FROM;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        self.tap = self
            .tap_frames()
            .clamp(1, self.delay.capacity().saturating_sub(1).max(1));
        let wet_target = self.travel();
        let feedback_target = FEEDBACK_FROM + (FEEDBACK_TO - FEEDBACK_FROM) * self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let feedback_step = (feedback_target - self.feedback) / frames as f32;

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let delayed_left = self.delay.read_back(self.tap, 0);
            let delayed_right = self.delay.read_back(self.tap, 1);
            self.delay.push(
                left + delayed_left * self.feedback,
                right + delayed_right * self.feedback,
            );
            self.wet += wet_step;
            self.feedback += feedback_step;
            out[frame * 2] = left + delayed_left * self.wet;
            out[frame * 2 + 1] = right + delayed_right * self.wet;
        }
        self.wet = wet_target;
        self.feedback = feedback_target;
    }
}
