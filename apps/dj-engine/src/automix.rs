//! A playlist that plays itself: the queue, and the joint between two tracks.
//!
//! The queue is fixed when the playthrough starts — the DJ's list may change under the hands, and a player that
//! re-reads it would jump to whatever the list says in the middle of a track (owner's decision, 03.12). The
//! joint is two channel faders and nothing else: the crossfader is not touched, and in this mode the engine
//! drives the faders itself (owner's decision, 03.12), so the hardware ones are only watched.
//!
//! The moments that must be exact — the first frame of the joint, the last one — are decided in the audio
//! callback from its own sample clock; this module only holds what that decision needs, and the queue.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use dj_sync::{DeckClock, PitchLimits, Reading, SyncMode, plan as plan_sync};

/// Seconds of head start a load gets before the joint: a decode that starts at the joint starts the joint late.
pub const PRELOAD_LEAD_SECONDS: u32 = 5;

/// The limit a joint starts with, in percent, until the DJ names another in Settings (owner's decision, 03.12).
///
/// Ten percent is about where a match stops being inaudible: past it the incoming track is a different record,
/// and stretching it onto the beat costs more than the joint gains.
pub const DEFAULT_BEAT_MATCH_PERCENT: f64 = 10.0;

/// The ratio that brings a track to another's tempo, or nothing when the two are too far apart.
///
/// `from_heard_bpm` is the tempo of the track that plays, as heard — the file's tempo times whatever the pitch
/// fader does; `to_file_bpm` is the incoming file's own tempo, whose deck is about to run at ratio one.
/// `percent` is the limit the DJ set: how far apart the two may stand, in percent.
#[must_use]
pub fn match_ratio(from_heard_bpm: f64, to_file_bpm: f64, percent: f64) -> Option<f64> {
    if !(from_heard_bpm.is_finite() && from_heard_bpm > 0.0) {
        return None;
    }
    if !(to_file_bpm.is_finite() && to_file_bpm > 0.0) {
        return None;
    }
    let ratio = from_heard_bpm / to_file_bpm;
    // A limit the file does not hold, or one a hand typed past the scale, is not a limit: the default stands.
    let limit = if percent.is_finite() {
        percent.clamp(0.0, 50.0) / 100.0
    } else {
        DEFAULT_BEAT_MATCH_PERCENT / 100.0
    };
    // The edge the DJ named is the edge: one tenth does not survive a division without a last bit of noise, so
    // the comparison is opened by an epsilon.
    ((ratio - 1.0).abs() <= limit + f64::EPSILON * 8.0).then_some(ratio)
}

/// What a beat-matched joint does: the speed each deck runs at, and the frame the incoming one starts from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Joint {
    /// The ratio the incoming deck is put to; the fade walks it back to one.
    pub ratio: f64,
    /// The ratio the outgoing deck ends the fade at — the one that puts it on the incoming track's own tempo.
    /// It starts the fade where it already stands, so the two decks walk the same road and never drift apart
    /// (owner's request, 03.12).
    pub master_target_ratio: f64,
    /// The frame of the incoming file the joint starts on — its first beat, placed where the master's beat is.
    pub start_frame: u64,
}

/// The joint between a track that plays and one that is about to, or nothing when there is no match to make.
///
/// Both halves come from the sync planner, so a joint and a hand's sync agree about what "on the beat" means.
/// `enabled` is the switch the DJ turned in Settings: off is an honest fade with nothing moved. `percent` is the
/// limit beside that switch: how far apart the two tempos may stand. `master_ratio` is the outgoing deck's own
/// speed, which is what turns its heard tempo back into the tempo its file was made at.
#[must_use]
pub fn beat_joint(
    master: &Reading,
    master_ratio: f64,
    follower: &DeckClock<'_>,
    enabled: bool,
    percent: f64,
) -> Option<Joint> {
    if !enabled {
        return None;
    }
    let file_bpm = follower.grid.bpm_at(follower.frame);
    let ratio = match_ratio(master.tempo_bpm, file_bpm, percent)?;
    // Where the outgoing deck has to end: its own file tempo times the ratio that hears the incoming track's
    // tempo. Two decks walking opposite ends of the same road stay on the beat for the whole joint instead of
    // sliding apart under the fade (owner's report, 03.12).
    let master_file_bpm = if master_ratio.is_finite() && master_ratio > 0.0 {
        master.tempo_bpm / master_ratio
    } else {
        master.tempo_bpm
    };
    let master_target_ratio = file_bpm / master_file_bpm.max(1e-9);
    // The follower stands where the joint will begin: its first frame, at the ratio it is about to be put to.
    let matched = DeckClock {
        grid: follower.grid,
        source_rate: follower.source_rate,
        frame: follower.frame,
        ratio,
    };
    let beat_frames = (60.0 / file_bpm.max(1e-9)) * follower.source_rate * ratio;
    let planned = plan_sync(
        master,
        &matched,
        SyncMode::Beat,
        PitchLimits::beyond_the_fader(),
    )
    .ok()?;
    // A deck cannot start before its first frame: a jump that would run off the head is moved a beat forward,
    // and a beat forward is the same phase.
    let mut start = planned.jump?.frames;
    let step = beat_frames.round().max(1.0) as i64;
    while start < 0 {
        start += step;
    }
    Some(Joint {
        ratio,
        master_target_ratio,
        start_frame: start as u64,
    })
}

/// The ratio at a point of a slide: `from` at the joint's first frame, `to` at its last, straight between.
///
/// Straight, because the joint is short and the ear hears a slide rather than a curve. Both decks of a joint walk
/// their own slide over the same `progress`, and because the two slides are the same tempo written twice — one in
/// each file's units — the decks hear the same tempo at every frame of the fade and the beat never drifts.
#[must_use]
pub fn slide(from: f64, to: f64, progress: f64) -> f64 {
    let t = progress.clamp(0.0, 1.0);
    from + (to - from) * t
}

/// The ratio at a point of the joint: the matched one at its first frame, the track's own speed at its last.
#[must_use]
pub fn ratio_at(matched: f64, progress: f64) -> f64 {
    slide(matched, 1.0, progress)
}

/// What the player is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// No playthrough.
    Off,
    /// One track runs on; the joint is ahead.
    Playing,
    /// Two tracks overlap, the faders walking from one to the other.
    Fading,
}

impl Phase {
    fn code(self) -> u8 {
        match self {
            Phase::Off => 0,
            Phase::Playing => 1,
            Phase::Fading => 2,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Phase::Playing,
            2 => Phase::Fading,
            _ => Phase::Off,
        }
    }

    /// The word the window draws.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Phase::Off => "stopped",
            Phase::Playing => "playing",
            Phase::Fading => "fading",
        }
    }
}

/// The queue of one playthrough and how far it has come.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The playlist this queue was read from.
    pub playlist: i64,
    /// The files, in the order they play.
    pub queue: Vec<String>,
    /// Which row plays now.
    pub at: usize,
    /// Frames of overlap at each joint.
    pub fade_frames: u64,
    /// How early the next track is asked for.
    pub lead_frames: u64,
    /// True once this row's next track has been asked for: a load is a decode, and asking twice decodes twice.
    asked: bool,
}

impl Plan {
    /// A queue at `at`, or nothing when the playlist holds no playable file.
    #[must_use]
    pub fn new(
        playlist: i64,
        queue: Vec<String>,
        at: usize,
        fade_seconds: f64,
        rate: u32,
    ) -> Option<Self> {
        let queue: Vec<String> = queue
            .into_iter()
            .filter(|path| !path.trim().is_empty())
            .collect();
        if queue.is_empty() {
            return None;
        }
        let rate = f64::from(rate.max(1));
        let fade_seconds = if fade_seconds.is_finite() {
            fade_seconds.clamp(1.0, 30.0)
        } else {
            4.0
        };
        let fade_frames = (fade_seconds * rate).round() as u64;
        let lead_frames = fade_frames + u64::from(PRELOAD_LEAD_SECONDS) * u64::from(rate as u32);
        Some(Self {
            playlist,
            at: at.min(queue.len() - 1),
            queue,
            fade_frames,
            lead_frames,
            asked: false,
        })
    }

    /// The file that plays now.
    #[must_use]
    pub fn current(&self) -> Option<&str> {
        self.queue.get(self.at).map(String::as_str)
    }

    /// The file the joint will bring in.
    #[must_use]
    pub fn next(&self) -> Option<&str> {
        self.queue.get(self.at + 1).map(String::as_str)
    }

    /// True once: the next track is close enough that its load must start.
    pub fn wants_preload(&mut self) -> bool {
        if self.asked || self.next().is_none() {
            return false;
        }
        self.asked = true;
        true
    }

    /// The row after this one plays now; false when the queue is over.
    pub fn advance(&mut self) -> bool {
        if self.at + 1 >= self.queue.len() {
            return false;
        }
        self.at += 1;
        self.asked = false;
        true
    }

    /// How many rows the queue holds.
    #[must_use]
    pub fn of(&self) -> usize {
        self.queue.len()
    }
}

/// What the audio callback and the player's own thread say to each other.
///
/// No mutex: the callback must never wait, so every fact here is one word.
#[derive(Debug)]
pub struct Slot {
    phase: AtomicU8,
    fade_frames: AtomicU64,
    from: AtomicUsize,
    to: AtomicUsize,
    next_ready: AtomicBool,
    /// Written by the callback every block: which channel plays and how much of its track is left.
    playing: AtomicUsize,
    remaining: AtomicU64,
    clock: AtomicU64,
    /// Set by the callback when a joint has finished; the player's thread advances the queue and clears it.
    finished: AtomicBool,
    /// Set by the player's thread when the DJ asked to cut to the next track now.
    cut: AtomicBool,
    /// The clock sample the joint began at.
    fade_started: AtomicU64,
    /// True until the callback has started the track the playthrough begins with.
    start_pending: AtomicBool,
    /// Which channels the mode owns: the two the playthrough uses.
    owned: AtomicU32,
    /// Whether the joint matches the beat (owner's request, 03.12).
    beat_match: AtomicBool,
    /// How far apart two tempos may stand and still be matched, in percent.
    beat_match_percent: AtomicU64,
    /// The ratio the incoming track was put to, in bits; one means no match was made.
    matched_ratio: AtomicU64,
    /// The outgoing deck's slide over the same joint: where it starts and where it has to end, in bits.
    master_from: AtomicU64,
    master_to: AtomicU64,
    /// Whether *any* joint of this playthrough has been matched, which is what the window reports: the joint's own
    /// ratio is cleared when the next one begins, and a label that went quiet the moment the joint ended would be
    /// a label nobody could read.
    joint_matched: AtomicBool,
}

impl Default for Slot {
    fn default() -> Self {
        Self::new()
    }
}

impl Slot {
    #[must_use]
    pub fn new() -> Self {
        Self {
            phase: AtomicU8::new(Phase::Off.code()),
            fade_frames: AtomicU64::new(0),
            from: AtomicUsize::new(0),
            to: AtomicUsize::new(0),
            next_ready: AtomicBool::new(false),
            playing: AtomicUsize::new(usize::MAX),
            remaining: AtomicU64::new(0),
            clock: AtomicU64::new(0),
            finished: AtomicBool::new(false),
            cut: AtomicBool::new(false),
            fade_started: AtomicU64::new(0),
            start_pending: AtomicBool::new(false),
            owned: AtomicU32::new(0),
            beat_match: AtomicBool::new(true),
            beat_match_percent: AtomicU64::new(DEFAULT_BEAT_MATCH_PERCENT.to_bits()),
            matched_ratio: AtomicU64::new(1.0f64.to_bits()),
            master_from: AtomicU64::new(1.0f64.to_bits()),
            master_to: AtomicU64::new(1.0f64.to_bits()),
            joint_matched: AtomicBool::new(false),
        }
    }

    /// Begin a playthrough over these two channels.
    pub fn begin(
        &self,
        from: usize,
        to: usize,
        fade_frames: u64,
        beat_match: bool,
        beat_match_percent: f64,
    ) {
        self.beat_match.store(beat_match, Ordering::Relaxed);
        self.beat_match_percent.store(
            if beat_match_percent.is_finite() {
                beat_match_percent
            } else {
                DEFAULT_BEAT_MATCH_PERCENT
            }
            .to_bits(),
            Ordering::Relaxed,
        );
        self.matched_ratio
            .store(1.0f64.to_bits(), Ordering::Relaxed);
        self.master_from.store(1.0f64.to_bits(), Ordering::Relaxed);
        self.master_to.store(1.0f64.to_bits(), Ordering::Relaxed);
        self.from.store(from, Ordering::Relaxed);
        self.to.store(to, Ordering::Relaxed);
        self.fade_frames.store(fade_frames, Ordering::Relaxed);
        self.next_ready.store(false, Ordering::Relaxed);
        self.finished.store(false, Ordering::Relaxed);
        self.cut.store(false, Ordering::Relaxed);
        self.owned.store((1 << from) | (1 << to), Ordering::Relaxed);
        self.start_pending.store(true, Ordering::Relaxed);
        self.phase.store(Phase::Playing.code(), Ordering::Relaxed);
    }

    /// End the playthrough. The track that plays goes on playing.
    pub fn stop(&self) {
        self.phase.store(Phase::Off.code(), Ordering::Relaxed);
        self.joint_matched.store(false, Ordering::Relaxed);
        self.next_ready.store(false, Ordering::Relaxed);
        self.finished.store(false, Ordering::Relaxed);
        self.cut.store(false, Ordering::Relaxed);
        self.owned.store(0, Ordering::Relaxed);
    }

    /// True until the callback has started the track a playthrough begins with.
    #[must_use]
    pub fn start_pending(&self) -> bool {
        self.start_pending.load(Ordering::Relaxed)
    }

    pub fn clear_start_pending(&self) {
        self.start_pending.store(false, Ordering::Relaxed);
    }

    #[must_use]
    pub fn phase(&self) -> Phase {
        Phase::from_code(self.phase.load(Ordering::Relaxed))
    }

    pub fn set_phase(&self, phase: Phase) {
        self.phase.store(phase.code(), Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_on(&self) -> bool {
        self.phase() != Phase::Off
    }

    /// Whether this playthrough's joints match the beat.
    #[must_use]
    pub fn beat_match(&self) -> bool {
        self.beat_match.load(Ordering::Relaxed)
    }

    /// How far apart this playthrough's joints may stand, in percent.
    #[must_use]
    pub fn beat_match_percent(&self) -> f64 {
        f64::from_bits(self.beat_match_percent.load(Ordering::Relaxed))
    }

    /// Remember the ratio the incoming track was put to, so the fade can walk it back to its own speed.
    pub fn set_matched_ratio(&self, ratio: f64) {
        self.matched_ratio.store(ratio.to_bits(), Ordering::Relaxed);
    }

    /// Say that a joint was made: the window reports the match, and a joint of two tracks at one tempo is a match
    /// too — the phase was put right, only the ratio stayed at one.
    pub fn note_joint_matched(&self) {
        self.joint_matched.store(true, Ordering::Relaxed);
    }

    /// Remember the road the outgoing deck walks while the incoming one walks its own: the two must hear the same
    /// tempo at every frame, or the joint slides out of phase while it sounds.
    pub fn set_master_slide(&self, from: f64, to: f64) {
        if from.is_finite() && from > 0.0 {
            self.master_from.store(from.to_bits(), Ordering::Relaxed);
        }
        if to.is_finite() && to > 0.0 {
            self.master_to.store(to.to_bits(), Ordering::Relaxed);
        }
    }

    /// Where the outgoing deck's slide starts and ends.
    #[must_use]
    pub fn master_slide(&self) -> (f64, f64) {
        (
            f64::from_bits(self.master_from.load(Ordering::Relaxed)),
            f64::from_bits(self.master_to.load(Ordering::Relaxed)),
        )
    }

    /// Whether a joint of this playthrough was put on the beat.
    #[must_use]
    pub fn joint_matched(&self) -> bool {
        self.joint_matched.load(Ordering::Relaxed)
    }

    /// The ratio a beat-matched joint began at; one when the joint was not matched.
    #[must_use]
    pub fn matched_ratio(&self) -> f64 {
        f64::from_bits(self.matched_ratio.load(Ordering::Relaxed))
    }

    #[must_use]
    pub fn fade_frames(&self) -> u64 {
        self.fade_frames.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn from(&self) -> usize {
        self.from.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn to(&self) -> usize {
        self.to.load(Ordering::Relaxed)
    }

    /// True when this channel belongs to the playthrough: the hand does not drive its fader.
    #[must_use]
    pub fn owns(&self, channel: usize) -> bool {
        self.owned.load(Ordering::Relaxed) & (1 << channel) != 0
    }

    pub fn mark_next_ready(&self, ready: bool) {
        self.next_ready.store(ready, Ordering::Relaxed);
    }

    #[must_use]
    pub fn next_is_ready(&self) -> bool {
        self.next_ready.load(Ordering::Relaxed)
    }

    /// Called by the callback once per block.
    pub fn publish(&self, playing: usize, remaining: u64, clock: u64) {
        self.playing.store(playing, Ordering::Relaxed);
        self.remaining.store(remaining, Ordering::Relaxed);
        self.clock.store(clock, Ordering::Relaxed);
    }

    #[must_use]
    pub fn playing(&self) -> usize {
        self.playing.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn remaining(&self) -> u64 {
        self.remaining.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn clock(&self) -> u64 {
        self.clock.load(Ordering::Relaxed)
    }

    /// The joint began at this clock sample.
    pub fn publish_start(&self, clock: u64) {
        self.fade_started.store(clock, Ordering::Relaxed);
    }

    /// The clock sample the joint began at.
    #[must_use]
    pub fn fade_started(&self) -> u64 {
        self.fade_started.load(Ordering::Relaxed)
    }

    /// The joint is over: the player's thread moves the queue on.
    pub fn request_finish(&self) {
        self.finished.store(true, Ordering::Relaxed);
    }

    /// True once after a joint finished.
    pub fn take_finished(&self) -> bool {
        self.finished.swap(false, Ordering::Relaxed)
    }

    /// The DJ asked for the next track now.
    pub fn request_cut(&self) {
        self.cut.store(true, Ordering::Relaxed);
    }

    /// True once after a cut was asked for.
    pub fn take_cut(&self) -> bool {
        self.cut.swap(false, Ordering::Relaxed)
    }
}

/// The player's own thread: preloads the next track, moves the queue on after a joint.
///
/// Nothing here decides when a joint begins — that is the callback's, from its sample clock. This thread is the
/// slow half: a decode, a file read, and the record of which row plays.
pub fn run(
    mut plan: Plan,
    slot: std::sync::Arc<Slot>,
    cells: std::sync::Arc<crate::StateCells>,
    loads: std::sync::mpsc::Sender<crate::LoadRequest>,
    decks: (dj_domain::DeckId, dj_domain::DeckId),
    rate: u32,
) {
    let mut channels = decks;
    let mut advertised = String::new();
    loop {
        if !slot.is_on() {
            return;
        }
        if slot.take_finished() {
            if !plan.advance() {
                // The queue is over: the last track plays to its end and the mode ends with it.
                slot.stop();
                cells.set_automix(None);
                crate::log::info("automix: the playlist is over");
                return;
            }
            channels = (channels.1, channels.0);
            slot.begin(
                channels.0.index(),
                channels.1.index(),
                plan.fade_frames,
                slot.beat_match(),
                slot.beat_match_percent(),
            );
            // The track that just came in is playing already: nothing to start.
            slot.clear_start_pending();
        }
        // The next track is asked for early enough that the decode is done before the joint.
        if slot.remaining() <= plan.lead_frames
            && plan.wants_preload()
            && let Some(path) = plan.next().map(str::to_string)
        {
            let _ = loads.send(crate::LoadRequest {
                command_id: 0,
                deck: channels.1,
                path,
            });
        }
        // The window reads this: what plays, what follows, and which row of how many.
        let phase = slot.phase().word().to_string();
        if phase != advertised {
            // Said once per joint, from the player's thread rather than the audio callback: a callback that
            // allocates a line is a callback that drops a block.
            if (slot.matched_ratio() - 1.0).abs() > f64::EPSILON {
                crate::log::info(format!(
                    "automix: the joint is beat-matched at ratio {:.4}, the incoming track's own speed is 1.0",
                    slot.matched_ratio()
                ));
            }
            advertised.clone_from(&phase);
            cells.set_automix(Some(dj_domain::AutoMixState {
                playlist: plan.playlist,
                position: plan.at,
                of: plan.of(),
                current_path: plan.current().unwrap_or_default().to_string(),
                next_path: plan.next().unwrap_or_default().to_string(),
                fade_seconds: plan.fade_frames as f64 / f64::from(rate.max(1)),
                // What the joint is doing, not what it meant to do: the ratio the deck was actually put to.
                beat_matched: slot.joint_matched(),
                phase,
            }));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
