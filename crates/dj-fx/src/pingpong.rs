//! Ping-pong: the repeats bounce between the channels, and the pattern is why this delay exists.
//!
//! Cross-feedback over one stereo delay line (Zölzer, *DAFX*, the stereo delay section): the left tap feeds the right
//! line and the right tap feeds the left one, so every repeat arrives on the other side of the room. The tap is half a
//! beat on one side of the knob and a quarter on the other — turning across the centre changes the pattern's speed,
//! which is a different effect, not more of the same one (DJP-FX-004).

use crate::FxUnit;
use crate::delay::DelayLine;

/// Enough for half a beat at the slowest tempo the shell allows.
const BUFFER_SECONDS: f32 = 2.0;
const DEFAULT_BEAT: f32 = 0.5;
/// A quarter of a beat: the fast side of the knob.
const SHORT_BEAT_SHARE: f32 = 0.25;
/// Half a beat: the slow side.
const LONG_BEAT_SHARE: f32 = 0.5;
/// Feedback at the ends of the knob: audible without running away.
const FEEDBACK_FROM: f32 = 0.20;
const FEEDBACK_TO: f32 = 0.62;

/// A stereo delay whose repeats alternate between the channels.
#[derive(Debug, Clone)]
pub struct PingPong {
    rate: f32,
    amount: f32,
    beat: f32,
    delay: DelayLine,
    wet: f32,
    feedback: f32,
}

impl Default for PingPong {
    fn default() -> Self {
        Self::new()
    }
}

impl PingPong {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            delay: DelayLine::with_capacity(1),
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

    /// How much of the effect is in the signal: the distance of the knob from its centre.
    fn travel(&self) -> f32 {
        self.amount.abs()
    }

    fn tap(&self) -> usize {
        let share = if self.amount < 0.0 {
            SHORT_BEAT_SHARE
        } else {
            LONG_BEAT_SHARE
        };
        let frames = (self.beat * share * self.rate) as usize;
        frames.clamp(1, self.delay.capacity().saturating_sub(1).max(1))
    }
}

impl FxUnit for PingPong {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.delay.prepare(sample_rate, BUFFER_SECONDS);
        self.reset();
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
        let tap = self.tap();
        let wet_target = self.travel();
        let feedback_target = FEEDBACK_FROM + (FEEDBACK_TO - FEEDBACK_FROM) * self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let feedback_step = (feedback_target - self.feedback) / frames as f32;

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let delayed_left = self.delay.read_back(tap, 0);
            let delayed_right = self.delay.read_back(tap, 1);
            // The cross is the effect: what came back on the left goes into the right line.
            self.delay.push(
                left + delayed_right * self.feedback,
                right + delayed_left * self.feedback,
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
