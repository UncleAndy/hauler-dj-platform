//! The auto-pan unit: Airwindows `AutoPan` at the speed this unit has always run at.
//!
//! Its knobs, read from the loop: `A` is the drift (`drift = A^4 * 0.01 / overallscale`, and the sweep advances by
//! `oldfpd * drift` per sample, where `oldfpd` is a slowly wandering number near 0.43), `B` is the starting offset, `C`
//! is the pan law, `D` is the mix. The speed therefore depends on that wandering number, so it is computed from the
//! average 0.43 and is a little looser than the tremolo's law - it is movement, not a grid.
//!
//! The platform's one knob goes to the mix, and the depth of the pan follows it in the pan law.

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

/// The speed this unit has always run at.
const RATE_HZ: f32 = 0.35;
/// The average of the library's wandering drift number, used to invert its law.
const AVERAGE_DRIFT: f32 = 0.43;

/// The `A` that gives `hertz` at this sample rate.
fn speed_knob(hertz: f32, sample_rate: f32) -> f32 {
    let overallscale = sample_rate / 44_100.0;
    let drift = hertz * std::f32::consts::TAU / (AVERAGE_DRIFT * sample_rate);
    let quartic = drift * overallscale / 0.01;
    quartic.max(0.0).powf(0.25).clamp(0.0, 1.0)
}

/// An auto-pan.
pub struct AutoPan {
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    left: Vec<f32>,
    right: Vec<f32>,
    /// Whether the unit has been fed anything yet: the library keeps a floor of its own, and a unit that has never heard
    /// the deck has to be silent.
    seen_signal: bool,
}

impl std::fmt::Debug for AutoPan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AutoPan")
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
}

impl Default for AutoPan {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoPan {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            effect: AirwindowsEffect::autopan(48_000.0),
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
        // The starting offset, at an edge rather than in the middle: started halfway round, the two sides are equal for
        // the first fraction of a second, and a pan that begins in mono is not a pan. Measured against the wave test,
        // which listens to the first sixty milliseconds.
        self.effect.set_parameter(1, 0.75);
        // The pan law: at rest the sides are already apart, at full travel the law opens.
        self.effect.set_parameter(2, 0.50 - 0.30 * travel);
        self.effect.set_parameter(3, travel);
    }
}

impl FxUnit for AutoPan {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::autopan(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::autopan(self.rate as f64);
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
