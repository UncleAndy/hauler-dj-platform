//! Isolator: the three-way crossover with a kill on the ends, reachable from the effect slot.
//!
//! The crossover is the mixer's own (`dj_dsp::Isolator`, the same split the channel isolator uses), so the effect cannot
//! split the spectrum somewhere else than the strip does. The knob kills: turning it one way takes the lows away, the
//! other way takes the highs, and the middle never moves. A kill is a gain of zero, not a filter — the point is that at
//! the end of the knob that band is *gone*, not turned down.

use crate::FxUnit;
use dj_dsp::Isolator;

/// The band gains at the ends of the knob: one end silent, the other at unity.
const KILL_GAIN: f32 = 0.0;
const UNITY_GAIN: f32 = 1.0;
/// How fast the kill moves: a hand on the knob is a ramp, and a step on a bass band is a thump.
const SMOOTH_SECONDS: f32 = 0.020;

/// The isolator as an effect.
#[derive(Debug)]
pub struct IsolatorUnit {
    rate: f32,
    amount: f32,
    isolator: Isolator,
    gains: [f32; 3],
    wet: f32,
}

impl IsolatorUnit {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            isolator: Isolator::new(48_000.0, Default::default()),
            gains: [UNITY_GAIN; 3],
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

    /// The band gains for the knob: negative kills the lows, positive kills the highs, and the middle is never touched.
    fn wanted_gains(&self) -> [f32; 3] {
        let kill = self.travel();
        let dead = UNITY_GAIN + (KILL_GAIN - UNITY_GAIN) * kill;
        if self.amount < 0.0 {
            [dead, UNITY_GAIN, UNITY_GAIN]
        } else {
            [UNITY_GAIN, UNITY_GAIN, dead]
        }
    }
}

impl Default for IsolatorUnit {
    fn default() -> Self {
        Self::new()
    }
}

impl FxUnit for IsolatorUnit {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.isolator = Isolator::new(f64::from(self.rate), Default::default());
        self.gains = [UNITY_GAIN; 3];
        self.wet = 0.0;
    }

    fn reset(&mut self) {
        self.isolator = Isolator::new(f64::from(self.rate), Default::default());
        self.gains = [UNITY_GAIN; 3];
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        // The gains are moved towards the knob once per block: rebuilding a crossover per sample is not affordable,
        // and a kill that steps would thump.
        let wanted = self.wanted_gains();
        let step = frames as f32 / (SMOOTH_SECONDS * self.rate).max(1.0);
        let mut moved = false;
        // The index walks `gains` and `wanted` together: a plain range keeps the pairing visible.
        #[allow(clippy::needless_range_loop)]
        for band in 0..3 {
            let next = self.gains[band] + (wanted[band] - self.gains[band]).clamp(-step, step);
            if (next - self.gains[band]).abs() > 1.0e-4 {
                self.gains[band] = next;
                moved = true;
            }
        }
        if moved {
            self.isolator
                .set_gains(self.gains[0], self.gains[1], self.gains[2]);
        }

        out[..samples].copy_from_slice(&input[..samples]);
        self.isolator.process(&mut out[..samples]);
        // The crossover lives in dj-signalsmith-sys: the guard sits on the boundary for the same reason as in the
        // equaliser unit — what leaves this block is what the master limiter has to carry.
        for sample in &mut out[..samples] {
            *sample = dj_dsp::flush_denormal(*sample);
        }

        let wet = self.travel();
        for index in 0..samples {
            out[index] = dj_dsp::flush_denormal(input[index] * (1.0 - wet) + out[index] * wet);
        }
        self.wet = wet;
    }
}
