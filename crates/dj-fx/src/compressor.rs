//! The compressor unit: Airwindows `Pressure6`.
//!
//! Two knobs, read from the source: `A` sets the threshold and the release together (`threshold = 1 - (A*0.9)^3`,
//! `adjSpd = (A*92 + 92) * overallscale`), and `B` is the mix at nine tenths. The platform's one knob is that first
//! knob, and the mix is held wide: a compressor that blends the dry signal back is not compressing.
//!
//! Measured before wiring, `ButterComp2` did not lower the crest of a bursting signal (2.788 out against 2.720 in).

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

fn apply(effect: &mut AirwindowsEffect, travel: f32) {
    let travel = travel.clamp(0.0, 1.0);
    // The knob walks the threshold from almost nothing to a real squeeze. The library's own law was steep at the start
    // and flat at the end, which on the ear read as "nothing, then a dip in volume".
    effect.set_parameter(0, 0.35 + 0.6 * travel);
    // Full wet: the library scales its own mix by 0.9, so 1 / 0.9 is the value that leaves no dry path behind.
    effect.set_parameter(1, 1.0 / 0.9);
}

/// A compressor.
pub struct Compressor {
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    left: Vec<f32>,
    right: Vec<f32>,
    seen_signal: bool,
}

impl std::fmt::Debug for Compressor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Compressor")
            .field("amount", &self.amount)
            .finish_non_exhaustive()
    }
}

impl Default for Compressor {
    fn default() -> Self {
        Self::new()
    }
}

impl Compressor {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            effect: AirwindowsEffect::pressure6(48_000.0),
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
        apply(&mut self.effect, travel);
    }
}

impl FxUnit for Compressor {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::pressure6(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::pressure6(self.rate as f64);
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
        // A compressor lowers the peaks; without making that level back up the effect reads as the volume dropping
        // every now and then. Three decibels at the far end of the travel, none at the near end: six pushed the peaks past full scale.
        let makeup = 10.0f32.powf((3.0 * self.travel()) / 20.0);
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
            out[frame * 2] = left * makeup;
            out[frame * 2 + 1] = right * makeup;
        }
    }
}
