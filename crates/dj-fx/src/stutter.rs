//! Stutter gate: a slice of the beat is caught and repeated with a gate, the way a sampler's trigger pad does it.
//!
//! The slice is an eighth of a beat, captured while the switch is down (Zölzer, *DAFX*, on freeze and stutter effects).
//! The gate is a square envelope at the slice rate with a short ramp — a hard square is a click, and the ramp is what
//! makes the repeats audible as rhythm rather than as a defect. When the switch goes up the slice is released and the
//! deck is heard again; the capture is thrown away so the next press starts from the music that is playing then.

use crate::FxUnit;
use crate::delay::DelayLine;

const DEFAULT_BEAT: f32 = 0.5;
/// The slice is this share of a beat.
const SLICE_BEAT_SHARE: f32 = 0.25;
/// How much of the slice is open: the rest of the gate is silence, which is what makes it a stutter.
/// The gate is open for this share of the slice: the knob takes it from open (the signal, untouched) to a long
/// hold of silence. A fixed duty of 0.85 left only 15% of the slice silent, which nobody could hear in a mix.
const DUTY_OPEN: f32 = 1.0;
const DUTY_SHUT: f32 = 0.35;
/// The gate's ramp, in seconds: short enough to be a rhythm, long enough not to click.
const RAMP_SECONDS: f32 = 0.005;
/// The slice is caught in a delay line used as a loop: enough for the longest slice at the slowest tempo.
const BUFFER_SECONDS: f32 = 2.0;

/// A slice of the beat, repeated.
#[derive(Debug, Clone)]
pub struct StutterGate {
    rate: f32,
    amount: f32,
    beat: f32,
    line: DelayLine,
    /// How far into the slice the read is, in frames.
    position: usize,
    slice: usize,
    /// The gate's phase inside the slice, and the ramp in frames.
    phase: f32,
    ramp: f32,
    wet: f32,
    engaged: bool,
    captured: bool,
}

impl Default for StutterGate {
    fn default() -> Self {
        Self::new()
    }
}

impl StutterGate {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            line: DelayLine::with_capacity(1),
            position: 0,
            slice: 1,
            phase: 0.0,
            ramp: 1.0,
            wet: 0.0,
            engaged: false,
            captured: false,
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

    fn slice_frames(&self) -> usize {
        ((self.beat * SLICE_BEAT_SHARE * self.rate) as usize)
            .clamp(1, self.line.capacity().saturating_sub(1).max(1))
    }

    /// The gate's value at a phase inside the slice: open for `DUTY`, ramped at both edges.
    fn gate(&self, phase: f32) -> f32 {
        let ramp = (self.ramp / self.slice.max(1) as f32).max(1.0e-4);
        let duty = DUTY_OPEN + (DUTY_SHUT - DUTY_OPEN) * self.amount.abs().clamp(0.0, 1.0);
        if phase < ramp {
            phase / ramp
        } else if phase < duty - ramp {
            1.0
        } else if phase < duty {
            (duty - phase) / ramp
        } else {
            0.0
        }
    }
}

impl FxUnit for StutterGate {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.line.prepare(sample_rate, BUFFER_SECONDS);
        self.ramp = (RAMP_SECONDS * self.rate).max(1.0);
        self.reset();
        self.slice = self.slice_frames();
    }

    fn reset(&mut self) {
        self.line.clear();
        self.position = 0;
        self.phase = 0.0;
        self.wet = 0.0;
        self.captured = false;
        self.slice = self.slice_frames();
    }

    fn engage(&mut self, on: bool) {
        // The switch is what starts and ends the capture: the slice must be the music of this moment, not a minute ago.
        if on && !self.engaged {
            self.position = 0;
            self.phase = 0.0;
            self.captured = false;
            self.slice = self.slice_frames();
        }
        self.engaged = on;
        if !on {
            self.captured = false;
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let slice = self.slice.max(1);

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];

            // The line is fed with the dry signal, so the capture is always the last slice played.
            self.line.push(left, right);
            if !self.captured && self.position + 1 >= slice {
                self.captured = true;
            }

            let gated = if self.captured {
                let index = self.position % slice;
                let phase = self.phase;
                let gain = self.gate(phase);
                // Read the slice from the line: the read stands `slice` frames behind the write, and rewinds inside
                // the slice as the position wraps.
                let back = slice - index;
                let l = self.line.read_back(back, 0);
                let r = self.line.read_back(back, 1);
                self.position = (self.position + 1) % slice;
                self.phase = (self.phase + 1.0 / slice as f32).fract();
                Some((l * gain, r * gain))
            } else {
                None
            };

            self.wet += wet_step;
            match gated {
                Some((l, r)) if self.engaged => {
                    out[frame * 2] = left * (1.0 - self.wet) + l * self.wet;
                    out[frame * 2 + 1] = right * (1.0 - self.wet) + r * self.wet;
                }
                _ => {
                    out[frame * 2] = left;
                    out[frame * 2 + 1] = right;
                }
            }
        }
        self.wet = wet_target;
    }
}
