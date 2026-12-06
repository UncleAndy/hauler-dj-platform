//! Pitch shifter: the material is read faster or slower than it is written, and the seam that makes is hidden under a
//! window.
//!
//! A delay line whose read position drifts against the write position changes pitch by exactly the drift (Zölzer, *DAFX*,
//! the pitch-shifting chapter: the classical delay-line shifter). The drift has to be undone somewhere, and where it is
//! undone there is a jump — so two taps half a grain apart run opposite sawteeth, each fading in while the other fades
//! out, and a Hann window on both makes the sum of the two windows one at every instant. That is the whole trick: the
//! click is not hidden, it is averaged away.
//!
//! The knob is semitones: the centre is the deck itself, the right end is an octave up, the left end an octave down.

use crate::FxUnit;
use crate::delay::DelayLine;

/// The grain: long enough that the window does not flutter, short enough that the doubling is not heard as an echo.
const GRAIN_SECONDS: f32 = 0.060;
const SEMITONES: f32 = 12.0;
/// The base delay the taps read from, so that the drift has somewhere to go in both directions.
const BASE_SECONDS: f32 = 0.070;
const BUFFER_SECONDS: f32 = 0.20;

/// A delay-line pitch shifter.
#[derive(Debug, Clone)]
pub struct PitchShifter {
    rate: f32,
    amount: f32,
    line: DelayLine,
    grain: f32,
    base: f32,
    /// Where both taps stand in the grain, 0 … 1.
    position: f32,
    /// How much of the shifted signal is heard: the centre of the knob must be the deck itself, and a shifter at rest is
    /// a hundred milliseconds of delay, which is not "no effect".
    wet: f32,
}

impl Default for PitchShifter {
    fn default() -> Self {
        Self::new()
    }
}

impl PitchShifter {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            line: DelayLine::with_capacity(1),
            grain: 1.0,
            base: 1.0,
            position: 0.0,
            wet: 0.0,
        }
    }

    pub fn set_amount(&mut self, amount: f32) {
        if amount.is_finite() {
            self.amount = amount.clamp(-1.0, 1.0);
        }
    }

    fn ratio(&self) -> f32 {
        (self.amount * SEMITONES / 12.0).exp2()
    }
}

impl FxUnit for PitchShifter {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.line.prepare(sample_rate, BUFFER_SECONDS);
        self.grain = (GRAIN_SECONDS * self.rate).max(2.0);
        self.base = (BASE_SECONDS * self.rate).max(2.0);
        self.reset();
    }

    fn reset(&mut self) {
        self.line.clear();
        self.position = 0.0;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let ratio = self.ratio();
        // The drift per frame, in grains: a ratio of two takes two grains of material for every grain of time.
        let drift = (1.0 - ratio) / self.grain;
        // The first quarter of the knob brings the shifter in, the rest of it moves the pitch: a knob that is both a
        // switch and a pitch control needs a rule, and this one keeps the seam of the mixture out of the middle.
        let wet_target = (self.amount.abs() * 4.0).min(1.0);
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            self.line.push(left, right);

            self.position += drift;
            if self.position >= 1.0 {
                self.position -= 1.0;
            } else if self.position < 0.0 {
                self.position += 1.0;
            }
            let other = if self.position >= 0.5 {
                self.position - 0.5
            } else {
                self.position + 0.5
            };

            // Hann windows half a grain apart sum to one: the tap that is leaving is exactly replaced by the one arriving.
            let weight = 0.5 - 0.5 * (self.position * std::f32::consts::TAU).cos();
            let other_weight = 1.0 - weight;

            let near = self.base + self.position * self.grain;
            let far = self.base + other * self.grain;
            let shaped_left = self.line.read_back_fractional(near, 0) * weight
                + self.line.read_back_fractional(far, 0) * other_weight;
            let shaped_right = self.line.read_back_fractional(near, 1) * weight
                + self.line.read_back_fractional(far, 1) * other_weight;

            self.wet += wet_step;
            out[frame * 2] = left * (1.0 - self.wet) + shaped_left * self.wet;
            out[frame * 2 + 1] = right * (1.0 - self.wet) + shaped_right * self.wet;
        }
        self.wet = wet_target;
    }
}
