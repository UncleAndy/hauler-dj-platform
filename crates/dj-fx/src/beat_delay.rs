//! Beat delay: the repeat is a musical fraction of the beat, and the knob chooses which fraction.
//!
//! Unlike the echo, which colours its tail, this one is a plain delay on purpose: the effect is the timing. The tap runs
//! from an eighth of a beat to three quarters as the knob travels, so a hand moving it plays the repeat length the way a
//! drummer would (Zölzer, *DAFX*, on rhythmic delays). The tap is retimed by a 20 ms equal-power crossfade, because
//! jumping a read pointer is a click.

use crate::FxUnit;
use crate::delay::DelayLine;
use crate::smooth::equal_power;

const BUFFER_SECONDS: f32 = 2.0;
const DEFAULT_BEAT: f32 = 0.5;
/// The tap at the short end and at the long end, in beats.
const SHARE_FROM: f32 = 0.125;
const SHARE_TO: f32 = 0.75;
const FEEDBACK_FROM: f32 = 0.25;
const FEEDBACK_TO: f32 = 0.55;
/// How long the tap takes to move to a new length.
const RETIME_SECONDS: f32 = 0.020;

/// A delay locked to a fraction of the beat.
#[derive(Debug, Clone)]
pub struct BeatDelay {
    rate: f32,
    amount: f32,
    beat: f32,
    delay: DelayLine,
    tap: f32,
    from: f32,
    fade: f32,
    fade_step: f32,
    wet: f32,
    feedback: f32,
}

impl Default for BeatDelay {
    fn default() -> Self {
        Self::new()
    }
}

impl BeatDelay {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            delay: DelayLine::with_capacity(1),
            tap: 1.0,
            from: 1.0,
            fade: 1.0,
            fade_step: 1.0,
            wet: 0.0,
            feedback: FEEDBACK_FROM,
        }
    }

    pub fn set_amount(&mut self, amount: f32) {
        if amount.is_finite() {
            self.amount = amount.clamp(-1.0, 1.0);
        }
    }

    pub fn set_beat(&mut self, seconds_per_beat: f32) {
        if seconds_per_beat.is_finite() && seconds_per_beat > 0.0 {
            self.beat = seconds_per_beat;
        }
    }

    fn travel(&self) -> f32 {
        self.amount.abs()
    }

    fn tap_frames(&self) -> f32 {
        let share = SHARE_FROM + (SHARE_TO - SHARE_FROM) * self.travel();
        let frames = self.beat * share * self.rate;
        frames.clamp(1.0, self.delay.capacity().saturating_sub(1) as f32)
    }

    /// Move the tap: when the length changes, the old tap fades out as the new one fades in.
    fn retime(&mut self) {
        let wanted = self.tap_frames();
        if (wanted - self.tap).abs() < 1.0 {
            return;
        }
        self.from = self.tap;
        self.tap = wanted;
        self.fade = 0.0;
        self.fade_step = (self.rate * RETIME_SECONDS).recip().min(1.0);
    }
}

impl FxUnit for BeatDelay {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.delay.prepare(sample_rate, BUFFER_SECONDS);
        self.tap = self.tap_frames();
        self.from = self.tap;
        self.fade = 1.0;
        self.wet = 0.0;
        self.feedback = FEEDBACK_FROM;
    }

    fn reset(&mut self) {
        self.delay.clear();
        self.fade = 1.0;
        self.wet = 0.0;
        self.feedback = FEEDBACK_FROM;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        self.retime();
        let tap = self.tap as usize;
        let from = self.from as usize;
        let fading = self.fade < 1.0;
        let wet_target = self.travel();
        let feedback_target = FEEDBACK_FROM + (FEEDBACK_TO - FEEDBACK_FROM) * self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let feedback_step = (feedback_target - self.feedback) / frames as f32;

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let mut delayed = [self.delay.read_back(tap, 0), self.delay.read_back(tap, 1)];
            if fading {
                let (keep, take) = equal_power(self.fade);
                delayed[0] = self.delay.read_back(from, 0) * keep + delayed[0] * take;
                delayed[1] = self.delay.read_back(from, 1) * keep + delayed[1] * take;
                self.fade = (self.fade + self.fade_step).min(1.0);
            }
            self.delay.push(
                left + delayed[0] * self.feedback,
                right + delayed[1] * self.feedback,
            );
            self.wet += wet_step;
            self.feedback += feedback_step;
            out[frame * 2] = left + delayed[0] * self.wet;
            out[frame * 2 + 1] = right + delayed[1] * self.wet;
        }
        self.wet = wet_target;
        self.feedback = feedback_target;
    }
}
