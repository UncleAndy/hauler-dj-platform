//! Channel EQ: the deck's own three-band equaliser, reachable from the effect slot with one knob.
//!
//! The bands are the mixer's (`dj_dsp::ChannelEq`, the same crossover and the same laws the channel strip uses), so the
//! effect is not a second equaliser with its own idea of where the bands meet: it is the one the DJ already trusts,
//! driven by one hand. The knob moves the middle band — the fullness of the track — and leaves the ends alone; that is
//! the single decision this wrapper makes.

use crate::FxUnit;
use dj_dsp::{ChannelEq, EqGains};

/// How far the middle band moves at the far end of the knob.
const MID_DB: f32 = 9.0;
/// How fast the band is allowed to move: a hand on the knob must be a ramp, not a step.
const SMOOTH_SECONDS: f32 = 0.030;

/// The channel equaliser as an effect.
#[derive(Debug)]
pub struct ChannelEqUnit {
    rate: f32,
    amount: f32,
    eq: ChannelEq,
    /// The gain the bands are set to, so the smoothing is done here and not by re-tuning per sample.
    mid_db: f32,
    wet: f32,
}

impl ChannelEqUnit {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            eq: ChannelEq::new(48_000.0),
            mid_db: 0.0,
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

    fn tune(&mut self, mid_db: f32) {
        self.eq.set_gains(EqGains {
            low_db: 0.0,
            mid_db,
            high_db: 0.0,
        });
    }
}

impl Default for ChannelEqUnit {
    fn default() -> Self {
        Self::new()
    }
}

impl FxUnit for ChannelEqUnit {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.eq = ChannelEq::new(f64::from(self.rate));
        self.mid_db = 0.0;
        self.wet = 0.0;
        self.tune(0.0);
    }

    fn reset(&mut self) {
        self.eq = ChannelEq::new(f64::from(self.rate));
        self.mid_db = 0.0;
        self.wet = 0.0;
        self.tune(0.0);
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wet_target = self.travel();
        if (wet_target - self.wet).abs() < 1.0e-4 {
            self.wet = wet_target;
        }
        // The band is retuned once per block, and only when it has actually moved: `set_gains` rebuilds coefficients.
        let wanted_db = self.amount * MID_DB;
        let step = frames as f32 / (SMOOTH_SECONDS * self.rate).max(1.0);
        let move_by = (wanted_db - self.mid_db).clamp(-MID_DB * step, MID_DB * step);
        if move_by.abs() > 1.0e-3 {
            self.mid_db += move_by;
            self.tune(self.mid_db);
        }

        out[..samples].copy_from_slice(&input[..samples]);
        self.eq.process(&mut out[..samples]);
        // The filter state lives in dj-signalsmith-sys, where this crate cannot reach it. The guard therefore sits on the
        // boundary: a denormal that leaves here would be carried by the master limiter, and that is the stage where the
        // cost is paid for the whole mix. The decay *inside* the library is a separate matter and is not fixed by this.
        for sample in &mut out[..samples] {
            *sample = dj_dsp::flush_denormal(*sample);
        }
        // The dry path stays available for the mix: the wrapper is an insert, and the knob decides how much of the
        // equalised deck is heard.
        let wet = self.wet;
        for index in 0..samples {
            out[index] = dj_dsp::flush_denormal(input[index] * (1.0 - wet) + out[index] * wet);
        }
        self.wet = wet_target;
    }
}
