//! Beat slicer: the deck is played one beat behind, and every slice is heard twice before the head moves on.
//!
//! The read head runs forward through a one-beat delay line and, at each slice boundary, steps back over the slice it has
//! just played — so the beat arrives as "slice, slice, next, next" (the stutter-slice texture of a sampler's slice mode,
//! Zölzer, *DAFX*, on freeze and slice effects). The knob chooses the slice: half a beat at the bottom, a sixteenth at the
//! top. When the head catches up with the live deck it falls back a whole beat, which is the only moment the pattern
//! restarts.

use crate::FxUnit;
use crate::delay::DelayLine;

const DEFAULT_BEAT: f32 = 0.5;
/// The longest the line must hold: a beat at the slowest tempo the shell allows, with room to spare.
const BUFFER_SECONDS: f32 = 4.0;

/// A slice-doubling slicer.
#[derive(Debug, Clone)]
pub struct BeatSlicer {
    rate: f32,
    amount: f32,
    beat: f32,
    line: DelayLine,
    /// How far behind the write head the read is, in frames.
    offset: f32,
    /// How far the head has travelled inside the current slice.
    travelled: f32,
    /// Whether this slice has already been repeated once.
    repeated: bool,
    wet: f32,
}

impl Default for BeatSlicer {
    fn default() -> Self {
        Self::new()
    }
}

impl BeatSlicer {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            line: DelayLine::with_capacity(1),
            offset: 0.0,
            travelled: 0.0,
            repeated: false,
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

    /// The slice: half a beat at the bottom of the knob, a sixteenth at the top.
    fn slice_frames(&self) -> f32 {
        let share = 0.5 / (1.0 + 7.0 * self.travel());
        (self.beat * share * self.rate).max(2.0)
    }

    fn window_frames(&self) -> f32 {
        (self.beat * self.rate).max(4.0)
    }
}

impl FxUnit for BeatSlicer {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.line.prepare(sample_rate, BUFFER_SECONDS);
        self.reset();
    }

    fn reset(&mut self) {
        self.line.clear();
        self.offset = 0.0;
        self.travelled = 0.0;
        self.repeated = false;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        // The first block after a switch-on has nothing behind it yet: fall back to the window and start there.
        if self.offset <= 0.0 {
            self.offset = self.window_frames();
        }
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let slice = self.slice_frames();
        let window = self.window_frames();

        for frame in 0..samples / 2 {
            let left = self.line.read_back_fractional(self.offset, 0);
            let right = self.line.read_back_fractional(self.offset, 1);
            self.line.push(input[frame * 2], input[frame * 2 + 1]);

            // A constant delay plays material at its own speed: the head does not move relative to the tape. The repeat is
            // a step further back, not a slower head — a moving head would change the pitch, and a slicer must not.
            self.travelled += 1.0;
            if self.travelled >= slice {
                self.travelled = 0.0;
                if !self.repeated {
                    self.offset += slice;
                    self.repeated = true;
                } else {
                    self.repeated = false;
                }
            }
            // The head has fallen four slices behind the live deck: let it go and start again from one beat back.
            if self.offset > window + 4.0 * slice {
                self.offset = window;
                self.travelled = 0.0;
                self.repeated = false;
            }

            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + right * self.wet;
        }
        self.wet = wet_target;
    }
}
