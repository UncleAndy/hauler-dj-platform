//! Trance gate: the beat is cut into steps and a fixed pattern of them is kept.
//!
//! A sixteen-step pattern, locked to the beat and read at a subdivision the knob chooses (Zölzer, *DAFX*, on
//! amplitude-shaping effects; the pattern itself is the familiar gate of the trance production). The step edges are
//! ramped over three milliseconds — a square edge at 8 Hz is a click train, not a rhythm. The pattern is the same every
//! bar on purpose: a gate whose pattern drifts is not a rhythm the deck can be mixed against.

use crate::FxUnit;

/// The steps that stay open, one bar of sixteen.
const PATTERN: [bool; 16] = [
    true, false, true, true, false, true, false, true, true, false, true, false, true, true, false,
    true,
];
/// How fast the gate opens and closes.
const RAMP_SECONDS: f32 = 0.003;
const DEFAULT_BEAT: f32 = 0.5;

/// A beat-locked gate with a fixed pattern.
#[derive(Debug, Clone)]
pub struct TranceGate {
    rate: f32,
    amount: f32,
    beat: f32,
    /// Position inside the bar, in frames, and the ramp of the step edges.
    position: f32,
    ramp: f32,
    gain: f32,
}

impl Default for TranceGate {
    fn default() -> Self {
        Self::new()
    }
}

impl TranceGate {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            position: 0.0,
            ramp: 1.0,
            gain: 1.0,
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

    /// Steps per beat: four at the bottom of the knob, sixteen at the top.
    fn steps_per_beat(&self) -> f32 {
        4.0 + 12.0 * self.travel()
    }
}

impl FxUnit for TranceGate {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.ramp = (RAMP_SECONDS * self.rate).max(1.0);
        self.reset();
    }

    fn reset(&mut self) {
        self.position = 0.0;
        self.gain = 1.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let depth = self.travel();
        let step_frames = (self.beat * self.rate / self.steps_per_beat()).max(1.0);
        let bar_frames = step_frames * 16.0;

        for frame in 0..samples / 2 {
            self.position += 1.0;
            if self.position >= bar_frames {
                self.position -= bar_frames;
            }
            let index = (self.position / step_frames) as usize;
            let open = PATTERN[index.min(15)];
            let target = if open { 1.0 } else { 0.0 };
            // Ramped toward the step's target: the ramp is the difference between a gate and a click.
            self.gain += (target - self.gain) * (1.0 / self.ramp).min(1.0);
            let gain = 1.0 - depth + depth * self.gain;
            out[frame * 2] = input[frame * 2] * gain;
            out[frame * 2 + 1] = input[frame * 2 + 1] * gain;
        }
    }
}
