//! DSP primitives: the three-band channel EQ (A14) and the biquad underneath it.
//!
//! The rule the whole crate follows: coefficients are computed off the audio callback, and the
//! callback only runs a direct-form biquad. They are computed once per knob position, when the
//! equaliser is built, so a move costs a copy of five numbers. A flat EQ is a bypass, not a
//! multiplication by one.
//!
//! - Backlog task: A14
//! - Requirements: DJP-MIX-002 (the three-band part), DJP-ARCH-006, DJP-NFR-008
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod auto_level;
pub mod biquad;

/// Below this a sample is flushed to zero: the floor of the denormal range, four hundred decibels down, where nothing
/// can be heard and everything costs a hundred times more.
const DENORMAL_FLOOR: f32 = 1.0e-25;

/// The guard every feedback path needs: a filter that rings down into the denormal range keeps the CPU busy on a deck
/// that has already gone silent, and nothing about the sound changes when those samples become zero.
///
/// Flushing to zero is the cheap half of the usual answer (the other half is a tiny direct-current offset that keeps the
/// values normal). It is applied where the state lives, not to the output: a flush on the way out hides the cost instead
/// of removing it.
#[inline]
pub fn flush_denormal(value: f32) -> f32 {
    if value.abs() < DENORMAL_FLOOR {
        0.0
    } else {
        value
    }
}
pub mod eq;
pub mod isolator;
pub mod maximizer;

pub use auto_level::SlowLevel;
pub use biquad::Biquad;
pub use dj_domain::{EQ_BOOST_DB, EQ_CUT_DB, EQ_FLOOR_DB, EqBand, EqGains};
pub use eq::{ChannelEq, Crossover, SILENT_DB, STEP_DB, gain_of_db};
pub use isolator::{Isolator, IsolatorBand};
pub use maximizer::{Maximizer, MaximizerSettings};

/// The knob's ends, re-exported here because this is where a caller looks for them.
///
/// `BOOST` is the DJ cap (+6 dB), `CUT` the ordinary cut (−26 dB) and `FLOOR` the isolator kill
/// (−120 dB). The filter accepts all three; only the knob law decides which end the hand reaches.
pub use dj_domain::{EQ_BOOST_DB as BOOST_DB, EQ_CUT_DB as CUT_DB, EQ_FLOOR_DB as FLOOR_DB};
