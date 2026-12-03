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

/// Seconds of head start a load gets before the joint: a decode that starts at the joint starts the joint late.
pub const PRELOAD_LEAD_SECONDS: u32 = 5;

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
        }
    }

    /// Begin a playthrough over these two channels.
    pub fn begin(&self, from: usize, to: usize, fade_frames: u64) {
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
            slot.begin(channels.0.index(), channels.1.index(), plan.fade_frames);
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
            advertised.clone_from(&phase);
            cells.set_automix(Some(dj_domain::AutoMixState {
                playlist: plan.playlist,
                position: plan.at,
                of: plan.of(),
                current_path: plan.current().unwrap_or_default().to_string(),
                next_path: plan.next().unwrap_or_default().to_string(),
                fade_seconds: plan.fade_frames as f64 / f64::from(rate.max(1)),
                phase,
            }));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
