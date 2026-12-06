//! Gate: what is below the threshold is taken away, and the knob decides where the threshold sits.
//!
//! An envelope follower with a fast attack and a slower release, and a gain that opens and closes over a few
//! milliseconds (Zölzer, *DAFX*): a gate that steps is a click, and a click in the middle of a set is worse than the
//! noise the gate was there to remove. At the bottom of the knob the gate is open for everything.

use crate::FxUnit;

/// The threshold at the ends of the knob: wide open, then high enough to cut a quiet intro.
const THRESHOLD_OPEN_DB: f32 = -80.0;
const THRESHOLD_CLOSED_DB: f32 = -20.0;
/// How fast the gate's own gain moves: fast enough to catch a note, slow enough not to click.
const OPEN_SECONDS: f32 = 0.002;
const CLOSE_SECONDS: f32 = 0.060;
/// How fast the detector follows the signal.
const DETECT_SECONDS: f32 = 0.001;

fn coefficient(seconds: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * rate).max(1.0)).exp()
}

/// A noise gate.
#[derive(Debug, Clone)]
pub struct Gate {
    rate: f32,
    amount: f32,
    detect: f32,
    open: f32,
    close: f32,
    envelope: f32,
    gain: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            detect: coefficient(DETECT_SECONDS, 48_000.0),
            open: coefficient(OPEN_SECONDS, 48_000.0),
            close: coefficient(CLOSE_SECONDS, 48_000.0),
            envelope: 0.0,
            gain: 1.0,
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

    fn threshold(&self) -> f32 {
        let db = THRESHOLD_OPEN_DB + (THRESHOLD_CLOSED_DB - THRESHOLD_OPEN_DB) * self.travel();
        10f32.powf(db / 20.0)
    }
}

impl FxUnit for Gate {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.detect = coefficient(DETECT_SECONDS, self.rate);
        self.open = coefficient(OPEN_SECONDS, self.rate);
        self.close = coefficient(CLOSE_SECONDS, self.rate);
        self.reset();
    }

    fn reset(&mut self) {
        self.envelope = 0.0;
        self.gain = 1.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let threshold = self.threshold();

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let peak = left.abs().max(right.abs());
            self.envelope += (peak - self.envelope) * self.detect;

            let target = if self.envelope >= threshold { 1.0 } else { 0.0 };
            let coeff = if target > self.gain {
                self.open
            } else {
                self.close
            };
            self.gain += (target - self.gain) * coeff;

            out[frame * 2] = left * self.gain;
            out[frame * 2 + 1] = right * self.gain;
        }
    }
}
