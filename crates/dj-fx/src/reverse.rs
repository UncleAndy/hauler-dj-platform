//! Reverse: the deck is played backwards, out of a window that keeps taking the newest material.
//!
//! A delay line read from its end toward its beginning (the reversed-playback technique of tape and sampler workflows;
//! Zölzer, *DAFX*, on time-reversal). Each pass reads the newest window backwards and then starts the next pass at the
//! newest window again, so what is heard is always the last half beat … two beats, reversed — not material from a minute
//! ago that has already left the room.

use crate::FxUnit;
use crate::delay::DelayLine;

const DEFAULT_BEAT: f32 = 0.5;
const BUFFER_SECONDS: f32 = 8.0;

/// A reversed window of the beat.
#[derive(Debug, Clone)]
pub struct Reverse {
    rate: f32,
    amount: f32,
    beat: f32,
    line: DelayLine,
    /// How far behind the write head the read is; it grows, which is what plays the window backwards.
    offset: f32,
    wet: f32,
}

impl Default for Reverse {
    fn default() -> Self {
        Self::new()
    }
}

impl Reverse {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            line: DelayLine::with_capacity(1),
            offset: 1.0,
            wet: 0.0,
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

    /// The window: half a beat at the bottom of the knob, two beats at the top.
    fn window_frames(&self) -> f32 {
        let beats = 0.5 + 1.5 * self.travel();
        (self.beat * beats * self.rate).max(4.0)
    }
}

impl FxUnit for Reverse {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.line.prepare(sample_rate, BUFFER_SECONDS);
        self.reset();
    }

    fn reset(&mut self) {
        self.line.clear();
        self.offset = 1.0;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let window = self.window_frames();

        for frame in 0..samples / 2 {
            let left = self.line.read_back_fractional(self.offset, 0);
            let right = self.line.read_back_fractional(self.offset, 1);
            self.line.push(input[frame * 2], input[frame * 2 + 1]);

            // Two frames further back per frame: the write head advances one and the read must retreat one, so the read
            // stands still against the material and walks backwards through it. Growing by one gave a frozen sample —
            // the head kept its distance and the window was never read (measured: 0 of 53 block edges fell).
            self.offset += 2.0;
            if self.offset >= window * 2.0 {
                self.offset = 1.0;
            }

            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + right * self.wet;
        }
        self.wet = wet_target;
    }
}
