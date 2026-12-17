//! Mixer: channel strips, crossfader, master processing, metering, cue bus (A04).
//!
//! Signal order follows the graph contract (DJP-ARCH-006): a deck arrives already gain-staged and
//! EQ'd, the mixer applies channel trim and fader, the crossfader, then master gain and the
//! limiter, and only then are the buses routed (DJP-ARCH-007).
//!
//! Everything here is preallocated by [`Mixer::prepare`] and runs without allocation, locks or
//! panics on the data path; non-finite input is replaced with silence and counted instead of
//! propagating (DJP-NFR-012, A04 acceptance).
//!
//! Ownership: dsp (`docs/architecture/crate-map.md`).
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

mod fx;

pub mod faders;

use dj_domain::FxPatch;
use fx::FxRack;

/// Which side of the crossfader a channel follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrossAssign {
    /// Left side: full level at crossfader 0.
    A,
    /// Right side: full level at crossfader 1.
    B,
    /// Bypasses the crossfader entirely (used for aux/record later).
    Thru,
}

pub use dj_domain::CrossfaderCurve;
/// Crossfader law, defined by the protocol so a client can name the one in force.
pub use fx::{FxReport, four_deck_realtime, fx_report, generates_sound, off_is_dry};

use dj_dsp::{Maximizer, MaximizerSettings, SlowLevel};
use dj_signalsmith_sys::{DEFAULT_FALL_SECONDS, LookaheadLimiter, PeakDecay};

/// The maximizer's settings, re-exported: a caller configuring the master should not have to
/// depend on the DSP crate for one struct.
pub use dj_dsp::MaximizerSettings as MasterMaximizerSettings;

/// One global effect section: four slots, applied in parallel to the section's bus.
///
/// Parallel on purpose (owner's decision, 06.12): every slot hears the same bus, so a filter in one slot and a drive in
/// another do not stand in each other's way. The price is that the dry signal travels through all four racks, so what
/// reaches the master is each slot's *contribution* — its output minus its input — and the dry signal is never counted
/// twice.
pub(crate) struct FxSection {
    slots: Vec<FxRack>,
    /// The sum of the channels that send here, post-fader.
    bus: Vec<f32>,
    /// One slot's output while its contribution is being computed.
    scratch: Vec<f32>,
    /// What the section's return is worth against the mix: 1.0 until a listening test says otherwise.
    return_gain: f32,
}

impl FxSection {
    fn new() -> Self {
        Self {
            slots: (0..dj_domain::FX_SLOTS).map(|_| FxRack::new()).collect(),
            bus: Vec::new(),
            scratch: Vec::new(),
            return_gain: 1.0,
        }
    }
}

/// What the master bus runs through after its gain.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum MasterProcessing {
    /// The look-ahead peak limiter the mixer has always used (DJP-MIX-006).
    #[default]
    Peak,
    /// The adaptive maximizer: boost, one programme-dependent envelope, optional three bands.
    Adaptive(MaximizerSettings),
    /// No processing beyond the master gain: the bypass DJP-MIX-006 asks for.
    Off,
}

/// Level the limiter holds, slightly below full scale to leave room for inter-sample peaks.
const LIMITER_THRESHOLD: f32 = 0.999;

/// One channel strip's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelSettings {
    /// Trim in decibels, applied before the fader.
    pub trim_db: f32,
    /// Channel fader, 0.0 … 1.0 linear.
    pub fader: f32,
    /// Crossfader side.
    pub assign: CrossAssign,
    /// True when the channel feeds the cue (headphone) bus, pre-crossfader.
    pub cue: bool,
}

impl Default for ChannelSettings {
    /// A channel starts with its fader **down**.
    ///
    /// The controller only reports a knob when the hand moves it — the panel is silent about its positions until it is
    /// touched (measured with `--inputs-watch`: at rest only the jog counters arrive, report 3). So whatever the engine
    /// holds is what the window shows until the first touch, and "open" was a lie: the DJ's faders stand closed, and a
    /// channel that starts at unity opens a track into the room the moment it is loaded (owner's decision, 24.11).
    fn default() -> Self {
        Self {
            trim_db: 0.0,
            fader: 0.0,
            assign: CrossAssign::Thru,
            cue: false,
        }
    }
}

/// Peak and RMS metering of one signal.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Meter {
    /// Highest absolute sample in the measured block.
    pub peak: f32,
    /// Root-mean-square of the block.
    pub rms: f32,
    /// What the bar shows: the block peak held and falling back over half a second.
    ///
    /// A meter that jumps to zero between blocks is a counter, not a meter — the eye cannot read a
    /// value that lives for four milliseconds. `peak` stays per block for tests and for clipping;
    /// `held` is the value that belongs on screen.
    pub held: f32,
}

/// Metering and clip accounting for one rendered block.
#[derive(Debug, Clone, PartialEq)]
pub struct Meters {
    /// Per-channel meters, post trim/fader/crossfader.
    pub channels: Vec<Meter>,
    /// Master bus after gain and limiter.
    pub master: Meter,
    /// Cue bus.
    pub cue: Meter,
    /// Samples that had to be replaced because they were not finite.
    pub non_finite_samples: u64,
    /// Samples that reached full scale on the master bus before the limiter.
    pub clipped_samples: u64,
    /// Smallest gain the master processing applied in the block (1.0 = none).
    pub limiter_gain: f32,
    /// Correction of the slow level control in force, in decibels (0 = none).
    pub auto_gain_db: f32,
}

impl Meters {
    /// True when anything reached full scale in this block.
    pub fn clipped(&self) -> bool {
        self.clipped_samples > 0
    }
}

/// Mixer state.
///
/// Usage per block: [`Mixer::begin_block`], one [`Mixer::mix_channel`] per deck, then
/// [`Mixer::finish_block`]; read the results with [`Mixer::master`], [`Mixer::cue`] and
/// [`Mixer::meters`].
pub struct Mixer {
    sample_rate: u32,
    channels: Vec<ChannelSettings>,
    block_frames: usize,
    master: Vec<f32>,
    cue: Vec<f32>,
    reference: Vec<f32>,
    crossfader: f32,
    /// The crossfader gain each channel finished its last block at: the next block starts there and ramps to
    /// the new value, so a fader that jumps between blocks does not jump in the sound.
    cross_applied: Vec<f32>,
    /// Where each channel fader stood at the end of the last block, for the same reason: a fade that arrives
    /// once per block — a hundred and ninety of them a second at 48 kHz — would otherwise step the gain at
    /// every boundary, and a step in gain is a click (owner's request, 03.12: the playlist's own fade).
    fader_applied: Vec<f32>,
    /// The hand's side of each fader: where it stands, and whether it drives the strip (owner's decision,
    /// 03.12 — a hand that arrives from far away must not throw the sound to where it stands).
    faders: faders::FaderBank,
    /// Whether the crossfader is reversed (hamster switch).
    hamster: bool,
    curve: CrossfaderCurve,
    master_gain: f32,
    cue_gain: f32,
    /// How much of the headphones is monitoring against the main mix: 1.0 is monitoring only, 0.0 is the room.
    cue_mix: f32,
    /// The master limiter: lookahead, so the gain is down before the peak arrives.
    limiter: LookaheadLimiter,
    /// What the master bus runs through, and the maximizer when that is the answer.
    master_processing: MasterProcessing,
    maximizer: Option<Maximizer>,
    /// Whether `prepare` has run: a type set before it is applied by it, not on top of it.
    prepared: bool,
    /// The slow automatic level (DJP-MIX-006's sibling): one gain, moved over seconds.
    slow_level: SlowLevel,
    /// Whether the slow level is switched on.
    auto_gain: bool,
    /// The cue bus runs through this to stay level with the master, which the limiter delays: a DJ
    /// mixing by ear must not hear the two buses a few milliseconds apart.
    cue_delay: Vec<f32>,
    /// How much of the preallocated cue delay line is in force. It follows the active processing's latency, and is
    /// kept separate from the buffer length so switching processing never resizes the line in the render path.
    cue_delay_frames: usize,
    cue_delay_pos: usize,
    /// Two global sections, each four slots. The bus is filled by the channels that send here, and the contribution of
    /// each slot is added to the master before the processing.
    sections: Vec<FxSection>,
    /// How far each channel is sent into each section, in the channels' order.
    sends: Vec<[f32; 2]>,
    /// One effect slot per channel: the deck's block goes through it before the trim (DJP-FX-003, insert).
    fx: Vec<FxRack>,
    /// One fall-back filter per metered signal: the channels, the master and the cue bus.
    channel_decay: Vec<PeakDecay>,
    master_decay: PeakDecay,
    cue_decay: PeakDecay,
    meters: Meters,
}

impl std::fmt::Debug for Mixer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mixer")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels.len())
            .field("crossfader", &self.crossfader)
            .field("master_gain", &self.master_gain)
            .field("meters", &self.meters)
            .finish()
    }
}

impl Mixer {
    /// Build a mixer for `channels` channel strips.
    pub fn new(channels: usize) -> Self {
        Self {
            sample_rate: 48_000,
            channels: vec![ChannelSettings::default(); channels.max(1)],
            block_frames: 0,
            master: Vec::new(),
            cue: Vec::new(),
            reference: Vec::new(),
            crossfader: 0.5,
            curve: CrossfaderCurve::ConstantPower,
            hamster: false,
            // One slot per strip, at the gain the fader starts at: the first block must not ramp from zero.
            cross_applied: vec![f32::NAN; channels.max(1)],
            fader_applied: vec![f32::NAN; channels.max(1)],
            faders: faders::FaderBank::new(channels.max(1), 48_000),
            master_gain: 1.0,
            cue_gain: 1.0,
            cue_mix: 1.0,
            limiter: LookaheadLimiter::new(2, 256, 48_000, LIMITER_THRESHOLD),
            master_processing: MasterProcessing::default(),
            maximizer: None,
            prepared: false,
            slow_level: SlowLevel::new(48_000),
            auto_gain: false,
            cue_delay: Vec::new(),
            cue_delay_frames: 0,
            cue_delay_pos: 0,
            channel_decay: (0..channels.max(1))
                .map(|_| PeakDecay::new(48_000, DEFAULT_FALL_SECONDS))
                .collect(),
            master_decay: PeakDecay::new(48_000, DEFAULT_FALL_SECONDS),
            cue_decay: PeakDecay::new(48_000, DEFAULT_FALL_SECONDS),
            fx: (0..channels.max(1)).map(|_| FxRack::new()).collect(),
            sections: (0..dj_domain::FX_SECTIONS)
                .map(|_| FxSection::new())
                .collect(),
            sends: vec![[0.0; 2]; channels.max(1)],
            meters: Meters {
                channels: vec![Meter::default(); channels.max(1)],
                master: Meter::default(),
                cue: Meter::default(),
                non_finite_samples: 0,
                clipped_samples: 0,
                limiter_gain: 1.0,
                auto_gain_db: 0.0,
            },
        }
    }

    /// DJP-ARCH-009 node contract: allocate for this rate and block size, reset state.
    pub fn prepare(&mut self, sample_rate: u32, max_block_frames: usize) {
        self.sample_rate = sample_rate.max(1);
        self.faders.set_rate(self.sample_rate);
        self.block_frames = 0;
        // Every effect of every strip is allocated here and only here: switching between them on the render path
        // moves an index and cannot fail (DJP-NFR-001).
        for rack in &mut self.fx {
            rack.prepare(self.sample_rate as f32, max_block_frames);
        }
        for section in &mut self.sections {
            section.bus = vec![0.0; max_block_frames * 2];
            section.scratch = vec![0.0; max_block_frames * 2];
            for slot in &mut section.slots {
                slot.prepare(self.sample_rate as f32, max_block_frames);
            }
        }
        self.master = vec![0.0; max_block_frames * 2];
        self.cue = vec![0.0; max_block_frames * 2];
        self.reference = vec![0.0; max_block_frames * 2];
        self.limiter = LookaheadLimiter::new(
            2,
            max_block_frames.max(1),
            self.sample_rate,
            LIMITER_THRESHOLD,
        );
        self.channel_decay = (0..self.channels.len())
            .map(|_| PeakDecay::new(self.sample_rate, DEFAULT_FALL_SECONDS))
            .collect();
        self.master_decay = PeakDecay::new(self.sample_rate, DEFAULT_FALL_SECONDS);
        self.cue_decay = PeakDecay::new(self.sample_rate, DEFAULT_FALL_SECONDS);
        // Allocate the worst case for every processing mode once: the adaptive maximizer is always present and the
        // cue delay line is as long as the longest look-ahead, so a live switch only changes indexes and settings.
        let adaptive_settings = match self.master_processing {
            MasterProcessing::Adaptive(settings) => settings,
            MasterProcessing::Peak | MasterProcessing::Off => MasterMaximizerSettings::default(),
        };
        self.maximizer = Some(Maximizer::new(
            self.sample_rate,
            self.block_capacity(),
            adaptive_settings,
        ));
        let max_latency = self
            .limiter
            .latency_frames()
            .max(self.maximizer.as_ref().map_or(0, Maximizer::latency_frames));
        self.cue_delay = vec![0.0; max_latency as usize * 2];
        self.prepared = true;
        self.slow_level = SlowLevel::new(self.sample_rate);
        self.slow_level.set_active(self.auto_gain);
        // The cue bus gets the same delay the master processing gives, so the two stay aligned.
        self.rebuild_master();
        self.meters.channels = vec![Meter::default(); self.channels.len()];
        self.meters.non_finite_samples = 0;
        self.meters.clipped_samples = 0;
        self.meters.limiter_gain = 1.0;
    }

    /// Latency the mixer adds to the graph, in frames.
    ///
    /// The master processing's look-ahead: the master comes out that much later than the material
    /// that made it, which is the price of the gain being down before a peak arrives. A bypass adds
    /// nothing, and the cue bus follows whatever is in force.
    pub fn latency_frames(&self) -> u32 {
        match self.master_processing {
            MasterProcessing::Peak => self.limiter.latency_frames(),
            MasterProcessing::Adaptive(_) => {
                self.maximizer.as_ref().map_or(0, Maximizer::latency_frames)
            }
            MasterProcessing::Off => 0,
        }
    }

    /// Switch the slow automatic level on or off. It sits after the master gain and before the
    /// processing, so it corrects the mix the DJ made rather than the limiter's work.
    pub fn set_master_auto_gain(&mut self, on: bool) {
        self.auto_gain = on;
        self.slow_level.set_active(on);
    }

    /// Whether the slow automatic level is on.
    pub fn master_auto_gain(&self) -> bool {
        self.auto_gain
    }

    /// What the master bus runs through.
    pub fn master_processing(&self) -> MasterProcessing {
        self.master_processing
    }

    /// Choose the master processing. Before `prepare` it is stored for `prepare`; afterwards the preallocated
    /// maximizer and cue delay are reused, so the settings thread can switch processing without allocating or moving
    /// the buffers into the render path.
    pub fn set_master_processing(&mut self, processing: MasterProcessing) {
        self.master_processing = processing;
        if self.prepared {
            self.rebuild_master();
        }
    }

    /// Point the active processing at its settings and the cue delay at its look-ahead.
    ///
    /// After `prepare` this allocates nothing: the maximizer buffers cover both band counts and the cue delay line
    /// was allocated for the longest look-ahead.
    fn rebuild_master(&mut self) {
        if let MasterProcessing::Adaptive(settings) = self.master_processing
            && let Some(maximizer) = self.maximizer.as_mut()
        {
            maximizer.set_settings(settings);
        }
        let frames = self.latency_frames() as usize;
        if self.cue_delay.len() < frames * 2 {
            self.cue_delay.resize(frames * 2, 0.0);
        }
        self.cue_delay_frames = frames;
        self.cue_delay.fill(0.0);
        self.cue_delay_pos = 0;
        self.limiter.reset();
        if let Some(maximizer) = self.maximizer.as_mut() {
            maximizer.reset();
        }
    }

    /// Frames one block may carry: what the buffers were allocated for.
    fn block_capacity(&self) -> usize {
        (self.master.len() / 2).max(1)
    }

    /// Tail length after the input stops.
    pub fn tail_frames(&self) -> u32 {
        0
    }

    /// Sample rate the mixer was prepared for.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Channel count.
    pub fn channel_count(&self) -> usize {
        self.channels.len()
    }

    /// Settings of one channel.
    pub fn channel(&self, index: usize) -> Option<&ChannelSettings> {
        self.channels.get(index)
    }

    /// Change one channel's settings. Values are sanitised here: a non-finite number keeps the
    /// previous value instead of poisoning the mix.
    pub fn set_channel(&mut self, index: usize, settings: ChannelSettings) {
        let Some(slot) = self.channels.get_mut(index) else {
            return;
        };
        if settings.trim_db.is_finite() {
            slot.trim_db = settings.trim_db.clamp(-60.0, 12.0);
        }
        if settings.fader.is_finite() {
            slot.fader = settings.fader.clamp(0.0, 1.0);
        }
        slot.assign = settings.assign;
        slot.cue = settings.cue;
        let fader = slot.fader;
        self.faders.adopt(index, fader);
    }

    /// The hand moved a channel fader. True when the software fader followed it.
    ///
    /// The fader follows only when the hand has come within a step of where the strip stands (1 %, or 5 % right
    /// after the hand was driving): the rest of the time the hand is only watched, so the mark under the slider
    /// can show where it is.
    pub fn fader_hand_moved(&mut self, index: usize, position: f32, clock: u64) -> bool {
        if !self.faders.hardware_moved(index, position, clock) {
            return false;
        }
        let value = self.faders.software(index);
        if let Some(slot) = self.channels.get_mut(index) {
            slot.fader = value;
        }
        true
    }

    /// Move a channel fader from the mix itself — the playlist player's fade — and let the hand go.
    pub fn set_fader_software(&mut self, index: usize, position: f32) {
        self.faders.set_software(index, position);
        let value = self.faders.software(index);
        if let Some(slot) = self.channels.get_mut(index) {
            slot.fader = value;
        }
    }

    /// Where the hand stands, for the mark the window draws.
    #[must_use]
    pub fn fader_hardware(&self, index: usize) -> f32 {
        self.faders.hardware(index)
    }

    /// True while the hand drives the fader.
    #[must_use]
    pub fn fader_attached(&self, index: usize) -> bool {
        self.faders.attached(index)
    }

    /// Crossfader position, 0.0 = A, 1.0 = B. Non-finite values are ignored.
    pub fn set_crossfader(&mut self, position: f32) {
        if position.is_finite() {
            self.crossfader = position.clamp(0.0, 1.0);
        }
    }

    /// Current crossfader position.
    pub fn crossfader(&self) -> f32 {
        self.crossfader
    }

    /// Crossfader law.
    pub fn set_curve(&mut self, curve: CrossfaderCurve) {
        self.curve = curve;
    }

    /// Master gain in force, linear.
    pub fn master_gain(&self) -> f32 {
        self.master_gain
    }

    /// Master gain, linear.
    pub fn set_master_gain(&mut self, gain: f32) {
        if gain.is_finite() {
            self.master_gain = gain.clamp(0.0, 4.0);
        }
    }

    /// Headphone volume, linear: applied to what the headphones hear, never to the room.
    pub fn set_cue_gain(&mut self, gain: f32) {
        if gain.is_finite() {
            self.cue_gain = gain.clamp(0.0, 4.0);
        }
    }

    /// How much of the headphones is monitoring against the main mix: 1.0 is monitoring only, 0.0 is the room.
    pub fn set_cue_mix(&mut self, mix: f32) {
        if mix.is_finite() {
            self.cue_mix = mix.clamp(0.0, 1.0);
        }
    }

    /// Headphone volume in force, linear.
    pub fn cue_gain(&self) -> f32 {
        self.cue_gain
    }

    /// Proportion between monitoring and the main mix in force.
    pub fn cue_mix(&self) -> f32 {
        self.cue_mix
    }

    /// Clear the buses and the per-block counters.
    pub fn begin_block(&mut self, frames: usize) {
        let frames = frames.min(self.master.len() / 2);
        self.block_frames = frames;
        self.master[..frames * 2].fill(0.0);
        self.cue[..frames * 2].fill(0.0);
        self.meters.clipped_samples = 0;
        for meter in &mut self.meters.channels {
            // The bar keeps its value across the block boundary: only the per-block numbers start over.
            meter.peak = 0.0;
            meter.rms = 0.0;
        }
    }

    /// Set one slot of a global section. The patch is whole, as for a channel: the shell never leaves a field for the
    /// engine to guess.
    pub fn set_section_slot(&mut self, section: usize, slot: usize, patch: FxPatch) {
        if let Some(rack) = self
            .sections
            .get_mut(section)
            .and_then(|section| section.slots.get_mut(slot))
        {
            rack.set_patch(patch);
        }
    }

    /// What a slot is set to, as the snapshot will publish it.
    pub fn section_slot(&self, section: usize, slot: usize) -> FxPatch {
        self.sections
            .get(section)
            .and_then(|section| section.slots.get(slot))
            .map(FxRack::patch)
            .unwrap_or_default()
    }

    /// The number of sections and the number of slots in one.
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    /// Slots in a section.
    pub fn slot_count(&self) -> usize {
        self.sections
            .first()
            .map_or(0, |section| section.slots.len())
    }

    /// Route a channel into a section: 0.0 is out, 1.0 is the whole post-fader signal.
    pub fn set_channel_send(&mut self, channel: usize, section: usize, level: f32) {
        let level = if level.is_finite() {
            level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Some(sends) = self.sends.get_mut(channel)
            && let Some(slot) = sends.get_mut(section)
        {
            *slot = level;
        }
    }

    /// How far a channel is sent into a section.
    pub fn channel_send(&self, channel: usize, section: usize) -> f32 {
        self.sends
            .get(channel)
            .and_then(|sends| sends.get(section))
            .copied()
            .unwrap_or(0.0)
    }

    /// The beat in seconds of output, for the slots that live on it.
    pub fn set_section_beat(&mut self, section: usize, seconds_per_beat: f32) {
        if let Some(section) = self.sections.get_mut(section) {
            for rack in &mut section.slots {
                rack.set_beat(seconds_per_beat);
            }
        }
    }

    /// Set one channel's effect. The patch is whole: the shell sends what the snapshot says plus its own change, so
    /// no field is ever guessed.
    pub fn set_deck_fx(&mut self, index: usize, patch: FxPatch) {
        if let Some(rack) = self.fx.get_mut(index) {
            rack.set_patch(patch);
        }
    }

    /// What a channel's effect is set to, as the snapshot will publish it.
    pub fn deck_fx(&self, index: usize) -> FxPatch {
        self.fx.get(index).map(FxRack::patch).unwrap_or_default()
    }

    /// The channel's beat in seconds of output: the echo and the roll live on it.
    pub fn set_deck_beat(&mut self, index: usize, seconds_per_beat: f32) {
        if let Some(rack) = self.fx.get_mut(index) {
            rack.set_beat(seconds_per_beat);
        }
    }

    /// How long a beat of this channel lasts in output seconds, from the deck's own tempo.
    ///
    /// Kept here so the engine has one place to ask: `60 / bpm` seconds of material, divided by the deck's tempo
    /// ratio, because a deck playing at 1.08 puts its beats out 8 % faster than the file holds them.
    pub fn beat_seconds(bpm: f32, tempo_ratio: f32) -> Option<f32> {
        if !bpm.is_finite() || bpm <= 0.0 || !tempo_ratio.is_finite() || tempo_ratio <= 0.0 {
            return None;
        }
        Some(60.0 / bpm / tempo_ratio)
    }

    /// Run one channel's block through its effect, in place.
    ///
    /// Called by the engine with the block the deck rendered, before [`Mixer::mix_channel`]: the effect is then in
    /// the monitoring bus and under the channel fader, which is what `insert` means (DJP-FX-003).
    pub fn process_fx(&mut self, index: usize, block: &mut [f32], frames: usize) {
        if let Some(rack) = self.fx.get_mut(index) {
            rack.process(block, frames);
        }
    }

    /// Mix one channel into the buses.
    ///
    /// `input` is that channel's stereo block for this callback. The trim, fader and crossfader
    /// are applied here; the cued copy goes to the cue bus pre-crossfader (PFL).
    pub fn mix_channel(&mut self, index: usize, input: &[f32]) {
        let Some(settings) = self.channels.get(index).copied() else {
            return;
        };
        let frames = self.block_frames.min(input.len() / 2);
        if frames == 0 {
            return;
        }

        let trim = db_to_gain(settings.trim_db);
        let cross_target = self.crossfader_gain(settings.assign);
        // The fader rides the block the same way the crossfader does: from where it stood to where it is now,
        // one small step per frame. A strip's first block has nothing to ride from and starts at its value.
        if self.fader_applied.len() < self.channels.len() {
            self.fader_applied.resize(self.channels.len(), f32::NAN);
        }
        let fader_target = settings.fader.clamp(0.0, 1.0);
        let fader_stored = self.fader_applied.get(index).copied().unwrap_or(f32::NAN);
        let fader_from = if fader_stored.is_finite() {
            fader_stored
        } else {
            fader_target
        };
        let fader_step = (fader_target - fader_from) / frames as f32;
        let fader_rides = (fader_target - fader_from).abs() > f32::EPSILON;
        // A fader that moves between two blocks would otherwise step the gain at the block boundary, and a
        // step in gain is a click in the sound. The applied gain rides from where the last block left it to
        // the new value across this block, which costs one multiply and one add per frame.
        if self.cross_applied.len() < self.channels.len() {
            self.cross_applied.resize(self.channels.len(), cross_target);
        }
        let stored = self.cross_applied.get(index).copied().unwrap_or(f32::NAN);
        // A strip's first block has nothing to ramp from: it starts at the fader's own gain.
        let cross_from = if stored.is_finite() {
            stored
        } else {
            cross_target
        };
        let cross_step = (cross_target - cross_from) / frames as f32;
        let ramped = (cross_target - cross_from).abs() > f32::EPSILON;

        // The strip's own number: the frame loop below shadows `index` with the sample index.
        let strip = index;
        let mut meter = Meter::default();
        let mut sum_squares = 0.0f64;

        for frame in 0..frames {
            for channel in 0..2 {
                let index = frame * 2 + channel;
                let sample = input[index];
                let sample = if sample.is_finite() {
                    sample
                } else {
                    self.meters.non_finite_samples += 1;
                    0.0
                };
                let fader = if fader_rides {
                    fader_from + fader_step * (frame as f32 + 1.0)
                } else {
                    fader_target
                };
                let channel_gain = trim * fader;
                let scaled = sample * channel_gain;
                let cross = if ramped {
                    cross_from + cross_step * (frame as f32 + 1.0)
                } else {
                    cross_target
                };
                let to_master = sample * channel_gain * cross;

                let m = &mut self.master[index];
                *m += to_master;
                // The send is taken after the fader and the crossfader, so a channel that is pulled down stops feeding
                // the section with it — a send that keeps feeding a silent channel is a reverb tail nobody asked for.
                for (section, send) in self.sends[strip].iter().enumerate() {
                    if *send > 0.0 {
                        self.sections[section].bus[index] += to_master * *send;
                    }
                }
                if to_master.abs() >= 1.0 {
                    self.meters.clipped_samples += 1;
                }
                if settings.cue {
                    // Post-gain, pre-fader (owner's decision, 20.11): the deck's own volume knob and the EQ are
                    // heard in the headphones, the channel fader and the crossfader are not. The headphone volume
                    // is applied once, where the buses meet in `finish_block`, so it never leaks into the room.
                    self.cue[index] += sample * trim;
                }
                meter.peak = meter.peak.max(scaled.abs());
                sum_squares += f64::from(scaled) * f64::from(scaled);
            }
        }

        if let Some(slot) = self.cross_applied.get_mut(index) {
            *slot = cross_target;
        }
        if let Some(slot) = self.fader_applied.get_mut(index) {
            *slot = fader_target;
        }

        meter.rms = (sum_squares / (frames * 2) as f64).sqrt() as f32;
        if let Some(decay) = self.channel_decay.get_mut(index) {
            meter.held = decay.block(meter.peak, frames);
        }
        if let Some(slot) = self.meters.channels.get_mut(index) {
            *slot = meter;
        }
    }

    /// Add every section's contribution to the master.
    ///
    /// Each slot hears the section's bus; what the mix gets is the slot's output minus that bus, so four bypassed slots
    /// add up to nothing and four active ones add four effects rather than four copies of the dry signal.
    fn process_sections(&mut self, frames: usize) {
        let samples = frames * 2;
        for section in &mut self.sections {
            let active: Vec<usize> = section
                .slots
                .iter()
                .enumerate()
                .filter(|(_, rack)| rack.patch().enabled)
                .map(|(index, _)| index)
                .collect();
            for slot in active {
                section.scratch[..samples].copy_from_slice(&section.bus[..samples]);
                section.slots[slot].process(&mut section.scratch[..samples], frames);
                let gain = section.return_gain;
                for index in 0..samples {
                    let contribution = (section.scratch[index] - section.bus[index]) * gain;
                    self.master[index] += contribution;
                }
            }
            for sample in &mut section.bus[..samples] {
                *sample = 0.0;
            }
        }
    }

    /// Apply master gain and the limiter, then measure the buses.
    pub fn finish_block(&mut self) {
        let frames = self.block_frames;
        let gain = self.master_gain;

        // Reference copy keeps the pre-limiter peak for the clip counter.
        self.reference[..frames * 2].copy_from_slice(&self.master[..frames * 2]);
        let pre_peak = self
            .reference
            .iter()
            .take(frames * 2)
            .fold(0.0f32, |acc, sample| acc.max(sample.abs() * gain));

        for sample in &mut self.master[..frames * 2] {
            *sample *= gain;
        }
        // The sections join the mix before the master gain: the DJ's master knob is the only level after them, and the
        // limiter holds what the sections did, not the other way round.
        self.process_sections(frames);
        // The slow level corrects the mix before the processing: what the limiter then holds is the
        // corrected mix, not the other way round.
        self.meters.auto_gain_db = self
            .slow_level
            .process(&mut self.master[..frames * 2], frames);
        let reduction = match self.master_processing {
            MasterProcessing::Peak => {
                self.limiter.process(&mut self.master[..frames * 2]);
                // The library does not report its gain; the peak of the block says the same thing at
                // the resolution the meter is read at.
                if pre_peak > LIMITER_THRESHOLD {
                    (LIMITER_THRESHOLD / pre_peak).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
            MasterProcessing::Adaptive(_) => self.maximizer.as_mut().map_or(1.0, |maximizer| {
                maximizer.process(&mut self.master[..frames * 2], frames)
            }),
            MasterProcessing::Off => 1.0,
        };

        let (peak, rms) = analyse(&self.master[..frames * 2]);
        self.meters.master = Meter {
            peak,
            rms,
            held: self.master_decay.block(peak, frames),
        };
        self.delay_cue(frames);
        // The headphones hear the proportion knob, taken against the limited main mix: the two buses meet here,
        // after the delay line that keeps monitoring level with the room, and nothing of this reaches `master`.
        let mix = self.cue_mix;
        let gain = self.cue_gain;
        if mix < 1.0 || gain != 1.0 {
            for sample in 0..frames * 2 {
                self.cue[sample] =
                    gain * (mix * self.cue[sample] + (1.0 - mix) * self.master[sample]);
            }
        }
        let (peak, rms) = analyse(&self.cue[..frames * 2]);
        self.meters.cue = Meter {
            peak,
            rms,
            held: self.cue_decay.block(peak, frames),
        };
        self.meters.limiter_gain = reduction;
        if pre_peak > 1.0 && self.meters.clipped_samples == 0 {
            // Gain can push an otherwise legal channel over full scale.
            self.meters.clipped_samples = 1;
        }
    }

    /// Push the cue bus through the delay line that matches the limiter's lookahead.
    fn delay_cue(&mut self, frames: usize) {
        let line = self.cue_delay_frames * 2;
        if line == 0 || self.cue_delay.len() < line {
            return;
        }
        for sample in 0..frames * 2 {
            let slot = self.cue_delay_pos;
            // What comes out of the line is the sample written a lookahead ago; what goes in is now.
            std::mem::swap(&mut self.cue_delay[slot], &mut self.cue[sample]);
            self.cue_delay_pos = if slot + 1 == line { 0 } else { slot + 1 };
        }
    }

    /// Master bus of the last finished block.
    pub fn master(&self) -> &[f32] {
        &self.master[..self.block_frames * 2]
    }

    /// The master bus before the master gain and the limiter.
    ///
    /// A monitor signal — the metronome — is mixed here: it is heard where the music is heard, and the
    /// limiter protects the sum instead of the DJ's ears having to protect the mix. Nothing else may
    /// write here: the bus is the mixer's own sum.
    pub fn master_bus(&mut self) -> &mut [f32] {
        &mut self.master[..self.block_frames * 2]
    }

    /// Cue bus of the last finished block.
    pub fn cue(&self) -> &[f32] {
        &self.cue[..self.block_frames * 2]
    }

    /// Both output buses at once, for the one signal that is heard in the room and in the headphones.
    ///
    /// The metronome is such a signal (owner's instruction, 23.11): a reference beat is only useful if the DJ hears it
    /// in the phones and the room hears it too. Two separate calls cannot borrow the mixer twice, and copying the
    /// block to join them afterwards would be a copy in the audio path.
    pub fn buses(&mut self) -> (&mut [f32], &mut [f32]) {
        let frames = self.block_frames * 2;
        (&mut self.master[..frames], &mut self.cue[..frames])
    }

    /// Metering of the last finished block.
    pub fn meters(&self) -> &Meters {
        &self.meters
    }

    /// Crossfader gain for one side, following the configured law.
    pub fn crossfader_gain(&self, assign: CrossAssign) -> f32 {
        // Hamster turns the fader round: the handle on the left opens the other side. A scratch DJ
        // holds the crossfader in whichever hand the routine needs, and the fader must not care.
        let position = if self.hamster {
            1.0 - self.crossfader
        } else {
            self.crossfader
        };
        match assign {
            CrossAssign::Thru => 1.0,
            CrossAssign::A => self.side_gain(1.0 - position),
            CrossAssign::B => self.side_gain(position),
        }
    }

    /// Whether the crossfader is reversed (hamster switch).
    pub fn hamster(&self) -> bool {
        self.hamster
    }

    /// Turn the crossfader round, or back.
    pub fn set_hamster(&mut self, on: bool) {
        self.hamster = on;
    }

    fn side_gain(&self, position: f32) -> f32 {
        let p = position.clamp(0.0, 1.0);
        match self.curve {
            CrossfaderCurve::Linear => p,
            CrossfaderCurve::ConstantPower => {
                // Quarter sine: at 0.5 each side sits at -3 dB, so the sum stays at unity.
                (p * std::f32::consts::FRAC_PI_2).sin()
            }
            // Smoothstep: flat at both ends, steepest in the middle. The handle does most of its
            // work over the central half of the travel.
            CrossfaderCurve::Smooth => p * p * (3.0 - 2.0 * p),
            // Cut: full until a quarter from the edge, then a hard cut. Both channels stay open
            // across the middle, which is what scratching wants.
            CrossfaderCurve::Sharp => (p / 0.25).clamp(0.0, 1.0),
            // Cut-in: nothing until the fader reaches the cut, then a ramp in decibels from -60 to 0
            // over two percent of the travel. In decibels rather than in amplitude, because that is
            // what the ear hears as a fader opening: an amplitude ramp spends most of its travel
            // almost silent and then arrives all at once.
            CrossfaderCurve::Cut { cut_in } => {
                let cut = f32::from(cut_in.min(100)) / 100.0;
                let half = 0.01;
                let t = ((p - (cut - half)) / (2.0 * half)).clamp(0.0, 1.0);
                db_to_gain(-60.0 + 60.0 * t)
            }
        }
    }

    /// The law currently in force.
    pub fn curve(&self) -> CrossfaderCurve {
        self.curve
    }
}

/// Converts decibels to a linear gain, clamping the silent end.
pub fn db_to_gain(db: f32) -> f32 {
    if !db.is_finite() {
        return 1.0;
    }
    if db <= -60.0 {
        return 0.0;
    }
    10f32.powf(db / 20.0)
}

/// Peak and RMS of one block, without the bar's fall back.
fn analyse(block: &[f32]) -> (f32, f32) {
    let mut peak = 0.0f32;
    let mut sum_squares = 0.0f64;
    for sample in block {
        peak = peak.max(sample.abs());
        sum_squares += f64::from(*sample) * f64::from(*sample);
    }
    let rms = if block.is_empty() {
        0.0
    } else {
        (sum_squares / block.len() as f64).sqrt() as f32
    };
    (peak, rms)
}
