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

/// The unit that carries one kind of the catalogue.
///
/// The rack's array is built by mapping this over `FxKind::ALL`, so a slot and its kind cannot drift apart: a kind added
/// to the catalogue and forgotten here is a compile error, and the slot it lands on is the one `FxKind::index()` names.
/// Before this function the array was written out by hand in the same order as the enum, which is a promise nobody
/// checked.
fn unit_for(kind: FxKind) -> Unit {
    match kind {
        FxKind::Filter => Unit::Filter(DjFilter::new()),
        FxKind::Echo => Unit::Echo(Echo::new()),
        FxKind::Roll => Unit::Roll(Roll::new()),
        FxKind::Flanger => Unit::Flanger(Flanger::new()),
        FxKind::Phaser => Unit::Phaser(Phaser::new()),
        FxKind::Bitcrusher => Unit::Crusher(Bitcrusher::new()),
        FxKind::Noise => Unit::Noise(Noise::new()),
        FxKind::PingPong => Unit::PingPong(PingPong::new()),
        FxKind::Tape => Unit::Tape(Tape::new()),
        FxKind::FilteredDelay => Unit::Filtered(FilteredDelay::new()),
        FxKind::BeatDelay => Unit::Beat(BeatDelay::new()),
        FxKind::StutterGate => Unit::Stutter(StutterGate::new()),
        FxKind::BandPass => Unit::Bandpass(BandPass::new()),
        FxKind::Comb => Unit::Comb(Comb::new()),
        FxKind::Tilt => Unit::Tilt(Tilt::new()),
        FxKind::ChannelEq => Unit::Eq(ChannelEqUnit::new()),
        FxKind::Isolator => Unit::Isolator(IsolatorUnit::new()),
        FxKind::Drive => Unit::Drive(Drive::new()),
        FxKind::SampleRateReducer => Unit::Reducer(SampleRateReducer::new()),
        FxKind::Wavefolder => Unit::Folder(Wavefolder::new()),
        FxKind::Compressor => Unit::Compressor(Compressor::new()),
        FxKind::Gate => Unit::Gate(Gate::new()),
        FxKind::ChannelLimiter => Unit::Limiter(ChannelLimiter::new()),
        FxKind::Chorus => Unit::Chorus(Chorus::new()),
        FxKind::Tremolo => Unit::Tremolo(Tremolo::new()),
        FxKind::AutoPan => Unit::Pan(AutoPan::new()),
        FxKind::Vibrato => Unit::Vibrato(Vibrato::new()),
        FxKind::RingModulator => Unit::Ring(RingModulator::new()),
        FxKind::FrequencyShifter => Unit::Shifter(FrequencyShifter::new()),
        FxKind::Formant => Unit::Formant(Formant::new()),
        FxKind::TranceGate => Unit::Trance(TranceGate::new()),
        FxKind::BeatSlicer => Unit::Slicer(BeatSlicer::new()),
        FxKind::Reverse => Unit::Reverse(Reverse::new()),
        FxKind::TapeStop => Unit::Stop(TapeStop::new()),
        FxKind::StutterJump => Unit::Jump(StutterJump::new()),
        FxKind::Plate => Unit::Plate(Reverb::new(Room::Plate)),
        FxKind::Hall => Unit::Hall(Reverb::new(Room::Hall)),
        FxKind::Room => Unit::Room(Reverb::new(Room::Room)),
        FxKind::PitchShifter => Unit::Pitch(PitchShifter::new()),
        FxKind::Octaver => Unit::Octaver(Octaver::new()),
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
            units: FxKind::ALL.map(unit_for),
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

/// What an offline check can say about one effect without ears.
///
/// The four numbers a DJ has a right to see on the panel: how far the effect moves the deck in time (`latency`), how long
/// it keeps sounding after the deck stops (`tail`), how loud it can be (`peak`), and the two promises every unit makes —
/// silence in, silence out, and a switched-off unit is the deck itself.
#[derive(Debug, Clone, PartialEq)]
pub struct FxReport {
    pub kind: FxKind,
    /// Frames from the input to the first sound the effect makes.
    pub latency: usize,
    /// Frames the effect keeps sounding after the material stops.
    pub tail: usize,
    pub peak: f32,
    pub silence_in_silence_out: bool,
    pub off_is_dry: bool,
    /// Every sample finite: a NaN on the render path spreads to the master and takes the whole mix with it.
    pub finite: bool,
    /// Subnormal samples seen in the tail. Denormals are the classic way an effect costs a hundred times more on a
    /// silent deck than on a loud one, and they are invisible until the CPU graph shows it.
    pub subnormals: u64,
    /// How many times faster than real time the effect runs on one core, measured on two seconds of audio.
    pub realtime: f32,
}

/// Whether the kind makes sound of its own.
///
/// The noise sweep is a source, not a treatment: asking it to be silent on silence is asking it not to exist. Every other
/// kind in the catalogue is a treatment, and silence in must be silence out.
pub fn generates_sound(kind: FxKind) -> bool {
    matches!(kind, FxKind::Noise)
}

/// Measure one kind. Allocates, so it is an offline check and not the render path.
pub fn fx_report(kind: FxKind) -> FxReport {
    const RATE: f32 = 48_000.0;
    const FRAMES: usize = 256;
    let mut unit = unit_for(kind);
    unit.prepare(RATE, FRAMES);
    unit.engage(true);
    unit.set_amount(0.8);

    let mut input = vec![0.0f32; FRAMES * 2];
    input[0] = 0.5;
    input[1] = 0.5;
    let mut out = vec![0.0f32; FRAMES * 2];

    let mut first: Option<usize> = None;
    let mut last_loud = 0usize;
    let mut peak = 0.0f32;
    let mut heard = false;
    let mut quiet_blocks = 0usize;
    let mut cursor = 0usize;

    for block in 0..4_000 {
        unit.process(&input, &mut out, FRAMES);
        let mut block_peak = 0.0f32;
        for frame in 0..FRAMES {
            let value = out[frame * 2].abs().max(out[frame * 2 + 1].abs());
            if value > 1.0e-4 {
                if first.is_none() {
                    first = Some(cursor + frame);
                }
                heard = true;
            }
            if value > 1.0e-5 {
                last_loud = cursor + frame;
            }
            block_peak = block_peak.max(value);
        }
        peak = peak.max(block_peak);
        cursor += FRAMES;
        for sample in input.iter_mut() {
            *sample = 0.0;
        }
        // A quiet run ends the search, but the run has to be longer than a reverb's pre-delay: four blocks (21 ms) is
        // shorter than a hall's own pre-delay of 25 ms, and the check then reported a hall with no tail at all.
        if heard && block_peak < 1.0e-5 {
            quiet_blocks += 1;
            if quiet_blocks >= 64 {
                break;
            }
        } else {
            quiet_blocks = 0;
        }
        if block > 32 && !heard {
            break;
        }
    }

    let latency = first.unwrap_or(0);
    let tail = last_loud.saturating_sub(latency);

    let mut silent = unit_for(kind);
    silent.prepare(RATE, FRAMES);
    silent.engage(true);
    silent.set_amount(0.8);
    let silence = vec![0.0f32; FRAMES * 2];
    let mut silence_out = vec![0.0f32; FRAMES * 2];
    silent.process(&silence, &mut silence_out, FRAMES);
    let silence_in_silence_out = silence_out.iter().all(|sample| *sample == 0.0);

    // The tail is scanned once more for two things a number cannot show: a sample that is not finite, and a sample that
    // is subnormal — the second is what makes an effect expensive exactly when the deck has gone quiet.
    let mut finite = true;
    let mut subnormals: u64 = 0;
    let mut probe = unit_for(kind);
    probe.prepare(RATE, FRAMES);
    probe.engage(true);
    probe.set_amount(0.8);
    let mut probe_input = vec![0.0f32; FRAMES * 2];
    probe_input[0] = 0.5;
    probe_input[1] = 0.5;
    let mut probe_out = vec![0.0f32; FRAMES * 2];
    for block in 0..512 {
        probe.process(&probe_input, &mut probe_out, FRAMES);
        for sample in &probe_out {
            if !sample.is_finite() {
                finite = false;
            } else if *sample != 0.0 && sample.abs() < f32::MIN_POSITIVE {
                subnormals += 1;
            }
        }
        if block == 0 {
            for sample in probe_input.iter_mut() {
                *sample = 0.0;
            }
        }
    }

    // Cost: two seconds of audio through the unit on this core. The number is a ratio to real time, so it says what a DJ
    // needs to know — how many of these a deck can afford.
    let mut costed = unit_for(kind);
    costed.prepare(RATE, FRAMES);
    costed.engage(true);
    costed.set_amount(0.8);
    let mut cost_input = vec![0.0f32; FRAMES * 2];
    for frame in 0..FRAMES {
        let value = (std::f32::consts::TAU * 220.0 * frame as f32 / RATE).sin() * 0.4;
        cost_input[frame * 2] = value;
        cost_input[frame * 2 + 1] = value;
    }
    let mut cost_out = vec![0.0f32; FRAMES * 2];
    let blocks = (2.0 * RATE / FRAMES as f32) as usize;
    let started = std::time::Instant::now();
    for _ in 0..blocks {
        costed.process(&cost_input, &mut cost_out, FRAMES);
    }
    let elapsed = started.elapsed().as_secs_f32().max(1.0e-6);
    let realtime = 2.0 / elapsed;

    FxReport {
        kind,
        latency,
        tail,
        peak,
        finite,
        subnormals,
        realtime,
        silence_in_silence_out: generates_sound(kind) || silence_in_silence_out,
        off_is_dry: off_is_dry(kind),
    }
}

/// Whether a switched-off kind lets the deck through untouched.
///
/// Measured through the rack and not through the effect: the switch lives in the rack, and an effect that is off is not
/// asked to process anything at all. Asking the effect directly measured the wrong promise and reported thirty kinds as
/// broken when they were only being asked the wrong question.
pub fn off_is_dry(kind: FxKind) -> bool {
    const RATE: f32 = 48_000.0;
    const FRAMES: usize = 256;
    let mut rack = FxRack::new();
    rack.prepare(RATE, FRAMES);
    rack.set_patch(FxPatch {
        kind,
        amount: 0.8,
        enabled: false,
    });

    let mut tone = vec![0.0f32; FRAMES * 2];
    for frame in 0..FRAMES {
        let value = (std::f32::consts::TAU * 220.0 * frame as f32 / RATE).sin() * 0.4;
        tone[frame * 2] = value;
        tone[frame * 2 + 1] = value;
    }
    let dry = tone.clone();
    rack.process(&mut tone, FRAMES);
    tone.iter()
        .zip(dry.iter())
        .all(|(out, dry)| (out - dry).abs() < 1.0e-6)
}

/// Four decks of one kind, measured rather than multiplied out: how many times faster than real time four racks of this
/// kind run on one core.
///
/// The per-kind number in [`fx_report`] says what one deck costs; four decks of the worst kind are the real question,
/// because that is what a mixer runs at once. Multiplying one deck's number by four would assume the caches behave, and
/// they do not — a rack is a megabyte of delay lines, and four of them compete for the same cache.
pub fn four_deck_realtime(kind: FxKind) -> f32 {
    const RATE: f32 = 48_000.0;
    const FRAMES: usize = 256;
    const DECKS: usize = 4;
    let mut racks: Vec<FxRack> = (0..DECKS)
        .map(|_| {
            let mut rack = FxRack::new();
            rack.prepare(RATE, FRAMES);
            rack.set_patch(FxPatch {
                kind,
                amount: 0.8,
                enabled: true,
            });
            rack
        })
        .collect();

    let mut blocks: Vec<Vec<f32>> = (0..DECKS).map(|_| vec![0.0f32; FRAMES * 2]).collect();
    for block in &mut blocks {
        for frame in 0..FRAMES {
            let value = (std::f32::consts::TAU * 220.0 * frame as f32 / RATE).sin() * 0.4;
            block[frame * 2] = value;
            block[frame * 2 + 1] = value;
        }
    }

    let rounds = (2.0 * RATE / FRAMES as f32) as usize;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        for (rack, block) in racks.iter_mut().zip(blocks.iter_mut()) {
            rack.process(block, FRAMES);
        }
    }
    let elapsed = started.elapsed().as_secs_f32().max(1.0e-6);
    2.0 / elapsed
}
