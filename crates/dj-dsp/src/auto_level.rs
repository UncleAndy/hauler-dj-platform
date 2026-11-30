//! A slow automatic level control for the master bus.
//!
//! This is not a compressor and not a limiter. It measures the master's level over seconds and moves
//! one gain towards a target, so a set keeps a similar loudness while the DJ rides faders. It is
//! deliberately slow — the measure takes eight seconds and the gain moves over two — and bounded to
//! three decibels either way: an automatic level that is heard is a fault, and one that can undo the
//! DJ's hand in the mix is a worse fault.
//!
//! What it is **not**: a histogram of the level equalised onto a target distribution (US9350312B1).
//! It is one RMS follower and one gain; there is no source histogram, no target histogram and no
//! mapping between them. See `docs/adr/0014-master-processing-patent-chart.md`.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

/// Level the master is held near, in dBFS RMS, when the control is on.
///
/// The per-track auto gain matches files at −15,1 dBFS RMS each; two of them sum to about −12, so the
/// target is the level a two-track mix already stands at, and the control has nothing to do until the
/// mix drifts away from it.
pub const TARGET_RMS_DB: f32 = -12.0;

/// Largest correction in either direction, in decibels.
pub const MAX_CORRECTION_DB: f32 = 3.0;

/// How close to the target counts as close enough: inside this band the gain does not move at all.
pub const DEADBAND_DB: f32 = 0.5;

/// Time constant of the level measurement, in seconds.
pub const MEASURE_SECONDS: f32 = 8.0;

/// Time constant of the gain, in seconds.
pub const GAIN_SECONDS: f32 = 2.0;

/// Below this the block is silence and teaches the measurement nothing, in dBFS.
pub const SILENCE_DB: f32 = -60.0;

fn coefficient(seconds: f32, frames: usize, sample_rate: f32) -> f32 {
    if seconds <= 0.0 || sample_rate <= 0.0 {
        return 1.0;
    }
    let tau = seconds * sample_rate;
    1.0 - (-(frames as f32) / tau).exp()
}

/// A slow RMS follower with one bounded gain.
#[derive(Debug)]
pub struct SlowLevel {
    sample_rate: f32,
    /// Measured level, smoothed, in dBFS.
    level_db: f32,
    /// Correction in force, in dB.
    gain_db: f32,
    /// Linear gain the last block ended at: where the next ramp starts.
    last_linear: f32,
    /// Whether the loop is switched on; off lets the gain walk home to unity.
    active: bool,
}

impl SlowLevel {
    /// A control that is switched off: it passes the signal and measures nothing until asked to.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(1) as f32,
            level_db: TARGET_RMS_DB,
            gain_db: 0.0,
            last_linear: 1.0,
            active: false,
        }
    }

    /// Switch the loop on or off. Off is not a hard bypass of the gain: it walks home to unity over its
    /// own time constant, so switching it off is not a step in the sound.
    pub fn set_active(&mut self, on: bool) {
        self.active = on;
    }

    /// Whether the loop is on.
    #[must_use]
    pub fn active(&self) -> bool {
        self.active
    }

    /// The correction in force, in decibels (0 = none).
    #[must_use]
    pub fn gain_db(&self) -> f32 {
        self.gain_db
    }

    /// Forget the history, as after a stop or a device change.
    pub fn reset(&mut self) {
        self.level_db = TARGET_RMS_DB;
        self.gain_db = 0.0;
        self.last_linear = 1.0;
    }

    /// Measure one interleaved stereo block and apply the correction in place.
    ///
    /// Returns the correction the block ran at, in decibels, for the report.
    pub fn process(&mut self, block: &mut [f32], frames: usize) -> f32 {
        let frames = frames.min(block.len() / 2);
        if frames == 0 {
            return self.gain_db;
        }
        // The level of this block, in dBFS RMS. A silent block teaches nothing: boosting silence would
        // wind the gain up to its limit and then drop it the moment the music returns.
        let mut sum = 0.0f64;
        for sample in &block[..frames * 2] {
            let value = f64::from(*sample);
            sum += value * value;
        }
        let mean = sum / (frames * 2) as f64;
        let block_db = if mean > 0.0 {
            10.0 * mean.log10() as f32
        } else {
            SILENCE_DB - 20.0
        };
        if block_db > SILENCE_DB {
            let level_step = coefficient(MEASURE_SECONDS, frames, self.sample_rate);
            self.level_db += (block_db - self.level_db) * level_step;
        }

        let target_db = if self.active && self.level_db > SILENCE_DB {
            let error =
                (TARGET_RMS_DB - self.level_db).clamp(-MAX_CORRECTION_DB, MAX_CORRECTION_DB);
            if error.abs() <= DEADBAND_DB {
                self.gain_db
            } else {
                error
            }
        } else {
            0.0
        };
        let gain_step = coefficient(GAIN_SECONDS, frames, self.sample_rate);
        self.gain_db += (target_db - self.gain_db) * gain_step;
        if !self.active && self.gain_db.abs() < 0.01 {
            self.gain_db = 0.0;
        }

        // One linear interpolation across the block: a step of gain at a block boundary is a click, and
        // the difference between ramping in dB and in amplitude over one block is under a hundredth of
        // a decibel.
        let to = 10f32.powf(self.gain_db / 20.0);
        let from = self.last_linear;
        let step = (to - from) / frames as f32;
        for frame in 0..frames {
            let gain = from + step * (frame as f32 + 1.0);
            block[frame * 2] *= gain;
            block[frame * 2 + 1] *= gain;
        }
        self.last_linear = to;
        self.gain_db
    }
}
