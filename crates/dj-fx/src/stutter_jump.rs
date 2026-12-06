//! Stutter jump: every slice is heard twice, and then the beat is thrown forward by a slice.
//!
//! The read head runs behind the live deck, repeats each slice once, and on the second pass jumps over the next slice —
//! the repeat-and-skip that a jog wheel does by hand (Zölzer, *DAFX*, on slicing; the "jump" half of a beat-jump control
//! in every DJ player). Loops live in `roll`; this one deliberately moves, so the beat keeps arriving somewhere new.

use crate::FxUnit;
use crate::delay::DelayLine;

const DEFAULT_BEAT: f32 = 0.5;
const BUFFER_SECONDS: f32 = 4.0;

/// A repeating slice that jumps forward.
#[derive(Debug, Clone)]
pub struct StutterJump {
    rate: f32,
    amount: f32,
    beat: f32,
    line: DelayLine,
    offset: f32,
    travelled: f32,
    repeated: bool,
    wet: f32,
}

impl Default for StutterJump {
    fn default() -> Self {
        Self::new()
    }
}

impl StutterJump {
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

    /// The slice: a quarter of a beat at the bottom of the knob, a sixteenth at the top.
    fn slice_frames(&self) -> f32 {
        let share = 0.25 / (1.0 + 3.0 * self.travel());
        (self.beat * share * self.rate).max(2.0)
    }

    fn window_frames(&self) -> f32 {
        (self.beat * self.rate).max(4.0)
    }
}

impl FxUnit for StutterJump {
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

            // Constant delay, as in the slicer: the head sits still against the tape and only the jumps move it.
            self.travelled += 1.0;
            if self.travelled >= slice {
                self.travelled = 0.0;
                if !self.repeated {
                    // Step back over the slice just played: the repeat.
                    self.offset += slice;
                    self.repeated = true;
                } else {
                    // Step closer to the live deck by a whole slice: the jump, and the material skipped is never heard.
                    self.offset -= slice;
                    self.repeated = false;
                }
            }
            // Bounds: nearer than two slices the jump would cut into what is being played, further than a beat and a
            // half it would be material from too long ago — both ends return the head to one beat back.
            if self.offset < 2.0 * slice || self.offset > window + 4.0 * slice {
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
