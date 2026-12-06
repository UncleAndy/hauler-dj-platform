//! Drive: the deck is pushed into a soft clipper, and the knob decides how hard.
//!
//! The curve is `tanh` (Zölzer, *DAFX*, the non-linear processing chapter): it saturates without the fizz of a hard clip
//! and it is bounded, so the master limiter never meets a surprise. The output is compensated by the gain that was put
//! in, so turning the knob up adds harmonics and *not* loudness — a DJ rides the fader for loudness.

use crate::FxUnit;
use crate::smooth::OnePole;

/// How hard the input is pushed at the far end of the knob.
const DRIVE_FROM: f32 = 1.0;
const DRIVE_TO: f32 = 12.0;
/// The compensation is smoothed so a hand on the knob is a ramp, not a step in level.
const SMOOTH_SECONDS: f32 = 0.020;

/// A soft-clipping drive.
#[derive(Debug, Clone)]
pub struct Drive {
    rate: f32,
    amount: f32,
    gain: OnePole,
    wet: f32,
}

impl Default for Drive {
    fn default() -> Self {
        Self::new()
    }
}

impl Drive {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            gain: OnePole::new(),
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

    fn drive(&self) -> f32 {
        DRIVE_FROM + (DRIVE_TO - DRIVE_FROM) * self.travel()
    }
}

impl FxUnit for Drive {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.gain.set_time(self.rate, SMOOTH_SECONDS);
        self.gain.reset(self.drive());
        self.wet = 0.0;
    }

    fn reset(&mut self) {
        self.gain.reset(self.drive());
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let target = self.drive();
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            let gain = self.gain.process(target);
            // Normalised tanh: the curve is divided by the value it gives at full scale, so the loudness stays and the
            // shape changes. Dividing by the gain instead would quieten the deck as the knob turned (measured: a
            // full-scale tone came out at 0.08 instead of staying at 1.0).
            let norm = gain.tanh().max(1.0e-3);
            let left = (input[frame * 2] * gain).tanh() / norm;
            let right = (input[frame * 2 + 1] * gain).tanh() / norm;
            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + right * self.wet;
        }
        self.wet = wet_target;
    }
}
