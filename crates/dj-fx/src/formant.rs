//! Formant: the deck is pushed through the resonances of a mouth, and the knob walks between vowels.
//!
//! Three peaking filters at the first three formants (Peterson & Barney's vowel measurements are the source of the
//! numbers; the cookbook's peaking EQ, Bristow-Johnson, supplies the shape). The knob is discrete on purpose: a vowel is a
//! place, not a slope, so it steps through A, E, I, O, U as it turns, and each step is smoothed over 40 ms so the step
//! cannot click.

use crate::FxUnit;
use crate::smooth::OnePole;
use dj_dsp::Biquad;

/// The first three formants of the five vowels, in hertz: A, E, I, O, U.
const VOWELS: [[f32; 3]; 5] = [
    [800.0, 1_150.0, 2_900.0],
    [400.0, 1_600.0, 2_700.0],
    [350.0, 1_700.0, 2_700.0],
    [450.0, 800.0, 2_830.0],
    [325.0, 700.0, 2_530.0],
];
/// How much the resonances lift their bands.
const FORMANT_GAIN_DB: f32 = 14.0;
/// How narrow each resonance is.
const FORMANT_Q: f32 = 7.0;
const SMOOTH_SECONDS: f32 = 0.040;

/// A vowel formant filter.
#[derive(Debug, Clone)]
pub struct Formant {
    rate: f32,
    amount: f32,
    bands: [[Biquad; 2]; 3],
    vowel: OnePole,
    wet: f32,
}

impl Default for Formant {
    fn default() -> Self {
        Self::new()
    }
}

impl Formant {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            bands: [[Biquad::from_coefficients(1.0, 0.0, 0.0, 1.0, 0.0, 0.0); 2]; 3],
            vowel: OnePole::new(),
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

    /// How far the effect is in: the first tenth of the knob brings it in, the rest walks the vowels. One knob cannot be
    /// both a switch and a selector without a rule like this one, and a vowel that only arrives at a quarter turn would
    /// leave the first quarter of the knob silent.
    fn wet_target(&self) -> f32 {
        (self.travel() * 10.0).min(1.0)
    }

    /// The vowel the knob is standing on, as a fraction 0 … 4.
    fn vowel_position(&self) -> f32 {
        let walked = ((self.travel() - 0.1) / 0.9).clamp(0.0, 1.0);
        walked * (VOWELS.len() - 1) as f32
    }

    fn tune(&mut self, position: f32) {
        let low = position.floor().clamp(0.0, (VOWELS.len() - 1) as f32) as usize;
        let high = (low + 1).min(VOWELS.len() - 1);
        let blend = (position - low as f32).clamp(0.0, 1.0);
        let mut centres = [0.0f32; 3];
        for band in 0..3 {
            centres[band] = VOWELS[low][band] + (VOWELS[high][band] - VOWELS[low][band]) * blend;
        }

        let rate = f64::from(self.rate);
        // The index reads `centres` several times in one pass: a plain range is clearer than three zipped iterators.
        #[allow(clippy::needless_range_loop)]
        for band in 0..3 {
            let omega = std::f64::consts::TAU * f64::from(centres[band]) / rate;
            let alpha = omega.sin() / (2.0 * f64::from(FORMANT_Q));
            let a = 10f64.powf(f64::from(FORMANT_GAIN_DB) / 40.0);
            // Peaking EQ: the boost sits exactly on the formant and the rest of the spectrum is left alone.
            let b0 = 1.0 + alpha * a;
            let b1 = -2.0 * omega.cos();
            let b2 = 1.0 - alpha * a;
            let a0 = 1.0 + alpha / a;
            let a1 = -2.0 * omega.cos();
            let a2 = 1.0 - alpha / a;
            for ear in 0..2 {
                self.bands[band][ear].set_coefficients(b0, b1, b2, a0, a1, a2);
            }
        }
    }
}

impl FxUnit for Formant {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.vowel.set_time(self.rate, SMOOTH_SECONDS);
        self.reset();
    }

    fn reset(&mut self) {
        for band in &mut self.bands {
            for ear in band {
                ear.reset();
            }
        }
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wanted = self.vowel_position();
        self.vowel.advance(wanted, frames);
        self.tune(self.vowel.value());
        let wet_target = self.wet_target();
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            let mut left = input[frame * 2];
            let mut right = input[frame * 2 + 1];
            for band in &mut self.bands {
                left = band[0].process(left);
                right = band[1].process(right);
            }
            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + right * self.wet;
        }
        self.wet = wet_target;
    }
}
