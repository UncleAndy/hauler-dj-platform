//! The deck's effect slot: seven units, one of them audible, and a switch that fades rather than steps.
//!
//! The slot sits at the head of the channel strip, before the trim, so what the DJ hears in the headphones is what
//! the effect does (monitoring is taken after the trim, which is after this), and the fader still decides how much of
//! it reaches the room (DJP-FX-003: insert).
//!
//! All seven units exist from the moment the mixer is prepared: switching between them moves an index, it does not
//! allocate, and it cannot fail on the audio path. Switching fades the dry signal out and the new one in over 20 ms —
//! the same reason the crossfader ramps: a step in gain is a click, and a click on the master is the one thing a DJ
//! never forgives.

use dj_domain::{FxKind, FxPatch};
use dj_fx::{
    AutoPan, BandPass, BeatDelay, BeatSlicer, Bitcrusher, ChannelEqUnit, ChannelLimiter, Chorus, Comb,
    Compressor, DjFilter, Drive, Echo, FilteredDelay, Flanger, Formant, FrequencyShifter, FxUnit, Gate,
    IsolatorUnit, Noise, Octaver, Phaser, PingPong, PitchShifter, Reverse, Reverb, RingModulator, Roll,
    Room, SampleRateReducer, StutterGate, StutterJump, Tape, TapeStop, Tilt, TranceGate, Tremolo,
    Vibrato, Wavefolder,
};

/// How long the switch takes to fade one way or the other.
const SWITCH_SECONDS: f32 = 0.020;

/// The seven units, indexable by the kind the protocol names.
///
/// The variants differ in size on purpose: the echo and the roll own seconds of delay line, the crusher owns nothing.
/// They are allocated once per strip and live in the rack, so the enum is big and never moved on the render path —
/// boxing them would trade that for a pointer hop per block, which is the wrong trade here.
#[allow(clippy::large_enum_variant)]
enum Unit {
    Filter(DjFilter),
    Echo(Echo),
    Roll(Roll),
    Flanger(Flanger),
    Phaser(Phaser),
    Crusher(Bitcrusher),
    Noise(Noise),
    PingPong(PingPong),
    Tape(Tape),
    Filtered(FilteredDelay),
    Beat(BeatDelay),
    Stutter(StutterGate),
    Bandpass(BandPass),
    Comb(Comb),
    Tilt(Tilt),
    Eq(ChannelEqUnit),
    Isolator(IsolatorUnit),
    Drive(Drive),
    Reducer(SampleRateReducer),
    Folder(Wavefolder),
    Compressor(Compressor),
    Gate(Gate),
    Limiter(ChannelLimiter),
    Chorus(Chorus),
    Tremolo(Tremolo),
    Pan(AutoPan),
    Vibrato(Vibrato),
    Ring(RingModulator),
    Shifter(FrequencyShifter),
    Formant(Formant),
    Trance(TranceGate),
    Slicer(BeatSlicer),
    Reverse(Reverse),
    Stop(TapeStop),
    Jump(StutterJump),
    Plate(Reverb),
    Hall(Reverb),
    Room(Reverb),
    Pitch(PitchShifter),
    Octaver(Octaver),
}

fn index_of(kind: FxKind) -> usize {
    match kind {
        FxKind::Filter => 0,
        FxKind::Echo => 1,
        FxKind::Roll => 2,
        FxKind::Flanger => 3,
        FxKind::Phaser => 4,
        FxKind::Bitcrusher => 5,
        FxKind::Noise => 6,
        FxKind::PingPong => 7,
        FxKind::Tape => 8,
        FxKind::FilteredDelay => 9,
        FxKind::BeatDelay => 10,
        FxKind::StutterGate => 11,
        FxKind::BandPass => 12,
        FxKind::Comb => 13,
        FxKind::Tilt => 14,
        FxKind::ChannelEq => 15,
        FxKind::Isolator => 16,
        FxKind::Drive => 17,
        FxKind::SampleRateReducer => 18,
        FxKind::Wavefolder => 19,
        FxKind::Compressor => 20,
        FxKind::Gate => 21,
        FxKind::ChannelLimiter => 22,
        FxKind::Chorus => 23,
        FxKind::Tremolo => 24,
        FxKind::AutoPan => 25,
        FxKind::Vibrato => 26,
        FxKind::RingModulator => 27,
        FxKind::FrequencyShifter => 28,
        FxKind::Formant => 29,
        FxKind::TranceGate => 30,
        FxKind::BeatSlicer => 31,
        FxKind::Reverse => 32,
        FxKind::TapeStop => 33,
        FxKind::StutterJump => 34,
        FxKind::Plate => 35,
        FxKind::Hall => 36,
        FxKind::Room => 37,
        FxKind::PitchShifter => 38,
        FxKind::Octaver => 39,
    }
}

impl Unit {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        match self {
            Unit::Filter(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Echo(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Roll(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Flanger(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Phaser(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Crusher(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Noise(unit) => unit.prepare(sample_rate, max_frames),
            Unit::PingPong(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Tape(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Filtered(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Beat(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Stutter(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Bandpass(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Comb(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Tilt(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Eq(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Isolator(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Drive(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Reducer(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Folder(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Compressor(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Gate(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Limiter(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Chorus(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Tremolo(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Pan(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Vibrato(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Ring(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Shifter(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Pitch(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Formant(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Trance(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Slicer(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Reverse(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Stop(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Jump(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Plate(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Hall(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Room(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Shifter(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Pitch(unit) => unit.prepare(sample_rate, max_frames),
            Unit::Octaver(unit) => unit.prepare(sample_rate, max_frames),
        }
    }

    fn reset(&mut self) {
        match self {
            Unit::Filter(unit) => unit.reset(),
            Unit::Echo(unit) => unit.reset(),
            Unit::Roll(unit) => unit.reset(),
            Unit::Flanger(unit) => unit.reset(),
            Unit::Phaser(unit) => unit.reset(),
            Unit::Crusher(unit) => unit.reset(),
            Unit::Noise(unit) => unit.reset(),
            Unit::PingPong(unit) => unit.reset(),
            Unit::Tape(unit) => unit.reset(),
            Unit::Filtered(unit) => unit.reset(),
            Unit::Beat(unit) => unit.reset(),
            Unit::Stutter(unit) => unit.reset(),
            Unit::Bandpass(unit) => unit.reset(),
            Unit::Comb(unit) => unit.reset(),
            Unit::Tilt(unit) => unit.reset(),
            Unit::Eq(unit) => unit.reset(),
            Unit::Isolator(unit) => unit.reset(),
            Unit::Drive(unit) => unit.reset(),
            Unit::Reducer(unit) => unit.reset(),
            Unit::Folder(unit) => unit.reset(),
            Unit::Compressor(unit) => unit.reset(),
            Unit::Gate(unit) => unit.reset(),
            Unit::Limiter(unit) => unit.reset(),
            Unit::Chorus(unit) => unit.reset(),
            Unit::Tremolo(unit) => unit.reset(),
            Unit::Pan(unit) => unit.reset(),
            Unit::Vibrato(unit) => unit.reset(),
            Unit::Ring(unit) => unit.reset(),
            Unit::Shifter(unit) => unit.reset(),
            Unit::Pitch(unit) => unit.reset(),
            Unit::Formant(unit) => unit.reset(),
            Unit::Trance(unit) => unit.reset(),
            Unit::Slicer(unit) => unit.reset(),
            Unit::Reverse(unit) => unit.reset(),
            Unit::Stop(unit) => unit.reset(),
            Unit::Jump(unit) => unit.reset(),
            Unit::Plate(unit) => unit.reset(),
            Unit::Hall(unit) => unit.reset(),
            Unit::Room(unit) => unit.reset(),
            Unit::Shifter(unit) => unit.reset(),
            Unit::Pitch(unit) => unit.reset(),
            Unit::Octaver(unit) => unit.reset(),
        }
    }

    fn engage(&mut self, on: bool) {
        match self {
            Unit::Filter(unit) => unit.engage(on),
            Unit::Echo(unit) => unit.engage(on),
            Unit::Roll(unit) => unit.engage(on),
            Unit::Flanger(unit) => unit.engage(on),
            Unit::Phaser(unit) => unit.engage(on),
            Unit::Crusher(unit) => unit.engage(on),
            Unit::Noise(unit) => unit.engage(on),
            Unit::PingPong(unit) => unit.engage(on),
            Unit::Tape(unit) => unit.engage(on),
            Unit::Filtered(unit) => unit.engage(on),
            Unit::Beat(unit) => unit.engage(on),
            Unit::Stutter(unit) => unit.engage(on),
            Unit::Bandpass(unit) => unit.engage(on),
            Unit::Comb(unit) => unit.engage(on),
            Unit::Tilt(unit) => unit.engage(on),
            Unit::Eq(unit) => unit.engage(on),
            Unit::Isolator(unit) => unit.engage(on),
            Unit::Drive(unit) => unit.engage(on),
            Unit::Reducer(unit) => unit.engage(on),
            Unit::Folder(unit) => unit.engage(on),
            Unit::Compressor(unit) => unit.engage(on),
            Unit::Gate(unit) => unit.engage(on),
            Unit::Limiter(unit) => unit.engage(on),
            Unit::Chorus(unit) => unit.engage(on),
            Unit::Tremolo(unit) => unit.engage(on),
            Unit::Pan(unit) => unit.engage(on),
            Unit::Vibrato(unit) => unit.engage(on),
            Unit::Ring(unit) => unit.engage(on),
            Unit::Shifter(unit) => unit.engage(on),
            Unit::Pitch(unit) => unit.engage(on),
            Unit::Formant(unit) => unit.engage(on),
            Unit::Trance(unit) => unit.engage(on),
            Unit::Slicer(unit) => unit.engage(on),
            Unit::Reverse(unit) => unit.engage(on),
            Unit::Stop(unit) => unit.engage(on),
            Unit::Jump(unit) => unit.engage(on),
            Unit::Plate(unit) => unit.engage(on),
            Unit::Hall(unit) => unit.engage(on),
            Unit::Room(unit) => unit.engage(on),
            Unit::Shifter(unit) => unit.engage(on),
            Unit::Pitch(unit) => unit.engage(on),
            Unit::Octaver(unit) => unit.engage(on),
        }
    }

    fn set_amount(&mut self, amount: f32) {
        match self {
            Unit::Filter(unit) => unit.set_amount(amount),
            Unit::Echo(unit) => unit.set_amount(amount),
            Unit::Roll(unit) => unit.set_amount(amount),
            Unit::Flanger(unit) => unit.set_amount(amount),
            Unit::Phaser(unit) => unit.set_amount(amount),
            Unit::Crusher(unit) => unit.set_amount(amount),
            Unit::Noise(unit) => unit.set_amount(amount),
            Unit::PingPong(unit) => unit.set_amount(amount),
            Unit::Tape(unit) => unit.set_amount(amount),
            Unit::Filtered(unit) => unit.set_amount(amount),
            Unit::Beat(unit) => unit.set_amount(amount),
            Unit::Stutter(unit) => unit.set_amount(amount),
            Unit::Bandpass(unit) => unit.set_amount(amount),
            Unit::Comb(unit) => unit.set_amount(amount),
            Unit::Tilt(unit) => unit.set_amount(amount),
            Unit::Eq(unit) => unit.set_amount(amount),
            Unit::Isolator(unit) => unit.set_amount(amount),
            Unit::Drive(unit) => unit.set_amount(amount),
            Unit::Reducer(unit) => unit.set_amount(amount),
            Unit::Folder(unit) => unit.set_amount(amount),
            Unit::Compressor(unit) => unit.set_amount(amount),
            Unit::Gate(unit) => unit.set_amount(amount),
            Unit::Limiter(unit) => unit.set_amount(amount),
            Unit::Chorus(unit) => unit.set_amount(amount),
            Unit::Tremolo(unit) => unit.set_amount(amount),
            Unit::Pan(unit) => unit.set_amount(amount),
            Unit::Vibrato(unit) => unit.set_amount(amount),
            Unit::Ring(unit) => unit.set_amount(amount),
            Unit::Shifter(unit) => unit.set_amount(amount),
            Unit::Pitch(unit) => unit.set_amount(amount),
            Unit::Formant(unit) => unit.set_amount(amount),
            Unit::Trance(unit) => unit.set_amount(amount),
            Unit::Slicer(unit) => unit.set_amount(amount),
            Unit::Reverse(unit) => unit.set_amount(amount),
            Unit::Stop(unit) => unit.set_amount(amount),
            Unit::Jump(unit) => unit.set_amount(amount),
            Unit::Plate(unit) => unit.set_amount(amount),
            Unit::Hall(unit) => unit.set_amount(amount),
            Unit::Room(unit) => unit.set_amount(amount),
            Unit::Shifter(unit) => unit.set_amount(amount),
            Unit::Pitch(unit) => unit.set_amount(amount),
            Unit::Octaver(unit) => unit.set_amount(amount),
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        match self {
            Unit::Filter(unit) => unit.process(input, out, frames),
            Unit::Echo(unit) => unit.process(input, out, frames),
            Unit::Roll(unit) => unit.process(input, out, frames),
            Unit::Flanger(unit) => unit.process(input, out, frames),
            Unit::Phaser(unit) => unit.process(input, out, frames),
            Unit::Crusher(unit) => unit.process(input, out, frames),
            Unit::Noise(unit) => unit.process(input, out, frames),
            Unit::PingPong(unit) => unit.process(input, out, frames),
            Unit::Tape(unit) => unit.process(input, out, frames),
            Unit::Filtered(unit) => unit.process(input, out, frames),
            Unit::Beat(unit) => unit.process(input, out, frames),
            Unit::Stutter(unit) => unit.process(input, out, frames),
            Unit::Bandpass(unit) => unit.process(input, out, frames),
            Unit::Comb(unit) => unit.process(input, out, frames),
            Unit::Tilt(unit) => unit.process(input, out, frames),
            Unit::Eq(unit) => unit.process(input, out, frames),
            Unit::Isolator(unit) => unit.process(input, out, frames),
            Unit::Drive(unit) => unit.process(input, out, frames),
            Unit::Reducer(unit) => unit.process(input, out, frames),
            Unit::Folder(unit) => unit.process(input, out, frames),
            Unit::Compressor(unit) => unit.process(input, out, frames),
            Unit::Gate(unit) => unit.process(input, out, frames),
            Unit::Limiter(unit) => unit.process(input, out, frames),
            Unit::Chorus(unit) => unit.process(input, out, frames),
            Unit::Tremolo(unit) => unit.process(input, out, frames),
            Unit::Pan(unit) => unit.process(input, out, frames),
            Unit::Vibrato(unit) => unit.process(input, out, frames),
            Unit::Ring(unit) => unit.process(input, out, frames),
            Unit::Shifter(unit) => unit.process(input, out, frames),
            Unit::Pitch(unit) => unit.process(input, out, frames),
            Unit::Formant(unit) => unit.process(input, out, frames),
            Unit::Trance(unit) => unit.process(input, out, frames),
            Unit::Slicer(unit) => unit.process(input, out, frames),
            Unit::Reverse(unit) => unit.process(input, out, frames),
            Unit::Stop(unit) => unit.process(input, out, frames),
            Unit::Jump(unit) => unit.process(input, out, frames),
            Unit::Plate(unit) => unit.process(input, out, frames),
            Unit::Hall(unit) => unit.process(input, out, frames),
            Unit::Room(unit) => unit.process(input, out, frames),
            Unit::Shifter(unit) => unit.process(input, out, frames),
            Unit::Pitch(unit) => unit.process(input, out, frames),
            Unit::Octaver(unit) => unit.process(input, out, frames),
        }
    }
}

/// One deck's effect slot.
pub(crate) struct FxRack {
    units: [Unit; 40],
    patch: FxPatch,
    /// The kind the switch is moving towards, while the dry signal fades out.
    pending_kind: Option<FxKind>,
    /// How much of the effect is in the signal, 0.0 … 1.0 — the distance of the knob from its centre, whichever way
    /// it was turned; the knob itself is signed and its centre is no effect at all (`FxPatch::amount`).
    wet: f32,
    rate: f32,
    scratch: Vec<f32>,
}

impl FxRack {
    pub(crate) fn new() -> Self {
        Self {
            units: [
                Unit::Filter(DjFilter::new()),
                Unit::Echo(Echo::new()),
                Unit::Roll(Roll::new()),
                Unit::Flanger(Flanger::new()),
                Unit::Phaser(Phaser::new()),
                Unit::Crusher(Bitcrusher::new()),
                Unit::Noise(Noise::new()),
                Unit::PingPong(PingPong::new()),
                Unit::Tape(Tape::new()),
                Unit::Filtered(FilteredDelay::new()),
                Unit::Beat(BeatDelay::new()),
                Unit::Stutter(StutterGate::new()),
                Unit::Bandpass(BandPass::new()),
                Unit::Comb(Comb::new()),
                Unit::Tilt(Tilt::new()),
                Unit::Eq(ChannelEqUnit::new()),
                Unit::Isolator(IsolatorUnit::new()),
                Unit::Drive(Drive::new()),
                Unit::Reducer(SampleRateReducer::new()),
                Unit::Folder(Wavefolder::new()),
                Unit::Compressor(Compressor::new()),
                Unit::Gate(Gate::new()),
                Unit::Limiter(ChannelLimiter::new()),
                Unit::Chorus(Chorus::new()),
                Unit::Tremolo(Tremolo::new()),
                Unit::Pan(AutoPan::new()),
                Unit::Vibrato(Vibrato::new()),
                Unit::Ring(RingModulator::new()),
                Unit::Shifter(FrequencyShifter::new()),
                Unit::Formant(Formant::new()),
                Unit::Trance(TranceGate::new()),
                Unit::Slicer(BeatSlicer::new()),
                Unit::Reverse(Reverse::new()),
                Unit::Stop(TapeStop::new()),
                Unit::Jump(StutterJump::new()),
                Unit::Plate(Reverb::new(Room::Plate)),
                Unit::Hall(Reverb::new(Room::Hall)),
                Unit::Room(Reverb::new(Room::Room)),
                Unit::Pitch(PitchShifter::new()),
                Unit::Octaver(Octaver::new()),
            ],
            patch: FxPatch::default(),
            pending_kind: None,
            wet: 0.0,
            rate: 48_000.0,
            scratch: Vec::new(),
        }
    }

    pub(crate) fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        };
        self.scratch = vec![0.0; max_frames.max(1) * 2];
        for unit in &mut self.units {
            unit.prepare(self.rate, max_frames);
        }
        self.wet = 0.0;
        self.pending_kind = None;
    }

    /// What the slot is set to, as the engine publishes it.
    pub(crate) fn patch(&self) -> FxPatch {
        self.patch
    }

    pub(crate) fn set_patch(&mut self, patch: FxPatch) {
        let patch = patch.clamped();
        if patch.kind != self.patch.kind {
            // The new unit fades in only after the old one has faded out: switching mid-signal is a crossfade, not a
            // jump between two algorithms.
            self.pending_kind = Some(patch.kind);
        }
        self.patch = patch;
        // The knob reaches every unit, not only the selected one: a unit chosen later must not start from a stale
        // amount.
        for unit in &mut self.units {
            unit.set_amount(self.patch.amount);
        }
    }

    /// The deck's beat in seconds of output, for the effects that live on it.
    pub(crate) fn set_beat(&mut self, seconds_per_beat: f32) {
        for unit in &mut self.units {
            match unit {
                Unit::Echo(echo) => echo.set_beat(seconds_per_beat),
                Unit::Roll(roll) => roll.set_beat(seconds_per_beat),
                Unit::Trance(gate) => gate.set_beat(seconds_per_beat),
                Unit::Slicer(slicer) => slicer.set_beat(seconds_per_beat),
                Unit::Reverse(reverse) => reverse.set_beat(seconds_per_beat),
                Unit::Jump(jump) => jump.set_beat(seconds_per_beat),
                _ => {}
            }
        }
    }

    /// Process a channel's block in place.
    ///
    /// The block is what the deck rendered (post-EQ); after this it is what the strip will trim, fade and crossfade.
    pub(crate) fn process(&mut self, block: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(block.len()).min(self.scratch.len());
        if samples == 0 {
            return;
        }
        let step = frames as f32 / (SWITCH_SECONDS * self.rate).max(1.0);

        // A unit change waits for the dry signal: `wet` reaching zero is the moment the old unit is silent.
        if self.wet <= 0.0
            && let Some(kind) = self.pending_kind.take()
        {
            self.units[index_of(self.patch.kind)].reset();
            self.units[index_of(kind)].reset();
            self.patch.kind = kind;
        }

        let target = if self.patch.enabled { 1.0 } else { 0.0 };
        let delta = (target - self.wet).clamp(-step, step);
        self.wet = (self.wet + delta).clamp(0.0, 1.0);
        if self.wet <= 0.0 {
            // Nothing of the effect is in the signal: the block stays exactly as the deck rendered it.
            self.units[index_of(self.patch.kind)].engage(false);
            return;
        }

        let index = index_of(self.patch.kind);
        // Roll captures the moment the switch goes down; every other unit ignores this.
        self.units[index].engage(self.patch.enabled);

        {
            let unit = &mut self.units[index];
            unit.process(block, &mut self.scratch[..samples], frames);
        }
        let wet = self.wet;
        for (dry, processed) in block.iter_mut().zip(self.scratch.iter()).take(samples) {
            *dry += (processed - *dry) * wet;
        }
    }
}
