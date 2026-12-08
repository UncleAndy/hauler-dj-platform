//! The tremolo unit: Airwindows `Tremolo` at the speed this unit has always run at.
//!
//! Its two knobs, read from the loop: `A` sets the sweep (`speedAmount = A^4`, then `speed = (0.0001 + speedAmount/1000)
//! / overallscale` radians per sample, one cycle per half turn of the sweep), and `B` sets the depth. The law was checked
//! against measurement: at 0.25 / 0.50 / 0.75 the formula gives 1.46 / 2.28 / 5.85 Hz and the measured level movement
//! was 1.46 / 2.29 / 5.86 Hz.
//!
//! So the speed knob is computed backwards from the frequency this unit always had (4.5 Hz), and the platform's one knob
//! goes to the depth.

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

/// The speed this unit has always run at.
const RATE_HZ: f32 = 4.5;
/// The depth either side of the knob.
const DEPTH_FROM: f32 = 0.10;
const DEPTH_TO: f32 = 0.95;

/// The `A` that gives `hertz` at this sample rate: the inverse of the library's own sweep law.
fn speed_knob(hertz: f32, sample_rate: f32) -> f32 {
    let overallscale = sample_rate / 44_100.0;
    // One cycle is a half turn of the sweep, so the sweep advances by half a turn per cycle.
    let sweep_per_sample = hertz * std::f32::consts::PI / sample_rate;
    let amount = (sweep_per_sample * overallscale - 0.0001) * 1_000.0;
    amount.max(0.0).powf(0.25).clamp(0.0, 1.0)
}

/// A tremolo.
pub struct Tremolo {
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    left: Vec<f32>,
    right: Vec<f32>,
    /// Whether the unit has been fed anything yet: the library keeps a floor of its own, and a unit that has never heard
    /// the deck has to be silent.
    seen_signal: bool,
}

impl std::fmt::Debug for Tremolo {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Tremolo")
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
}

impl Default for Tremolo {
    fn default() -> Self {
        Self::new()
    }
}

impl Tremolo {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            effect: AirwindowsEffect::tremolo(48_000.0),
            left: Vec::new(),
            right: Vec::new(),
            seen_signal: false,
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

    fn apply(&mut self) {
        let travel = self.travel();
        self.effect.set_parameter(0, speed_knob(RATE_HZ, self.rate));
        self.effect
            .set_parameter(1, DEPTH_FROM + (DEPTH_TO - DEPTH_FROM) * travel);
    }
}

impl FxUnit for Tremolo {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::tremolo(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::tremolo(self.rate as f64);
        self.apply();
        self.seen_signal = false;
        for sample in &mut self.left {
            *sample = 0.0;
        }
        for sample in &mut self.right {
            *sample = 0.0;
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 || frames == 0 {
            return;
        }
        let frames = samples / 2;
        if self.left.len() < frames {
            self.left.resize(frames, 0.0);
            self.right.resize(frames, 0.0);
        }
        self.apply();
        for frame in 0..frames {
            self.left[frame] = input[frame * 2];
            self.right[frame] = input[frame * 2 + 1];
            if input[frame * 2].abs() > 1.0e-6 || input[frame * 2 + 1].abs() > 1.0e-6 {
                self.seen_signal = true;
            }
        }
        self.effect.process(&mut self.left, &mut self.right, frames);
        for frame in 0..frames {
            let left = if self.seen_signal {
                dj_dsp::flush_denormal(self.left[frame])
            } else {
                0.0
            };
            let right = if self.seen_signal {
                dj_dsp::flush_denormal(self.right[frame])
            } else {
                0.0
            };
            out[frame * 2] = left;
            out[frame * 2 + 1] = right;
        }
    }
}
