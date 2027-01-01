//! Domain contracts: the command protocol, acknowledgements, state snapshots and the
//! audio-frame timebase that every other crate speaks.
//!
//! Status: **A01**. These types are the wire format of the engine bridge (ADR-003), so
//! they are serialisable and versioned from the start: a field added here is a protocol
//! change, not a refactor. This is the one crate where `missing_docs` is enforced —
//! naming the semantics of a field is how the protocol stays readable.
//!
//! Ownership: audio-core (`docs/architecture/crate-map.md`).
//!
//! - Requirements: DJP-ARCH-001, DJP-ARCH-002, DJP-ARCH-004, DJP-DATA-002
//! - Commands carry `command_id`, an optional `effective_sample` and a target; the
//!   engine answers with an ack and changes state by no other path.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]
#![warn(missing_docs)]

use serde::{Deserialize, Serialize};

mod grid;

pub use grid::{BeatGrid, BeatSegment};

/// Version tag of the command protocol. Bump it on any incompatible change.
pub const COMMAND_PROTOCOL: &str = "command-v1";
/// Version tag of the state snapshot protocol. Bump it on any incompatible change.
pub const STATE_PROTOCOL: &str = "state-v1";

/// An edit the DJ makes to a beat grid, in the beats the grid is made of.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum GridEdit {
    /// Move every beat by this many frames; positive is later. At 48 kHz, 48 frames are a millisecond.
    Shift {
        /// Frames to move the grid by.
        frames: i64,
    },
    /// Give the track this tempo, keeping its first beat where it is.
    Tempo {
        /// Beats per minute, as the DJ hears them.
        bpm: f64,
    },
    /// Read the same grid twice as fast: every other beat becomes a beat (the "×2" of a half-time
    /// reading).
    Double,
    /// Read the same grid half as fast: every second beat is the beat (the "½" of a double-time
    /// reading).
    Half,
    /// Put a beat on this frame — the play head, where the DJ hears the beat they are looking at.
    ///
    /// A shift by however far the nearest beat of the grid is from that frame: the tempo and the counting
    /// stay as they were, and the grid moves the shortest way onto the head. It is the button for a grid
    /// that is right about the tempo and a few tens of milliseconds out of place at the play head, which is
    /// the one mistake the ten-millisecond arrows take many presses to fix.
    Here {
        /// Frame of the track the beat has to land on.
        frame: u64,
    },
    /// Move only the stretch that plays at this frame, by this many frames; positive is later.
    ///
    /// [`GridEdit::Shift`] moves the whole grid, and on a track with two tempos that drags the sections the
    /// DJ already matched to the drums. This one moves the section under the play head and leaves the rest.
    ShiftStretch {
        /// Frame inside the stretch to move — the play head.
        frame: u64,
        /// Frames to move it by; positive is later.
        frames: i64,
    },
    /// Put a beat of the stretch that plays at this frame onto that very frame.
    ///
    /// [`GridEdit::Here`] for one section: the stretch under the play head moves the shortest way onto the
    /// head, the other sections stay put.
    SnapStretch {
        /// Frame the beat has to land on — the play head.
        frame: u64,
    },
    /// Read the stretch that plays at this frame `factor` times its tempo: `2.0` doubles it, `0.5` halves.
    LevelStretch {
        /// Frame inside the stretch — the play head.
        frame: u64,
        /// What the tempo of that section is multiplied by.
        factor: f64,
    },
    /// Count this many beats to the bar.
    ///
    /// The measurement counts the accents of the low band, and a bar whose accent it cannot hear is counted
    /// in four — a waltz that reads as four is the DJ's to fix, and so is a bar of six. Everything that
    /// counts bars reads this: the bar line on the wave, the `bar N/4` of the deck, and the square a shift
    /// rebases by.
    Metre {
        /// Beats in a bar, 2 to 8; anything else is refused rather than clamped into a bar nobody plays.
        beats: u8,
    },
    /// Start a new stretch of the grid at this frame, at the tempo the stretch there already has.
    ///
    /// The DJ's route to a variable grid: put the play head where the music changes, split, then type the
    /// tempo of that stretch. Nothing about the grid before the head moves, so the part already matched to
    /// the drums stays matched.
    Split {
        /// Frame where the new stretch begins — the play head.
        frame: u64,
    },
    /// Drop the stretch that plays at this frame, merging it into the one before it.
    ///
    /// The first stretch is refused: something has to describe the beginning of the track, and dropping it
    /// would leave the grid with no anchor at all.
    DropStretch {
        /// Frame inside the stretch to drop — the play head.
        frame: u64,
    },
    /// Give the stretch that plays at this frame this tempo, leaving every other stretch alone.
    ///
    /// This is the manual tempo of a variable grid: [`GridEdit::Tempo`] retimes the whole grid, which is the
    /// same thing only while the track has one stretch.
    StretchTempo {
        /// Frame inside the stretch to retime — the play head.
        frame: u64,
        /// Beats per minute for that stretch.
        bpm: f64,
    },
}

/// A deck as the engine sees it.
///
/// C and D exist in the protocol from the start so that going from two decks to four is
/// not a protocol break (DJP-DECK-001, DJP-DECK-009).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DeckId {
    /// Deck A.
    A,
    /// Deck B.
    B,
    /// Deck C (R1).
    C,
    /// Deck D (R1).
    D,
}

impl DeckId {
    /// Number of decks the protocol knows about.
    pub const COUNT: usize = 4;

    /// Stable index of the deck, used for fixed-size tables.
    pub fn index(self) -> usize {
        match self {
            DeckId::A => 0,
            DeckId::B => 1,
            DeckId::C => 2,
            DeckId::D => 3,
        }
    }
}

/// Sections of global effects: left and right (owner's decision, 06.12).
pub const FX_SECTIONS: usize = 2;

/// Effect slots in one section. Slots are applied in parallel: each hears the section's bus, and what reaches the
/// master is the sum of their contributions.
pub const FX_SLOTS: usize = 4;

/// One coalesced slot per continuous control per deck, plus one per EQ band per deck.
///
/// The EQ needs its own block: a band is a separate knob, and with one slot per channel two knobs
/// moving at once would overwrite each other, so one of them would silently stop following the hand.
pub const COALESCE_SLOTS: usize = (CoalesceKey::COUNT - 1) * DeckId::COUNT
    + EqBand::COUNT * DeckId::COUNT
    + FX_SECTIONS * FX_SLOTS;

/// First slot of the section-slot block, which follows the EQ block: a slot of a global section is a knob of its own,
/// and eight of them cannot share the four deck slots.
pub const SECTION_SLOT_BASE: usize =
    (CoalesceKey::COUNT - 1) * DeckId::COUNT + EqBand::COUNT * DeckId::COUNT;

/// Position in the *source* material, in frames.
///
/// DJP-DATA-002: source frames and the device audio clock are different timebases and
/// are never mixed implicitly; any conversion names its `sample_rate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SourceFrame(pub u64);

/// Half-open range of source frames: `start..end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRange {
    /// First frame of the range.
    pub start: SourceFrame,
    /// One past the last frame of the range.
    pub end: SourceFrame,
}

impl FrameRange {
    /// Build a range, rejecting empty or inverted ones.
    pub fn new(start: u64, end: u64) -> Option<Self> {
        if end <= start {
            return None;
        }
        Some(Self {
            start: SourceFrame(start),
            end: SourceFrame(end),
        })
    }

    /// Number of frames in the range.
    pub fn len(&self) -> u64 {
        self.end.0.saturating_sub(self.start.0)
    }

    /// True when the range covers no frames.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// True when `frame` lies inside the range.
    pub fn contains(&self, frame: SourceFrame) -> bool {
        frame.0 >= self.start.0 && frame.0 < self.end.0
    }
}

/// What a cue command asks for (DJP-DECK-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CueAction {
    /// Store the current position in hotcue slot `0..8`.
    Set(u8),
    /// Remove hotcue slot `0..8`.
    Delete(u8),
    /// Jump playback to hotcue slot `0..8`.
    Jump(u8),
}

/// Which of the two range points of a track a command touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangePoint {
    /// Where the track begins for a hand: a load puts the playhead here.
    Start,
    /// Where the track ends for AutoMix: the virtual finish, not the end of the file.
    Stop,
}

/// What a range-point command asks for: the same three gestures a hotcue has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointAction {
    /// Store the point at the current position.
    Set,
    /// Remove the point.
    Delete,
    /// Move playback to the point.
    Jump,
}

/// Crossfader law: how the two sides trade level as the handle moves.
///
/// The law travels in the protocol rather than living in the engine, because a client has to show
/// which one is in force and a person will notice the difference between them (DJP-MIX-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossfaderCurve {
    /// Each side falls linearly; both sit at half at the centre.
    Linear,
    /// Quarter sine: each side sits at −3 dB at the centre and the energy sum stays at unity.
    /// The DJ default.
    #[default]
    ConstantPower,
    /// S-curve: flat at both extremes, steepest in the middle.
    Smooth,
    /// Cut: full until a quarter from the edge, then a hard cut, so both channels stay open across
    /// the middle. The scratch setting.
    Sharp,
    /// Cut-in: closed until `cut_in` percent of the travel, then open over a two-percent ramp in
    /// decibels. A scratch mixer's fader, where the open channel is a decision made at one end of the
    /// travel rather than a balance across it (DJP-MIX-004).
    Cut {
        /// Where the fader opens, in percent of the whole travel.
        cut_in: u8,
    },
}

/// Where a cut-in fader opens by default: five percent of the travel.
///
/// Hansen measures the cut-in of a scratch mixer's fader at 2–3 mm of 45 mm, which is 4,4–6,7 %; five
/// sits in the middle of what he measured.
pub const DEFAULT_CUT_IN_PERCENT: u8 = 5;

impl CrossfaderCurve {
    /// Every law, in the order a selector shows them.
    pub const ALL: [Self; 5] = [
        Self::ConstantPower,
        Self::Linear,
        Self::Smooth,
        Self::Sharp,
        Self::Cut {
            cut_in: DEFAULT_CUT_IN_PERCENT,
        },
    ];

    /// Name used on the wire and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::ConstantPower => "constant_power",
            Self::Smooth => "smooth",
            Self::Sharp => "sharp",
            Self::Cut { .. } => "cut",
        }
    }

    /// Parse a name; `None` for anything unknown, so a typo cannot silently mean the default.
    pub fn parse(name: &str) -> Option<Self> {
        let wanted = name.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|law| law.as_str() == wanted)
            // `cut:7` is the same law with the fader opening at seven percent: the value travels with the
            // name, so a client can ask for a sharp fader without a second command.
            .or_else(|| {
                let percent = wanted.strip_prefix("cut:")?.parse::<u8>().ok()?;
                Some(Self::Cut { cut_in: percent })
            })
    }
}

/// A band of the channel three-band equaliser (A14, DJP-MIX-002).
///
/// The band travels in the protocol rather than in the shell: a client names the knob it moved, and
/// the engine answers with the value it actually applied, so three knobs cannot each keep their own
/// idea of the setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqBand {
    /// Low shelf.
    Low,
    /// Mid peak.
    Mid,
    /// High shelf.
    High,
}

impl EqBand {
    /// Every band, in table order.
    pub const ALL: [Self; 3] = [Self::Low, Self::Mid, Self::High];

    /// How many bands a channel has.
    pub const COUNT: usize = Self::ALL.len();

    /// Stable index, used by the command queue and by the coefficient table.
    pub fn index(self) -> usize {
        match self {
            Self::Low => 0,
            Self::Mid => 1,
            Self::High => 2,
        }
    }

    /// Name used on the wire and on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Mid => "mid",
            Self::High => "high",
        }
    }

    /// Parse a name; `None` for anything unknown, so a typo cannot silently move another band.
    pub fn parse(name: &str) -> Option<Self> {
        let wanted = name.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|band| band.as_str() == wanted)
    }
}

/// How far a band can be lifted, in decibels — the DJ limit, not the studio one.
///
/// The boost is capped low on purpose: a shelf lift raises the loudness of the whole channel, and at
/// +26 dB one knob could double the level of a bass-heavy track (measured on our own curve: +11 dB
/// RMS at +12 dB of low shelf). +6 dB is what a mixer channel offers, and it is the number the curve
/// was measured against.
pub const EQ_BOOST_DB: f32 = 6.0;

/// How far a band can be cut with the ordinary law: a deep cut, but not a kill.
pub const EQ_CUT_DB: f32 = 26.0;

/// The floor of the knob, reached only in isolator mode.
///
/// -120 dB is silence in practice — a millionth of the signal — and it is still an ordinary shelf
/// coefficient, so a full kill needs no second filter and no mode in the engine: the knob law
/// decides how far left the hand can go, the filter simply obeys the number it is given.
pub const EQ_FLOOR_DB: f32 = -120.0;

/// The three band gains of one channel, in decibels.
///
/// This is both the payload of a knob command and the published state, so the number a person moves
/// and the number the strip draws are one number.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct EqGains {
    /// Low shelf gain.
    #[serde(default)]
    pub low_db: f32,
    /// Mid peak gain.
    #[serde(default)]
    pub mid_db: f32,
    /// High shelf gain.
    #[serde(default)]
    pub high_db: f32,
}

impl EqGains {
    /// Everything at unity: the section is then skipped rather than multiplied by one.
    pub const FLAT: Self = Self {
        low_db: 0.0,
        mid_db: 0.0,
        high_db: 0.0,
    };

    /// True when no band would change the signal.
    pub fn is_flat(&self) -> bool {
        self.low_db == 0.0 && self.mid_db == 0.0 && self.high_db == 0.0
    }

    /// One band's gain.
    pub fn band(&self, band: EqBand) -> f32 {
        match band {
            EqBand::Low => self.low_db,
            EqBand::Mid => self.mid_db,
            EqBand::High => self.high_db,
        }
    }

    /// Set one band, clamped into the accepted range.
    ///
    /// A value that is not a number is refused as unity: a NaN from a broken client must not become a
    /// filter that outputs silence and looks like a dead channel.
    pub fn set_band(&mut self, band: EqBand, gain_db: f32) {
        let value = if gain_db.is_finite() {
            gain_db.clamp(EQ_FLOOR_DB, EQ_BOOST_DB)
        } else {
            0.0
        };
        match band {
            EqBand::Low => self.low_db = value,
            EqBand::Mid => self.mid_db = value,
            EqBand::High => self.high_db = value,
        }
    }

    /// Every band inside the range and finite.
    pub fn clamped(self) -> Self {
        let mut out = self;
        for band in EqBand::ALL {
            out.set_band(band, out.band(band));
        }
        out
    }
}

/// One when the field is absent, so an older snapshot reads as unity gain rather than as silence.
fn unity() -> f32 {
    1.0
}

/// What a deck does when it follows another deck's beat (DJP-SYNC-002).
///
/// Off is the default and the honest state of a deck nobody synchronised: the phase is still reported,
/// because a DJ wants to see how far apart two decks are before deciding to lock them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    /// Nothing is followed; the deck keeps its own speed and its own beat.
    #[default]
    Off,
    /// Follow the master's tempo, keep the deck's own beat where it stands.
    Tempo,
    /// Follow the master's tempo and stand on its beat.
    Beat,
}

impl SyncMode {
    /// Whether the deck follows anything at all.
    ///
    /// Taken by reference because serde's `skip_serializing_if` hands it one: a mode of `off` is left
    /// off the wire rather than published twenty times a second.
    pub fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

/// One command from a client to the engine.
///
/// Every state change of the live engine goes through one of these (DJP-ARCH-001).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DjCommand {
    /// A press named by the shared vocabulary (`crates/dj-controller-core/src/actions.rs`).
    ///
    /// The engine resolves the name with the state it already owns — is the deck playing, is slip on, is the hotcue
    /// filled — so a key and a pad mean the same thing, and neither the window nor the service keeps a table of its own.
    Action {
        /// The name from the vocabulary, spelled as a profile spells it, for example deck_a.play.
        name: String,
        /// Where the browser's cursor stands: a load takes this, and the engine does not own the browser's view.
        #[serde(default)]
        browser_cursor: String,
        /// Whether the browser is on screen: a toggle of a thing the engine cannot see.
        #[serde(default)]
        browser_open: bool,
    },
    /// Transport: `enabled = false` is Stop, which is a critical command.
    Play {
        /// Target deck.
        deck: DeckId,
        /// True to play, false to stop.
        enabled: bool,
    },
    /// Prepare a file into a deck (ADR-0008).
    ///
    /// Acknowledged as `Accepted`, not `Applied`: the deck is playable only when the state reports
    /// `Ready`, because decoding and cache building happen off the audio path.
    Load {
        /// Target deck.
        deck: DeckId,
        /// Absolute path as the client spelled it.
        path: String,
    },
    /// Show the browser or fold it away.
    ///
    /// The panel has a VIEW button and the window has one of its own; both say the same thing here, so the two can
    /// never disagree about whether the collection is on screen.
    BrowserShow {
        /// True to put the browser on screen, false to fold it away.
        open: bool,
    },
    /// Start writing the master to a file, or stop writing it (DJP-MIX-005).
    ///
    /// A toggle, not a value: the engine holds whether a recording is running, so the window's button
    /// and a controller's button ask the same thing and cannot disagree about it.
    RecordToggle,
    /// Fold the browser away if it is on screen, show it if it is not.
    ///
    /// The engine holds that state, so the engine decides: a controller that cannot see the snapshots (an F1 on a rig
    /// without a deck panel) would otherwise repeat the same request forever (owner's report, 29.11).
    BrowserToggle,
    /// Say which deck a side of the panel is driving, so the window can show it and a press knows where to load.
    /// Say whether a controller is present: the service that owns the panel says yes while it is connected, and the
    /// engine says no when that connection ends — a service that is killed leaves no hidden buttons behind.
    PanelPresent {
        /// Whether the panel's service is connected and driving.
        present: bool,
    },
    /// The deck a side of the panel drives: the window shows it, and a load lands there.
    PanelDeck {
        /// Which side of the panel.
        side: PanelSide,
        /// The deck that side drives.
        deck: DeckId,
    },
    /// Move the browser's own left block — the collection, the playlists and the files — a row down (positive) or up.
    ///
    /// The same shape as `BrowserStep`, and for the same reason: the window is the only client that knows what the rail is
    /// showing and how deep the tree is, so the panel asks for a move rather than naming a row.
    BrowserPlaceStep {
        /// Rows to move; negative is up.
        delta: i32,
    },
    /// Open or close the level the left block's cursor is on: a folder in the playlist tree, or the place itself.
    BrowserPlaceToggle,
    /// Tell the engine where the browser's cursor stands, so the panel knows what a press would load.
    BrowserCursor {
        /// The path the cursor is on, as the window spells it.
        path: String,
    },
    /// Move the browser's cursor a row down (positive) or up (negative), as the browse encoder turns.
    ///
    /// A step, not a row number: the window is the only client that knows which list is showing, and a row number from
    /// the panel would mean a different track in the files list than in the collection.
    BrowserStep {
        /// Rows to move; negative is up.
        delta: i32,
    },
    /// Measure the deck's tempo again and replace the stored grid (B02, DJP-MEDIA-006).
    ///
    /// The deck's own analysis runs once, at load; this is the DJ saying "measure it again", after the
    /// first answer was wrong — so it overrides what the file remembers instead of deferring to it.
    AnalyzeTempo {
        /// Target deck.
        deck: DeckId,
        /// The file the deck holds, as the client spelled it when it loaded it.
        path: String,
    },
    /// Lock or unlock the beat grid of the track in this deck (DJP-SYNC-003).
    ///
    /// A locked grid is the DJ's decision made permanent: no measurement replaces it and no edit moves it.
    /// The flag lives in the track's metadata and in the collection, so it travels with the file.
    SetAnalysisLock {
        /// Target deck.
        deck: DeckId,
        /// The file the deck holds, as the client spelled it when it loaded it.
        path: String,
        /// True to lock the grid, false to unlock it.
        enabled: bool,
    },
    /// Edit the beat grid of the track in this deck (DJP-SYNC-003).
    ///
    /// The DJ is the one who decides where the beat is: the measurement is a first answer, and every
    /// edit here overrules it for good — the grid is written into the file and locked against the next
    /// automatic measurement.
    EditGrid {
        /// Target deck.
        deck: DeckId,
        /// The file the deck holds, as the client spelled it when it loaded it: the edit is written
        /// beside the music.
        path: String,
        /// What to do to the grid.
        edit: GridEdit,
    },
    /// Add files and folders to the collection (DJP-MEDIA-004).
    ///
    /// The engine does the work: the collection is written by one process, and the browser only says
    /// what the DJ picked. Progress and the duplicate question travel back in the snapshot.
    Import {
        /// Files and folders, as the browser spells them.
        paths: Vec<String>,
        /// The collection root to add them to.
        root: String,
        /// Run the batch on several workers.
        parallel: bool,
    },
    /// Read the collection again from the files: tags and metadata, then the genre counts.
    ///
    /// Files without a record are measured, the rest keep their measured tempo and key.
    Rescan {
        /// The folders to read.
        roots: Vec<String>,
    },
    /// Stop the running import between files: the file in hand is finished.
    ImportCancel,
    /// Measure a file that is not on a deck: tempo and key, written beside it (DJP-MEDIA-004).
    ///
    /// The collection asks for this when a track arrived without metadata, and when the DJ asks for the
    /// answer again. Acknowledged as `Accepted`: the measurement is a full decode and runs on a worker,
    /// so the new numbers appear in the file and in the next listing, not in this snapshot.
    AnalyzeTrack {
        /// The file to measure.
        path: String,
    },
    /// Measure several files at once, with progress published the way an import publishes it.
    ///
    /// The collection asks for this: one file from its menu, or a whole selection. The batch runs on a
    /// worker — a measurement is two full decodes per file — and `parallel` spreads it over threads.
    AnalyzeTracks {
        /// The files to measure.
        paths: Vec<String>,
        /// Run the batch on several workers.
        parallel: bool,
    },
    /// Measure the detailed features: Base when missing, then the cheap deep-1 pass.
    AnalyzeDetailed {
        /// The files to measure.
        paths: Vec<String>,
    },
    /// Create model stems for selected tracks without running Detailed analysis.
    CreateStems {
        /// The files to create stems for.
        paths: Vec<String>,
    },
    /// Suggest hotcues for selected tracks that already carry the full `deep` analysis level.
    AutoCues {
        /// The files to process; tracks below `deep` are refused by the engine.
        paths: Vec<String>,
    },
    /// Stop a running analysis between files: the file in hand is finished.
    AnalyzeCancel,
    /// Внешняя модель удара: скачать или удалить (ADR-0012).
    ///
    /// Экран показывает лицензию и атрибуцию до того, как отправит это, и решает сам: приложение
    /// работает и без модели, только уровнем темпа хуже.
    Model {
        /// Что сделать.
        op: ModelOp,
    },
    /// Answer the duplicate question the engine is waiting on.
    ImportAnswer {
        /// What to do with the file in question.
        answer: DuplicateAnswer,
    },
    /// Return a deck to `Empty` and stop it.
    Eject {
        /// Target deck.
        deck: DeckId,
    },
    /// The metronome: a click on every beat of this deck's grid (DJP-SYNC-003).
    ///
    /// A click is a reference, not part of the music. It follows the deck's own play head, so a paused
    /// deck is silent and a track that changes tempo clicks in its own tempo — and it goes out beside
    /// the mix on the master bus, because a reference nobody can hear beside the track is no use.
    Metronome {
        /// Target deck: whose grid the click follows.
        deck: DeckId,
        /// Whether the click sounds.
        enabled: bool,
    },
    /// Switch loop mode for a deck: on repeats every saved loop, off repeats none.
    SetLoopMode {
        /// Target deck.
        deck: DeckId,
        /// Whether loop mode is on.
        enabled: bool,
    },
    /// Set the two global grid modes the deck's performance controls obey.
    ///
    /// `snap` places stored markers (hotcues, Start/Stop points, loop edges) on the nearest
    /// beat-grid line. `quantize` defers cue jumps, loop switches, loop sizes/moves and beat
    /// jumps until playback reaches the next beat-grid line, so the action happens on the beat
    /// instead of between beats. The window owns both switches and forwards them here so a
    /// controller press and the deck's own buttons obey the same modes.
    SetGridModes {
        /// Place stored markers on the nearest line of the grid.
        snap: bool,
        /// Run a performance action when playback reaches the next line of the grid.
        quantize: bool,
    },
    /// Store the deck's active loop on a pad, so the same four bars come back with one press
    /// (DJP-DECK-003, DJP-DECK-004).
    SetPadLoop {
        /// Target deck.
        deck: DeckId,
        /// Hotcue slot `0..8`.
        slot: u8,
    },
    /// The name and the colour of a hotcue: what makes a pad recognisable in a dark booth.
    ///
    /// A cue's position is a `Cue` command; this one only writes what a hand sees, and it is critical
    /// because a lost rename is a lost piece of the DJ's own library.
    SetCueMeta {
        /// Target deck.
        deck: DeckId,
        /// Hotcue slot `0..8`.
        slot: u8,
        /// New name, or `None` to leave it alone.
        label: Option<String>,
        /// New colour as `#rrggbb`, or `None` to leave it alone.
        color: Option<String>,
    },
    /// Hotcue operation.
    Cue {
        /// Target deck.
        deck: DeckId,
        /// What to do with the slot.
        action: CueAction,
    },
    /// Start or stop point of a track: the same three gestures, on a point that is not a hotcue slot.
    SetRangePoint {
        /// Target deck.
        deck: DeckId,
        /// Which point.
        point: RangePoint,
        /// What to do with it.
        action: PointAction,
        /// Where to put the point; `None` means the position the deck is at now.
        ///
        /// Restoring a track reads its points back from the file, and a saved point is not the position the deck
        /// happens to stand at when the restore runs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<SourceFrame>,
    },
    /// Seek the source position.
    SeekFrames {
        /// Target deck.
        deck: DeckId,
        /// Destination in source frames.
        frame: SourceFrame,
    },
    /// Play the material backwards from the playhead (DJP-DECK-007).
    ///
    /// Critical: a lost "off" would leave a deck running into the start of the file. A deck whose
    /// source cannot be walked backwards — one still streaming from disk — refuses with `NotSupported`,
    /// because the alternative is a callback waiting on a decoder.
    SetReverse {
        /// Target deck.
        deck: DeckId,
        /// Whether the material plays backwards.
        enabled: bool,
    },
    /// Switch slip on or off (DJP-DECK-007).
    ///
    /// With slip on, a jump or a loop moves the sound but not the virtual play head; switching it off
    /// puts the sound where the track would be. Critical: a lost "off" would leave the deck slipped.
    SetSlip {
        /// Target deck.
        deck: DeckId,
        /// Whether slip is on.
        enabled: bool,
    },
    /// Select playable lanes in Vocal, Drum, Bass, Other order; an empty mask returns to Original.
    SetStemSelection {
        /// Target deck.
        deck: DeckId,
        /// Which available lanes replace the original mix.
        selection: [bool; 4],
    },
    /// Beatjump: move the play head by a musical distance (DJP-DECK-006).
    ///
    /// Fractions and multiples of a beat are one command: `beats` is a number and its sign says which
    /// way. With `quantize` the jump lands on a line of the deck's grid — the grid the loop button and
    /// the wave already obey — and without it the jump is a plain step of time from where the play head
    /// stands, offset inside the beat kept.
    BeatJump {
        /// Target deck.
        deck: DeckId,
        /// Beats to move: `0.25`, `0.5`, `1`, `2`, `4`, `8`, `32`; negative jumps back.
        beats: f64,
        /// Land on the grid instead of a plain step of time.
        quantize: bool,
    },
    /// Tempo change, 1.0 is the source tempo.
    SetTempoRatio {
        /// Target deck.
        deck: DeckId,
        /// Playback rate multiplier.
        ratio: f64,
    },
    /// Follow another deck's beat, or stop following it (DJP-SYNC-002).
    Sync {
        /// The following deck.
        deck: DeckId,
        /// What it follows: nothing, the tempo, or the tempo and the beat.
        mode: SyncMode,
    },
    /// Make this deck the master the others follow (DJP-SYNC-001).
    ///
    /// A master is a deck, not a number: the others need its beat, not only its tempo, and a tempo
    /// without a phase cannot put two kicks together.
    Master {
        /// The deck that leads.
        deck: DeckId,
    },
    /// No deck leads until a hand names one (DJP-SYNC-001).
    ///
    /// The decks that were following stop following, and keep playing exactly as they were: the tempo
    /// a hand set is a decision, not a state to undo. A lit SYNC over nothing would be a button lying
    /// about what it does, so the mode goes off with the leader.
    MasterOff,
    /// A hand on the record (DJP-DECK-009): the speed it moves the material at, and whether it holds.
    ///
    /// The speed is physical — source frames per second, signed — so the shell can work it out from the
    /// mouse and the zoom alone, without knowing the deck's device rate. The engine turns it into the
    /// deck's own units. Continuous by nature: the shell sends it while the hand moves and stops sending
    /// when the hand lets go, which is why a still hand is `speed: 0` and not a missing command.
    Hand {
        /// Target deck.
        deck: DeckId,
        /// Source frames per second; positive is forward, negative is back, zero is a hand that holds
        /// the record still — silence, because the needle sits in a groove that is not moving.
        speed: f64,
        /// True while the hand is on the record.
        held: bool,
    },
    /// Bend the rate the way a hand on the platter does (DJP-DECK-006): `-1 … 1`, zero lets go.
    ///
    /// Continuous: the shell sends the deflection while the control is held and zero on release. It is
    /// not a tempo change — the fader keeps its value, and the deck returns to it when the hand is off.
    Nudge {
        /// Target deck.
        deck: DeckId,
        /// Deflection, `-1 … 1`, of the deck's nudge range.
        amount: f32,
    },
    /// Channel gain in linear units (1.0 = unity).
    SetChannelGain {
        /// Target deck / channel.
        deck: DeckId,
        /// Linear gain.
        linear_gain: f32,
    },
    /// One band of a channel's three-band equaliser, in decibels (A14, DJP-MIX-002).
    ///
    /// One band per command: the shell sends exactly the band the hand touched, and the queue keeps
    /// a slot per band, so two knobs moving together do not cancel each other.
    SetChannelEq {
        /// Target deck / channel.
        deck: DeckId,
        /// Which band moved.
        band: EqBand,
        /// New gain, clamped to `EQ_FLOOR_DB`…`EQ_BOOST_DB` by the engine.
        gain_db: f32,
    },
    /// Crossfader position, 0.0 = A, 1.0 = B.
    SetCrossfader {
        /// Linear position.
        position: f32,
    },
    /// Choose the crossfader law.
    SetCrossfaderCurve {
        /// The law to use from the next block on.
        curve: CrossfaderCurve,
    },
    /// Turn the crossfader round: the handle on the left opens the other side.
    ///
    /// A scratch DJ holds the fader in whichever hand the routine needs, so the direction is a decision about
    /// the instrument, not about the track.
    SetHamster {
        /// True when the fader is reversed.
        on: bool,
    },
    /// Master output gain in linear units (1.0 = unity); the knob at the top of the mixer.
    SetMasterGain {
        /// Linear gain.
        linear_gain: f32,
    },
    /// The channel fader of a channel: the level control a hand rides during a mix.
    ///
    /// A fader is not a gain. Gain (trim) is set once per track to line up levels and sits before the
    /// EQ; the fader moves continuously after it, and the two must not share one number: a knob that
    /// is re-trimmed mid-set and a fader that is thrown at the same moment would fight each other.
    /// 0.0 is silence, 1.0 is unity — a channel fader does not boost.
    SetChannelFader {
        /// Target deck / channel.
        deck: DeckId,
        /// Fader position, 0.0 … 1.0.
        position: f32,
    },
    /// Put a channel into the headphones, or take it out (monitoring).
    ///
    /// The cued channel is heard in the headphones after its own volume knob and its EQ, before the channel
    /// fader and before the crossfader: a DJ listens to what is coming next, not to what the room already hears.
    SetChannelCue {
        /// Target deck / channel.
        deck: DeckId,
        /// True when the channel feeds the headphone bus.
        on: bool,
    },
    /// Headphone volume in linear units (1.0 = unity); applies to the headphones, never to the room.
    SetCueGain {
        /// Linear gain.
        linear_gain: f32,
    },
    /// How much of the headphones is monitoring against the main mix: 1.0 is monitoring only, 0.0 is the room.
    SetCueMix {
        /// Proportion, 0.0 … 1.0.
        mix: f32,
    },
    /// Set one deck's effect: which unit, how much of it, and whether it is in the path at all.
    ///
    /// The patch travels whole on every change — a knob sends the amount, a switch sends the same patch with
    /// `enabled` turned around — because a partial patch makes the engine guess which field the DJ meant, and a guess
    /// that is wrong is a knob that springs back.
    SetDeckFx {
        /// Target deck.
        deck: DeckId,
        /// The whole patch.
        patch: FxPatch,
    },
    /// Set one slot of a global effect section: which kind, how much of it, and whether it is in the path.
    ///
    /// A slot is addressed by its section and its place in it, because that is what the window shows: two sections of
    /// four. The patch travels whole, for the same reason it does on a deck — a partial patch makes the engine guess,
    /// and a guess that is wrong is a knob that springs back.
    SetSectionSlot {
        /// Section number, 0 (left) … 1 (right).
        section: u8,
        /// Slot in the section, 0 … 3.
        slot: u8,
        /// The whole patch.
        patch: FxPatch,
    },
    /// Route one channel into a global effect section, or take it out.
    ///
    /// The level is a fraction rather than a switch even though the window sends only 0 and 1 today: the wire format
    /// will not have to change the day a send becomes a knob.
    SetChannelSend {
        /// Target deck: a channel is a deck's strip, and the shell knows its decks by name.
        deck: DeckId,
        /// Section number, 0 (left) … 1 (right).
        section: u8,
        /// Send level, 0.0 … 1.0.
        level: f32,
    },
    /// Activate, move or clear a loop.
    SetLoop {
        /// Target deck.
        deck: DeckId,
        /// Loop region, or `None` to clear it.
        region: Option<FrameRange>,
    },
    /// Put a loop of a musical length under the play head (DJP-DECK-005).
    ///
    /// A loop made by two presses is the frames between them: musical only if the hand was on the beat.
    /// This one is built from the grid instead — the start snaps to the nearest beat and the end is
    /// `beats` beats later, so the seam is where the bar is. Refused when the deck has no grid, when
    /// `beats` is zero, or when the region would cross another loop.
    LoopBeats {
        /// Target deck.
        deck: DeckId,
        /// Length in beats: fractions (1/4, 1/2) and multiples (1, 2, 4, 8, 16, 32, 64).
        beats: f64,
    },
    /// Move the active loop by whole beats, keeping its length (DJP-DECK-005).
    ///
    /// The play head that stood inside the loop moves with it: a loop that is moved out from under the
    /// sound is a jump, and the DJ asked for a loop, not for a jump.
    LoopMove {
        /// Target deck.
        deck: DeckId,
        /// Beats to move: positive is later in the track, negative is earlier.
        beats: i32,
    },
    /// The panel's Loop button was pressed: the same press the window's own button makes (DJP-DECK-005).
    ///
    /// What the press means — the first that marks a loop's start, the second that closes it, or a switch of the mode
    /// inside a saved loop — is decided where the button is drawn. The deck only counts the press, so the hand on the
    /// panel and the hand on the screen run one function and not two that drift apart.
    LoopPress {
        /// Target deck.
        deck: DeckId,
    },
    /// Preview: one track played into the monitor bus, apart from the decks (owner's request, 02.12).
    ///
    /// The DJ listens to a track before he loads it. The preview goes to the headphones when the settings
    /// name a monitor, and to the master when they do not; nothing of the master processing touches it and
    /// nothing of it reaches the room. It is a playhead and a volume, and that is all it is.
    Preview(PreviewAction),
    /// Ask for a page of the collection (DJP-MEDIA-007).
    ///
    /// Not a deck command: it never reaches the audio path. The answer arrives in the snapshot's
    /// `collection`, carrying the `id` of this question — an answer to somebody else's question is not
    /// an answer.
    QueryCollection {
        /// What to show: the order, the genres, the search and the page.
        query: CollectionQuery,
    },
    /// Build a non-persistent playlist preview from Detailed analysis.
    PlanPlaylist {
        /// The user's hard constraints and target curve.
        request: PlaylistPlanRequest,
    },
    /// Play a playlist by itself: one track after another, joined by a fade of the channel faders
    /// (owner's request, 03.12).
    ///
    /// The crossfader is not part of it: the joint is two channel faders, and in this mode the engine drives
    /// them itself, ignoring the hardware ones until the mode ends.
    AutoMix {
        /// The gesture.
        op: AutoMixOp,
    },
    /// Ask for a page of one playlist (DJP-MEDIA-004).
    ///
    /// Not a deck command, like the collection's page: it never reaches the audio path, and the answer
    /// arrives in the snapshot's `playlist_page`, carrying the `id` of this question.
    QueryPlaylist {
        /// Which playlist, and what of it.
        query: PlaylistQuery,
    },
    /// An edit of the playlists (DJP-MEDIA-004): one command, the shapes of the edits inside.
    Playlists {
        /// The edit: which playlist, and what to do with it.
        op: PlaylistOp,
    },
    /// A script command: load, start, stop or remove a script.
    ///
    /// The script is resolved and validated before it is queued: a script that names a deck that is not
    /// there, an action that is not in the vocabulary, or an event that cannot be reached is refused here,
    /// not at the next grid line.
    Script {
        /// The gesture.
        op: ScriptOp,
    },
}

impl DjCommand {
    /// Commands that must never be dropped or coalesced.
    ///
    /// Losing Stop, Load or Seek silently is a defect (DJP-ARCH-002/003); continuous
    /// controls are the only ones allowed to collapse.
    pub fn is_critical(&self) -> bool {
        match self {
            // A press is one gesture: half of it is a wrong state, so a name is never coalesced.
            DjCommand::Action { .. }
            | DjCommand::Play { .. }
            | DjCommand::Metronome { .. }
            | DjCommand::SetPadLoop { .. }
            | DjCommand::SetLoopMode { .. }
            | DjCommand::SetGridModes { .. }
            | DjCommand::SetCueMeta { .. }
            | DjCommand::Cue { .. }
            | DjCommand::SetRangePoint { .. }
            | DjCommand::SeekFrames { .. }
            | DjCommand::SetLoop { .. }
            | DjCommand::LoopBeats { .. }
            | DjCommand::LoopMove { .. }
            | DjCommand::LoopPress { .. }
            | DjCommand::BeatJump { .. }
            | DjCommand::SetSlip { .. }
            | DjCommand::SetStemSelection { .. }
            | DjCommand::SetReverse { .. }
            // A hand's speed is a continuous control: the next update is a millisecond away, and the one
            // that matters is the last before the hand stops.
            | DjCommand::Hand { .. }
            | DjCommand::Sync { .. }
            | DjCommand::Master { .. }
            | DjCommand::MasterOff
            | DjCommand::Load { .. }
            // A nudge is one row of a list: dropping it loses the row the DJ turned to.
            | DjCommand::BrowserStep { .. }
            | DjCommand::BrowserPlaceStep { .. }
            | DjCommand::BrowserPlaceToggle
            // Which deck a side drives: losing it puts a press into a deck nobody is looking at.
            | DjCommand::PanelDeck { .. }
            | DjCommand::PanelPresent { .. }
            | DjCommand::BrowserShow { .. }
            | DjCommand::BrowserToggle
            // A press of Rec is one of a handful in a set: losing it loses the recording.
            | DjCommand::RecordToggle
            // A preview is one press on a track: dropping it loses the track the DJ wanted to hear.
            | DjCommand::Preview { .. }
            | DjCommand::BrowserCursor { .. }
            | DjCommand::AnalyzeTempo { .. }
            | DjCommand::EditGrid { .. }
            | DjCommand::SetAnalysisLock { .. }
            | DjCommand::Import { .. }
            | DjCommand::Rescan { .. }
            | DjCommand::ImportCancel
            | DjCommand::AnalyzeTrack { .. }
            | DjCommand::AnalyzeTracks { .. }
            | DjCommand::AnalyzeDetailed { .. }
            | DjCommand::CreateStems { .. }
            | DjCommand::AutoCues { .. }
            | DjCommand::AnalyzeCancel
            | DjCommand::ImportAnswer { .. }
            | DjCommand::Model { .. }
            | DjCommand::QueryCollection { .. }
            | DjCommand::PlanPlaylist { .. }
            | DjCommand::QueryPlaylist { .. }
            | DjCommand::Playlists { .. }
            // A start, a stop and a next are presses: dropping one loses the row the DJ asked for.
            | DjCommand::AutoMix { .. }
            | DjCommand::Eject { .. }
            // A script load, start, stop or remove is one gesture: dropping it loses the script the DJ
            // asked for, and the events it will fire.
            | DjCommand::Script { .. } => true,
            DjCommand::SetTempoRatio { .. }
            | DjCommand::Nudge { .. }
            | DjCommand::SetChannelGain { .. }
            | DjCommand::SetChannelFader { .. }
            | DjCommand::SetChannelCue { .. }
            | DjCommand::SetChannelSend { .. }
            | DjCommand::SetDeckFx { .. }
            | DjCommand::SetSectionSlot { .. }
            | DjCommand::SetCueGain { .. }
            | DjCommand::SetCueMix { .. }
            | DjCommand::SetChannelEq { .. }
            | DjCommand::SetCrossfader { .. }
            | DjCommand::SetHamster { .. }
            | DjCommand::SetCrossfaderCurve { .. }
            | DjCommand::SetMasterGain { .. } => false,
        }
    }

    /// Fixed queue slot for this continuous control, or `None` for critical commands.
    ///
    /// The slot includes the deck: a gain change on deck B must not overwrite the pending
    /// gain of deck A. Critical commands never share a slot (DJP-ARCH-003).
    pub fn coalesce_slot(&self) -> Option<usize> {
        let key = self.coalesce_key()?;
        let deck = match self {
            DjCommand::SetTempoRatio { deck, .. }
            | DjCommand::Nudge { deck, .. }
            | DjCommand::SetChannelGain { deck, .. }
            | DjCommand::SetChannelFader { deck, .. }
            | DjCommand::SetChannelCue { deck, .. }
            | DjCommand::SetDeckFx { deck, .. }
            | DjCommand::SetChannelEq { deck, .. } => deck.index(),
            DjCommand::SetSectionSlot { section, slot, .. } => {
                *section as usize * FX_SLOTS + *slot as usize
            }
            _ => 0,
        };
        Some(match self {
            // The EQ block lives after the deck-wide controls, so the two schemes cannot overlap.
            DjCommand::SetChannelEq { band, .. } => {
                CoalesceKey::EQ_SLOT_BASE + deck * EqBand::COUNT + band.index()
            }
            // The section slots live in their own block after the EQ: eight knobs cannot share four deck slots.
            DjCommand::SetSectionSlot { .. } => SECTION_SLOT_BASE + deck,
            _ => key.index() * DeckId::COUNT + deck,
        })
    }

    /// Slot a continuous control collapses into, or `None` for critical commands.
    ///
    /// A newer value supersedes an older one, so a fader flood cannot push critical
    /// commands out of the queue.
    pub fn coalesce_key(&self) -> Option<CoalesceKey> {
        match self {
            DjCommand::SetTempoRatio { .. } => Some(CoalesceKey::Tempo),
            DjCommand::Nudge { .. } => Some(CoalesceKey::Nudge),
            DjCommand::SetChannelGain { .. } => Some(CoalesceKey::ChannelGain),
            DjCommand::SetChannelFader { .. } => Some(CoalesceKey::ChannelFader),
            DjCommand::SetDeckFx { .. } => Some(CoalesceKey::DeckFx),
            DjCommand::SetSectionSlot { .. } => Some(CoalesceKey::UnitFx),
            DjCommand::SetChannelCue { .. } => Some(CoalesceKey::ChannelCue),
            DjCommand::SetCueGain { .. } => Some(CoalesceKey::CueGain),
            DjCommand::SetCueMix { .. } => Some(CoalesceKey::CueMix),
            DjCommand::SetChannelEq { .. } => Some(CoalesceKey::ChannelEq),
            DjCommand::SetCrossfader { .. } => Some(CoalesceKey::Crossfader),
            DjCommand::SetCrossfaderCurve { .. } => Some(CoalesceKey::CrossfaderCurve),
            DjCommand::SetMasterGain { .. } => Some(CoalesceKey::MasterGain),
            _ => None,
        }
    }
}

/// Key of a coalesced control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CoalesceKey {
    /// Tempo ratio of a deck.
    Tempo,
    /// Channel gain of a deck.
    ChannelGain,
    /// Crossfader position.
    Crossfader,
    /// Crossfader law: only the last choice matters.
    CrossfaderCurve,
    /// Master gain: only the last value matters.
    MasterGain,
    /// Channel fader of a deck: the last position wins.
    ChannelFader,
    /// Deck effect: a knob turned quickly must not queue up, and a switch pressed twice must end where the hand left
    /// it.
    DeckFx,
    /// A nudge of a deck: the last deflection wins.
    Nudge,
    /// A cued channel: the last press wins.
    ChannelCue,
    /// Headphone volume: only the last value matters.
    CueGain,
    /// The proportion between monitoring and the main mix: only the last value matters.
    CueMix,
    /// One band of a deck's equaliser: the last value of that band wins.
    ChannelEq,
    /// A master unit's patch: a knob turned quickly must not queue up.
    UnitFx,
}

impl CoalesceKey {
    /// Number of distinct coalesced controls.
    ///
    /// This has to name every variant: it sizes the queue, and it used to say three while five keys
    /// existed, so the master gain landed past the end of the array.
    pub const COUNT: usize = 13;

    /// First slot of the EQ block: the deck-wide controls come first, one block of `DeckId::COUNT`
    /// slots each.
    pub const EQ_SLOT_BASE: usize = (Self::COUNT - 1) * DeckId::COUNT;

    /// Stable index of this key, used by the fixed-size queue.
    pub fn index(self) -> usize {
        match self {
            CoalesceKey::Tempo => 0,
            CoalesceKey::ChannelGain => 1,
            CoalesceKey::Crossfader => 2,
            CoalesceKey::CrossfaderCurve => 3,
            CoalesceKey::MasterGain => 4,
            CoalesceKey::ChannelFader => 5,
            CoalesceKey::Nudge => 6,
            // Monitoring's three controls come before the EQ, so the EQ block still sits last: its slots are a
            // block of three per deck, placed after every deck-wide control.
            CoalesceKey::ChannelCue => 7,
            CoalesceKey::CueGain => 8,
            CoalesceKey::CueMix => 9,
            // The deck's effect is a whole patch, so it holds one slot per deck like the fader does; the EQ block
            // still comes last, because its three bands need a block of their own.
            CoalesceKey::ChannelEq => 12,
            CoalesceKey::DeckFx => 10,
            // The units hold one slot each, like a deck-wide control: their block comes before the EQ's.
            CoalesceKey::UnitFx => 11,
        }
    }
}

/// Identifier of a command, unique within an engine epoch.
pub type CommandId = u64;

/// A command bound to the audio-clock sample at which it must take effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduledCommand {
    /// Identifier echoed back in the ack.
    pub id: CommandId,
    /// Device-clock sample (not a source frame) at which it becomes effective.
    pub effective_sample: u64,
    /// The command itself.
    pub command: DjCommand,
}

/// Who issued a command, so a stuck controller is distinguishable from a stuck UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandOrigin {
    /// The user interface process.
    Ui,
    /// A MIDI/HID controller adapter.
    Controller,
    /// The engine itself (scheduler, session restore).
    Internal,
}

/// Что сделать с внешней моделью удара.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelOp {
    /// Скачать величину (`full` или `small`) в хранилище пользователя.
    Download {
        /// Величина из манифеста.
        variant: String,
    },
    /// Удалить установленную величину.
    Delete {
        /// Величина из манифеста.
        variant: String,
    },
    /// Скачать другую модель по идентификатору и варианту из её манифеста.
    DownloadAsset {
        /// Идентификатор записи модели.
        id: String,
        /// Вариант записи модели.
        variant: String,
    },
    /// Поставить ONNX Runtime для видеокарты: на Linux — сама библиотека, на Windows — она и библиотеки NVIDIA,
    /// которые грузит её провайдер.
    InstallRuntime,
    /// Убрать рантайм из хранилища.
    DeleteRuntime,
}

/// Outcome of a command, reported back to the issuer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AckStatus {
    /// Queued; it will be applied at or after its `effective_sample`.
    Accepted,
    /// Rejected before touching engine state; nothing changed.
    Rejected(RejectReason),
    /// Applied exactly at this audio-clock sample.
    Applied {
        /// Device-clock sample of application.
        at_sample: u64,
    },
}

/// Why a command was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RejectReason {
    /// No room left in the queue for this class of command.
    QueueFull,
    /// The engine does not implement this command yet.
    NotSupported,
    /// A parameter was outside its accepted range.
    InvalidValue,
    /// The deck is playing: loading would cut the track the room is dancing to.
    Busy,
    /// The command was addressed to an older engine epoch.
    StaleEpoch,
    /// The named thing does not exist (a script, a collection page, a playlist).
    NotFound,
}

/// A recording in progress, as the client needs to see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingState {
    /// Frames written into the file so far.
    pub frames: u64,
    /// Frames the writer had to drop because it fell behind.
    pub overruns: u64,
    /// Rate the file is written at.
    pub sample_rate: u32,
    /// Bits per sample the file is written with.
    pub bit_depth: u8,
}

/// Acknowledgement of a single command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ack {
    /// Identifier of the command being acknowledged.
    pub command_id: CommandId,
    /// What happened to it.
    pub status: AckStatus,
}

impl Ack {
    /// The command was queued.
    pub fn accepted(command_id: CommandId) -> Self {
        Self {
            command_id,
            status: AckStatus::Accepted,
        }
    }

    /// The command was applied at `at_sample`.
    pub fn applied(command_id: CommandId, at_sample: u64) -> Self {
        Self {
            command_id,
            status: AckStatus::Applied { at_sample },
        }
    }

    /// The command was rejected for `reason`.
    pub fn rejected(command_id: CommandId, reason: RejectReason) -> Self {
        Self {
            command_id,
            status: AckStatus::Rejected(reason),
        }
    }
}

/// Hotcue slots a deck exposes (DJP-DECK-003).
pub const HOTCUE_SLOTS: usize = 8;

/// How far a deck has got with preparing its material.
///
/// `Ready` is what ADR-0008 calls the moment a deck may be played: index built and window filled
/// for lossless, PCM written for lossy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeckLoad {
    /// Nothing loaded.
    Empty,
    /// Decoding, indexing or building the PCM cache.
    Loading {
        /// 0.0 … 1.0, as reported by the loader.
        progress: f32,
    },
    /// Playable.
    Ready,
    /// The file could not be prepared; the message is shown to the user as-is.
    Failed {
        /// Short, already user-facing reason.
        message: String,
    },
}

/// Track metadata a display needs. Unknown fields stay `None` rather than a guess.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackMeta {
    /// Track title.
    pub title: String,
    /// Artist, empty when unknown.
    pub artist: String,
    /// Duration in source frames, when the container states it.
    pub duration_frames: Option<u64>,
    /// Beats per minute, once analysis exists (DJP-MEDIA-006).
    pub bpm: Option<f64>,
    /// Frame of the first beat of the grid: the beat lines sit at
    /// `first_beat_frame + k · 60 / bpm · rate`. Defaulted and omitted when unknown, so a snapshot from
    /// a build without a tempo detector reads the same as one from a file without a measured grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_beat_frame: Option<u64>,
    /// The beat grid in full: one segment per tempo, so a track that changes tempo is described
    /// honestly (DJP-SYNC-003). Absent when nothing was measured and nothing was edited, which reads
    /// the same as a file without a grid; `bpm` and `first_beat_frame` stay as the first segment for
    /// clients that only know a single tempo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<BeatGrid>,
    /// Musical key, once analysis exists.
    pub key: Option<String>,
    /// The DJ locked this track's beat grid: no measurement and no grid edit may touch it.
    ///
    /// Defaulted and omitted when off, so a client that knows nothing of the lock reads the same document.
    #[serde(default, skip_serializing_if = "is_false")]
    pub analysis_lock: bool,
}

/// Peak levels for meters, linear 0.0 … 1.0.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Levels {
    /// Left channel peak.
    pub peak_left: f32,
    /// Right channel peak.
    pub peak_right: f32,
    /// Left bar value: the peak held and falling back, which is what a meter shows.
    ///
    /// Defaulted, so a snapshot from a build without ballistics still reads: a client that knows
    /// nothing about the fall back is not a protocol error.
    #[serde(default)]
    pub held_left: f32,
    /// Right bar value.
    #[serde(default)]
    pub held_right: f32,
}

impl Levels {
    /// Silence.
    pub const SILENT: Levels = Levels {
        peak_left: 0.0,
        peak_right: 0.0,
        held_left: 0.0,
        held_right: 0.0,
    };
}

/// Whether a count or a rate is zero, so a field that says nothing stays off the wire.
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Whether a bend is at rest, so a nudge that is not happening stays off the wire.
fn is_no_bend(value: &f32) -> bool {
    value.abs() < f32::EPSILON
}

/// Whether a flag is false, so a switch that is off stays off the wire.
/// A flag that is true unless a snapshot says otherwise.
fn yes() -> bool {
    true
}

/// The ten percent of beat match the engine was built with, for a client that names no limit.
fn ten() -> f64 {
    10.0
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Whether a lane mask selects nothing, so its default stays off the wire.
fn is_no_stems(value: &[bool; 4]) -> bool {
    value.iter().all(|selected| !selected)
}

/// Whether a count of events is zero: a deck that has never clicked says nothing about clicks.
/// The same for the frame rate, which is a `u32` on the wire.
fn is_zero_frame_hz(value: &u32) -> bool {
    *value == 0
}

fn is_zero_f32(value: &f32) -> bool {
    value.abs() < 1e-6
}

/// A channel that sends to no section: nothing to say on the wire.
fn sends_nowhere(sends: &[f32; 2]) -> bool {
    sends.iter().all(|level| *level == 0.0)
}

fn is_zero_count(value: &u64) -> bool {
    *value == 0
}

/// Whether a meter is silent, so a bus nobody listens to says nothing on the wire.
fn levels_are_silent(levels: &Levels) -> bool {
    levels.peak_left == 0.0
        && levels.peak_right == 0.0
        && levels.held_left == 0.0
        && levels.held_right == 0.0
}

/// Whether the headphone knobs are where they start: the document stays as it was for a client that never
/// touched monitoring.
fn headphones_are_default(levels: &HeadphoneLevels) -> bool {
    *levels == HeadphoneLevels::default()
}

/// What the headphones are set to: the two knobs in the middle of the mixer.
///
/// Defaulted, so a snapshot from a build without monitoring still parses here — and so a client can tell
/// "monitoring is silent" from "this build has no monitoring".
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HeadphoneLevels {
    /// Volume, linear.
    pub gain: f32,
    /// Proportion between monitoring and the main mix: 1.0 is monitoring only.
    pub mix: f32,
}

impl Default for HeadphoneLevels {
    fn default() -> Self {
        // The default the mixer starts at: the headphones hear the cued channels, and nothing has been turned down.
        Self {
            gain: 1.0,
            mix: 1.0,
        }
    }
}

/// Which effect stands in the deck's slot (DJP-FX-004: the initial set).
///
/// One at a time: the DJ asked for a knob and a switch per deck, and a chain of effects is a separate
/// piece of work (DJP-FX-002). The names are wire format — see `dj-fx/tests/kinds.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FxKind {
    /// Bipolar DJ filter: the centre is the signal itself, one way cuts the highs, the other the lows.
    ///
    /// The default: a fresh slot is the signal itself, so the first thing a DJ sees is not a deck that already
    /// sounds changed.
    #[default]
    Filter,
    /// Delay line locked to the track's beat, with feedback and a damped tail.
    Echo,
    /// Beat repeat: the last fraction of a beat loops while the switch is held.
    Roll,
    /// Short modulated delay with feedback: the comb that sweeps.
    Flanger,
    /// Cascaded all-pass stages swept by an oscillator: the notches that move.
    Phaser,
    /// Quantised amplitude and sample-and-hold: the dirty digital sound.
    Bitcrusher,
    /// Noise through a resonant band-pass, its centre on the knob: the sweep.
    Noise,
    /// Delay whose repeats alternate between the channels (wave 1 of the catalogue).
    PingPong,
    /// Delay with the imperfections of tape: wow, flutter, saturation and a damped tail.
    Tape,
    /// Delay whose repeats come back through a band-pass, so the tail is a colour.
    FilteredDelay,
    /// Delay locked to a musical fraction of the beat, the fraction chosen by the knob.
    BeatDelay,
    /// A slice of the beat, caught and repeated behind a gate.
    StutterGate,
    /// Only a band of the deck survives, and the knob chooses where the band sits (wave 2).
    BandPass,
    /// A short delay fed back on itself: a comb whose pitch follows the knob.
    Comb,
    /// Low and high ends pulled in opposite directions: the deck leans one way.
    Tilt,
    /// The channel's own three-band equaliser, driven by one knob.
    ChannelEq,
    /// The three-way crossover with a kill on the ends.
    Isolator,
    /// Soft clipping: the deck is pushed into a curve, and the harmonics are the sound (wave 3).
    Drive,
    /// The deck sampled far below its own rate: the staircase is the effect.
    SampleRateReducer,
    /// The signal folded back on itself instead of clipped.
    Wavefolder,
    /// A peak compressor: the loud parts come down.
    Compressor,
    /// A noise gate: what is below the threshold is taken away.
    Gate,
    /// A ceiling for this deck alone.
    ChannelLimiter,
    /// Two modulated taps a quarter cycle apart: the widened copy (wave 4).
    Chorus,
    /// The level moves with a sine, both channels together.
    Tremolo,
    /// The deck walks between the speakers.
    AutoPan,
    /// The pitch moves: a delay whose length keeps changing.
    Vibrato,
    /// The deck multiplied by a sine carrier: the sidebands are the sound.
    RingModulator,
    /// Every partial moves by the same number of hertz.
    FrequencyShifter,
    /// The resonances of a mouth, and the knob walks between vowels.
    Formant,
    /// A fixed sixteen-step gate locked to the beat (wave 5).
    TranceGate,
    /// Slices of the beat, each heard twice before the head moves on.
    BeatSlicer,
    /// The newest window of the beat, played backwards.
    Reverse,
    /// The deck slowed to nothing, then let go again.
    TapeStop,
    /// Each slice twice, then the beat thrown forward by a slice.
    StutterJump,
    /// A metal sheet: short and bright (wave 6).
    Plate,
    /// A large space: long and dark.
    Hall,
    /// A booth: short and dry.
    Room,
    /// The delay-line shifter: an octave either way (wave 7).
    PitchShifter,
    /// A square at half the deck's frequency.
    Octaver,
}

impl FxKind {
    /// The number the state cell and the shell's lists use.
    pub fn index(self) -> u8 {
        match self {
            Self::Filter => 0,
            Self::Echo => 1,
            Self::Roll => 2,
            Self::Flanger => 3,
            Self::Phaser => 4,
            Self::Bitcrusher => 5,
            Self::Noise => 6,
            Self::PingPong => 7,
            Self::Tape => 8,
            Self::FilteredDelay => 9,
            Self::BeatDelay => 10,
            Self::StutterGate => 11,
            Self::BandPass => 12,
            Self::Comb => 13,
            Self::Tilt => 14,
            Self::ChannelEq => 15,
            Self::Isolator => 16,
            Self::Drive => 17,
            Self::SampleRateReducer => 18,
            Self::Wavefolder => 19,
            Self::Compressor => 20,
            Self::Gate => 21,
            Self::ChannelLimiter => 22,
            Self::Chorus => 23,
            Self::Tremolo => 24,
            Self::AutoPan => 25,
            Self::Vibrato => 26,
            Self::RingModulator => 27,
            Self::FrequencyShifter => 28,
            Self::Formant => 29,
            Self::TranceGate => 30,
            Self::BeatSlicer => 31,
            Self::Reverse => 32,
            Self::TapeStop => 33,
            Self::StutterJump => 34,
            Self::Plate => 35,
            Self::Hall => 36,
            Self::Room => 37,
            Self::PitchShifter => 38,
            Self::Octaver => 39,
        }
    }

    /// The kind a number stands for, or `None` if the number is not one of ours.
    pub fn from_index(index: u8) -> Option<Self> {
        Self::ALL.get(usize::from(index)).copied()
    }

    /// The three-letter code a strip shows: short enough for a narrow block, and the same for a deck slot and a
    /// unit — one catalogue, one name per kind.
    pub fn code(self) -> &'static str {
        match self {
            Self::Filter => "FLT",
            Self::Echo => "ECH",
            Self::Roll => "ROL",
            Self::Flanger => "FLG",
            Self::Phaser => "PHS",
            Self::Bitcrusher => "BIT",
            Self::Noise => "NSE",
            Self::PingPong => "PPG",
            Self::Tape => "TAP",
            Self::FilteredDelay => "FLQ",
            Self::BeatDelay => "BDL",
            Self::StutterGate => "STG",
            Self::BandPass => "BPF",
            Self::Comb => "CMB",
            Self::Tilt => "TLT",
            Self::ChannelEq => "CEQ",
            Self::Isolator => "ISO",
            Self::Drive => "DRV",
            Self::SampleRateReducer => "SRR",
            Self::Wavefolder => "WFL",
            Self::Compressor => "CMP",
            Self::Gate => "GTE",
            Self::ChannelLimiter => "LIM",
            Self::Chorus => "CHO",
            Self::Tremolo => "TRM",
            Self::AutoPan => "PAN",
            Self::Vibrato => "VIB",
            Self::RingModulator => "RNG",
            Self::FrequencyShifter => "FSH",
            Self::Formant => "FMT",
            Self::TranceGate => "TGT",
            Self::BeatSlicer => "SLC",
            Self::Reverse => "REV",
            Self::TapeStop => "TSP",
            Self::StutterJump => "STJ",
            Self::Plate => "PLT",
            Self::Hall => "HAL",
            Self::Room => "ROO",
            Self::PitchShifter => "PSH",
            Self::Octaver => "OCT",
        }
    }

    /// The name the chooser shows. The code is three letters for a strip; a list of forty codes is not a list a DJ can
    /// read, so the long name lives here, next to the code, and travels with the catalogue.
    pub fn name(self) -> &'static str {
        match self {
            Self::Filter => "Filter",
            Self::Echo => "Echo",
            Self::Roll => "Loop roll",
            Self::Flanger => "Flanger",
            Self::Phaser => "Phaser",
            Self::Bitcrusher => "Bitcrusher",
            Self::Noise => "Noise sweep",
            Self::PingPong => "Ping-pong delay",
            Self::Tape => "Tape echo",
            Self::FilteredDelay => "Filtered delay",
            Self::BeatDelay => "Beat delay",
            Self::StutterGate => "Stutter gate",
            Self::BandPass => "Band-pass",
            Self::Comb => "Comb filter",
            Self::Tilt => "Tilt EQ",
            Self::ChannelEq => "Channel EQ",
            Self::Isolator => "Isolator",
            Self::Drive => "Drive",
            Self::SampleRateReducer => "Sample-rate reducer",
            Self::Wavefolder => "Wavefolder",
            Self::Compressor => "Compressor",
            Self::Gate => "Gate",
            Self::ChannelLimiter => "Channel limiter",
            Self::Chorus => "Chorus",
            Self::Tremolo => "Tremolo",
            Self::AutoPan => "Auto-pan",
            Self::Vibrato => "Vibrato",
            Self::RingModulator => "Ring modulator",
            Self::FrequencyShifter => "Frequency shifter",
            Self::Formant => "Formant",
            Self::TranceGate => "Trance gate",
            Self::BeatSlicer => "Beat slicer",
            Self::Reverse => "Reverse",
            Self::TapeStop => "Tape stop",
            Self::StutterJump => "Stutter jump",
            Self::Plate => "Plate reverb",
            Self::Hall => "Hall reverb",
            Self::Room => "Room reverb",
            Self::PitchShifter => "Pitch shifter",
            Self::Octaver => "Sub-octaver",
        }
    }

    /// Every effect, in the order the shell offers them.
    pub const ALL: [Self; 40] = [
        Self::Filter,
        Self::Echo,
        Self::Roll,
        Self::Flanger,
        Self::Phaser,
        Self::Bitcrusher,
        Self::Noise,
        Self::PingPong,
        Self::Tape,
        Self::FilteredDelay,
        Self::BeatDelay,
        Self::StutterGate,
        Self::BandPass,
        Self::Comb,
        Self::Tilt,
        Self::ChannelEq,
        Self::Isolator,
        Self::Drive,
        Self::SampleRateReducer,
        Self::Wavefolder,
        Self::Compressor,
        Self::Gate,
        Self::ChannelLimiter,
        Self::Chorus,
        Self::Tremolo,
        Self::AutoPan,
        Self::Vibrato,
        Self::RingModulator,
        Self::FrequencyShifter,
        Self::Formant,
        Self::TranceGate,
        Self::BeatSlicer,
        Self::Reverse,
        Self::TapeStop,
        Self::StutterJump,
        Self::Plate,
        Self::Hall,
        Self::Room,
        Self::PitchShifter,
        Self::Octaver,
    ];
}

/// Everything the engine needs to know about one deck's effect.
///
/// It travels whole on every change: the shell sends what the snapshot says plus its own change, so the
/// engine never has to guess which field the DJ meant, and a stale knob cannot win over a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FxPatch {
    /// Which effect is in the slot.
    pub kind: FxKind,
    /// Where the knob stands, −1.0 … 1.0. The centre is the deck's own signal — no effect at all — and the two
    /// ways from it are two different effects in the same unit: the filter goes low-pass one way and high-pass the
    /// other, the echo short one way and long the other. The distance from the centre is how much.
    pub amount: f32,
    /// Whether the deck's signal goes through the effect or around it.
    pub enabled: bool,
}

impl Default for FxPatch {
    fn default() -> Self {
        // A fresh slot: the filter at its centre (which is the signal itself) and switched out, so the
        // first thing a DJ sees cannot be a deck that already sounds changed.
        Self {
            kind: FxKind::Filter,
            amount: 0.0,
            enabled: false,
        }
    }
}

impl FxPatch {
    /// The patch with its numbers made safe: the amount saturates into −1.0 … 1.0, and a non-finite one
    /// becomes the centre rather than one of the two effects.
    pub fn clamped(self) -> Self {
        let amount = if self.amount.is_finite() {
            self.amount.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        Self { amount, ..self }
    }
}

/// State of one deck in a snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckSnapshot {
    /// Which deck this describes.
    pub deck: DeckId,
    /// Blocks the deck asked its source for and did not get (DJP-SYNC: a starved deck is not a drifted
    /// one, and a phase meter cannot tell them apart on its own). A deck that was never starved says
    /// nothing about it, so the wire format an older client reads stays the same.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub underruns: u64,
    /// Preparation state: whether the deck can be played at all (ADR-0008 `Ready`).
    pub load: DeckLoad,
    /// Transport state.
    pub playing: bool,
    /// Source position in frames (not seconds, not the device clock).
    pub source_frame: SourceFrame,
    /// Frames left to the end of the track, when the duration is known.
    pub remaining_frames: Option<u64>,
    /// Position as a fraction of the track, when the duration is known; drives the position bar.
    pub position_ratio: Option<f32>,
    /// Track metadata for the display; `None` when nothing is loaded.
    pub track: Option<TrackMeta>,
    /// True when the DJ locked this track's beat grid: the editor and the measurement both stand down.
    #[serde(default, skip_serializing_if = "is_false")]
    pub analysis_lock: bool,
    /// The deck's effect as the engine has it. Defaulted, so a snapshot from a build without effects still parses.
    #[serde(default)]
    pub fx: FxPatch,
    /// How far this channel is sent into each global section, left then right. Defaulted and left off the wire when it
    /// sends nowhere: a snapshot from a build without sections still parses, and the frozen document of an older client
    /// stays byte-identical.
    #[serde(default, skip_serializing_if = "sends_nowhere")]
    pub sends: [f32; 2],
    /// Active loop region, if any.
    pub loop_region: Option<FrameRange>,
    /// Presses of the panel's Loop button, counted. The window's own button and the hardware one are the same press, so
    /// the deck counts it and the shell answers it with the function its button runs (owner's request, 25.11).
    /// Defaulted, so a snapshot from a build without the counter still parses.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub loop_press_seq: u64,
    /// Stored hotcues; slot order is stable across snapshots.
    pub hotcues: Vec<Option<SourceFrame>>,
    /// Where the track starts, when the DJ put a Start point; a load puts the playhead here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_point: Option<SourceFrame>,
    /// The virtual finish AutoMix counts back from; `None` means the end of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_point: Option<SourceFrame>,
    /// Loops stored on pads; a pad holds a point or a loop, never both.
    #[serde(default)]
    pub pad_loops: Vec<Option<FrameRange>>,
    /// Every loop loop mode is watching: the saved ones plus the one the Loop button made. A track
    /// holds many loops, and loop mode repeats all of them.
    #[serde(default)]
    pub active_loops: Vec<FrameRange>,
    /// Names of the hotcues, slot for slot; `None` where a cue has no name or no cue exists.
    ///
    /// Defaulted, so a state document written before pads had names still reads: a client that knows
    /// nothing about labels is not a protocol error.
    #[serde(default)]
    pub cue_labels: Vec<Option<String>>,
    /// Colours of the hotcues as `#rrggbb`, slot for slot.
    #[serde(default)]
    pub cue_colors: Vec<Option<String>>,
    /// True while a measurement is running over this deck's file (B02).
    ///
    /// Defaulted: a client that knows nothing about re-measuring is not a protocol error, and an old
    /// engine never says a measurement is running.
    #[serde(default)]
    pub analyzing: bool,
    /// The level correction the file itself asked for, in decibels, before the settings' share — `None` when the file
    /// was never measured.
    ///
    /// This is the number the window shows beside the clock: a DJ reading "−3,2 dB" is reading what was done to the
    /// record, and the deck's own gain (`auto_gain_db`) is that number taken down by the configured share — a product
    /// with a setting in it, which is not what a correction means (owner's report, 25.11: the label sat at the floor
    /// because the share was zero, and told the DJ nothing about the track).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_gain_correction_db: Option<f32>,
    /// True while this deck is close enough to the end of its track to warn, and is not inside a loop.
    ///
    /// The rule lives in the engine, not in the clients: the deck's edge in the window, the jog's ring and the panel's
    /// screen must flash at the same moment, and three copies of one rule is three chances to disagree. Defaulted and
    /// omitted when false, so a client that knows nothing about the warning reads the same wire it always did.
    #[serde(default, skip_serializing_if = "is_false")]
    pub end_warning: bool,
    /// True while loop mode repeats this deck's loops.
    ///
    /// The Loop button draws this and keeps no copy of its own: a mode the engine refused would
    /// otherwise look lit, and a lit button over a silent loop is worse than no button.
    #[serde(default, skip_serializing_if = "is_false")]
    pub loop_mode: bool,
    /// True while the metronome clicks this deck's grid.
    ///
    /// Defaulted and omitted when off: a client that knows nothing about a click is not a protocol
    /// error, and an engine that never clicks says nothing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub metronome: bool,
    /// Clicks the metronome has played for this deck since the engine started.
    ///
    /// The one number that shows the click reached the audio path and not only the state: a check
    /// cannot hear, and "the flag is on" is not the same claim as "it clicks".
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub clicks: u64,
    /// Sample rate of the source material, so a client can turn frames into seconds and beats into
    /// lines on the wave (DJP-SYNC-003). Defaulted to zero: a client that knows nothing about beats is
    /// not a protocol error.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub source_rate: u32,
    /// The file the deck holds. A client that reconnects, or one that wonders whether its own load has
    /// arrived yet, reads it here instead of remembering what it asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Where the play head is in beats: `12.5` is halfway between the twelfth and thirteenth beat of
    /// the grid (DJP-SYNC-003). Defaulted and omitted when the track has no grid, so a client that
    /// knows nothing about beats is not a protocol error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<f64>,
    /// How far this deck stands from the master inside the bar, in beats, wrapped to half a bar either
    /// way (DJP-SYNC-002). A beat-level phase cannot tell "on the beat" from "on the wrong beat", and on
    /// a bar of four that is a quarter of the music.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_error_beats: Option<f32>,
    /// The tempo under the play head. Differs from `track.bpm` only on a track that changes tempo, and
    /// it is the number the deck shows and sync has to follow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_bpm: Option<f64>,
    /// Current output peaks.
    pub levels: Levels,
    /// Waveform envelope, once the deck has one.
    ///
    /// Absent from the wire when there is none: a client from an older build keeps working, and a
    /// deck without a picture is not a protocol error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform: Option<Waveform>,
    /// Current linear gain.
    pub linear_gain: f32,
    /// Correction the loader measured for this file, linear. Not a knob: shown beside the clock.
    #[serde(default = "unity")]
    pub auto_gain: f32,
    /// The same correction in decibels, as measured. Absent when the level was never measured, so a
    /// shell can tell "no correction" from "nothing was measured".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_gain_db: Option<f32>,
    /// Current tempo ratio.
    pub tempo_ratio: f64,
    /// The bend a hand on the platter is applying right now, `-1 … 1` (DJP-DECK-006).
    ///
    /// Defaulted and left off the wire at rest: a client that knows nothing about nudging is not a
    /// protocol error, and a deck whose hand is off is not bending anything.
    #[serde(default, skip_serializing_if = "is_no_bend")]
    pub nudge: f32,
    /// Whether slip is on (DJP-DECK-007). Defaulted and left off the wire when off: a client that knows
    /// nothing about slip is not a protocol error.
    #[serde(default, skip_serializing_if = "is_false")]
    pub slip: bool,
    /// Whether this deck plays its material from memory rather than a decoder.
    ///
    /// Left off the wire when false: a streamed deck is the ordinary case, and a client that knows
    /// nothing about the cache is not a protocol error.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cached: bool,
    /// Bytes this deck holds in memory, zero when it streams (DJP-MEDIA cache).
    ///
    /// Said next to `cached` because "in memory" without a size cannot answer the only question a DJ
    /// has about it: will the next track fit.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub cached_bytes: u64,
    /// Playable canonical lanes in Vocal, Drum, Bass, Other order.
    #[serde(default, skip_serializing_if = "is_no_stems")]
    pub stem_available: [bool; 4],
    /// Selected canonical lanes in the same order; an empty mask selects Original.
    #[serde(default, skip_serializing_if = "is_no_stems")]
    pub stem_selection: [bool; 4],
    /// Whether the material plays backwards (DJP-DECK-007). Left off the wire when forward.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reverse: bool,
    /// Where the virtual play head stands while slip is on: what the shell draws as the ghost marker.
    /// Absent when nothing is slipping, so "no slip" and "slip at frame zero" cannot be confused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slip_frame: Option<SourceFrame>,
    /// Channel fader in force, linear: 1.0 is unity, 0.0 is silence.
    ///
    /// A snapshot without the number means the channel was never touched, and a channel that was never touched stands
    /// closed: unity here would open a track into the room on its own (owner's decision, 24.11).
    #[serde(default)]
    pub fader: f32,
    /// Where the hand stands when it is not the one driving: the window draws it as a mark under the slider.
    ///
    /// A pickup needs two positions on the screen — the software value the mix uses and the hardware value the
    /// hand is at — or the DJ has nothing to steer by (owner's decision, 03.12). Absent while the hand drives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_fader: Option<f32>,
    /// True while the hand drives the fader; false while a pickup is in progress or the player owns it.
    ///
    /// Defaulted true and left off the wire when true: a snapshot from a build without the rule describes a
    /// fader the hand owns, which is what every client before this one assumed.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub fader_attached: bool,
    /// True when this channel feeds the headphones (monitoring). Left off the wire when it does not.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cue: bool,
    /// The three band gains in force on this channel (A14), already on the knob's grid.
    ///
    /// Defaulted so a snapshot from a build without the EQ still parses here.
    #[serde(default)]
    pub eq: EqGains,
    /// Whether this deck leads the others (DJP-SYNC-001). Left off the wire when it does not.
    #[serde(default, skip_serializing_if = "is_false")]
    pub master: bool,
    /// What this deck follows (DJP-SYNC-002). Left off the wire when it follows nothing.
    #[serde(default, skip_serializing_if = "SyncMode::is_off")]
    pub sync: SyncMode,
    /// How far this deck's beat stands from the master's, in milliseconds, positive when the deck has
    /// to move forward. Absent when the deck follows nothing or has no beat to compare.
    ///
    /// This is what a phase meter draws, and it is published rather than computed by every client: the
    /// engine is the only place that sees both decks at one instant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_error_ms: Option<f64>,
}

/// Where a deck's waveform envelope lives (DJP-MEDIA-003).
///
/// The envelope itself is a file: a five-minute track is a few hundred kilobytes of extremes, which
/// does not belong in a snapshot that is published twenty times a second. The UI reads the file once
/// and draws it; the timebase is source frames, so no scaling is needed to place the playhead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Waveform {
    /// Cached envelope file, as an absolute path.
    pub path: String,
    /// Frames each column covers: the timebase.
    pub frames_per_bucket: u32,
    /// Number of columns in the file.
    pub buckets: u32,
    /// Source sample rate, so a client can turn columns into seconds.
    pub sample_rate: u32,
}

/// What the DJ answered when the file offered turned out to be the same recording as one already in
/// the collection (DJP-MEDIA-005).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateAnswer {
    /// Keep the copy already there; the new file is not added.
    Skip,
    /// Put the new file in place of the old one; the old one goes to `_duplicates/`.
    Replace,
    /// Keep both, without a marker: the pair is a duplicate again on the next addition.
    Add,
    /// Keep both and mark the new copy as a variant, so the pair is not a duplicate again.
    AddMarked,
}

/// What a client needs to judge a duplicate: the file offered and the one already in the collection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackFacts {
    /// Path as the engine has it.
    pub path: String,
    /// Name without the extension.
    pub name: String,
    /// Container as the decoder named it, e.g. `FLAC` or `MP3`.
    pub format: String,
    /// Sample rate in hertz.
    pub sample_rate: u32,
    /// Bits per sample, zero when the container does not say.
    #[serde(default)]
    pub bits: u32,
    /// Average bitrate in kilobits per second, zero when it cannot be computed.
    #[serde(default)]
    pub bitrate_kbps: f64,
    /// Duration in milliseconds.
    pub duration_ms: u64,
    /// Size in bytes.
    pub size_bytes: u64,
    /// True when the format keeps every sample.
    pub lossless: bool,
}

/// The question the engine asks when a duplicate needs the DJ's decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicateQuestion {
    /// The file the DJ is adding.
    pub incoming: TrackFacts,
    /// The file already in the collection.
    pub existing: TrackFacts,
    /// How much the two fingerprints agree, 0…1.
    pub agreement: f32,
}

/// State of the import the DJ started from the browser (DJP-MEDIA-004, DJP-MEDIA-005).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportState {
    /// Files the batch will try.
    pub total: usize,
    /// Files already decided.
    pub done: usize,
    /// Files added to the collection.
    pub placed: usize,
    /// Files left out because they were already there.
    pub skipped: usize,
    /// Files that could not be read.
    pub failed: usize,
    /// True while the batch is running.
    pub running: bool,
    /// The file being worked on, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The question waiting for an answer, when the batch is paused on one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<DuplicateQuestion>,
}

/// State of the analysis the DJ started from the collection (DJP-MEDIA-004).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyzeState {
    /// Files the batch will try.
    pub total: usize,
    /// Files already measured (both passes done).
    pub done: usize,
    /// Files whose grid pass is finished.
    #[serde(default)]
    pub grids: usize,
    /// Files whose key pass is finished — the pass that does not wait for the model.
    #[serde(default)]
    pub keys: usize,
    /// Files that got a tempo or a key written beside them.
    pub measured: usize,
    /// Which pass this batch is: `base` or `detailed`.
    #[serde(default)]
    pub tier: String,
    /// What the current file is doing: `measure`, `base`, `deep-1`, `stems`, `mood`, `done`.
    #[serde(default)]
    pub phase: String,
    /// Files whose deep-1 pass is finished.
    #[serde(default)]
    pub deep: usize,
    /// Files whose stems pass is finished.
    #[serde(default)]
    pub stems: usize,
    /// Files whose mood pass is finished.
    #[serde(default)]
    pub mood: usize,
    /// True while the batch is running.
    pub running: bool,
    /// The file being worked on, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

/// A column the interface can order the collection by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionSort {
    /// Artist, case-insensitive.
    Artist,
    /// Album, case-insensitive.
    Album,
    /// Title, case-insensitive.
    Title,
    /// Tempo in BPM.
    Bpm,
    /// Musical key, as the record spells it.
    Key,
    /// Length, from the frames the record carries.
    Time,
}

/// One sort key: the column and which way it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionOrder {
    /// The column.
    pub column: CollectionSort,
    /// True for A→Z, false for Z→A. Rows with nothing to say go last either way.
    pub ascending: bool,
}

/// One question about a page of the collection.
///
/// The interface asks, the engine reads the index: the list arrives as a page, so opening the section
/// costs the same on a hundred thousand rows as on a thousand. `id` comes back in the answer, because
/// an answer to somebody else's question is not an answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CollectionQuery {
    /// The caller's marker, returned with the answer.
    pub id: u64,
    /// The sort keys in order. Empty means artist, album, title.
    #[serde(default)]
    pub order: Vec<CollectionOrder>,
    /// Genres to narrow to: a track is kept when it carries any of them. Empty is the whole collection.
    #[serde(default)]
    pub genres: Vec<String>,
    /// What the DJ typed: matched against artist, album and title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// Rows to skip: the page before this one.
    #[serde(default)]
    pub offset: usize,
    /// Rows in the page; zero means a hundred — a caller that did not choose a width.
    #[serde(default)]
    pub limit: usize,
    /// The folders the list is opened on: the index is one for the machine, the list is one for these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// Ask for the genres of these folders instead of rows.
    #[serde(default, skip_serializing_if = "is_false")]
    pub genres_only: bool,
    /// Lower bound of the tempo range: a track is kept when its tempo is not below this, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm_min: Option<f64>,
    /// Upper bound of the tempo range: a track is kept when its tempo is not above this, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm_max: Option<f64>,
    /// Keys to keep, in any spelling the record stores ("8d", "8m", "8D", "8M"); empty is every key.
    /// Comparison is trimmed + lower-cased against the index column.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    /// Restrict to tracks whose grid lock state matches this value; `None` keeps every lock state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<bool>,
}

/// The normal form of a musical key as the record stores it and the MCP surface speaks it:
/// trimmed, lower-cased, `1d`/`12d` or `1m`/`12m`. Anything else is refused.
pub fn normalize_key(raw: &str) -> Option<String> {
    let text = raw.trim().to_lowercase();
    if text.len() < 2 || text.len() > 3 {
        return None;
    }
    let (number, side) = text.split_at(text.len() - 1);
    let parsed: u8 = number.parse().ok()?;
    if !(1..=12).contains(&parsed) {
        return None;
    }
    match side {
        "d" | "m" => Some(format!("{parsed}{side}")),
        _ => None,
    }
}

impl CollectionQuery {
    /// Check the query before the index is asked: non-finite or non-positive tempo bounds, an
    /// inverted range or an unreadable key is an error, not an empty answer.
    pub fn validate(&self) -> Result<(), String> {
        for (field, value) in [("bpm_min", self.bpm_min), ("bpm_max", self.bpm_max)] {
            if let Some(value) = value
                && (!value.is_finite() || value <= 0.0)
            {
                return Err(format!("{field} {value} is not a finite positive number"));
            }
        }
        if let (Some(min), Some(max)) = (self.bpm_min, self.bpm_max)
            && min > max
        {
            return Err(format!("bpm_min {min} is above bpm_max {max}"));
        }
        for key in &self.keys {
            if normalize_key(key).is_none() {
                return Err(format!("key '{key}' is not a 1d..12d or 1m..12m key"));
            }
        }
        Ok(())
    }
}

/// One row of the collection, as the list shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionRow {
    /// The record's fingerprint: the row's identity, and how a genre filter finds it.
    pub fingerprint: String,
    /// Where the file is, so the list can load it into a deck.
    pub path: String,
    /// Artist, as the record says.
    pub artist: String,
    /// Title, as the record says.
    pub title: String,
    /// Album, as the record says.
    pub album: String,
    /// The raw genre tag, joined back together: the links, not this field, decide what a track is.
    #[serde(default)]
    pub genre: String,
    /// Release year, when the record has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    /// Tempo in BPM, when the record has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    /// Musical key, in the notation the record keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub musical_key: Option<String>,
    /// The DJ's rating.
    #[serde(default)]
    pub rating: u8,
    /// Frames of the source file: the list shows the length without decoding anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_frames: Option<u64>,
    /// Sample rate that gives those frames their meaning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// True when the DJ locked this track's beat grid.
    #[serde(default, skip_serializing_if = "is_false")]
    pub analysis_lock: bool,
    /// The symbol the list puts after the tempo when the track is more than one tempo: `↗` for one that only gets
    /// faster, `↘` for one that only slows down, `~` for one that does both. Empty for a track of one tempo, which is
    /// why nothing is written for the ordinary case (owner's request, 26.11).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bpm_trend: String,
    /// How deep the analysis of this track has gone: `none`, `base`, `detailed` or `deep`.
    ///
    /// A fact about the record, read off the two side tables and never stored in the row it summarises. The client
    /// colours from it; whether a track is "analysed" at all is the client's reading of this string.
    /// The string is always written — the panel draws a colour for every track, and silence would read as "unknown"
    /// rather than "none".
    #[serde(default)]
    pub analysis_level: String,
    /// When the track was last played, milliseconds since the epoch.
    ///
    /// The column that marks a track as "played recently" is decided against the window the engine
    /// publishes, so the row carries the fact and the client does the arithmetic (DJP-MEDIA-004).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played_ms: Option<u64>,
}

/// One playlist, as the tree shows it: enough to draw the list without asking about every row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistStub {
    /// The playlist's row in the index; the id the edits name it by.
    pub id: i64,
    /// The name the DJ gave it, as he typed it.
    pub name: String,
    /// The folder it sits in, as a path like `Sets/Deep`; empty is the root.
    #[serde(default)]
    pub folder: String,
    /// Older revisions lose to newer ones when the file mirror and the database disagree.
    #[serde(default = "one_revision")]
    pub revision: i64,
    /// How many rows it holds.
    #[serde(default)]
    pub tracks: usize,
}

/// One interval of the playlist's desired relative energy.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlaylistEnergySegment {
    /// Length of the interval in seconds.
    pub duration_seconds: f64,
    /// Relative energy from 0.0 to 1.0.
    pub energy: f32,
}

/// Inputs for one automatic playlist preview.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaylistPlanRequest {
    /// Any one of these genres is allowed; empty means all genres.
    #[serde(default)]
    pub genres: Vec<String>,
    /// Hard minimum duration of the complete playlist, in seconds.
    pub duration_min_seconds: f64,
    /// Hard maximum duration of the complete playlist, in seconds.
    pub duration_max_seconds: f64,
    /// Piecewise-constant energy target.
    #[serde(default)]
    pub energy_segments: Vec<PlaylistEnergySegment>,
    /// Optional fingerprint pinned to the first position.
    #[serde(default)]
    pub start_fingerprint: Option<String>,
}

/// One row returned by a generated playlist preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistPlanTrack {
    /// Stable library identity.
    pub fingerprint: String,
    /// Current file path.
    pub path: String,
    /// Artist shown in the preview.
    pub artist: String,
    /// Track title shown in the preview.
    pub title: String,
    /// Useful duration in seconds, when known.
    pub duration_seconds: Option<f64>,
    /// Measured tempo in BPM, when known.
    pub bpm: Option<f64>,
    /// Measured musical key, when known.
    pub musical_key: Option<String>,
    /// The 32-point analyzed energy curve, when available.
    pub energy_curve: Option<Vec<f32>>,
}

/// The answer to one playlist plan request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaylistPlanResult {
    /// The command id that requested this result.
    pub id: u64,
    /// Proposed tracks in playback order.
    #[serde(default)]
    pub tracks: Vec<PlaylistPlanTrack>,
    /// Sum of the track durations, in seconds.
    pub duration_seconds: f64,
    /// False means the requested hard bounds were not met; the plan cannot be saved.
    pub satisfies_duration_bounds: bool,
    /// Number of Detailed rows considered.
    pub considered: usize,
    /// Rows excluded because the mood classifiers disagreed.
    pub skipped_uncertain: usize,
    /// Rows excluded by requested filters or missing required measurements.
    pub skipped_filter: usize,
}

/// The folders and the playlists the DJ has, in his order (DJP-MEDIA-004).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaylistTree {
    /// Folder paths, in the order the DJ set.
    #[serde(default)]
    pub folders: Vec<String>,
    /// Every playlist: folder by folder, then the DJ's order inside each.
    #[serde(default)]
    pub playlists: Vec<PlaylistStub>,
}

fn one_revision() -> i64 {
    1
}

/// A track going into a playlist: the fingerprint is the identity, the path is how it plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistAdd {
    /// The track's identity: the same bytes on another machine are the same row of a playlist.
    pub fingerprint: String,
    /// Where the file is now, so a row can be drawn before the index has seen the track.
    #[serde(default)]
    pub path: String,
}

/// One gesture of the playlist player (owner's request, 03.12).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AutoMixOp {
    /// Play this playlist from `from`, with this overlap at every joint.
    Start {
        /// Which playlist.
        playlist: i64,
        /// The row it begins at, counting from zero.
        #[serde(default)]
        from: usize,
        /// Seconds of overlap at each joint; the engine clamps it.
        fade_seconds: f64,
        /// Match the beat of the incoming track to the one playing, and drift back to its own tempo over
        /// the joint (owner's request, 03.12). Defaulted on, so a client from before the switch asks for
        /// the behaviour it already knew.
        #[serde(default = "yes")]
        beat_match: bool,
        /// How far apart the two tempos may stand and still be matched, in percent. Defaulted, so a client
        /// from before the number still asks for the ten percent the engine was built with.
        #[serde(default = "ten")]
        beat_match_percent: f64,
    },
    /// Stop making joints. The track that is playing goes on playing.
    Stop,
    /// Begin the joint with the next track now, without waiting for the end.
    Next,
}

/// What the playlist player is doing, as the window draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoMixState {
    /// The playlist that plays.
    pub playlist: i64,
    /// Which row of the fixed queue plays now, counting from zero.
    pub position: usize,
    /// How many rows the queue holds.
    pub of: usize,
    /// The file of the row that plays.
    pub current_path: String,
    /// The file the joint will bring in, empty on the last row.
    pub next_path: String,
    /// Seconds of overlap, as the engine took them.
    pub fade_seconds: f64,
    /// Whether the joint that is running was put on the beat: the incoming track came in at the other one's
    /// tempo and phase. Defaulted, so a snapshot from a build without the match still parses.
    #[serde(default)]
    pub beat_matched: bool,
    /// `playing` while a track runs on, `fading` in the overlap, `stopped` while the joints are off.
    pub phase: String,
}

/// One edit of the playlists. One command on the wire, many shapes of edit: a playlist app answers
/// gestures, not a protocol vocabulary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PlaylistOp {
    /// Make a playlist in a folder, at the end.
    Create {
        /// The name the DJ typed.
        name: String,
        /// The folder it goes in; empty is the root.
        folder: String,
    },
    /// Create a new playlist from an already reviewed preview, preserving its exact row order.
    CreateWithTracks {
        /// The name the DJ typed.
        name: String,
        /// The folder it goes in; empty is the root.
        folder: String,
        /// The edited preview rows, in the order they are to play.
        tracks: Vec<PlaylistAdd>,
    },
    /// Give a playlist another name.
    Rename {
        /// Which playlist.
        playlist: i64,
        /// The new name.
        name: String,
    },
    /// Throw a playlist away, file and all.
    Delete {
        /// Which playlist.
        playlist: i64,
    },
    /// Move a playlist to the end of another folder.
    Move {
        /// Which playlist.
        playlist: i64,
        /// The folder it moves to; empty is the root.
        folder: String,
    },
    /// Append tracks, in the order given.
    AddTracks {
        /// Which playlist.
        playlist: i64,
        /// The tracks, in the order they are to stand.
        tracks: Vec<PlaylistAdd>,
    },
    /// Drop rows by their place, counting from zero.
    RemoveRows {
        /// Which playlist.
        playlist: i64,
        /// The places to drop, counting from zero.
        positions: Vec<usize>,
    },
    /// Move the row at `from` to the place `to`.
    Reorder {
        /// Which playlist.
        playlist: i64,
        /// The row to move.
        from: usize,
        /// The place it arrives at, counted after the removal.
        to: usize,
    },
    /// Drop the repeats of a track, keeping the first of each.
    RemoveDuplicates {
        /// Which playlist.
        playlist: i64,
    },
    /// Make a folder, as a path like `Sets/Deep`.
    FolderCreate {
        /// The path of the folder.
        path: String,
    },
    /// Rename a folder and everything under it.
    FolderRename {
        /// The path it has.
        from: String,
        /// The path it takes.
        to: String,
    },
    /// Delete a folder: its playlists move to the root, they are not thrown away with it.
    FolderDelete {
        /// The path of the folder that goes.
        path: String,
    },
}

/// What to show of one playlist: its rows in the DJ's order (no sorting and no filters: the order of a
/// playlist *is* the DJ's, and the owner asked for no filters here).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaylistQuery {
    /// The caller's marker, returned with the answer: an answer to somebody else's question is not an answer.
    pub id: u64,
    /// Which playlist's rows are asked for.
    pub playlist: i64,
    /// What the DJ typed: matched against artist, album and title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// How many rows to skip, for a list that is read a page at a time.
    #[serde(default)]
    pub offset: usize,
    /// How many rows to answer with; zero means a page of the default width.
    #[serde(default)]
    pub limit: usize,
}

/// Where the browser stands: whether it is on screen, what its cursor points at, and the last nudge from the panel.
///
/// The window is the only client that knows which list is showing — a folder, the collection or a playlist — and the
/// panel cannot ask it directly: every client talks to the engine and to nothing else. So the browser's place travels
/// through the engine. The window publishes the row its cursor stands on; the panel asks for one row up or down; and the
/// window moves its own highlight, because it is the one that knows what a row is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserState {
    /// Whether the browser is on screen. Open until someone folds it away.
    #[serde(default = "browser_open_by_default")]
    pub open: bool,
    /// The path the cursor stands on, as the window remembers it. Absent while nothing is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// How many nudges the panel has asked for: a reader applies each sequence number once.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub step_seq: u64,
    /// Rows the last nudge asked the cursor to move; negative is up.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub step: i32,
    /// How many moves of the **left block** the panel has asked for: the collection, the playlists and the files, and the
    /// rows of the playlist tree under them. Counted like `step_seq`, so one turn is applied once.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub place_seq: u64,
    /// Rows the last move of the left block asked for; negative is up.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub place_step: i32,
    /// How many fold/unfold asks the panel has made: with Shift held, the press of the encoder opens or closes a level.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub place_toggle_seq: u64,
}

/// Whether the panel drives the decks a session starts with: left A, right B.
fn is_resting_panel(decks: &PanelDecks) -> bool {
    *decks == PanelDecks::default()
}

/// Whether the browser is where a session starts: open, nothing selected, no nudge standing.
fn is_resting_browser(state: &BrowserState) -> bool {
    // Every counter counts: while one of them has moved, the window has something to apply, and skipping the struct left
    // the rail's cursor still — the panel asked for a move and the ask never left the engine (owner's report, 24.11).
    state.open
        && state.cursor.is_none()
        && state.step_seq == 0
        && state.step == 0
        && state.place_seq == 0
        && state.place_step == 0
        && state.place_toggle_seq == 0
}

fn browser_open_by_default() -> bool {
    true
}

fn is_zero_i32(value: &i32) -> bool {
    *value == 0
}

impl Default for BrowserState {
    /// A program that hides the collection on start hides the music.
    fn default() -> Self {
        Self {
            open: true,
            cursor: None,
            step_seq: 0,
            step: 0,
            place_seq: 0,
            place_step: 0,
            place_toggle_seq: 0,
        }
    }
}

/// Which deck each side of the panel is driving.
///
/// The S4 has one deck switch per side: the left side moves between decks A and C, the right between B and D. That choice
/// belongs to the controller and has to be visible in the window — a press that loads into a deck nobody is looking at is
/// a press the DJ cannot predict. The engine carries it because it is the one channel every client shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelDecks {
    /// The deck the left side of the panel drives: A or C.
    pub left: DeckId,
    /// The deck the right side drives: B or D.
    pub right: DeckId,
    /// Whether a controller is present: a service of the panel is connected and driving the decks.
    ///
    /// A fact, not a choice, and it lives here because the engine is the one channel every client shares: the window
    /// folds away the buttons the controller already has under a hand, and a window that guessed would either hide
    /// them under a controller that is not there or leave them on a desk where they are dead (owner's request, 25.11).
    /// Left off the wire when false: a session without a panel is the ordinary case.
    #[serde(default, skip_serializing_if = "is_false")]
    pub present: bool,
}

impl Default for PanelDecks {
    /// Left is A and right is B until the deck switch says otherwise: that is where a set begins.
    fn default() -> Self {
        Self {
            left: DeckId::A,
            right: DeckId::B,
            present: false,
        }
    }
}

/// What the preview player is asked to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PreviewAction {
    /// Start the file from its beginning, in the monitor bus when there is one.
    Start {
        /// The file to play.
        path: String,
    },
    /// Start the row the browser has under its cursor: what a preview button on the panel means.
    ///
    /// A controller does not know paths — it knows the row the DJ turned to — and the engine holds the cursor,
    /// so the resolution happens there and the button stays one button.
    StartCursor,
    /// Play what the bar is showing, from where its playhead stands: the button the DJ presses after a stop.
    Play,
    /// Stop playing and give the file back.
    Stop,
    /// Move the playhead, in source frames.
    Seek {
        /// Where to move it.
        position_frames: u64,
    },
    /// Set the preview's own volume, in decibels. `0` is the file as it is.
    Gain {
        /// The volume, in decibels.
        gain_db: f32,
    },
}

/// What the window needs to draw the preview player: where the playhead is and what it costs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PreviewState {
    /// The file playing.
    pub path: String,
    /// The name the list shows: the file's stem, as the row said.
    pub title: String,
    /// True while it sounds: the player hides itself on stop when the settings say so.
    pub playing: bool,
    /// Where the playhead is, in source frames.
    pub position_frames: u64,
    /// How long the file is, in frames: the bar needs its end.
    pub duration_frames: u64,
    /// The preview's own volume, in decibels.
    pub gain_db: f32,
    /// True when it goes to the headphones, false when it falls back to the master.
    pub in_monitor: bool,
}

/// Which side of the panel a deck switch belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelSide {
    /// The left side: decks A and C.
    Left,
    /// The right side: decks B and D.
    Right,
}

/// One page of the collection, or of a playlist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionPage {
    /// The `id` of the question this answers.
    pub id: u64,
    /// The rows of the page, in the order asked for.
    pub rows: Vec<CollectionRow>,
    /// How many rows the filter found: the list needs to know how long it is before its end.
    pub total: usize,
}

/// One genre and how many tracks carry it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GenreCount {
    /// The genre as the collection spells it.
    pub name: String,
    /// How many tracks carry it.
    pub count: usize,
}

/// One finished play of a deck: what was played, where, and how long it actually sounded.
///
/// The unit is a continuous interval of playing: a pause, a stop or an unload ends it, while loops,
/// jumps and tempo changes do not. The engine writes these off the audio path (DJP-MEDIA-004).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayRow {
    /// Content fingerprint of the track, the same key the index and the metadata files use.
    pub fingerprint: String,
    /// Where the file was when it was played.
    #[serde(default)]
    pub path: String,
    /// Which deck played it (A = 0).
    pub deck: u8,
    /// When the interval started, milliseconds since the epoch.
    pub started_at_ms: u64,
    /// How long the deck played, in seconds.
    pub seconds: f64,
}

/// Состояние внешней модели удара (ADR-0012): что установлено и не идёт ли работа.
///
/// В снапшот попадает только то, что нужно экрану: величину, лицензию, признак работы и последнюю
/// ошибку. Манифест с размерами и хэшами знает клиент, а веса — хранилище пользователя.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelStatus {
    /// Установленная величина: `full`, `small` или пусто.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub variant: String,
    /// Лицензия установленной модели, SPDX.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license: String,
    /// Чем считает загруженная сессия: `cuda` либо `cpu`; пусто — модель ещё не загружалась.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// Скачивание или удаление идёт прямо сейчас.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub busy: bool,
    /// ONNX Runtime для карты поставлен в хранилище; на Windows — вместе с cuDNN, cuBLAS, cuRAND и CUDA Runtime.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runtime: bool,
    /// Последняя ошибка загрузки или удаления, если была.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// Все остальные загружаемые файлы моделей из манифестов.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<ModelAssetStatus>,
}

/// Состояние одного набора файлов модели в пользовательском хранилище.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAssetStatus {
    /// Идентификатор записи из манифеста.
    pub id: String,
    /// Вариант записи из манифеста.
    pub variant: String,
    /// Название для Settings → AI.
    pub title: String,
    /// Файлы, которые обязаны присутствовать для установленного набора.
    #[serde(default)]
    pub files: Vec<String>,
    /// Общий объём загрузки артефакта и всех companions, в байтах.
    pub bytes: u64,
    /// SPDX или название лицензии из манифеста.
    pub license: String,
    /// Ссылка на лицензию из манифеста.
    pub license_url: String,
    /// Атрибуция из манифеста.
    pub attribution: String,
    /// Все обязательные файлы присутствуют и имеют ожидаемый размер.
    pub installed: bool,
    /// Сейчас этот набор загружается.
    pub busy: bool,
    /// Последняя ошибка загрузки этого набора.
    pub error: String,
}

impl ModelStatus {
    /// Ничего не установлено и ничего не происходит: тогда поля нет и в проводе.
    pub fn is_empty(&self) -> bool {
        self.variant.is_empty() && !self.busy && self.error.is_empty() && self.assets.is_empty()
    }
}

/// One row of the catalogue the shell draws: what the engine knows and the code its strip shows.
///
/// The catalogue travels with the snapshot so a block never keeps a list of its own: a kind added to the engine
/// appears in the shell without the shell being edited, and a kind the engine does not know cannot be offered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FxCatalogueEntry {
    /// The kind itself, under its wire name.
    pub kind: FxKind,
    /// The code the strip shows, three letters.
    pub code: String,
    /// The name the chooser shows: the code is for the strip, and a list of three letters is not a list a DJ can read.
    #[serde(default)]
    pub name: String,
    /// How far the effect moves the deck in time, in frames: what the DJ has a right to see before choosing it.
    #[serde(default)]
    pub latency_frames: u32,
    /// How long the effect keeps sounding after the deck stops, in frames — the tail that arrives after a deck is
    /// already silent.
    #[serde(default)]
    pub tail_frames: u32,
}

/// One of the four master effect units as the engine has it (DJP-FX-002).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FxUnitSnapshot {
    /// Section number, 0 (left) … 1 (right).
    #[serde(default)]
    pub section: u8,
    /// Slot in the section, 0 … 3.
    #[serde(default)]
    pub slot: u8,
    /// What the unit holds: kind, amount, switch.
    pub patch: FxPatch,
}

/// Which way Ableton Link runs (D15, DJP-SYNC-007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkMode {
    /// Link is not used; no peer session is joined.
    #[default]
    Off,
    /// We publish the leader's tempo and beat into the Link session.
    Master,
    /// A Link session leads every deck with sync on.
    Sync,
}

/// The state the Ableton Link bridge reports for the strip block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    /// Disabled or mode `off`.
    Off,
    /// Master mode with the leader playing.
    Sending,
    /// Master waiting for a leader, or sync mode with Link's transport stopped.
    Stopped,
    /// Sync mode: a Link session is found.
    Locked,
    /// Sync mode: no peers or no usable tempo.
    Lost,
}

/// What the window draws in its Ableton Link block (D15, DJP-SYNC-007).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkStatus {
    /// Whether the feature is enabled in the settings.
    pub enabled: bool,
    /// Effective mode: `off` while disabled.
    pub mode: LinkMode,
    /// Link state: off, sending, stopped, locked or lost.
    pub state: LinkState,
    /// Master: leader tempo; sync: session tempo; zero when none.
    #[serde(default)]
    pub bpm: f32,
    /// Peers in the Link session.
    #[serde(default)]
    pub peers: u32,
    /// Last error (missing native feature, SDK failure), if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// Which way MIDI clock runs (DJP-SYNC-006, C18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiClockMode {
    /// No clock crosses the MIDI ports.
    #[default]
    Off,
    /// The engine is the clock source: 24 ticks per quarter note and Start/Continue/SPP/Stop go out.
    Master,
    /// An incoming clock leads: decks in sync follow it instead of a master deck.
    Slave,
}

/// The state the MIDI clock bridge reports for the window's MIDI block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiClockState {
    /// Disabled or mode `off`.
    Off,
    /// Master mode with a running transport.
    Sending,
    /// Master mode waiting for a leader, or slave mode with the transport stopped.
    Stopped,
    /// Slave mode: ticks are fresh.
    Locked,
    /// Slave mode: ticks are late but still followed.
    Coasting,
    /// Slave mode: the clock is gone.
    Lost,
}

/// What the window draws in its MIDI block and what the deck master buttons obey (DJP-SYNC-006).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MidiClockStatus {
    /// Whether the feature is enabled in the settings.
    pub enabled: bool,
    /// Effective mode: `off` while disabled.
    pub mode: MidiClockMode,
    /// Clock state: sending, stopped, locked, coasting or lost.
    pub state: MidiClockState,
    /// Master: the leader's tempo; slave: the estimated incoming tempo; zero when none.
    #[serde(default)]
    pub bpm: f32,
    /// RMS jitter of incoming ticks in milliseconds.
    #[serde(default)]
    pub jitter_ms: f32,
    /// Missing ticks counted by the incoming tracker.
    #[serde(default)]
    pub gaps: u32,
    /// Ticks seen by the incoming tracker.
    #[serde(default)]
    pub ticks: u64,
    /// Last port error, if any.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// When an event of a script fires.
///
/// The grid-carrying targets are resolved against the deck's beat grid, not against a fixed clock, so a script
/// survives a tempo change: the event means "on bar 8", not "8 seconds from now".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// The deck's play head has reached this source frame (1-based frame number, like every other frame in this crate).
    AtFrame {
        /// 1-based source frame.
        frame: u64,
    },
    /// A beat of the beat grid, 1-based: the grid is the track's own measure.
    Beat {
        /// 1-based beat number.
        beat: f64,
    },
    /// A bar of the beat grid, 1-based: `beats_per_bar` beats per bar.
    Bar {
        /// 1-based bar number.
        bar: f64,
    },
    /// The play head has reached the hotcue at this slot (1-based).
    Cue {
        /// The slot, 1..=8.
        slot: u8,
    },
    /// The play head has reached the start of the active loop.
    LoopStart,
    /// The play head has reached the end of the active loop.
    LoopEnd,
    /// The play head has reached the saved range start.
    RangeStart,
    /// The play head has reached the saved range stop.
    RangeStop,
    /// The event fires as soon as the script starts.
    Now,
}

/// One event of a script: when it fires and what it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptEvent {
    /// When this event fires.
    pub at: Trigger,
    /// Discrete action names from the controller vocabulary (`deck_a.play`, `deck_a.hotcue_3`, …).
    ///
    /// Serialized under the legacy wire key `do`; it remains supported for saved scripts.
    #[serde(default, rename = "do", skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    /// Direct engine commands, using the same `DjCommand` variants that MCP control tools submit.
    ///
    /// This carries parameters for value-based controls such as faders and gains. Read-only queries and
    /// nested script commands are refused by `dj_automation` because events have no response channel and
    /// scripts must remain finite.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<DjCommand>,
}

/// What kind of script is this: an unbound one that can fire for any composition, one bound to a
/// specific composition, or the v1 deck-bound one.
///
/// `Deck` is not a kind the client must write — a v1 script with no `kind` field means the same
/// thing — but it is what the snapshot reports, so a client can tell the three apart at a glance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptKind {
    /// An unbound script: usable for any composition. It fires on the deck it is started with.
    Global,
    /// A script bound to one composition: it fires on the deck that holds that composition.
    Linked,
    /// The v1 deck-bound script: bound to a single deck.
    Deck,
}

/// The binding of a linked script: which composition it belongs to.
///
/// The fingerprint is the stable key — content-based, so a rename or a move does not break it.
/// The path is convenience for the person reading the file: the file the composition came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptBinding {
    /// The content fingerprint of the composition, as `dj_library` computes it.
    pub fingerprint: String,
    /// Where the composition came from, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A loaded script: an ordered list of events and the deck they target.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Script {
    /// Stable identifier chosen by the client.
    pub id: String,
    /// The name a person reports it under.
    pub name: String,
    /// Which deck the events target. Required for a deck-bound (v1) script; absent for a global
    /// or a linked one.
    pub deck: Option<DeckId>,
    /// The kind of script. Absent means the v1 deck-bound kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ScriptKind>,
    /// The composition a linked script is bound to. Absent for every other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<ScriptBinding>,
    /// The events, in the order they fire.
    pub events: Vec<ScriptEvent>,
}

/// Where a script is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptPhase {
    /// Loaded and waiting for the start.
    Loaded,
    /// Running: events fire as the deck's play head reaches their targets.
    Running,
    /// Every event fired or was skipped by design.
    Done,
    /// The script failed; `ScriptState::failure` carries the reason.
    Failed,
    /// Stopped by a command. The state stays visible.
    Stopped,
}

/// What the engine knows about a script, as the shell draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptState {
    /// The stable identifier of the script.
    pub id: String,
    /// The name a person reports it under.
    pub name: String,
    /// Which deck the events target, when the script is bound to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck: Option<DeckId>,
    /// The kind of the script: global, linked or deck-bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ScriptKind>,
    /// The composition a linked script is bound to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<ScriptBinding>,
    /// Where the script is in its life.
    pub phase: ScriptPhase,
    /// How many events the script holds.
    pub events_total: usize,
    /// How many events have fired.
    pub fired: usize,
    /// How many events were skipped because the target could not be reached (deck gone, track changed, …).
    pub skipped: usize,
    /// The index of the first event not yet fired, while running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_event: Option<usize>,
    /// Why the script failed, while `phase == Failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// The commands a script can carry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScriptOp {
    /// Load (or replace) a script from its JSON form.
    Load {
        /// The script JSON.
        json: String,
    },
    /// Start a loaded script.
    Start {
        /// The id of the loaded script.
        id: String,
        /// The deck a global or linked script fires on. Required for both kinds; checked against
        /// the stored deck for the v1 deck-bound script, ignored when absent.
        deck: Option<DeckId>,
    },
    /// Stop a running script.
    Stop {
        /// The id of the running script.
        id: String,
    },
    /// Remove a script entirely.
    Remove {
        /// The id of the script to remove.
        id: String,
    },
    /// Read back the stored definition of a script.
    Get {
        /// The id of the script to read.
        id: String,
    },
    /// Reset a script to Loaded, ready to start again from the first event.
    Reset {
        /// The id of the script to reset.
        id: String,
    },
}

/// The answer to a script.get query: the script's stored definition, under the id of the question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptDefinitionResult {
    /// The command id that requested this answer.
    pub id: u64,
    /// The script as it is stored: the exact JSON the client wrote, re-serialized.
    pub script: Script,
}

/// What the deck's position means for a trigger: the target source frame and the device-clock deadline.
///
/// This is the pure output of resolving a trigger against the deck's current state; the scheduler turns it into
/// a `ScheduledCommand` without parsing JSON or the grid inside the audio path.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TriggerTarget {
    /// The source frame the event fires at, or the current frame when it fires now.
    pub frame: u64,
    /// Device-clock sample at which the event becomes effective.
    pub effective_sample: u64,
}

/// Read-only state published to the UI and controllers (DJP-ARCH-004).
///
/// `revision` grows monotonically and `epoch` changes when the engine restarts, so a
/// stale snapshot can never be read as confirmation that a command took effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Protocol tag, so a client can refuse an incompatible snapshot.
    pub protocol: String,
    /// Monotonic revision of this snapshot.
    pub revision: u64,
    /// Engine epoch; changes on restart.
    pub epoch: u64,
    /// Device-clock position at the moment of publication.
    pub audio_clock_samples: u64,
    /// Device sample rate the clock is counted at.
    pub sample_rate: u32,
    /// The plays this engine has finished, oldest first.
    ///
    /// Defaulted and skipped when empty, so a client from a build without the journal still reads a
    /// snapshot, and a wire without history stays byte-identical to what it was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plays: Vec<PlayRow>,
    /// How long a track stays "played recently", in milliseconds: the window the collection column,
    /// and a DJ reading it, are both about. Zero means the build had no opinion.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub recent_window_ms: u64,
    /// How often the screen is meant to be redrawn, from the settings: the shell takes its own frame rate
    /// from here, because the settings file is the engine's to read (it owns `dj-config`).
    #[serde(default, skip_serializing_if = "is_zero_frame_hz")]
    pub frame_hz: u32,
    /// How many rows the engine has written into the collection index since it started.
    ///
    /// A client that holds a list asked for it once, and an edit of the grid, a measurement or an import changes the
    /// record behind that list. The counter is the word that the record moved: the list is asked again when it changes,
    /// once per change and not once per snapshot (owner's report, 26.11: a grid edited in the collection left the row
    /// showing the old tempo and the old colour).
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub library_revision: u64,
    /// Rows whose numbers changed since the last snapshot: an analysis that finished on load, a key measured
    /// on the way into a deck.
    ///
    /// These are handed over, not repeated, and the client patches the row where it stands. Asking the page
    /// again would redraw the whole list and move the DJ's window under his hands; the row is one row, and a
    /// tempo that appeared is not a reason to rebuild thirty thousand of them (owner's request, 02.12: a
    /// track loaded from the collection got its tempo and key on the deck, and the list kept the empty cells).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows_changed: Vec<CollectionRow>,
    /// The preview player, when there is one: the window draws a bar for it under the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<PreviewState>,
    /// The key the room is dancing to, as a key name (`8d`, `8m`): the master's while a master plays, otherwise the
    /// first deck that does.
    ///
    /// A list colours a track by how its own key sits against this one — the same, a step up or down the wheel, the
    /// parallel key — so the reference travels with the snapshot and the client does not guess which deck leads
    /// (owner's request, 26.11). Absent when nothing plays, which is the same as "no colour anywhere".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_reference: Option<String>,
    /// Внешняя модель удара: что установлено (ADR-0012).
    ///
    /// Defaulted and skipped when nothing is installed, so the wire stays byte-identical on a build
    /// without the model, and an older client reads a snapshot it knows.
    #[serde(default, skip_serializing_if = "ModelStatus::is_empty")]
    pub model: ModelStatus,
    /// MIDI clock: whether the feature is on, which way it runs and what it sees (DJP-SYNC-006).
    ///
    /// Absent while the feature is off, so a build without it writes the same wire as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_clock: Option<MidiClockStatus>,
    /// Ableton Link: whether the feature is on, which way it runs and what it sees (DJP-SYNC-007).
    ///
    /// Absent while the feature is off, so a build without it writes the same wire as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkStatus>,
    /// Crossfader position at the moment of publication.
    pub crossfader: f32,
    /// Crossfader law in force at the moment of publication.
    #[serde(default)]
    pub crossfader_curve: CrossfaderCurve,
    /// True when the crossfader is reversed: the shell shows the switch in the state the engine has.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hamster: bool,
    /// Master output peak since the previous snapshot, after gain and the limiter.
    #[serde(default)]
    pub master: Levels,
    /// Master gain in force, linear.
    #[serde(default = "unity")]
    pub master_gain: f32,
    /// What the headphones carry: the monitoring bus, measured where it leaves the mixer.
    ///
    /// Left off the wire while nothing is cued, so a snapshot without monitoring stays the document an older
    /// client already reads.
    #[serde(default, skip_serializing_if = "levels_are_silent")]
    pub cue: Levels,
    /// Headphone volume and the proportion between monitoring and the main mix; off the wire at its defaults.
    #[serde(default, skip_serializing_if = "headphones_are_default")]
    pub headphones: HeadphoneLevels,
    /// Frames the master path delays the sound by: the limiter's lookahead.
    ///
    /// Defaulted, so a snapshot from a build without a lookahead still reads as zero.
    #[serde(default)]
    pub master_latency_frames: u32,
    /// How far the master processing is pulling the level down, in decibels (0 = none).
    ///
    /// The meter draws it as a bar growing downwards: a DJ has to see that the limiter is working, not
    /// guess it from a peak that stayed under zero. Defaulted and left off the wire at zero, so a
    /// snapshot without processing stays the document an older client already reads.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub master_gain_reduction_db: f32,
    /// What the recorder is doing, when it is doing anything (DJP-MIX-005).
    ///
    /// Absent while nothing is written, so a client shows the button as it found it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<RecordingState>,
    /// Bytes the whole-track cache may hold (its budget), zero when the cache is off.
    ///
    /// The deck reports what it costs; this says what it is allowed to cost, which is what makes the
    /// number a fraction instead of a fact nobody can judge.
    #[serde(default, skip_serializing_if = "is_zero_count")]
    pub cache_budget_bytes: u64,
    /// One entry per deck.
    pub decks: Vec<DeckSnapshot>,
    /// The four master units, in order. Skipped when empty, so a client from a build without units still reads a
    /// snapshot and a wire without units stays byte-identical to what it was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx_sections: Vec<FxUnitSnapshot>,
    /// The effects the engine can put in a slot, in the order it offers them. Skipped when empty, so an engine from
    /// a build without a catalogue keeps the wire it had.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx_catalogue: Vec<FxCatalogueEntry>,
    /// The import the DJ started from the browser, while it runs or while it waits for an answer.
    ///
    /// Absent when nothing was imported since the engine started: a client that knows nothing about
    /// imports is not a protocol error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<ImportState>,
    /// The analysis the DJ started from the collection: progress, absent when none ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<AnalyzeState>,
    /// Which deck each side of the panel drives: the deck switch moves it, and a load from the panel lands there.
    #[serde(default, skip_serializing_if = "is_resting_panel")]
    pub panel: PanelDecks,
    /// Where the browser stands: on screen or folded away, what its cursor points at, and the last nudge from the panel.
    ///
    /// Skipped while it is where a session begins, so a wire that never touched the browser stays byte-identical to what
    /// it was before the panel could move it.
    #[serde(default, skip_serializing_if = "is_resting_browser")]
    pub browser: BrowserState,
    /// The last collection page the engine was asked for: the browser reads it from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<CollectionPage>,
    /// The folders and playlists the DJ has (DJP-MEDIA-004). Small enough to travel with every snapshot:
    /// a tree is names, not rows, and the rows are asked for by `QueryPlaylist`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlists: Option<PlaylistTree>,
    /// The answer to the last `QueryPlaylist` (DJP-MEDIA-004), in its own cell: two questions in flight
    /// must not overwrite each other's answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_page: Option<CollectionPage>,
    /// One answer to a playlist-plan request; its command id lets the caller reject stale previews.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_plan: Option<PlaylistPlanResult>,
    /// The playlist player, when a playlist is playing itself (owner's request, 03.12).
    ///
    /// Absent when no playthrough runs, so a snapshot from a build without the player reads the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automix: Option<AutoMixState>,
    /// The genres the collection carries, with how many tracks carry each.
    ///
    /// A separate answer on purpose: the page and the count are different questions, and one slot for
    /// both would let the second answer erase the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<GenreCount>,
    /// The scripts the engine holds, in load order: the shell draws one line per script.
    ///
    /// Defaulted and skipped when empty, so a client from a build without scripts still reads a snapshot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<ScriptState>,
    /// One answer to a script.get query, carried once and then let go of.
    ///
    /// Holds the script's definition for the bridge to pick up — the query is answered through the
    /// snapshot, never by a synchronous call back into the engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_definition: Option<ScriptDefinitionResult>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_classified_for_the_queue() {
        assert!(
            DjCommand::Play {
                deck: DeckId::A,
                enabled: false
            }
            .is_critical()
        );
        assert!(
            DjCommand::SeekFrames {
                deck: DeckId::B,
                frame: SourceFrame(480)
            }
            .is_critical()
        );
        assert!(!DjCommand::SetCrossfader { position: 0.5 }.is_critical());
        assert_eq!(
            DjCommand::SetCrossfader { position: 0.5 }.coalesce_key(),
            Some(CoalesceKey::Crossfader)
        );
        assert_eq!(
            DjCommand::Play {
                deck: DeckId::A,
                enabled: true
            }
            .coalesce_key(),
            None
        );
    }

    #[test]
    fn coalesced_slots_are_per_deck_and_never_collide() {
        let a = DjCommand::SetChannelGain {
            deck: DeckId::A,
            linear_gain: 0.5,
        };
        let b = DjCommand::SetChannelGain {
            deck: DeckId::B,
            linear_gain: 0.25,
        };
        assert_ne!(a.coalesce_slot(), b.coalesce_slot());
        assert!(a.coalesce_slot().unwrap_or(usize::MAX) < COALESCE_SLOTS);
        assert!(b.coalesce_slot().unwrap_or(usize::MAX) < COALESCE_SLOTS);
        assert_eq!(
            DjCommand::Play {
                deck: DeckId::A,
                enabled: true
            }
            .coalesce_slot(),
            None
        );
    }

    #[test]
    fn create_stems_is_a_critical_round_trip_command() {
        let command = DjCommand::CreateStems {
            paths: vec!["/music/track.flac".to_string()],
        };
        assert!(command.is_critical());
        let json = serde_json::to_string(&command).unwrap_or_else(|err| panic!("serialise: {err}"));
        let decoded: DjCommand =
            serde_json::from_str(&json).unwrap_or_else(|err| panic!("deserialise: {err}"));
        assert_eq!(decoded, command);
    }

    #[test]
    fn a_command_survives_a_json_round_trip() {
        let command = DjCommand::SetLoop {
            deck: DeckId::B,
            region: FrameRange::new(1_000, 48_000),
        };
        let json = serde_json::to_string(&command).unwrap_or_else(|err| panic!("serialise: {err}"));
        let decoded: DjCommand =
            serde_json::from_str(&json).unwrap_or_else(|err| panic!("deserialise: {err}"));
        assert_eq!(decoded, command);
    }

    #[test]
    fn playlist_plan_request_is_non_critical_and_round_trips_with_energy_segments() {
        let command = DjCommand::PlanPlaylist {
            request: PlaylistPlanRequest {
                genres: vec!["House".to_string(), "Disco".to_string()],
                duration_min_seconds: 3_600.0,
                duration_max_seconds: 5_400.0,
                energy_segments: vec![PlaylistEnergySegment {
                    duration_seconds: 900.0,
                    energy: 0.7,
                }],
                start_fingerprint: Some("track-fp".to_string()),
            },
        };

        assert!(command.is_critical());
        let json = serde_json::to_string(&command).unwrap_or_else(|err| panic!("serialise: {err}"));
        let decoded: DjCommand =
            serde_json::from_str(&json).unwrap_or_else(|err| panic!("deserialise: {err}"));
        assert_eq!(decoded, command);
    }

    #[test]
    fn create_with_tracks_keeps_the_preview_order_on_the_wire() {
        let op = PlaylistOp::CreateWithTracks {
            name: "Night drive".to_string(),
            folder: "Sets".to_string(),
            tracks: vec![
                PlaylistAdd {
                    fingerprint: "second".to_string(),
                    path: "/music/second.flac".to_string(),
                },
                PlaylistAdd {
                    fingerprint: "first".to_string(),
                    path: "/music/first.flac".to_string(),
                },
            ],
        };
        let json = serde_json::to_string(&op).unwrap_or_else(|err| panic!("serialise: {err}"));
        let decoded: PlaylistOp =
            serde_json::from_str(&json).unwrap_or_else(|err| panic!("deserialise: {err}"));
        assert_eq!(decoded, op);
    }

    #[test]
    fn a_scheduled_command_keeps_its_sample_and_id() {
        let scheduled = ScheduledCommand {
            id: 7,
            effective_sample: 5_333,
            command: DjCommand::Play {
                deck: DeckId::A,
                enabled: true,
            },
        };
        let json = serde_json::to_string(&scheduled).unwrap_or_else(|err| panic!("{err}"));
        let decoded: ScheduledCommand =
            serde_json::from_str(&json).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(decoded, scheduled);
    }

    #[test]
    fn every_coalesced_control_has_its_own_slot() {
        let keys = [
            CoalesceKey::Tempo,
            CoalesceKey::ChannelGain,
            CoalesceKey::Crossfader,
            CoalesceKey::CrossfaderCurve,
            CoalesceKey::MasterGain,
            CoalesceKey::ChannelFader,
            CoalesceKey::ChannelEq,
        ];
        for key in keys {
            // The queue is sized from COUNT, and COUNT once said three while five keys existed: the
            // master gain then landed past the end of the array, inside the audio callback.
            assert!(
                key.index() < CoalesceKey::COUNT,
                "{key:?} is outside the table"
            );
        }
        let mut seen = std::collections::BTreeSet::new();
        for deck in [DeckId::A, DeckId::B, DeckId::C, DeckId::D] {
            let fader = DjCommand::SetChannelFader {
                deck,
                position: 0.5,
            };
            let slot = fader.coalesce_slot().unwrap_or(usize::MAX);
            assert!(
                slot < COALESCE_SLOTS,
                "{deck:?} fader lands outside the queue"
            );
            assert!(seen.insert(slot), "{deck:?} fader shares a slot");
            for band in EqBand::ALL {
                let command = DjCommand::SetChannelEq {
                    deck,
                    band,
                    gain_db: 3.0,
                };
                let slot = command.coalesce_slot().unwrap_or(usize::MAX);
                assert!(
                    slot < COALESCE_SLOTS,
                    "{deck:?} {band:?} lands outside the queue"
                );
                assert!(
                    seen.insert(slot),
                    "{deck:?} {band:?} shares a slot with another control"
                );
            }
        }
    }

    #[test]
    fn an_eq_gain_is_clamped_and_a_nan_reads_as_unity() {
        let mut gains = EqGains::FLAT;
        gains.set_band(EqBand::Low, 99.0);
        assert_eq!(gains.low_db, EQ_BOOST_DB);
        gains.set_band(EqBand::Mid, f32::NAN);
        assert_eq!(gains.mid_db, 0.0);
        assert_eq!(gains.band(EqBand::High), 0.0);
        assert!(!gains.is_flat(), "the boosted low band was forgotten");
        assert!(
            !gains.clamped().is_flat(),
            "clamping dropped the boosted band"
        );

        // A kill is allowed to reach the floor: the knob, not the engine, decides whether the hand can
        // get there (isolator mode), and the filter simply obeys the number it is given.
        let mut kill = EqGains::FLAT;
        kill.set_band(EqBand::Low, -999.0);
        assert_eq!(kill.low_db, EQ_FLOOR_DB);
    }

    #[test]
    fn an_empty_or_inverted_range_is_rejected() {
        assert!(FrameRange::new(10, 10).is_none());
        assert!(FrameRange::new(10, 9).is_none());
        let range = FrameRange::new(10, 20).unwrap_or_else(|| panic!("valid range"));
        assert_eq!(range.len(), 10);
        assert!(range.contains(SourceFrame(19)));
        assert!(!range.contains(SourceFrame(20)));
    }
}
