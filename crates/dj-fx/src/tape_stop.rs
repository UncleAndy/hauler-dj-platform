//! Tape stop: the deck is slowed to nothing the way a stopped turntable slows, and then let go again.
//!
//! The write head keeps running; the read head slows down, which lowers the pitch and stretches time exactly as a tape
//! does when the motor is cut (the varispeed trick: a read pointer whose speed is a fraction of the write speed — J. O.
//! Smith, *Physical Audio Signal Processing*). The knob sets how long the fall takes: half a second at the bottom, four at
//! the top. After a short silence the head is let go and the cycle starts again — a tape stop that could never restart
//! would be a one-shot trigger, and a unit on the effects rack must be usable as an effect.

use crate::FxUnit;
use crate::delay::DelayLine;

/// The silence at the bottom of the fall before the cycle starts again.
const HOLD_SECONDS: f32 = 0.4;
/// The fall at the ends of the knob.
const FALL_FROM_SECONDS: f32 = 0.5;
const FALL_TO_SECONDS: f32 = 4.0;
const BUFFER_SECONDS: f32 = 8.0;

/// A repeating tape stop.
#[derive(Debug, Clone)]
pub struct TapeStop {
    rate: f32,
    amount: f32,
    line: DelayLine,
    /// How far behind the write head the read is, in frames.
    offset: f32,
    /// How far into the fall, in frames, and how long the fall and the hold are.
    progress: f32,
    fall: f32,
    hold: f32,
    wet: f32,
}

impl Default for TapeStop {
    fn default() -> Self {
        Self::new()
    }
}

impl TapeStop {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            line: DelayLine::with_capacity(1),
            offset: 1.0,
            progress: 0.0,
            fall: 1.0,
            hold: 1.0,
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

    fn fall_frames(&self) -> f32 {
        let seconds = FALL_FROM_SECONDS + (FALL_TO_SECONDS - FALL_FROM_SECONDS) * self.travel();
        (seconds * self.rate).max(64.0)
    }
}

impl FxUnit for TapeStop {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.line.prepare(sample_rate, BUFFER_SECONDS);
        self.fall = self.fall_frames();
        self.hold = HOLD_SECONDS * self.rate;
        self.reset();
    }

    fn reset(&mut self) {
        self.line.clear();
        self.offset = 1.0;
        self.progress = 0.0;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        self.fall = self.fall_frames();
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            let left = self.line.read_back_fractional(self.offset, 0);
            let right = self.line.read_back_fractional(self.offset, 1);
            self.line.push(input[frame * 2], input[frame * 2 + 1]);

            if self.progress < self.fall {
                // The playback rate is `1 − (how fast the read falls behind)`, so a rate that must fall from one to
                // nothing needs the delay to grow from nothing to one: `+progress / fall` per frame. Growing the delay
                // by what is *left* of the rate did the opposite, and the deck started frozen and sped up into the stop
                // (measured: 0.0018 crossings a sample early against 0.0045 late).
                let rate = self.progress / self.fall;
                self.offset += rate;
                self.progress += 1.0;
            } else if self.progress < self.fall + self.hold {
                // The hold: the tape has stopped, and nothing is read because nothing moves.
                self.progress += 1.0;
            } else {
                // Let go: the head snaps back to the live material and the fall starts over.
                self.offset = 1.0;
                self.progress = 0.0;
            }

            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + right * self.wet;
        }
        self.wet = wet_target;
    }
}
