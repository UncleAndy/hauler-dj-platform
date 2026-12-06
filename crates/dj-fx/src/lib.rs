//! Deck effects (DJP-FX-001, DJP-FX-004): one slot per deck, driven by a knob and a switch.
//!
//! Every effect here is written from the standard literature, not tuned by ear, and each module's doc
//! comment names the formula it implements and the source it came from:
//!
//! - biquad coefficients (LPF, HPF, band-pass, all-pass) and the equal-power curves used at every seam —
//!   Robert Bristow-Johnson, *Audio EQ Cookbook*;
//! - parameter smoothing and delay lines — Julius O. Smith III, CCRMA (*Introduction to Digital Filters*,
//!   *Physical Audio Signal Processing*);
//! - the shapes of echo, flanger, phaser and crusher — Udo Zölzer (ed.), *DAFX: Digital Audio Effects*;
//! - denormal and NaN hygiene on the render path — the RT practice the mixer already follows
//!   (DJP-NFR-001, `docs/architecture/rt-contract.md`).
//!
//! The knob is one field, −1.0 … 1.0, and the centre of it is the deck's own signal — no effect at all (owner's
//! request, 25.11). The two ways from the centre are two different effects in the same unit, never one effect read
//! twice: the filter cuts the highs to the left and the lows to the right, the echo is a slapback to the left and a
//! long tail to the right, the crusher takes the level to the left and the time axis to the right. The distance from
//! the centre is how much. `crates/dj-fx/tests/centre.rs` measures both halves of that promise for every unit.
//!
//! The contract is the same as the mixer's: everything is preallocated by [`FxUnit::prepare`], and
//! [`FxUnit::process`] allocates nothing, takes no locks and cannot panic on the audio path.
//!
//! Ownership: dsp (`docs/architecture/crate-map.md`).
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod auto_pan;
pub mod band_pass;
pub mod channel_limiter;
pub mod compressor;
pub mod beat_delay;
pub mod beat_slicer;
pub mod bitcrusher;
pub mod channel_eq_unit;
pub mod chorus;
pub mod comb;
pub mod delay;
pub mod drive;
pub mod echo;
pub mod filter;
pub mod formant;
pub mod frequency_shifter;
pub mod gate;
pub mod filtered_delay;
pub mod isolator_unit;
pub mod flanger;
pub mod noise;
pub mod octaver;
pub mod phaser;
pub mod pingpong;
pub mod pitch_shifter;
pub mod ring_modulator;
pub mod reverse;
pub mod reverb;
pub mod roll;
pub mod sample_rate_reducer;
pub mod stutter;
pub mod stutter_jump;
pub mod tape;
pub mod tape_stop;
pub mod tremolo;
pub mod tilt;
pub mod trance_gate;
pub mod vibrato;
pub mod wavefolder;
pub mod smooth;

pub use auto_pan::AutoPan;
pub use band_pass::BandPass;
pub use channel_limiter::ChannelLimiter;
pub use compressor::Compressor;
pub use beat_delay::BeatDelay;
pub use beat_slicer::BeatSlicer;
pub use bitcrusher::Bitcrusher;
pub use channel_eq_unit::ChannelEqUnit;
pub use chorus::Chorus;
pub use comb::Comb;
pub use dj_domain::{FxKind, FxPatch};
pub use drive::Drive;
pub use echo::Echo;
pub use filter::DjFilter;
pub use filtered_delay::FilteredDelay;
pub use formant::Formant;
pub use frequency_shifter::FrequencyShifter;
pub use gate::Gate;
pub use isolator_unit::IsolatorUnit;
pub use flanger::Flanger;
pub use noise::Noise;
pub use octaver::Octaver;
pub use phaser::Phaser;
pub use pingpong::PingPong;
pub use pitch_shifter::PitchShifter;
pub use ring_modulator::RingModulator;
pub use reverse::Reverse;
pub use reverb::{Reverb, Room};
pub use roll::Roll;
pub use sample_rate_reducer::SampleRateReducer;
pub use stutter::StutterGate;
pub use stutter_jump::StutterJump;
pub use tape::Tape;
pub use tape_stop::TapeStop;
pub use tremolo::Tremolo;
pub use wavefolder::Wavefolder;
pub use tilt::Tilt;
pub use trance_gate::TranceGate;
pub use vibrato::Vibrato;

/// One effect in the deck's slot: it takes the channel's block and writes what the room should hear.
///
/// The block is interleaved stereo at the mixer's sample rate, the same shape the mixer already hands
/// around, so a slot can sit in the strip without a conversion step.
pub trait FxUnit: Send {
    /// Take the sample rate and the largest block that will ever arrive. Buffers are allocated here and
    /// only here: after this call the effect must not allocate (DJP-NFR-001).
    fn prepare(&mut self, sample_rate: f32, max_frames: usize);

    /// Forget everything that outlives a block: delay lines, filter state, oscillator phase.
    ///
    /// Called when the effect is switched away from, so the next switch-on starts clean instead of
    /// replaying a tail from a minute ago.
    fn reset(&mut self);

    /// Process `frames` interleaved stereo frames from `input` into `out`.
    ///
    /// `input` and `out` may be the same length or longer; only `frames * 2` samples are read and
    /// written. The mixer keeps them apart so that the dry signal is still available for the crossfade
    /// when an effect is switched on or off.
    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize);

    /// The switch, for effects whose behaviour depends on *when* it went down rather than on the audio alone.
    ///
    /// A roll is the case: it captures the beat fraction that is playing at this moment and freezes it, so it has
    /// to be told that the switch closed. Everything else keeps the default, which does nothing.
    fn engage(&mut self, on: bool) {
        let _ = on;
    }

    /// How much later than the input this effect's output arrives, in frames.
    ///
    /// The lookahead limiter already delays the master bus; an effect that delays as well has to say so,
    /// or the monitoring bus and the room drift apart (DJP-FX-004 asks for a latency report).
    fn latency_frames(&self) -> usize {
        0
    }
}

/// The slot with nothing in it: the signal passes through untouched.
///
/// It exists so that the mixer's slot has a defined occupant before any effect is written, and so that
/// "the effect is off" has exactly one meaning on the render path — the same samples in and out.
#[derive(Debug, Default, Clone, Copy)]
pub struct Dry;

impl FxUnit for Dry {
    fn prepare(&mut self, _sample_rate: f32, _max_frames: usize) {}

    fn reset(&mut self) {}

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        out[..samples].copy_from_slice(&input[..samples]);
    }
}
