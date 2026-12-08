//! Tilt: the low end and the high end move in opposite directions, so the deck leans one way or the other.
//!
//! Two shelves from the cookbook (Robert Bristow-Johnson, *Audio EQ Cookbook*) — a low shelf and a high shelf — driven
//! with opposite gains: turning the knob one way lifts the bottom and drops the top, the other way does the reverse.
//! A tilt is not a tone control on one end; it is the balance of the whole spectrum, which is what a DJ reaches for when
//! a track was mastered in a different room.

use crate::FxUnit;
use crate::smooth::OnePole;
use dj_dsp::Biquad;

/// How far the two ends of the spectrum move apart at the far end of the knob.
const TILT_DB: f32 = 9.0;
const LOW_CORNER_HZ: f32 = 250.0;
const HIGH_CORNER_HZ: f32 = 4_000.0;

/// A tilt filter: low shelf and high shelf, pulled apart by the knob.
#[derive(Debug, Clone)]
pub struct Tilt {
    rate: f32,
    amount: f32,
    low: [Biquad; 2],
    high: [Biquad; 2],
    tilt: OnePole,
    wet: f32,
}

impl Default for Tilt {
    fn default() -> Self {
        Self::new()
    }
}

impl Tilt {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            low: [
                Biquad::from_coefficients(1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
                Biquad::from_coefficients(1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
            ],
            high: [
                Biquad::from_coefficients(1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
                Biquad::from_coefficients(1.0, 0.0, 0.0, 1.0, 0.0, 0.0),
            ],
            tilt: OnePole::new(),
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

    /// The gains of the two shelves: equal and opposite, so the middle stays where it is.
    fn gains_db(&self) -> (f32, f32) {
        // Turning the knob up leans the deck brighter: the top comes up, the bottom goes down by the same amount, so
        // the middle of the spectrum stays where it was.
        let lean = self.amount * TILT_DB;
        (-lean, lean)
    }

    fn tune(&mut self, low_db: f32, high_db: f32) {
        let rate = f64::from(self.rate);
        let omega = std::f64::consts::TAU * f64::from(LOW_CORNER_HZ) / rate;
        let (sin, cos) = (omega.sin(), omega.cos());
        let alpha = sin / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a = 10f64.powf(f64::from(low_db) / 40.0);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        self.low[0].set_coefficients(
            a * ((a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha,
        );
        self.low[1].set_coefficients(
            a * ((a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha,
        );

        let omega = std::f64::consts::TAU * f64::from(HIGH_CORNER_HZ) / rate;
        let (sin, cos) = (omega.sin(), omega.cos());
        let alpha = sin / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a = 10f64.powf(f64::from(high_db) / 40.0);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        for shelf in &mut self.high {
            shelf.set_coefficients(
                a * ((a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                a * ((a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha),
                (a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha,
                2.0 * ((a - 1.0) - (a + 1.0) * cos),
                (a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha,
            );
        }
    }
}

impl FxUnit for Tilt {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.tilt.set_time(self.rate, 0.030);
        self.reset();
    }

    fn reset(&mut self) {
        for shelf in &mut self.low {
            shelf.reset();
        }
        for shelf in &mut self.high {
            shelf.reset();
        }
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let (low_db, high_db) = self.gains_db();
        self.tune(low_db, high_db);
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;

        for frame in 0..samples / 2 {
            let mut left = input[frame * 2];
            let mut right = input[frame * 2 + 1];
            left = self.high[0].process(self.low[0].process(left));
            right = self.high[1].process(self.low[1].process(right));
            self.wet += wet_step;
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + right * self.wet;
        }
        self.wet = wet_target;
    }
}
