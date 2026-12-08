//! Band-pass: only a band of the deck survives, and the knob chooses where the band sits.
//!
//! The biquad is the cookbook's constant-skirt band-pass (Robert Bristow-Johnson, *Audio EQ Cookbook*), with a Q high
//! enough to be heard as a filter rather than as a tone control. The centre is smoothed over 30 ms and the coefficients
//! are recomputed once per block: a hand sweeping the knob must move the band, not step it.

use crate::FxUnit;
use crate::smooth::OnePole;
use dj_dsp::Biquad;

const CENTRE_LOW_HZ: f32 = 180.0;
const CENTRE_HIGH_HZ: f32 = 7_000.0;
const Q: f32 = 4.0;
/// The band-pass loses power at its own centre (a constant-skirt biquad is −6 dB there), so the wet path is scaled to
/// unity at the centre — otherwise turning the knob up would also turn the deck down.
const CENTRE_MAKEUP: f32 = 2.0;

/// A resonant band-pass on the knob.
#[derive(Debug, Clone)]
pub struct BandPass {
    rate: f32,
    amount: f32,
    band: [Biquad; 2],
    centre: OnePole,
    wet: f32,
}

impl Default for BandPass {
    fn default() -> Self {
        Self::new()
    }
}

impl BandPass {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            band: [
                Biquad::from_coefficients(1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
                Biquad::from_coefficients(1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
            ],
            centre: OnePole::new(),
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

    fn centre_hz(&self) -> f32 {
        let t = if self.amount < 0.0 {
            1.0 - self.travel()
        } else {
            self.travel()
        };
        CENTRE_LOW_HZ * (CENTRE_HIGH_HZ / CENTRE_LOW_HZ).powf(t)
    }

    fn tune(&mut self, centre_hz: f32) {
        let omega = std::f64::consts::TAU * f64::from(centre_hz.clamp(20.0, self.rate * 0.45))
            / f64::from(self.rate);
        let alpha = omega.sin() / (2.0 * f64::from(Q));
        // Constant skirt: b0 = alpha, b2 = −alpha, b1 = 0, a0 = 1 + alpha.
        for band in &mut self.band {
            band.set_coefficients(
                alpha,
                0.0,
                -alpha,
                1.0 + alpha,
                -2.0 * omega.cos(),
                1.0 - alpha,
            );
        }
    }
}

impl FxUnit for BandPass {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.centre.set_time(self.rate, 0.030);
        self.reset();
    }

    fn reset(&mut self) {
        self.band[0].reset();
        self.band[1].reset();
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        self.tune(self.centre_hz());

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let banded_left = self.band[0].process(left) * CENTRE_MAKEUP;
            let banded_right = self.band[1].process(right) * CENTRE_MAKEUP;
            self.wet += wet_step;
            out[frame * 2] = left * (1.0 - self.wet) + banded_left * self.wet;
            out[frame * 2 + 1] = right * (1.0 - self.wet) + banded_right * self.wet;
        }
        self.wet = wet_target;
    }
}
