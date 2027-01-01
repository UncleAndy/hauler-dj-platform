//! The engine's own logic, separate from the process that hosts it.
//!
//! The binary owns threads, sockets and signals; everything that decides what a command does and
//! what a snapshot says lives here, so it can be tested without spawning a process. That
//! distinction came from a hanging integration test: spawning a server inside a test binary is a
//! fragile way to check a rule.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};

use dj_audio_io::Renderer;
use dj_codec::{PcmCache, PrefetchConfig, Prefetcher};
use dj_deck::{Deck, DeckSource, DeckSourceBundle, RetiredLoopBuffers};
use dj_domain::CommandId;
use dj_domain::{
    Ack, AckStatus, BeatGrid, BeatSegment, CueAction, DeckId, DeckLoad, DeckSnapshot, DjCommand,
    EqGains, FrameRange, GridEdit, Levels, LinkMode, MidiClockMode, PointAction, RangePoint,
    RejectReason, ScheduledCommand, Snapshot, SourceFrame, TrackMeta,
};
use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, Mixer};
use dj_sync::{
    BeatClock, DeckClock, LockState, Phase, PitchLimits, RateTrim, Reading, SyncMode,
    plan as plan_sync,
};

pub mod auto_cues;

/// The set of scripts the engine holds, in load order.
///
/// The command thread adds and removes scripts; the scheduler thread reads and fires them; the publisher is handed
/// the rendered states. One mutex, one writer per operation — the scripts are a few lines of JSON, not a lock
/// held through a render block.
#[derive(Debug, Default)]
pub struct ScriptRegistry {
    entries: Vec<dj_automation::ScriptRun>,
}

impl ScriptRegistry {
    /// Load a script, replacing any already loaded under the same id.
    pub fn load(&mut self, script: dj_domain::Script) {
        self.entries.retain(|entry| entry.script.id != script.id);
        self.entries.push(dj_automation::ScriptRun::new(script));
    }

    /// Start a loaded script. The anchor deck is the deck the events fire on: the caller chooses it
    /// for a global or a linked script, and passes `None` for a v1 deck-bound script, whose own
    /// deck is the anchor. Returns the phase it was in before the start, or `None` when the id is unknown.
    pub fn start(
        &mut self,
        id: &str,
        anchor: Option<dj_domain::DeckId>,
    ) -> Option<dj_domain::ScriptPhase> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.script.id == id)?;
        let before = entry.phase;
        entry.start(anchor);
        Some(before)
    }

    /// The script behind an id, read-only — the caller validates the start against it.
    pub fn find(&self, id: &str) -> Option<&dj_domain::Script> {
        self.entries
            .iter()
            .find(|entry| entry.script.id == id)
            .map(|entry| &entry.script)
    }

    /// Stop a running script. Returns whether it was running.
    pub fn stop(&mut self, id: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.script.id == id) else {
            return false;
        };
        let was_running = entry.phase == dj_domain::ScriptPhase::Running;
        entry.stop();
        was_running
    }

    /// Reset a script to Loaded, keeping its definition: the events are fresh again. Returns the
    /// phase the script was in before the reset, or `None` when the id is unknown.
    pub fn reset(&mut self, id: &str) -> Option<dj_domain::ScriptPhase> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.script.id == id)?;
        let before = entry.phase;
        entry.reset();
        Some(before)
    }

    /// The script's stored definition, read-only — what an agent gets back through script.get.
    pub fn definition(&self, id: &str) -> Option<&dj_domain::Script> {
        self.entries
            .iter()
            .find(|entry| entry.script.id == id)
            .map(|entry| &entry.script)
    }

    /// Remove a script entirely. Returns whether it existed.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.script.id != id);
        self.entries.len() != before
    }

    /// The rendered states, in load order.
    pub fn states(&self) -> Vec<dj_domain::ScriptState> {
        self.entries.iter().map(|entry| entry.state()).collect()
    }

    /// The index and the anchor deck of the running scripts.
    pub fn running(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                (entry.phase == dj_domain::ScriptPhase::Running).then_some(index)
            })
            .collect()
    }

    /// Borrow one entry mutably by index.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut dj_automation::ScriptRun> {
        self.entries.get_mut(index)
    }
}

pub mod automix;
pub mod beatmodel;
pub mod clap2model;
pub mod duality;
pub mod fxcheck;
pub mod history;
pub mod keymodel;
pub mod live;
pub mod log;
pub mod loop_prep;
pub mod meta;
pub mod metronome;
pub mod model_files;
pub mod model_pool;
pub mod playlists;
pub mod plays;
pub mod scripts_store;
pub mod stemmodel;
pub mod stems;
pub use live::LiveSettings;
pub use loop_prep::{LoopPrepRequest, PreparedLoopAudio, prepare_loop_audio};

/// What a pad carries besides its frame: a name and a colour, each optional.
type CuePad = (Option<String>, Option<String>);

/// One deck's eight pads.
type DeckPads = [CuePad; HOTCUE_SLOTS];

/// A loop on a pad, as frames of the source file.
type PadLoop = Option<(u64, u64)>;

/// One deck's eight loop pads.
type DeckLoops = [PadLoop; HOTCUE_SLOTS];

/// The two global grid modes a command path obeys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridModes {
    /// Stored markers land on the nearest line of the beat grid.
    pub snap: bool,
    /// Performance actions wait for the next line of the beat grid.
    pub quantize: bool,
}

/// Apply a command with both grid modes off: the library's standalone entry point.
pub fn apply(decks: &mut [Deck], mixer: &mut Mixer, command: &ScheduledCommand, clock: u64) -> Ack {
    apply_with_modes(decks, mixer, command, clock, GridModes::default())
}

/// Apply a command with the modes the window has set.
pub fn apply_with_modes(
    decks: &mut [Deck],
    mixer: &mut Mixer,
    command: &ScheduledCommand,
    clock: u64,
    modes: GridModes,
) -> Ack {
    let id = command.id;
    let at = command.effective_sample.max(clock);

    // Everything addressed to a deck resolves the target once, so an unknown deck is reported the
    // same way for every command instead of once per variant.
    let deck_id = match &command.command {
        DjCommand::Play { deck, .. }
        | DjCommand::Cue { deck, .. }
        | DjCommand::SetRangePoint { deck, .. }
        | DjCommand::SetCueMeta { deck, .. }
        | DjCommand::SetPadLoop { deck, .. }
        | DjCommand::SetLoopMode { deck, .. }
        | DjCommand::SeekFrames { deck, .. }
        | DjCommand::SetLoop { deck, .. }
        | DjCommand::LoopBeats { deck, .. }
        | DjCommand::LoopMove { deck, .. }
        | DjCommand::LoopPress { deck, .. }
        | DjCommand::SetTempoRatio { deck, .. }
        | DjCommand::Nudge { deck, .. }
        | DjCommand::Hand { deck, .. }
        | DjCommand::BeatJump { deck, .. }
        | DjCommand::SetSlip { deck, .. }
        | DjCommand::SetStemSelection { deck, .. }
        | DjCommand::SetReverse { deck, .. }
        | DjCommand::Sync { deck, .. }
        | DjCommand::Metronome { deck, .. }
        | DjCommand::Eject { deck }
        | DjCommand::Load { deck, .. } => Some(*deck),
        _ => None,
    };

    if let Some(deck_id) = deck_id {
        let Some(target) = decks.iter_mut().find(|candidate| candidate.id() == deck_id) else {
            return Ack {
                command_id: id,
                status: AckStatus::Rejected(RejectReason::InvalidValue),
            };
        };
        return match &command.command {
            DjCommand::Play { enabled, .. } => {
                if *enabled {
                    if !target.play() {
                        return Ack {
                            command_id: id,
                            status: AckStatus::Rejected(RejectReason::NotSupported),
                        };
                    }
                } else {
                    target.pause();
                }
                Ack::applied(id, at)
            }
            // The hand works in the file's own frames per second; the deck counts in the device's, so the
            // conversion belongs here, where the device rate is known, and not in the shell.
            DjCommand::Hand { speed, held, .. } => {
                let rate = speed / f64::from(target.output_rate().max(1));
                target.grab(*held);
                target.set_hand_rate(rate);
                Ack::applied(id, at)
            }
            DjCommand::SetLoopMode { enabled, .. } => {
                target.set_loop_mode(*enabled);
                Ack::applied(id, at)
            }
            // The press is counted on the command path below, where the cells are; here it is only accepted, so the
            // client gets an ack like every other command.
            DjCommand::LoopPress { .. } => Ack::applied(id, at),
            // A click is a reference beside the music, so the decision lives on the deck and the
            // generator lives beside the mix: the deck knows its grid, the graph knows the sample.
            DjCommand::Metronome { enabled, .. } => {
                target.set_metronome(*enabled);
                Ack::applied(id, at)
            }
            DjCommand::SetPadLoop { slot, .. } => {
                let region = target.loop_region();
                if target.set_pad_loop(usize::from(*slot), region) {
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            DjCommand::SetCueMeta {
                slot, label, color, ..
            } => {
                if target.set_cue_meta(usize::from(*slot), label.clone(), color.clone()) {
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            DjCommand::Cue { action, .. } => {
                let done = match *action {
                    CueAction::Set(slot) => {
                        let frame = if modes.snap {
                            target.snap_to_grid(target.position())
                        } else {
                            None
                        };
                        match frame {
                            Some(frame) => target.store_hotcue_at(usize::from(slot), frame),
                            None => target.store_hotcue(usize::from(slot)),
                        }
                    }
                    CueAction::Delete(slot) => {
                        target.delete_hotcue(usize::from(slot));
                        true
                    }
                    CueAction::Jump(slot) => target.jump_pad(usize::from(slot)).is_some(),
                };
                if done {
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            DjCommand::SetRangePoint {
                point,
                action,
                frame,
                ..
            } => {
                let done = match *action {
                    PointAction::Set => {
                        let mut placed = match *frame {
                            Some(frame) => frame.0,
                            None => target.position(),
                        };
                        if modes.snap
                            && let Some(snapped) = target.snap_to_grid(placed)
                        {
                            placed = snapped;
                        }
                        target.store_range_point_at(*point, placed)
                    }
                    PointAction::Delete => target.delete_range_point(*point),
                    PointAction::Jump => target.jump_range_point(*point).is_some(),
                };
                if done {
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            DjCommand::SeekFrames { frame, .. } => {
                target.seek(frame.0);
                Ack::applied(id, at)
            }
            DjCommand::SetLoop { region, .. } => {
                // With Snap on, the loop's two edges are markers too: they land on the nearest grid
                // line, exactly as a hotcue or a range point does.
                let requested = *region;
                let region = match requested {
                    Some(region) if modes.snap => {
                        let start = target
                            .snap_to_grid(region.start.0)
                            .unwrap_or(region.start.0);
                        let end = target.snap_to_grid(region.end.0).unwrap_or(region.end.0);
                        FrameRange::new(start, end).or(Some(region))
                    }
                    other => other,
                };
                // A loop that would sit on another one is refused here, not drawn and then ignored:
                // loops never overlap, so the request has no meaning and the DJ has to know.
                if target.set_loop(region) {
                    // With Quantize on, the window leaves the seek into the new loop to the engine:
                    // the loop may be armed on a later beat than the press, so seeking at press time
                    // would move the head before the loop exists.
                    if modes.quantize
                        && let Some(region) = region
                        && !region.contains(SourceFrame(target.position()))
                    {
                        target.seek(region.start.0);
                    }
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            // A loop of a musical length (DJP-DECK-005): built from the grid, so the seam is on the bar
            // rather than on the frame the hand happened to hit. The play head steps into the new loop
            // when it is outside it — pressing "4" is a request to hear those four beats.
            DjCommand::LoopBeats { beats, .. } => {
                let at = target.position();
                match target.loop_by_beats(at, *beats) {
                    Some(region) => {
                        if !region.contains(SourceFrame(target.position())) {
                            target.seek(region.start.0);
                        }
                        Ack::applied(id, at)
                    }
                    None => Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    },
                }
            }
            // Moving the active loop keeps its length and takes the play head with it: a loop that moves
            // out from under the sound is a jump, and a jump is not what was asked for.
            DjCommand::LoopMove { beats, .. } => match target.move_loop(*beats) {
                Some(region) => {
                    if !region.contains(SourceFrame(target.position())) {
                        target.seek(region.start.0);
                    }
                    Ack::applied(id, at)
                }
                None => Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                },
            },
            // A load never runs in the callback; if it arrives here the routing broke, and a
            // rejection is better than an ack that claims work which did not happen.
            DjCommand::Load { .. } => Ack {
                command_id: id,
                status: AckStatus::Rejected(RejectReason::NotSupported),
            },
            // A name belongs to the command thread, which expands it into real commands before any graph sees it. If
            // one arrives here the expansion broke, and a refusal is better than an ack for work nobody did.
            DjCommand::Action { .. } => Ack {
                command_id: id,
                status: AckStatus::Rejected(RejectReason::NotSupported),
            },
            DjCommand::Eject { .. } => {
                target.eject();
                Ack::applied(id, at)
            }
            // The deck resamples: the rate is its own, and the pitch moves with it, as on a turntable.
            // Key lock — the rate without the pitch — is a different task (DJP-DECK-008).
            DjCommand::SetTempoRatio { ratio, .. } => {
                if ratio.is_finite()
                    && (dj_deck::MIN_TEMPO_RATIO..=dj_deck::MAX_TEMPO_RATIO).contains(ratio)
                {
                    target.set_tempo(*ratio);
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            // A hand on the platter: the deck bends its own rate, the fader keeps its value, and the
            // state says the bend is in force. The deck clamps the deflection, so a client cannot ask
            // for more bend than the range promises.
            DjCommand::Nudge { amount, .. } => {
                if amount.is_finite() {
                    target.set_nudge(f64::from(*amount));
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            DjCommand::SetSlip { enabled, .. } => {
                target.set_slip(*enabled);
                Ack::applied(id, at)
            }
            DjCommand::Sync { mode, .. } => {
                target.set_sync(*mode);
                Ack::applied(id, at)
            }
            DjCommand::SetStemSelection { selection, .. } => {
                if target.set_stem_selection(*selection) {
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::InvalidValue),
                    }
                }
            }
            // Reverse walks cached material directly or asks the off-callback worker for synchronized
            // windows when any attached lane cannot seek immediately.
            DjCommand::SetReverse { enabled, .. } => {
                if target.set_reverse(*enabled) == *enabled {
                    Ack::applied(id, at)
                } else {
                    Ack {
                        command_id: id,
                        status: AckStatus::Rejected(RejectReason::NotSupported),
                    }
                }
            }
            // A jump is measured on the deck's own grid: the DJ asks for beats, not for frames, and a
            // deck without a grid has no beats to give — that refusal is the honest answer.
            DjCommand::BeatJump {
                beats, quantize, ..
            } => match target.beat_jump(*beats, *quantize) {
                Some(_) => Ack::applied(id, at),
                None => Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                },
            },
            _ => unreachable!("only deck commands reach here"),
        };
    }

    match &command.command {
        DjCommand::SetGridModes { .. } => Ack::applied(id, at),
        // One master at a time: making a deck lead takes the flag off every other deck, so two decks
        // can never both claim to be the beat everything else follows (DJP-SYNC-001).
        DjCommand::MasterOff => {
            for deck in decks.iter_mut() {
                deck.set_master(false);
                // Following nothing is not a speed: the deck keeps the tempo it was given and plays on.
                if !deck.sync().is_off() {
                    deck.set_sync(SyncMode::Off);
                }
            }
            Ack::applied(id, at)
        }
        DjCommand::Master { deck: chosen } => {
            if !decks.iter().any(|candidate| candidate.id() == *chosen) {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            }
            for deck in decks.iter_mut() {
                deck.set_master(deck.id() == *chosen);
            }
            Ack::applied(id, at)
        }
        DjCommand::SetCrossfaderCurve { curve } => {
            mixer.set_curve(*curve);
            Ack::applied(id, at)
        }
        DjCommand::SetHamster { on } => {
            mixer.set_hamster(*on);
            Ack::applied(id, at)
        }
        DjCommand::SetDeckFx { deck, patch } => {
            // Whole patch, one place: the shell sends what the snapshot said plus its own change, so the engine
            // never has to guess which field moved.
            mixer.set_deck_fx(deck.index(), *patch);
            Ack::applied(id, at)
        }
        DjCommand::SetSectionSlot {
            section,
            slot,
            patch,
        } => {
            // A section or a slot this engine does not have is refused, not clamped: a shell from a build with a different
            // layout must hear about it rather than write over a slot that is not there.
            if (*section as usize) >= mixer.section_count()
                || (*slot as usize) >= mixer.slot_count()
            {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            }
            mixer.set_section_slot(*section as usize, *slot as usize, *patch);
            Ack::applied(id, at)
        }
        DjCommand::SetChannelSend {
            deck,
            section,
            level,
        } => {
            // A deck this engine does not have, or a section that is not there, is refused: a shell from another build
            // must hear about it rather than route a channel into nothing.
            let Some(index) = decks.iter().position(|candidate| candidate.id() == *deck) else {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            };
            if (*section as usize) >= mixer.section_count() || !level.is_finite() {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            }
            mixer.set_channel_send(index, *section as usize, *level);
            Ack::applied(id, at)
        }
        DjCommand::SetMasterGain { linear_gain } => {
            mixer.set_master_gain(*linear_gain);
            Ack::applied(id, at)
        }
        DjCommand::SetCrossfader { position } => {
            mixer.set_crossfader(*position);
            Ack::applied(id, at)
        }
        DjCommand::SetChannelGain { deck, linear_gain } => {
            // A channel's gain is its deck's own trim: it is what the deck applies to its output and
            // what the snapshot reports back as `linear_gain`. This used to move a mixer channel
            // fader instead — and every deck but A moved channel 1, so a knob on C changed B while the
            // slider sprang back to a value nobody had set.
            match decks.iter_mut().find(|candidate| candidate.id() == *deck) {
                Some(target) => {
                    target.set_gain(*linear_gain);
                    Ack::applied(id, at)
                }
                None => Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                },
            }
        }
        DjCommand::SetChannelCue { deck, on } => {
            // The cued channel is heard in the headphones only: the mixer takes it after the channel's own volume
            // and EQ, before the fader and the crossfader (owner's decision, 20.11).
            let Some(index) = decks.iter().position(|candidate| candidate.id() == *deck) else {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            };
            let Some(current) = mixer.channel(index).copied() else {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            };
            mixer.set_channel(
                index,
                ChannelSettings {
                    cue: *on,
                    ..current
                },
            );
            Ack::applied(id, at)
        }
        DjCommand::SetCueGain { linear_gain } => {
            if !linear_gain.is_finite() {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            }
            mixer.set_cue_gain(*linear_gain);
            Ack::applied(id, at)
        }
        DjCommand::SetCueMix { mix } => {
            if !mix.is_finite() {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            }
            mixer.set_cue_mix(*mix);
            Ack::applied(id, at)
        }
        DjCommand::SetChannelFader { deck, position } => {
            // The fader belongs to the mixer's strip; the gain belongs to the deck. Writing a fader
            // into the deck's gain was the old mistake: the slider sprang back and a knob moved the
            // wrong channel.
            let Some(index) = decks.iter().position(|candidate| candidate.id() == *deck) else {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            };
            // The strip must exist: a fader for a channel nobody has is a bad command, not a pick-up.
            if mixer.channel(index).is_none() {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            }
            if !position.is_finite() {
                return Ack {
                    command_id: id,
                    status: AckStatus::Rejected(RejectReason::InvalidValue),
                };
            }
            // The hand reports where it stands; the fader follows only when it has come close (owner's
            // decision, 03.12). Applied either way: the controller's position was taken, which is what the
            // mark under the slider needs.
            mixer.fader_hand_moved(index, *position, clock);
            Ack::applied(id, at)
        }
        DjCommand::SetChannelEq {
            deck,
            band,
            gain_db,
        } => match decks.iter_mut().find(|candidate| candidate.id() == *deck) {
            Some(target) => {
                // The coefficients for every knob position were tabulated when the deck was built, so
                // this arm is a lookup and a copy of five numbers — a knob is allowed in the callback,
                // arithmetic is not.
                let mut gains = target.eq_gains();
                gains.set_band(*band, *gain_db);
                target.set_eq_gains(gains);
                Ack::applied(id, at)
            }
            None => Ack {
                command_id: id,
                status: AckStatus::Rejected(RejectReason::InvalidValue),
            },
        },
        _ => Ack {
            command_id: id,
            status: AckStatus::Rejected(RejectReason::NotSupported),
        },
    }
}

/// The key the room is dancing to: the master's while a master plays, otherwise the first deck that does.
///
/// The signature is the three facts the choice needs, not the deck structure: a test can then describe a mixer with
/// tuples instead of building four deck descriptions, which is the same rule the panel's pure functions follow. A deck
/// that plays a track whose key was never measured says nothing — not "unknown", which a list would have to draw.
pub fn choose_key_reference<'a>(
    decks: impl IntoIterator<Item = (bool, bool, Option<&'a str>)>,
) -> Option<String> {
    decks
        .into_iter()
        .filter(|(playing, _, _)| *playing)
        .filter_map(|(_, master, key)| {
            let key = key.map(str::trim)?;
            (!key.is_empty()).then(|| (master, key.to_owned()))
        })
        // The master first: `false` sorts before `true` for a deck that is not one.
        .min_by_key(|(master, _)| !*master)
        .map(|(_, key)| key)
}

pub fn snapshot(
    decks: &[Deck],
    mixer: &Mixer,
    revision: u64,
    clock: u64,
    rate: u32,
    epoch: u64,
) -> Snapshot {
    let mut published_decks: Vec<DeckSnapshot> = decks.iter().map(Deck::snapshot).collect();
    fill_phase_errors(&mut published_decks, beats_per_bar(decks));
    Snapshot {
        midi_clock: None,
        link: None,
        fx_sections: Vec::new(),
        fx_catalogue: Vec::new(),
        scripts: Vec::new(),
        script_definition: None,
        panel: dj_domain::PanelDecks::default(),
        browser: dj_domain::BrowserState::default(),
        model: Default::default(),
        playlists: None,
        playlist_page: None,
        playlist_plan: None,
        automix: None,
        plays: Vec::new(),
        recent_window_ms: 0,
        frame_hz: 0,
        library_revision: crate::meta::GRIDS_WRITTEN.load(std::sync::atomic::Ordering::Relaxed),
        rows_changed: Vec::new(),
        preview: None,
        // A snapshot built from the mixer alone has no decks to read a key from.
        key_reference: None,
        import: None,
        analysis: None,
        collection: None,
        genres: Vec::new(),
        protocol: dj_domain::STATE_PROTOCOL.to_string(),
        // A snapshot taken from the mixer alone says nothing about the loader's cache.
        cache_budget_bytes: 0,
        revision,
        epoch,
        audio_clock_samples: clock,
        sample_rate: rate,
        crossfader: mixer.crossfader(),
        crossfader_curve: mixer.curve(),
        hamster: mixer.hamster(),
        master: dj_domain::Levels {
            peak_left: mixer.meters().master.peak,
            peak_right: mixer.meters().master.peak,
            held_left: mixer.meters().master.held,
            held_right: mixer.meters().master.held,
        },
        master_gain: mixer.master_gain(),
        master_latency_frames: mixer.latency_frames(),
        master_gain_reduction_db: 20.0 * mixer.meters().limiter_gain.clamp(1e-6, 1.0).log10(),
        recording: None,
        cue: dj_domain::Levels {
            peak_left: mixer.meters().cue.peak,
            peak_right: mixer.meters().cue.peak,
            held_left: mixer.meters().cue.held,
            held_right: mixer.meters().cue.held,
        },
        headphones: dj_domain::HeadphoneLevels {
            gain: mixer.cue_gain(),
            mix: mixer.cue_mix(),
        },
        decks: published_decks
            .into_iter()
            .enumerate()
            .map(|(index, mut published)| {
                // The fader is the mixer's, keyed by the strip the deck feeds; so is the monitoring switch.
                published.fader = mixer.channel(index).map_or(1.0, |settings| settings.fader);
                published.cue = mixer.channel(index).is_some_and(|settings| settings.cue);
                published.hardware_fader = Some(mixer.fader_hardware(index));
                published.fader_attached = mixer.fader_attached(index);
                published
            })
            .collect(),
    }
}

/// How many decks the published state has room for.
pub const MAX_DECKS: usize = 4;

/// Which side of the crossfader each deck follows.
///
/// Every channel used to be `Thru`, which bypasses the crossfader by design: the handle moved and the
/// sound never changed, because nothing was listening to it. A and C are the left side, B and D the
/// right, matching where the decks sit in the shell.
pub fn assign_crossfader_sides(mixer: &mut Mixer, decks: &[DeckId]) {
    for (index, id) in decks.iter().enumerate() {
        let Some(existing) = mixer.channel(index).copied() else {
            continue;
        };
        let assign = match id {
            DeckId::A | DeckId::C => CrossAssign::A,
            DeckId::B | DeckId::D => CrossAssign::B,
        };
        mixer.set_channel(index, ChannelSettings { assign, ..existing });
    }
}

/// Hotcue slots per deck, matching the contract.
pub const HOTCUE_SLOTS: usize = 8;

/// Sentinel for "no value" inside an atomic.
const EMPTY: u64 = u64::MAX;

/// Facts about a deck that change only when a track is prepared.
///
/// These carry strings and are therefore never touched by the render thread; they are cloned when
/// the publisher builds a snapshot.
#[derive(Clone, Debug)]
pub struct DeckStatic {
    /// Which deck.
    pub deck: DeckId,
    /// Preparation state.
    pub load: DeckLoad,
    /// Track metadata, when something is loaded.
    pub track: Option<TrackMeta>,
    /// Total frames, when the duration is known.
    pub total_frames: Option<u64>,
    /// Waveform envelope, once the loader has built it.
    pub waveform: Option<dj_domain::Waveform>,
    /// Correction measured from the file's loudness, linear; applied with the trim, shown beside the
    /// clock, and never written into the knob.
    pub auto_gain: f32,
    /// The same correction in decibels, `None` when the level of this file was never measured.
    pub auto_gain_db: Option<f32>,
    /// What the file itself asked for, in decibels, before the settings' share.
    pub auto_gain_correction_db: Option<f32>,
    /// True while the tempo of this deck's file is being measured again (B02).
    pub analyzing: bool,
    /// True when the DJ locked this track's grid: no measurement and no edit may move it.
    pub analysis_lock: bool,
    /// The beat grid in source frames, one segment per tempo (DJP-SYNC-003).
    pub grid: Option<BeatGrid>,
    /// Sample rate of the source material: the timebase the grid is expressed in.
    pub source_rate: u32,
    /// The file the deck holds, as it was opened. A client that reconnects does not load anything and
    /// therefore does not know this path; the engine does, and an edit can name the deck alone.
    pub path: Option<String>,
}

impl DeckStatic {
    /// Take the static half of a deck snapshot.
    pub fn from_snapshot(snapshot: &DeckSnapshot) -> Self {
        let total_frames = snapshot
            .track
            .as_ref()
            .and_then(|track| track.duration_frames)
            .or_else(|| {
                snapshot
                    .remaining_frames
                    .map(|left| left + snapshot.source_frame.0)
            });
        Self {
            deck: snapshot.deck,
            load: snapshot.load.clone(),
            track: snapshot.track.clone(),
            total_frames,
            waveform: snapshot.waveform.clone(),
            auto_gain: snapshot.auto_gain,
            auto_gain_db: snapshot.auto_gain_db,
            auto_gain_correction_db: snapshot.auto_gain_correction_db,
            analyzing: snapshot.analyzing,
            analysis_lock: snapshot.analysis_lock,
            grid: snapshot.track.as_ref().and_then(|track| track.grid.clone()),
            source_rate: snapshot.source_rate,
            // The snapshot says nothing about the file it came from: only a load knows that.
            path: None,
        }
    }
}

/// Apply a full publication of one deck to the publisher's slot, and answer the lock in force.
///
/// A full publication carries the lock as it stood when the file was prepared, and a load that was
/// already running lands **after** the DJ's press: taken at face value it wiped the decision off the
/// deck while the file and the collection kept it, so the deck "lost" its lock and the next press put
/// the lock back instead of opening it. A publication of the **same track** may therefore only turn the
/// lock on. Turning it off is the lock's own publication (`Published::AnalysisLock`) or a different
/// track arriving — a file's lock is not another file's.
pub fn apply_deck_publication(slot: &mut DeckStatic, incoming: DeckStatic) -> bool {
    let same_track = slot.path.is_some() && slot.path == incoming.path;
    let mut next = incoming;
    if same_track && !next.analysis_lock {
        next.analysis_lock = slot.analysis_lock;
    }
    let lock = next.analysis_lock;
    *slot = next;
    lock
}

/// Per-deck scalar state, published without a lock.
struct DeckCells {
    playing: AtomicBool,
    /// Whether the metronome clicks this deck's grid.
    metronome: AtomicBool,
    /// Clicks played since start: the proof that a click reached the audio path.
    clicks: AtomicU64,
    // Whether a source is attached. This one belongs here, not in the static section: eject changes
    // it, and a snapshot that kept saying "Ready" kept a track on screen that was no longer in the
    // deck.
    attached: AtomicBool,
    /// Four canonical stem lanes packed in Vocal, Drum, Bass, Other order.
    stem_available: AtomicU8,
    stem_selection: AtomicU8,
    /// Static infos published for this deck that claim `Ready`, and the attaches the graph has applied.
    ///
    /// `attached` alone answers "the deck holds *a* source", which is true the moment a new load is published
    /// and the previous track is still in the deck: a client that acts on that word seeks the old track, and the
    /// attach then puts the head at the start. A publication is honest only once the graph has answered it.
    sent: AtomicU64,
    attached_loads: AtomicU64,
    frame: AtomicU64,
    gain: AtomicU32,
    tempo: AtomicU64,
    /// The deck's effect as the mixer has it: kind, amount and switch, published so the shell draws the engine's
    /// state and not its own last click.
    fx_kind: AtomicU8,
    fx_amount: AtomicU32,
    fx_enabled: AtomicBool,
    peak_left: AtomicU32,
    peak_right: AtomicU32,
    held_left: AtomicU32,
    held_right: AtomicU32,
    loop_start: AtomicU64,
    loop_end: AtomicU64,
    /// Presses of the panel's Loop button: counted here so the publisher can carry the count to the shell.
    loop_press_seq: AtomicU64,
    hotcues: [AtomicU64; HOTCUE_SLOTS],
    /// Where the track starts, when the DJ set a Start point; `EMPTY` means there is none.
    range_start: AtomicU64,
    /// The virtual finish AutoMix counts back from; `EMPTY` means the end of the file.
    range_stop: AtomicU64,
    // The three band gains as applied, so the publisher can say what the strip should draw without
    // borrowing the deck.
    eq_low: AtomicU32,
    eq_mid: AtomicU32,
    eq_high: AtomicU32,
    // The channel fader as applied by the mixer strip.
    fader: AtomicU32,
    /// Where the hand stands, when it is not the one driving: two positions on the screen are what a pickup
    /// is steered by (owner's decision, 03.12).
    hand: AtomicU32,
    /// True while the hand drives the fader.
    hand_attached: AtomicBool,
    /// True when this channel feeds the headphones (monitoring).
    cue: AtomicBool,
    // The nudge in force, `-1 … 1`, so the state can say the hand is still on the platter.
    nudge: AtomicU32,
    // Slip and its virtual head: the ghost marker a client draws beside the play head.
    slip: AtomicBool,
    slip_frame: AtomicU64,
    reverse: AtomicBool,
    /// Blocks this deck asked its source for and did not get: a starved deck is not a drifted one.
    underruns: AtomicU64,
    cached: AtomicBool,
    cached_bytes: AtomicU64,
    // What the deck follows (DJP-SYNC-002), as one byte: off, tempo, beat.
    sync: AtomicU8,
    /// The follower's distance from the master's beat, in milliseconds, measured at the end of a render
    /// block where both decks are in hand. `u32::MAX` means it has not been measured yet.
    phase_error_ms: AtomicU32,
    // Whether the deck leads the others (DJP-SYNC-001).
    master: AtomicBool,
}

impl DeckCells {
    fn new() -> Self {
        Self {
            fx_kind: AtomicU8::new(0),
            fx_amount: AtomicU32::new(0.0f32.to_bits()),
            fx_enabled: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            metronome: AtomicBool::new(false),
            clicks: AtomicU64::new(0),
            attached: AtomicBool::new(false),
            stem_available: AtomicU8::new(0),
            stem_selection: AtomicU8::new(0),
            sent: AtomicU64::new(0),
            attached_loads: AtomicU64::new(0),
            frame: AtomicU64::new(0),
            hand: AtomicU32::new(0.0f32.to_bits()),
            // A strip the hand has never lost: the snapshot says so too.
            hand_attached: AtomicBool::new(true),
            gain: AtomicU32::new(1.0f32.to_bits()),
            tempo: AtomicU64::new(1.0f64.to_bits()),
            peak_left: AtomicU32::new(0),
            peak_right: AtomicU32::new(0),
            held_left: AtomicU32::new(0),
            held_right: AtomicU32::new(0),
            loop_start: AtomicU64::new(EMPTY),
            loop_end: AtomicU64::new(EMPTY),
            loop_press_seq: AtomicU64::new(0),
            hotcues: std::array::from_fn(|_| AtomicU64::new(EMPTY)),
            range_start: AtomicU64::new(EMPTY),
            range_stop: AtomicU64::new(EMPTY),
            eq_low: AtomicU32::new(0),
            eq_mid: AtomicU32::new(0),
            eq_high: AtomicU32::new(0),
            fader: AtomicU32::new(1.0f32.to_bits()),
            cue: AtomicBool::new(false),
            nudge: AtomicU32::new(0.0f32.to_bits()),
            slip: AtomicBool::new(false),
            slip_frame: AtomicU64::new(EMPTY),
            reverse: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            cached: AtomicBool::new(false),
            cached_bytes: AtomicU64::new(0),
            sync: AtomicU8::new(0),
            phase_error_ms: AtomicU32::new(u32::MAX),
            master: AtomicBool::new(false),
        }
    }
}

/// The sync mode as one byte, so the render thread can publish it without allocating.
fn sync_index(mode: SyncMode) -> u8 {
    match mode {
        SyncMode::Off => 0,
        SyncMode::Tempo => 1,
        SyncMode::Beat => 2,
    }
}

/// The mode a published byte stands for; anything unknown is `off`, because a client cannot have asked
/// for a mode this build does not have.
fn sync_from_index(index: u8) -> SyncMode {
    match index {
        1 => SyncMode::Tempo,
        2 => SyncMode::Beat,
        _ => SyncMode::Off,
    }
}

/// Every following deck's distance from the master's beat, measured where both decks are in hand.
///
/// A phase is a distance between two positions at *one* instant. Measured later, from a snapshot, it is a
/// distance between two positions taken from different render blocks, and one block is 5,3 ms at 256
/// frames: a deck standing on the beat then reads as five milliseconds off, at random, and a soak of
/// perfectly good behaviour looks broken. So the number is taken here, at the end of the block, where the
/// master and the follower have both been advanced.
fn publish_phase_errors(decks: &[Deck], cells: &[DeckCells], external: Option<Option<Reading>>) {
    if let Some(external) = external {
        // An external clock leads every deck with sync on; when it is not usable the phase is not
        // measured (unknown, not zero), and the internal master is not consulted.
        let usable = external.filter(|reading| {
            reading.running
                && reading.tempo_bpm.is_finite()
                && reading.tempo_bpm > 0.0
                && reading.lock() != LockState::Lost
        });
        for (index, deck) in decks.iter().enumerate() {
            let Some(cell) = cells.get(index) else {
                return;
            };
            let measured = usable.and_then(|reading| {
                if deck.sync().is_off() {
                    return None;
                }
                let mine = master_reading(deck)?;
                let beats = dj_sync::error_beats(mine.phase, reading.phase);
                Some((beats * 60_000.0 / reading.tempo_bpm) as f32)
            });
            match measured {
                Some(ms) => cell.phase_error_ms.store(ms.to_bits(), Ordering::Relaxed),
                None => cell.phase_error_ms.store(u32::MAX, Ordering::Relaxed),
            }
        }
        return;
    }
    let master = decks.iter().position(Deck::master).or_else(|| {
        decks
            .iter()
            .position(|deck| deck.is_playing() && deck.beat_grid().is_some())
    });
    let Some(master_index) = master else {
        return;
    };
    let Some(leading) = master_reading(&decks[master_index]) else {
        return;
    };
    for (index, deck) in decks.iter().enumerate() {
        let Some(cell) = cells.get(index) else {
            return;
        };
        if index == master_index || deck.sync().is_off() {
            cell.phase_error_ms.store(u32::MAX, Ordering::Relaxed);
            continue;
        }
        let Some(reading) = master_reading(deck) else {
            cell.phase_error_ms.store(u32::MAX, Ordering::Relaxed);
            continue;
        };
        let beats = dj_sync::error_beats(reading.phase, leading.phase);
        let ms = beats * 60_000.0 / leading.tempo_bpm;
        #[allow(clippy::cast_possible_truncation)]
        let ms = ms as f32;
        cell.phase_error_ms.store(ms.to_bits(), Ordering::Relaxed);
    }
}

/// Blocks between two sync steps: at 256 frames a block this is a step every 43 ms, which is the tick
/// the planner was measured at.
const SYNC_BLOCKS: u32 = 8;

/// Every following deck's distance from the master's beat, in milliseconds (DJP-SYNC-002).
///
/// A phase is a distance between two decks at one instant, so it is filled in where both are in hand:
/// by the publisher for the wire, and by the free snapshot for tests. Positive means the deck has to
/// move forward to stand on the master's beat.
pub fn fill_phase_errors(decks: &mut [DeckSnapshot], beats_per_bar: u8) {
    let master = decks.iter().position(|deck| deck.master).or_else(|| {
        decks
            .iter()
            .position(|deck| deck.playing && deck.beat.is_some())
    });
    let Some(master_index) = master else {
        return;
    };
    let Some((master_beat, master_bpm)) = beat_of(&decks[master_index]) else {
        return;
    };
    let master_phase = Phase::of(master_beat);
    let bar = f64::from(beats_per_bar.max(1));
    for (index, deck) in decks.iter_mut().enumerate() {
        if index == master_index || deck.sync.is_off() {
            continue;
        }
        // A deck that stands still publishes its distance too, and the number moves as the master plays:
        // that is what it means. "Where the head stands against the master's beat right now" is the
        // question a hand asks before pressing play, and a meter parked in the centre answers it wrongly
        // — it reads as "aligned" over a deck that is a beat and a half off. The loop never acts on this
        // number for a stopped deck; it is a reading, not an instruction.
        if let Some((beat, _)) = beat_of(deck) {
            deck.phase_error_ms =
                Some(dj_sync::error_beats(Phase::of(beat), master_phase) * 60_000.0 / master_bpm);
            #[allow(clippy::cast_possible_truncation)]
            {
                deck.bar_error_beats =
                    Some(dj_sync::bar_error_beats(beat, master_beat, bar) as f32);
            }
        }
    }
}

/// Bar length of the deck that leads: the bar is a property of the music the master is playing.
fn beats_per_bar(decks: &[Deck]) -> u8 {
    let master = decks
        .iter()
        .find(|deck| deck.master())
        .or_else(|| {
            decks
                .iter()
                .find(|deck| deck.is_playing() && deck.beat_grid().is_some())
        })
        .or_else(|| decks.iter().find(|deck| deck.beat_grid().is_some()));
    master
        .and_then(dj_deck::Deck::beat_grid)
        .map_or(4, |grid| grid.beats_per_bar())
}

/// Phase and heard tempo of a deck, when it has a beat to speak of.
fn beat_of(deck: &DeckSnapshot) -> Option<(f64, f64)> {
    let beat = deck.beat?;
    let bpm = deck.local_bpm?;
    let heard = bpm * deck.tempo_ratio;
    (heard.is_finite() && heard > 0.0).then_some((beat, heard))
}

/// What the sync loop remembers between two steps (DJP-SYNC-002).
///
/// A jump does not land in the same block it is asked for: a deck reading from disk is silent until its
/// decoder catches up, and asking again before that happens keeps it silent for good. So the loop
/// remembers how long ago each deck was moved, and waits.
#[derive(Debug, Clone)]
pub struct SyncMemory {
    steps_since_jump: [u16; MAX_DECKS],
    /// The mode each deck had at the last step: a mode that has just come on is a hand asking for the
    /// tempo now, not a deck that is still trimming its way there.
    last_mode: [SyncMode; MAX_DECKS],
    /// The file tempo each deck was last matched against. A deck under a new track has a new tempo, and
    /// the ratio of the track before it is a wrong speed, not a starting point.
    matched_bpm: [f64; MAX_DECKS],
    /// The ratio the plan asked for at the last step. A plan that asks for a different ratio is a master whose
    /// tempo has moved, and that is taken in one step; the same ratio asking again is a deck holding a tempo,
    /// which is what the trim is for.
    asked_ratio: [f64; MAX_DECKS],
    /// Seconds the external clock has been continuously usable (DJP-SYNC-006): a beat jump waits until the
    /// clock has settled on its phase instead of chasing the first ticks.
    external_since: f64,
}

impl Default for SyncMemory {
    /// A deck that was never moved may be moved at once: the wait exists for a jump that is still
    /// landing, and at the start there is none.
    fn default() -> Self {
        Self {
            steps_since_jump: [Self::QUIET_STEPS; MAX_DECKS],
            last_mode: [SyncMode::Off; MAX_DECKS],
            matched_bpm: [0.0; MAX_DECKS],
            asked_ratio: [0.0; MAX_DECKS],
            external_since: 0.0,
        }
    }
}

impl SyncMemory {
    /// Steps to wait after a jump: at one step per 43 ms this is half a second. A seek needs that long
    /// before the material arrives and the time-stretch stage settles; a jump asked for inside that
    /// window measures a transient and lands on a deck that has not yet played from the new place.
    const QUIET_STEPS: u16 = 12;

    /// Whether a deck may be moved onto the beat now.
    fn allows_jump(&self, index: usize) -> bool {
        self.steps_since_jump[index] >= Self::QUIET_STEPS
    }

    /// Remember that a deck was just moved.
    fn note_jump(&mut self, index: usize) {
        self.steps_since_jump[index] = 0;
    }

    /// One control step has passed.
    fn tick(&mut self) {
        for steps in &mut self.steps_since_jump {
            *steps = steps.saturating_add(1);
        }
    }
}

/// Which deck leads: the one a hand made master, else the first playing deck with a beat, else the
/// first deck that has one. Deterministic, so the phase meter cannot flicker between two masters.
/// What the master's beat is, read once: the followers are compared against one instant.
fn master_reading(deck: &Deck) -> Option<Reading> {
    let grid = deck.beat_grid()?;
    let rate = f64::from(deck.source_rate());
    if rate <= 0.0 {
        return None;
    }
    let beat = grid.beat_at(deck.position(), rate);
    let bpm = grid.bpm_at(deck.position()) * deck.tempo_ratio();
    bpm.is_finite().then_some(Reading {
        name: "the master deck",
        tempo_bpm: bpm,
        phase: Phase::of(beat),
        age_ms: 0.0,
        // A paused deck still has a beat: it is the beat the DJ lined the next track up against, and
        // a sync that dies whenever the master is stopped is a sync nobody can trust at the moment
        // it is needed. A file with no grid is the case that has nothing to follow, and it has
        // already returned above.
        running: true,
    })
}

/// Who leads the decks for this sync step (DJP-SYNC-001/006).
#[derive(Debug, Clone, Copy)]
pub enum SyncLead {
    /// The internal leader: an explicit master deck or the first playing one, as before.
    Internal,
    /// An external MIDI clock leads every deck with sync on; `None` while its tempo is not known or the
    /// clock is lost, in which case the decks keep the tempo they have.
    External(Option<Reading>),
}

/// How fast a deck is allowed to move toward an external clock's tempo, in percent per second
/// (DJP-SYNC-006): appearing mid-set must not bump the speed.
const EXTERNAL_ACQUIRE_PERCENT_PER_SECOND: f64 = 0.5;

/// A beat jump against the external clock waits this long after the clock became usable: the first
/// ticks of a reconnection are still settling and a seek on each of them is a stuttering deck.
const EXTERNAL_JUMP_AFTER_SECONDS: f64 = 0.5;

/// One step of the sync control loop: match the followers' tempo, and stand them on the master's beat
/// when that is what they were asked for (DJP-SYNC-001/002).
///
/// Pure arithmetic on decks: no allocation, no locks, no I/O, so it runs inside the audio callback. It
/// is idempotent — a second step moves the tempo no further than the trim allows and a deck already on
/// the beat asks for no seek.
pub fn sync_step(decks: &mut [Deck], memory: &mut SyncMemory, seconds: f64) {
    sync_step_with(decks, memory, seconds, SyncLead::Internal);
}

/// One step of the sync control loop with an explicit lead: the internal master deck, or a MIDI clock.
pub fn sync_step_with(decks: &mut [Deck], memory: &mut SyncMemory, seconds: f64, lead: SyncLead) {
    // A tempo match is not a fader: the sync reaches the master's tempo whatever the fader's travel.
    let limits = PitchLimits::beyond_the_fader();
    let trim = RateTrim::default();
    memory.tick();
    if let SyncLead::External(reading) = lead {
        sync_step_external(decks, memory, seconds, reading, limits);
        return;
    }
    // Resolved before the loop and per follower: the master is a deck, and a deck cannot lead itself.
    // Fixed arrays and no allocation: this runs in the audio callback, where a Vec is a defect measured
    // by `the_callback_path_does_not_allocate`.
    let explicit = decks.iter().position(|deck| deck.master());
    let mut readings: [Option<(Reading, bool)>; MAX_DECKS] = [None; MAX_DECKS];
    for (index, deck) in decks.iter().enumerate().take(MAX_DECKS) {
        if deck.has_source() && deck.beat_grid().is_some() {
            // A stopped deck still says what the tempo is, and following its speed is legal. Its beat,
            // though, stands still: a follower pulled onto a beat that is not moving is pulled back
            // every step, and a deck asked to seek four times a second never gets to play its material.
            // So the beat is only followed while the master is running.
            readings[index] = master_reading(deck).map(|reading| (reading, deck.is_playing()));
        }
    }
    for (index, deck) in decks.iter_mut().enumerate() {
        let leader = explicit.filter(|master| *master != index).or_else(|| {
            (0..readings.len()).find(|master| *master != index && readings[*master].is_some())
        });
        let Some((master, master_running)) =
            leader.and_then(|master| readings.get(master).copied().flatten())
        else {
            continue;
        };
        let mode = deck.sync();
        // A deck that has just been put into sync, or has just had a track loaded under it, is a deck
        // that needs the tempo now: the trim is how a tempo is held, not how it is reached.
        let fresh = !mode.is_off() && memory.last_mode[index] != mode;
        memory.last_mode[index] = mode;
        if mode.is_off() || !deck.has_source() {
            continue;
        }
        // The plan is made while the deck is read only; the deck is changed after it, so a refusal can
        // leave it exactly as it was.
        let planned = {
            let Some(grid) = deck.beat_grid() else {
                continue;
            };
            let follower = DeckClock {
                grid,
                source_rate: f64::from(deck.source_rate()),
                frame: deck.position(),
                ratio: deck.tempo_ratio(),
            };
            plan_sync(&master, &follower, mode, limits)
        };
        let Ok(planned) = planned else {
            continue;
        };
        let new_track = (memory.matched_bpm[index] - planned.follower_bpm).abs() > 0.01;
        memory.matched_bpm[index] = planned.follower_bpm;
        // A plan that asks for a new ratio is a master whose tempo has moved. That is taken in one step: the
        // deck reaches the new target inside its own thirty-millisecond glide, so the ear hears one new tempo
        // and the phase stays where it was. Walking to it with the trim is what a hand used to hear as a
        // stutter — the ratio slides for a second, the phase slides with it, and the beat corrector fires seek
        // after seek (owner's report, 2026-11-20).
        let moved = (memory.asked_ratio[index] - planned.ratio).abs() > 1e-6;
        memory.asked_ratio[index] = planned.ratio;
        if fresh || new_track {
            // The hand asked for this tempo, or the file under the deck changed: the deck goes to the
            // master's tempo in one piece.
            deck.set_tempo_ratio(planned.ratio);
        } else if moved {
            // The master moved: the deck takes the new tempo in the same block, without its own thirty-
            // millisecond glide. The resampler is sample-continuous and takes a jump; the owner hears the
            // glide as a slide and asked for a step, twice (2026-11-20).
            deck.set_tempo_ratio(planned.ratio);
        } else {
            // Holding a tempo is another matter: the trim's travel is slow enough to be inaudible and
            // fast enough to land inside a bar.
            let next = trim.step(deck.tempo_ratio(), planned.ratio, seconds);
            deck.set_tempo(next);
        }
        // A beat is a jump, not a pull: the hand asked for the beat, and a slow correction is heard as a
        // deck losing the mix. One frame is below what anybody can hear, so it is not worth a seek.
        // A deck that is not playing is not chasing anything. A stopped follower next to a playing
        // master has a phase that runs away from it at the master's tempo, and jumping onto that beat
        // every half second drags the play head backwards in steps a person can both see and hear. It
        // is aligned on the first step after it starts playing, and not before.
        if mode == SyncMode::Beat
            && master_running
            && deck.is_playing()
            && memory.allows_jump(index)
            && let Some(jump) = planned.jump
        {
            // One millisecond is the smallest error a person can hear in a mix, and a deck cannot be
            // moved by less than a frame: below the band a jump is noise, not a correction.
            let audible = f64::from(deck.source_rate()) / 1000.0;
            if jump.frames.unsigned_abs() as f64 > audible {
                let target = i128::from(deck.position()) + i128::from(jump.frames);
                if let Ok(target) = u64::try_from(target.max(0)) {
                    deck.seek(target);
                    memory.note_jump(index);
                }
            }
        }
    }
}

/// One sync step with an external MIDI clock as the lead (DJP-SYNC-006).
///
/// While the clock is usable every deck with sync on follows it: the internal master flag is ignored,
/// because an external clock and a master deck must not pull against each other. When the clock is lost
/// the decks keep their tempo — no jump, no fallback to a master deck. A deck that was just put into
/// sync, or has just loaded a track, takes the matched tempo in one piece; an already-synced deck walks
/// toward it at [`EXTERNAL_ACQUIRE_PERCENT_PER_SECOND`].
#[allow(clippy::needless_range_loop)]
fn sync_step_external(
    decks: &mut [Deck],
    memory: &mut SyncMemory,
    seconds: f64,
    reading: Option<Reading>,
    limits: PitchLimits,
) {
    let trim = RateTrim::percent_per_second(EXTERNAL_ACQUIRE_PERCENT_PER_SECOND);
    let usable = reading.filter(|reading| {
        reading.running
            && reading.tempo_bpm.is_finite()
            && reading.tempo_bpm > 0.0
            && reading.lock() != LockState::Lost
    });
    let Some(reading) = usable else {
        memory.external_since = 0.0;
        // Hold: remember the modes so a deck switched into sync during the outage still walks in
        // gently when the clock comes back rather than snapping.
        for index in 0..decks.len().min(MAX_DECKS) {
            memory.last_mode[index] = decks[index].sync();
        }
        return;
    };
    memory.external_since = (memory.external_since + seconds).min(60.0);
    let beat_window_open =
        reading.lock() == LockState::Locked && memory.external_since >= EXTERNAL_JUMP_AFTER_SECONDS;
    for index in 0..decks.len().min(MAX_DECKS) {
        let mode = decks[index].sync();
        if mode.is_off() || !decks[index].has_source() {
            memory.last_mode[index] = mode;
            continue;
        }
        let fresh = memory.last_mode[index] != mode;
        memory.last_mode[index] = mode;
        let planned = {
            let Some(grid) = decks[index].beat_grid() else {
                continue;
            };
            let follower = DeckClock {
                grid,
                source_rate: f64::from(decks[index].source_rate()),
                frame: decks[index].position(),
                ratio: decks[index].tempo_ratio(),
            };
            plan_sync(&reading, &follower, mode, limits)
        };
        let Ok(planned) = planned else {
            continue;
        };
        let new_track = (memory.matched_bpm[index] - planned.follower_bpm).abs() > 0.01;
        memory.matched_bpm[index] = planned.follower_bpm;
        memory.asked_ratio[index] = planned.ratio;
        if fresh || new_track {
            decks[index].set_tempo_ratio(planned.ratio);
        } else {
            let next = trim.step(decks[index].tempo_ratio(), planned.ratio, seconds);
            decks[index].set_tempo(next);
        }
        if mode == SyncMode::Beat
            && beat_window_open
            && decks[index].is_playing()
            && memory.allows_jump(index)
            && let Some(jump) = planned.jump
        {
            let audible = f64::from(decks[index].source_rate()) / 1000.0;
            if jump.frames.unsigned_abs() as f64 > audible {
                let target = i128::from(decks[index].position()) + i128::from(jump.frames);
                if let Ok(target) = u64::try_from(target.max(0)) {
                    decks[index].seek(target);
                    memory.note_jump(index);
                }
            }
        }
    }
}

/// The law as one byte, so the render thread can publish it without allocating.
///
/// A cut-in law carries its own number, so the byte carries it too: four plus the percent. The client has to
/// know where the fader opens, and a law that publishes without its value would show a fader that opens
/// somewhere other than where it does.
fn curve_index(curve: CrossfaderCurve) -> u8 {
    match curve {
        CrossfaderCurve::Linear => 0,
        CrossfaderCurve::ConstantPower => 1,
        CrossfaderCurve::Smooth => 2,
        CrossfaderCurve::Sharp => 3,
        CrossfaderCurve::Cut { cut_in } => 4u8.saturating_add(cut_in.min(100)),
    }
}

/// The inverse; an unknown byte reads as the default law rather than as nothing.
fn curve_at(index: u8) -> CrossfaderCurve {
    match index {
        0 => CrossfaderCurve::Linear,
        2 => CrossfaderCurve::Smooth,
        3 => CrossfaderCurve::Sharp,
        1 => CrossfaderCurve::ConstantPower,
        other => CrossfaderCurve::Cut {
            cut_in: other.saturating_sub(4).min(100),
        },
    }
}

/// Open a file for the preview: the same streaming source a deck gets, and nothing measured.
///
/// The preview is not a deck: no tempo, no key, no waveform, no gain correction. The DJ wants to hear the
/// track, and every measurement here would be a decode he did not ask for.
pub fn open_preview(path: &std::path::Path, rate: u32) -> Result<PreviewTrack, String> {
    let config = PrefetchConfig::for_sample_rate(rate, 2.0);
    // Resampled onto the engine's rate, like a deck: a 44.1 kHz file read at a 48 kHz clock played
    // 8.8 % fast, and the DJ heard the same track at two speeds in one pair of headphones
    // (owner's report, 14.12). `info` then describes the output timeline, so the bar's duration and
    // the playhead counted by the callback are the same frames.
    let mut prefetcher =
        Prefetcher::open_resampled(path, config, rate).map_err(|error| error.to_string())?;
    let info = prefetcher.info().clone();
    prefetcher
        .wait_ready(config.window_frames, std::time::Duration::from_secs(30))
        .map_err(|error| error.to_string())?;
    Ok(PreviewTrack {
        source: Box::new(prefetcher),
        duration_frames: info.frames.unwrap_or(0),
    })
}

/// One preview on its way into the audio callback.
pub struct PreviewTrack {
    /// The stream, already warmed: the callback only reads it.
    pub source: Box<dyn DeckSource>,
    /// Frames in the file, for the bar's end.
    pub duration_frames: u64,
}

/// The preview player's state, shared between the audio callback and the publisher.
///
/// The position moves every block, so it is an atomic and not a lock: a mutex in the callback is a
/// deadline miss waiting to happen. The name and the title change twice per preview — on start and on
/// stop — and they live behind a mutex the callback never touches.
#[derive(Debug, Default)]
pub struct PreviewShared {
    playing: std::sync::atomic::AtomicBool,
    position: std::sync::atomic::AtomicU64,
    duration: std::sync::atomic::AtomicU64,
    gain_bits: std::sync::atomic::AtomicU32,
    in_monitor: std::sync::atomic::AtomicBool,
    /// Keep the bar after a stop (`preview.hide_when_stopped = false`): the DJ pressed stop, not "forget".
    keep_after_stop: std::sync::atomic::AtomicBool,
    names: std::sync::Mutex<(String, String)>,
}

impl PreviewShared {
    /// Say what plays and where: the callback only moves the playhead after this.
    pub fn start(&self, path: String, title: String, duration_frames: u64, in_monitor: bool) {
        if let Ok(mut names) = self.names.lock() {
            *names = (path, title);
        }
        self.duration
            .store(duration_frames, std::sync::atomic::Ordering::Relaxed);
        self.in_monitor
            .store(in_monitor, std::sync::atomic::Ordering::Relaxed);
        self.position.store(0, std::sync::atomic::Ordering::Relaxed);
        self.playing
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Say whether the bar survives a stop: the settings own this, and the window only draws what it gets.
    pub fn set_keep_after_stop(&self, keep: bool) {
        self.keep_after_stop
            .store(keep, std::sync::atomic::Ordering::Relaxed);
    }

    /// Stop: the player goes away, and the bar goes with it unless the settings keep it.
    pub fn stop(&self) {
        self.playing
            .store(false, std::sync::atomic::Ordering::Relaxed);
        if self
            .keep_after_stop
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            // The playhead stays where the DJ stopped it: the bar is a player, and a player that forgets its
            // place when paused is a player nobody presses twice.
            return;
        }
        self.position.store(0, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut names) = self.names.lock() {
            *names = (String::new(), String::new());
        }
    }

    /// True when the preview goes to the headphones, false when it falls back to the master.
    pub fn in_monitor(&self) -> bool {
        self.in_monitor.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// True while it sounds.
    pub fn is_playing(&self) -> bool {
        self.playing.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Where the playhead is, in source frames. The callback is the only writer.
    pub fn set_position(&self, frames: u64) {
        self.position
            .store(frames, std::sync::atomic::Ordering::Relaxed);
    }

    /// The preview's volume, linear: the callback reads it every block, so it is an atomic of bits.
    pub fn set_gain_db(&self, gain_db: f32) {
        self.gain_bits
            .store(gain_db.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }

    /// The preview's volume in decibels.
    pub fn gain_db(&self) -> f32 {
        f32::from_bits(self.gain_bits.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// What the window draws, or nothing when no preview was ever asked for in this run.
    pub fn state(&self) -> Option<dj_domain::PreviewState> {
        let (path, title) = self.names.lock().ok().map(|names| names.clone())?;
        if path.is_empty() {
            return None;
        }
        Some(dj_domain::PreviewState {
            path,
            title,
            playing: self.is_playing(),
            position_frames: self.position.load(std::sync::atomic::Ordering::Relaxed),
            duration_frames: self.duration.load(std::sync::atomic::Ordering::Relaxed),
            gain_db: self.gain_db(),
            in_monitor: self.in_monitor.load(std::sync::atomic::Ordering::Relaxed),
        })
    }
}

/// The render thread's only way out: plain atomic stores.
///
/// A snapshot allocates (it carries track metadata and a hotcue vector), so building one in the
/// audio path would break the real-time contract. The render thread therefore stores numbers here,
/// and a separate thread reads them at display rate and assembles the message. This is the fix for
/// the mutex-in-the-render-thread that A06 shipped with.
pub struct StateCells {
    clock: AtomicU64,
    crossfader: AtomicU32,
    curve: AtomicU8,
    /// Whether the crossfader is reversed: published so the shell can show the switch as the engine has it.
    hamster: AtomicBool,
    master_peak: AtomicU32,
    /// Gain reduction of the master processing in force, in decibels, as bits.
    master_reduction: AtomicU32,
    /// Beats in the bar of the music that leads; four until a deck says otherwise.
    beats_per_bar: AtomicU8,
    master_held: AtomicU32,
    master_latency: AtomicU32,
    master_gain: AtomicU32,
    /// Headphone volume, linear.
    cue_gain: AtomicU32,
    /// Proportion between monitoring and the main mix.
    cue_mix: AtomicU32,
    /// The eight section slots as the mixer has them: kind, amount and switch, section order then slot order.
    slot_kind: [AtomicU8; dj_domain::FX_SECTIONS * dj_domain::FX_SLOTS],
    slot_amount: [AtomicU32; dj_domain::FX_SECTIONS * dj_domain::FX_SLOTS],
    slot_enabled: [AtomicBool; dj_domain::FX_SECTIONS * dj_domain::FX_SLOTS],
    /// How far each deck is sent into each global section, left then right (bits of f32).
    sends: [[AtomicU32; dj_domain::FX_SECTIONS]; MAX_DECKS],
    count: AtomicUsize,
    /// Bytes the whole-track cache may hold: the whole a deck's cost is a fraction of.
    cache_budget: AtomicU64,
    /// How long before a track's end the decks warn, in seconds; 0 is off (`DisplaySettings::end_warning`).
    end_warning_seconds: AtomicU32,
    decks: [DeckCells; MAX_DECKS],
    /// Hotcue names and colours, per deck and slot.
    ///
    /// Strings cannot live in an atomic cell, and a name changes once in a while rather than every
    /// block: the command thread writes here, the publisher thread reads. Neither is the callback.
    cue_meta: std::sync::Mutex<Vec<DeckPads>>,
    /// Loops on pads, per deck: a range is not an atomic word either.
    pad_loops: std::sync::Mutex<Vec<DeckLoops>>,
    /// Loops loop mode is watching, per deck: as many as the track has, not one.
    /// Whether loop mode repeats each deck's loops, one flag per deck.
    loop_mode: std::sync::Mutex<Vec<bool>>,
    active_loops: std::sync::Mutex<Vec<Vec<(u64, u64)>>>,
    /// The import the DJ started from the browser: progress and the question it waits on.
    ///
    /// The worker writes here and the publisher reads; neither is the audio callback, and a batch of
    /// files never blocks the mix.
    import: std::sync::Mutex<Option<dj_domain::ImportState>>,
    /// Что известно про внешнюю модель удара: величину, лицензию, работу, ошибку.
    model: std::sync::Mutex<dj_domain::ModelStatus>,
    /// The analysis the DJ started from the collection: progress of the batch.
    analysis: std::sync::Mutex<Option<dj_domain::AnalyzeState>>,
    /// The collection pages the browser asked for and no snapshot has carried yet, oldest first.
    ///
    /// A queue, not one slot. Two questions are in flight all the time — the list itself and a check of it, or the list
    /// before and after a genre click — and one slot meant the later answer overwrote the earlier one before any
    /// snapshot carried it: the answer was simply gone, and `--collection-page-check` sat waiting for its own id on a
    /// correct engine (defect found while measuring the thirty-thousand-track page, 02.12). Each answer leaves the
    /// queue once, in the snapshot that carries it.
    collection: std::sync::Mutex<Vec<dj_domain::CollectionPage>>,
    /// The folders and playlists the DJ has (DJP-MEDIA-004): the tree the panel draws.
    playlists: std::sync::Mutex<Option<dj_domain::PlaylistTree>>,
    /// The playlist pages no snapshot has carried yet, oldest first: the same queue for the same reason.
    playlist_page: std::sync::Mutex<Vec<dj_domain::CollectionPage>>,
    /// Playlist plans awaiting publication, one response per command id.
    playlist_plan: std::sync::Mutex<Vec<dj_domain::PlaylistPlanResult>>,
    /// What the playlist player is doing, and on which row (owner's request, 03.12).
    automix: std::sync::Mutex<Option<dj_domain::AutoMixState>>,
    /// Rows that moved and no snapshot has carried yet: a tempo measured on load, a key written on the way
    /// into a deck. A queue like the pages, and for the same reason — two decks loaded together are two rows.
    rows_changed: std::sync::Mutex<Vec<dj_library::TrackRow>>,
    /// The preview player, when this engine has one: the bar under the list is drawn from it.
    preview: std::sync::Mutex<Option<std::sync::Arc<PreviewShared>>>,
    /// Which deck each side of the panel drives: written by the command thread, read by the publisher.
    panel: std::sync::Mutex<dj_domain::PanelDecks>,
    /// Where the browser stands: on screen or folded away, what its cursor points at, the last nudge.
    ///
    /// Two clients share this and neither is the audio callback: the window publishes its cursor, the panel asks for a
    /// row, and the publisher reads the whole thing into every snapshot.
    browser: std::sync::Mutex<dj_domain::BrowserState>,
    /// The genres of the collection, with their counts: the answer to the genre question.
    genres: std::sync::Mutex<Vec<dj_domain::GenreCount>>,
    /// The scripts the engine holds, in load order: the publisher hands a copy to every snapshot.
    ///
    /// The writer is the scheduler worker thread and the reader is the publisher, so it is a mutex, not an atomic —
    /// a vector of states is not one word.
    scripts: std::sync::Mutex<Vec<dj_domain::ScriptState>>,
    /// One script.get answer in flight, in the same shape the playlist plans travel.
    ///
    /// The queue is small and single-shot: the answer is carried by a snapshot, then let go of.
    script_definition: std::sync::Mutex<Vec<dj_domain::ScriptDefinitionResult>>,
    /// The MIDI clock bridge, when the engine started one: every snapshot carries what it sees.
    midi_clock: std::sync::OnceLock<Arc<dj_midi::ClockBridge>>,
    /// The Ableton Link bridge, when the engine started one: every snapshot carries what it sees.
    link: std::sync::OnceLock<Arc<dj_link::LinkBridge>>,
}

impl Default for StateCells {
    fn default() -> Self {
        Self::new()
    }
}

/// What the scheduler needs to know about one deck: the play head, whether it runs and what it holds.
///
/// Published by the audio callback through the cells; read by the scheduler thread off the audio path.
#[derive(Debug, Clone)]
pub struct DeckView {
    /// Where the play head stands, in source frames.
    pub frame: u64,
    /// Whether the deck plays.
    pub playing: bool,
    /// Whether the deck plays backwards: events only fire on forward playback, so a reverse never
    /// fires an event — a scratch must not start a avalanche (owner's rule, 03.12).
    pub reverse: bool,
    /// Whether a source is attached.
    pub attached: bool,
    /// The active loop region, when the deck holds one.
    pub loop_region: Option<(u64, u64)>,
    /// The saved range start, when the DJ set one.
    pub range_start: Option<u64>,
    /// The saved range stop, when the DJ set one.
    pub range_stop: Option<u64>,
    /// The saved hotcue frames, index 0 = slot 1.
    pub hotcues: [Option<u64>; dj_domain::HOTCUE_SLOTS],
    /// The deck's tempo ratio: how much the deck's own tempo outruns the file's.
    pub tempo_ratio: f64,
}

impl StateCells {
    /// What a press needs to know, gathered from the cells the decks already write.
    ///
    /// Only the facts that change what a press means: whether each deck plays, carries slip or reverse, listens in the
    /// headphones, is the master, and which hotcue slots hold a point. Everything else — tempo, grid, level — stays
    /// where it is.
    pub fn action_state(&self) -> dj_controller_core::ActionState {
        let mut state = dj_controller_core::ActionState::default();
        for index in 0..4.min(self.decks.len()) {
            let deck = &self.decks[index];
            state.playing[index] = deck.playing.load(std::sync::atomic::Ordering::Relaxed);
            state.slip[index] = deck.slip.load(std::sync::atomic::Ordering::Relaxed);
            state.reverse[index] = deck.reverse.load(std::sync::atomic::Ordering::Relaxed);
            state.channel_cue[index] = deck.cue.load(std::sync::atomic::Ordering::Relaxed);
            state.master[index] = deck.master.load(std::sync::atomic::Ordering::Relaxed);
            for slot in 0..9.min(deck.hotcues.len()) {
                state.hotcues[index][slot] =
                    deck.hotcues[slot].load(std::sync::atomic::Ordering::Relaxed) != 0;
            }
            let available = deck
                .stem_available
                .load(std::sync::atomic::Ordering::Relaxed);
            let selection = deck
                .stem_selection
                .load(std::sync::atomic::Ordering::Relaxed);
            for lane in 0..4 {
                state.stem_available[index][lane] = available & (1 << lane) != 0;
                state.stem_selection[index][lane] = selection & (1 << lane) != 0;
            }
        }
        // Recording and the browser belong to the window: it says where its cursor stands when it presses.
        state
    }
    /// Put a hotcue's name and colour where the publisher will find them.
    pub fn set_cue_meta(
        &self,
        deck: usize,
        slot: usize,
        label: Option<String>,
        color: Option<String>,
    ) {
        if slot >= HOTCUE_SLOTS {
            return;
        }
        let mut guard = self
            .cue_meta
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while guard.len() <= deck {
            guard.push(std::array::from_fn(|_| (None, None)));
        }
        if let Some(name) = label {
            guard[deck][slot].0 = Some(name);
        }
        if let Some(hex) = color {
            guard[deck][slot].1 = Some(hex);
        }
    }

    /// Put a loop on a pad where the publisher will find it.
    pub fn set_pad_loop(&self, deck: usize, slot: usize, region: PadLoop) {
        if slot >= HOTCUE_SLOTS {
            return;
        }
        let mut guard = self
            .pad_loops
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while guard.len() <= deck {
            guard.push(std::array::from_fn(|_| None));
        }
        guard[deck][slot] = region;
    }

    /// Put the mode where the publisher will find it: the Loop button draws this, not a copy.
    pub fn set_loop_mode(&self, deck: usize, on: bool) {
        let mut guard = self
            .loop_mode
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while guard.len() <= deck {
            guard.push(false);
        }
        guard[deck] = on;
    }

    /// Put the deck a side of the panel drives where the publisher will find it.
    /// Say whether a controller is present, where the publisher will find it.
    ///
    /// The service of the panel sets it while its connection lives, and the connection's own end clears it: the window
    /// folds its deck buttons away while a controller is there, and a service that was killed must not leave them folded.
    pub fn set_panel_present(&self, present: bool) {
        let mut guard = self.panel.lock().unwrap_or_else(|error| error.into_inner());
        guard.present = present;
    }

    pub fn set_panel_deck(&self, side: dj_domain::PanelSide, deck: dj_domain::DeckId) {
        let mut guard = self.panel.lock().unwrap_or_else(|error| error.into_inner());
        match side {
            dj_domain::PanelSide::Left => guard.left = deck,
            dj_domain::PanelSide::Right => guard.right = deck,
        }
    }

    /// The device clock at the moment of publication: the scheduler reads it to place events.
    pub fn clock(&self) -> u64 {
        self.clock.load(Ordering::Acquire)
    }

    /// Whether the browser is on screen, as the publisher will find it.
    pub fn browser_open(&self) -> bool {
        let guard = self
            .browser
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.open
    }

    /// Show or fold away the browser where the publisher will find it.
    pub fn set_browser_open(&self, open: bool) {
        let mut guard = self
            .browser
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.open = open;
    }

    /// Put the browser's cursor where the publisher will find it.
    pub fn set_browser_cursor(&self, path: Option<String>) {
        let mut guard = self
            .browser
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.cursor = path;
    }

    /// Where the browser's cursor stands: the row a preview button means.
    pub fn browser_cursor(&self) -> String {
        self.browser
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cursor
            .clone()
            .unwrap_or_default()
    }

    /// Count a move of the left block, where the publisher will find it.
    pub fn note_browser_place(&self, delta: i32) {
        let mut guard = self
            .browser
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.place_seq = guard.place_seq.wrapping_add(1);
        guard.place_step = delta;
    }

    /// Count a fold or unfold of the left block's current level.
    pub fn note_browser_place_toggle(&self) {
        let mut guard = self
            .browser
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.place_toggle_seq = guard.place_toggle_seq.wrapping_add(1);
    }

    /// Count a nudge from the panel: the sequence number is what makes each turn applied once, and the rows are summed
    /// here because a hand turns faster than the publisher draws — keeping only the last nudge lost the rest, and the
    /// cursor lagged behind the hand (owner's report, 29.11).
    pub fn note_browser_step(&self, delta: i32) {
        let mut guard = self
            .browser
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.step_seq = guard.step_seq.wrapping_add(1);
        guard.step = guard.step.saturating_add(delta);
    }

    /// What the publisher reads for one deck.
    fn loop_mode_of(&self, deck: usize) -> bool {
        let guard = self
            .loop_mode
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.get(deck).copied().unwrap_or(false)
    }

    /// Put the armed loops where the publisher will find them.
    pub fn set_active_loops(&self, deck: usize, regions: Vec<(u64, u64)>) {
        let mut guard = self
            .active_loops
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while guard.len() <= deck {
            guard.push(Vec::new());
        }
        guard[deck] = regions;
    }

    /// What the publisher reads for one deck.
    fn active_loops_of(&self, deck: usize) -> Vec<(u64, u64)> {
        let guard = self
            .active_loops
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.get(deck).cloned().unwrap_or_default()
    }

    /// Forget a deck's loops: a new track brings its own.
    pub fn clear_pad_loops(&self, deck: usize) {
        let mut guard = self
            .pad_loops
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(slots) = guard.get_mut(deck) {
            *slots = std::array::from_fn(|_| None);
        }
    }

    /// What the publisher reads for one deck.
    fn pad_loops_of(&self, deck: usize) -> DeckLoops {
        let guard = self
            .pad_loops
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard
            .get(deck)
            .cloned()
            .unwrap_or_else(|| std::array::from_fn(|_| None))
    }

    /// Write one pad's name and colour as the deck holds it now, including "nothing at all".
    ///
    /// `set_cue_meta` cannot do this: there `None` means "leave this half alone", which is what a rename
    /// needs. Clearing a pad needs the opposite — the client must stop showing a name that is gone.
    pub fn write_cue_meta(
        &self,
        deck: usize,
        slot: usize,
        label: Option<String>,
        color: Option<String>,
    ) {
        if slot >= HOTCUE_SLOTS {
            return;
        }
        let mut guard = self
            .cue_meta
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while guard.len() <= deck {
            guard.push(std::array::from_fn(|_| (None, None)));
        }
        guard[deck][slot] = (label, color);
    }

    /// Forget a deck's names and colours: a new track brings its own.
    pub fn clear_cue_meta(&self, deck: usize) {
        let mut guard = self
            .cue_meta
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(slots) = guard.get_mut(deck) {
            *slots = std::array::from_fn(|_| (None, None));
        }
    }

    /// What the publisher reads for one deck.
    fn cue_meta_of(&self, deck: usize) -> DeckPads {
        let guard = self
            .cue_meta
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard
            .get(deck)
            .cloned()
            .unwrap_or_else(|| std::array::from_fn(|_| (None, None)))
    }

    /// What the import worker published, for the snapshot.
    pub fn set_import(&self, state: Option<dj_domain::ImportState>) {
        let mut guard = self
            .import
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *guard = state;
    }

    /// What the import worker published, for a test or a reader that needs nothing else.
    pub fn import(&self) -> Option<dj_domain::ImportState> {
        self.import
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Что известно про внешнюю модель удара, для снапшота.
    pub fn set_model(&self, status: dj_domain::ModelStatus) {
        let mut guard = self.model.lock().unwrap_or_else(|error| error.into_inner());
        *guard = status;
    }

    /// Что известно про внешнюю модель удара, для читателя.
    pub fn model(&self) -> dj_domain::ModelStatus {
        self.model
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// What the analysis worker published, for the snapshot.
    pub fn set_analysis(&self, state: Option<dj_domain::AnalyzeState>) {
        let mut guard = self
            .analysis
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *guard = state;
    }

    /// What the analysis worker published, for a test or a reader that needs nothing else.
    pub fn analysis(&self) -> Option<dj_domain::AnalyzeState> {
        self.analysis
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Empty state, room for [`MAX_DECKS`] decks.
    pub fn new() -> Self {
        Self {
            clock: AtomicU64::new(0),
            crossfader: AtomicU32::new(0.5f32.to_bits()),
            curve: AtomicU8::new(curve_index(CrossfaderCurve::default())),
            hamster: AtomicBool::new(false),
            master_peak: AtomicU32::new(0),
            master_reduction: AtomicU32::new(0),
            beats_per_bar: AtomicU8::new(4),
            master_held: AtomicU32::new(0),
            master_latency: AtomicU32::new(0),
            master_gain: AtomicU32::new(1.0f32.to_bits()),
            cue_gain: AtomicU32::new(1.0f32.to_bits()),
            cue_mix: AtomicU32::new(1.0f32.to_bits()),
            slot_kind: std::array::from_fn(|_| AtomicU8::new(0)),
            // A fresh slot is at nothing: the knob stands at its bottom-left until a hand turns it (owner's decision).
            slot_amount: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            slot_enabled: std::array::from_fn(|_| AtomicBool::new(false)),
            sends: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU32::new(0u32))),
            count: AtomicUsize::new(0),
            cache_budget: AtomicU64::new(0),
            end_warning_seconds: AtomicU32::new(0.0f32.to_bits()),
            decks: std::array::from_fn(|_| DeckCells::new()),
            cue_meta: std::sync::Mutex::new(Vec::new()),
            pad_loops: std::sync::Mutex::new(Vec::new()),
            loop_mode: std::sync::Mutex::new(Vec::new()),
            active_loops: std::sync::Mutex::new(Vec::new()),
            import: std::sync::Mutex::new(None),
            model: std::sync::Mutex::new(dj_domain::ModelStatus::default()),
            analysis: std::sync::Mutex::new(None),
            collection: std::sync::Mutex::new(Vec::new()),
            playlists: std::sync::Mutex::new(None),
            playlist_page: std::sync::Mutex::new(Vec::new()),
            playlist_plan: std::sync::Mutex::new(Vec::new()),
            automix: std::sync::Mutex::new(None),
            rows_changed: std::sync::Mutex::new(Vec::new()),
            preview: std::sync::Mutex::new(None),
            panel: std::sync::Mutex::new(dj_domain::PanelDecks::default()),
            browser: std::sync::Mutex::new(dj_domain::BrowserState::default()),
            genres: std::sync::Mutex::new(Vec::new()),
            scripts: std::sync::Mutex::new(Vec::new()),
            script_definition: std::sync::Mutex::new(Vec::new()),
            midi_clock: std::sync::OnceLock::new(),
            link: std::sync::OnceLock::new(),
        }
    }

    /// Put a collection page where the snapshot publishes it.
    ///
    /// The writer is the engine's own thread and the reader is the publisher: a mutex, not an atomic —
    /// a page is a vector, and half a vector is not a page.
    /// The answers a queue keeps before the oldest is given up on.
    ///
    /// Twenty snapshots a second carry twenty answers a second, so eight is four hundred milliseconds of backlog: enough
    /// for a burst of questions, small enough that a client which stopped reading cannot grow the engine's memory.
    const PAGE_QUEUE: usize = 8;

    /// Put the genre counts where the snapshot publishes them.
    pub fn set_genres(&self, genres: Vec<dj_domain::GenreCount>) {
        if let Ok(mut slot) = self.genres.lock() {
            *slot = genres;
        }
    }

    /// Put the scripts where the snapshot publishes them.
    ///
    /// The writer is the scheduler worker thread: a snapshot reads the list as it exists, never a partial one.
    pub fn set_scripts(&self, scripts: Vec<dj_domain::ScriptState>) {
        if let Ok(mut slot) = self.scripts.lock() {
            *slot = scripts;
        }
    }

    /// Publish one script.get answer. Duplicates are replaced, the queue is capped like the
    /// collection pages: an answer nobody carried is given up on with a log line, never lost silently.
    pub fn set_script_definition(&self, result: dj_domain::ScriptDefinitionResult) {
        if let Ok(mut queue) = self.script_definition.lock() {
            if let Some(at) = queue.iter().position(|held| held.id == result.id) {
                queue[at] = result;
                return;
            }
            queue.push(result);
            while queue.len() > Self::PAGE_QUEUE {
                let dropped = queue.remove(0);
                crate::log::error(format!(
                    "the answer to script.get question {} was never carried by a snapshot and is given up on",
                    dropped.id
                ));
            }
        }
    }

    /// Read one deck's state from the cells the audio callback writes.
    ///
    /// This is the scheduler's view: the play head, whether the deck runs and what it holds, in the one place the
    /// deck publishes the fact at all. A deck that is not here answers `None`, so an event whose anchor deck is
    /// gone is skipped rather than fired against a ghost.
    pub fn deck_view(&self, index: usize) -> Option<DeckView> {
        let cells = self.decks.get(index)?;
        let frame = cells.frame.load(Ordering::Relaxed);
        let playing = cells.playing.load(Ordering::Relaxed);
        let reverse = cells.reverse.load(Ordering::Relaxed);
        let attached = cells.attached.load(Ordering::Relaxed);
        let loop_start = cells.loop_start.load(Ordering::Relaxed);
        let loop_end = cells.loop_end.load(Ordering::Relaxed);
        let loop_region = (loop_start != EMPTY && loop_end != EMPTY && loop_start < loop_end)
            .then_some((loop_start, loop_end));
        let range_start = cells.range_start.load(Ordering::Relaxed);
        let range_start = (range_start != EMPTY).then_some(range_start);
        let range_stop = cells.range_stop.load(Ordering::Relaxed);
        let range_stop = (range_stop != EMPTY).then_some(range_stop);
        let hotcues = std::array::from_fn(|slot| {
            let value = cells.hotcues[slot].load(Ordering::Relaxed);
            (value != EMPTY).then_some(value)
        });
        let tempo_ratio = f64::from_bits(cells.tempo.load(Ordering::Relaxed));
        Some(DeckView {
            frame,
            playing,
            reverse,
            attached,
            loop_region,
            range_start,
            range_stop,
            hotcues,
            tempo_ratio,
        })
    }

    /// Give the cells the preview the audio callback moves: the window reads it from the snapshot.
    pub fn attach_preview(&self, preview: std::sync::Arc<PreviewShared>) {
        if let Ok(mut held) = self.preview.lock() {
            *held = Some(preview);
        }
    }

    /// Put a refreshed row where the snapshots take it from.
    ///
    /// One row per fingerprint: a load writes the grid and then the key, and the second write is the same
    /// row again — the client wants the last one, not both.
    pub fn publish_row(&self, row: dj_library::TrackRow) {
        if let Ok(mut queue) = self.rows_changed.lock() {
            if let Some(at) = queue
                .iter()
                .position(|held| held.fingerprint == row.fingerprint)
            {
                queue[at] = row;
                return;
            }
            queue.push(row);
            // Sixty-four rows is more than two decks and a batch can move between two snapshots, and small
            // enough that a client which stopped reading cannot grow the engine's memory.
            while queue.len() > 64 {
                queue.remove(0);
            }
        }
    }

    /// Say what the playlist player is doing, or nothing when it is off.
    pub fn set_automix(&self, state: Option<dj_domain::AutoMixState>) {
        if let Ok(mut held) = self.automix.lock() {
            *held = state;
        }
    }

    /// Put a collection page in the queue the snapshots take from.
    ///
    /// An answer with the same id replaces its twin instead of queueing twice: a question asked again while its first
    /// answer is still waiting is one answer, and two copies of a fifty-thousand-row page is memory nobody wants.
    pub fn set_collection(&self, page: dj_domain::CollectionPage) {
        if let Ok(mut queue) = self.collection.lock() {
            Self::enqueue(&mut queue, page);
        }
    }

    /// One answer into a queue of answers, oldest given up when the queue is full.
    fn enqueue(queue: &mut Vec<dj_domain::CollectionPage>, page: dj_domain::CollectionPage) {
        if let Some(at) = queue.iter().position(|held| held.id == page.id) {
            queue[at] = page;
            return;
        }
        queue.push(page);
        while queue.len() > Self::PAGE_QUEUE {
            let dropped = queue.remove(0);
            crate::log::error(format!(
                "the answer to question {} was never carried by a snapshot and is given up on",
                dropped.id
            ));
        }
    }

    /// The oldest answer waiting for a snapshot, taken out of the queue.
    fn dequeue(queue: &mut Vec<dj_domain::CollectionPage>) -> Option<dj_domain::CollectionPage> {
        if queue.is_empty() {
            None
        } else {
            Some(queue.remove(0))
        }
    }

    /// Publish the playlist tree: names and folders, small enough for every snapshot.
    pub fn set_playlists(&self, tree: dj_domain::PlaylistTree) {
        if let Ok(mut slot) = self.playlists.lock() {
            *slot = Some(tree);
        }
    }

    /// Publish a page of one playlist: its own queue, because its questions race with the collection's.
    pub fn set_playlist_page(&self, page: dj_domain::CollectionPage) {
        if let Ok(mut queue) = self.playlist_page.lock() {
            Self::enqueue(&mut queue, page);
        }
    }

    /// Publish a playlist-plan answer, preserving its requesting command id.
    pub fn set_playlist_plan(&self, plan: dj_domain::PlaylistPlanResult) {
        if let Ok(mut queue) = self.playlist_plan.lock() {
            if let Some(at) = queue.iter().position(|held| held.id == plan.id) {
                queue[at] = plan;
            } else {
                queue.push(plan);
            }
            while queue.len() > Self::PAGE_QUEUE {
                queue.remove(0);
            }
        }
    }

    /// Publish the scalars. No allocation, no lock, no syscall: callable from a callback.
    /// Record the cache budget: the snapshot says how full the cache is, and "full" needs a whole.
    pub fn set_cache_budget(&self, bytes: u64) {
        self.cache_budget.store(bytes, Ordering::Relaxed);
    }

    /// Record the bar length of the music that leads: the publisher works from the cells and cannot see
    /// a grid, and the bar is what the phase meter draws.
    pub fn set_beats_per_bar(&self, beats: u8) {
        self.beats_per_bar.store(beats, Ordering::Relaxed);
    }

    /// Hand the cells the MIDI clock bridge so every snapshot carries what it sees (DJP-SYNC-006).
    pub fn attach_midi_clock(&self, bridge: Arc<dj_midi::ClockBridge>) {
        let _ = self.midi_clock.set(bridge);
    }

    /// Hand the cells the Ableton Link bridge so every snapshot carries what it sees (D15).
    pub fn attach_link(&self, bridge: Arc<dj_link::LinkBridge>) {
        let _ = self.link.set(bridge);
    }

    /// The Ableton Link status for the window; `None` while the feature is off.
    fn link_status(&self) -> Option<dj_domain::LinkStatus> {
        let bridge = self.link.get()?;
        let report = bridge.report();
        if !report.enabled && report.mode == LinkMode::Off {
            return None;
        }
        Some(dj_domain::LinkStatus {
            enabled: report.enabled,
            mode: report.mode,
            state: match report.state {
                dj_link::LinkState::Off => dj_domain::LinkState::Off,
                dj_link::LinkState::Sending => dj_domain::LinkState::Sending,
                dj_link::LinkState::Stopped => dj_domain::LinkState::Stopped,
                dj_link::LinkState::Locked => dj_domain::LinkState::Locked,
                dj_link::LinkState::Lost => dj_domain::LinkState::Lost,
            },
            bpm: report.bpm as f32,
            peers: u32::try_from(report.peers).unwrap_or(u32::MAX),
            error: report.error,
        })
    }

    /// The MIDI clock status for the window; `None` while the feature is off so the wire stays as it was.
    fn midi_clock_status(&self) -> Option<dj_domain::MidiClockStatus> {
        let bridge = self.midi_clock.get()?;
        let report = bridge.report();
        if !report.enabled && report.mode == MidiClockMode::Off {
            return None;
        }
        Some(dj_domain::MidiClockStatus {
            enabled: report.enabled,
            mode: report.mode,
            state: match report.state {
                dj_midi::clock::ClockState::Off => dj_domain::MidiClockState::Off,
                dj_midi::clock::ClockState::Sending => dj_domain::MidiClockState::Sending,
                dj_midi::clock::ClockState::Stopped => dj_domain::MidiClockState::Stopped,
                dj_midi::clock::ClockState::Locked => dj_domain::MidiClockState::Locked,
                dj_midi::clock::ClockState::Coasting => dj_domain::MidiClockState::Coasting,
                dj_midi::clock::ClockState::Lost => dj_domain::MidiClockState::Lost,
            },
            bpm: report.bpm as f32,
            jitter_ms: report.jitter_ms as f32,
            gaps: report.gaps,
            ticks: report.ticks,
            error: report.error,
        })
    }

    pub fn publish(&self, decks: &[Deck], mixer: &Mixer, clock: u64) {
        self.publish_with_lead(decks, mixer, clock, None);
    }

    /// Publish with the lead the callback saw: `None` internal, `Some(reading)` an external MIDI clock
    /// (`Some(None)` means slave mode with no usable clock).
    pub fn publish_with_lead(
        &self,
        decks: &[Deck],
        mixer: &Mixer,
        clock: u64,
        external: Option<Option<Reading>>,
    ) {
        self.clock.store(clock, Ordering::Relaxed);
        // The phases first, at the instant the block ended. Everything else here is a reading of one deck;
        // a phase is a distance between two, and it can only be honest while both are in hand.
        publish_phase_errors(decks, &self.decks, external);
        self.crossfader
            .store(mixer.crossfader().to_bits(), Ordering::Relaxed);
        self.curve
            .store(curve_index(mixer.curve()), Ordering::Relaxed);
        self.hamster.store(mixer.hamster(), Ordering::Relaxed);
        self.master_held
            .store(mixer.meters().master.held.to_bits(), Ordering::Relaxed);
        self.master_latency
            .store(mixer.latency_frames(), Ordering::Relaxed);
        self.master_peak
            .store(mixer.meters().master.peak.to_bits(), Ordering::Relaxed);
        self.master_reduction.store(
            (20.0 * mixer.meters().limiter_gain.clamp(1e-6, 1.0).log10()).to_bits(),
            Ordering::Relaxed,
        );
        self.master_gain
            .store(mixer.master_gain().to_bits(), Ordering::Relaxed);
        // The section slots, in order: the shell draws eight slots from the engine's state, not from its own last click.
        for section in 0..dj_domain::FX_SECTIONS {
            for slot in 0..dj_domain::FX_SLOTS {
                let index = section * dj_domain::FX_SLOTS + slot;
                let patch = mixer.section_slot(section, slot);
                self.slot_kind[index].store(patch.kind.index(), Ordering::Relaxed);
                self.slot_amount[index].store(patch.amount.to_bits(), Ordering::Relaxed);
                self.slot_enabled[index].store(patch.enabled, Ordering::Relaxed);
            }
            for deck in 0..MAX_DECKS {
                self.sends[deck][section].store(
                    mixer.channel_send(deck, section).to_bits(),
                    Ordering::Relaxed,
                );
            }
        }
        let count = decks.len().min(MAX_DECKS);
        self.count.store(count, Ordering::Release);
        self.cue_gain
            .store(mixer.cue_gain().to_bits(), Ordering::Relaxed);
        self.cue_mix
            .store(mixer.cue_mix().to_bits(), Ordering::Relaxed);
        for (index, deck) in decks.iter().take(MAX_DECKS).enumerate() {
            let cells = &self.decks[index];
            cells.playing.store(deck.is_playing(), Ordering::Relaxed);
            cells.metronome.store(deck.metronome(), Ordering::Relaxed);
            cells.clicks.store(deck.clicks(), Ordering::Relaxed);
            cells
                .underruns
                .store(deck.stats().underruns, Ordering::Relaxed);
            cells.attached.store(deck.has_source(), Ordering::Relaxed);
            let stem_mask = |lanes: [bool; 4]| {
                lanes
                    .iter()
                    .enumerate()
                    .fold(0u8, |mask, (index, enabled)| {
                        mask | (u8::from(*enabled) << index)
                    })
            };
            cells
                .stem_available
                .store(stem_mask(deck.stem_available()), Ordering::Relaxed);
            cells
                .stem_selection
                .store(stem_mask(deck.stem_selection()), Ordering::Relaxed);
            cells.frame.store(deck.position(), Ordering::Relaxed);
            cells
                .hand
                .store(mixer.fader_hardware(index).to_bits(), Ordering::Relaxed);
            cells
                .hand_attached
                .store(mixer.fader_attached(index), Ordering::Relaxed);
            cells.gain.store(deck.gain().to_bits(), Ordering::Relaxed);
            cells
                .tempo
                .store(deck.tempo_ratio().to_bits(), Ordering::Relaxed);
            #[allow(clippy::cast_possible_truncation)]
            cells
                .nudge
                .store((deck.nudge() as f32).to_bits(), Ordering::Relaxed);
            cells.slip.store(deck.slip(), Ordering::Relaxed);
            cells.reverse.store(deck.reverse(), Ordering::Relaxed);
            cells.sync.store(sync_index(deck.sync()), Ordering::Relaxed);
            cells.master.store(deck.master(), Ordering::Relaxed);
            cells
                .cached
                .store(deck.reads_from_memory(), Ordering::Relaxed);
            cells
                .cached_bytes
                .store(deck.memory_bytes().unwrap_or(0), Ordering::Relaxed);
            cells
                .slip_frame
                .store(deck.slip_frame().unwrap_or(EMPTY), Ordering::Relaxed);
            let levels = deck.levels();
            cells
                .peak_left
                .store(levels.peak_left.to_bits(), Ordering::Relaxed);
            cells
                .peak_right
                .store(levels.peak_right.to_bits(), Ordering::Relaxed);
            cells
                .held_left
                .store(levels.held_left.to_bits(), Ordering::Relaxed);
            cells
                .held_right
                .store(levels.held_right.to_bits(), Ordering::Relaxed);
            match deck.loop_region() {
                Some(region) => {
                    cells.loop_start.store(region.start.0, Ordering::Relaxed);
                    cells.loop_end.store(region.end.0, Ordering::Relaxed);
                }
                None => {
                    cells.loop_start.store(EMPTY, Ordering::Relaxed);
                    cells.loop_end.store(EMPTY, Ordering::Relaxed);
                }
            }
            for (slot, cue) in deck.hotcues().iter().enumerate() {
                cells.hotcues[slot].store(cue.unwrap_or(EMPTY), Ordering::Relaxed);
                cells.range_start.store(
                    deck.range_point(RangePoint::Start).unwrap_or(EMPTY),
                    Ordering::Relaxed,
                );
                cells.range_stop.store(
                    deck.range_point(RangePoint::Stop).unwrap_or(EMPTY),
                    Ordering::Relaxed,
                );
            }
            cells.fader.store(
                mixer
                    .channel(index)
                    .map_or(1.0, |settings| settings.fader)
                    .to_bits(),
                Ordering::Relaxed,
            );
            cells.cue.store(
                mixer.channel(index).is_some_and(|settings| settings.cue),
                Ordering::Relaxed,
            );
            let fx = mixer.deck_fx(index);
            cells.fx_kind.store(fx.kind.index(), Ordering::Relaxed);
            cells
                .fx_amount
                .store(fx.amount.to_bits(), Ordering::Relaxed);
            cells.fx_enabled.store(fx.enabled, Ordering::Relaxed);
            // The two headphone knobs are the mixer's, not the strip's: written once, outside the per-deck loop.

            let eq = deck.eq_gains();
            cells.eq_low.store(eq.low_db.to_bits(), Ordering::Relaxed);
            cells.eq_mid.store(eq.mid_db.to_bits(), Ordering::Relaxed);
            cells.eq_high.store(eq.high_db.to_bits(), Ordering::Relaxed);
        }
    }

    /// The loader published a static info for this deck that claims `Ready`: until the graph answers it, the
    /// snapshot must keep saying `Loading`.
    pub fn note_publication(&self, deck: dj_domain::DeckId) {
        if let Some(cells) = self.decks.get(deck.index()) {
            cells.sent.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The graph applied the publication for this deck — attached a track, or took one out: either way the
    /// snapshot's static info is no longer ahead of the deck.
    pub fn note_applied(&self, deck: dj_domain::DeckId) {
        if let Some(cells) = self.decks.get(deck.index()) {
            cells.attached_loads.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Tell the publisher how long before a track's end to warn, in seconds; 0 is off.
    ///
    /// Set once at startup from the settings file: the warning is a display setting, and the engine reads its settings
    /// the way it reads the sample rate — before the first block, not while the music plays.
    pub fn set_end_warning_seconds(&self, seconds: f32) {
        let seconds = if seconds.is_finite() {
            seconds.clamp(0.0, dj_config::MAX_END_WARNING_SECONDS)
        } else {
            0.0
        };
        self.end_warning_seconds
            .store(seconds.to_bits(), Ordering::Relaxed);
    }

    /// The warning in force, in seconds.
    fn end_warning_seconds(&self) -> f32 {
        f32::from_bits(self.end_warning_seconds.load(Ordering::Relaxed))
    }

    /// Assemble a snapshot. Allocates, so it belongs to the publisher thread, never the callback.
    pub fn read(&self, statics: &[DeckStatic], rate: u32, epoch: u64, revision: u64) -> Snapshot {
        let count = self
            .count
            .load(Ordering::Acquire)
            .min(statics.len())
            .min(MAX_DECKS);
        let mut decks = Vec::with_capacity(count);
        for (index, fixed) in statics.iter().take(count).enumerate() {
            let cells = &self.decks[index];
            // A publication the graph has not answered is a load on its way: the deck may still hold the
            // previous track, and nothing read from this snapshot belongs to the new one yet.
            let answered =
                cells.attached_loads.load(Ordering::Relaxed) >= cells.sent.load(Ordering::Relaxed);
            let attached = cells.attached.load(Ordering::Relaxed) && answered;
            let frame = cells.frame.load(Ordering::Relaxed);
            let total = if attached { fixed.total_frames } else { None };
            // `Ready` means the deck holds the source, which is when a client may act on it. The
            // loader knows the file, but the graph attaches it a block later; a cue sent into that
            // window would belong to nothing, so the gap reads as `Loading` rather than `Ready`.
            let load = match (attached, answered, &fixed.load) {
                (true, _, state) => state.clone(),
                // Published and not answered: on its way. Calling it empty blinks the deck back to nothing
                // while the DJ is watching it load.
                (false, false, _) => DeckLoad::Loading { progress: 0.0 },
                (false, true, DeckLoad::Loading { progress }) => DeckLoad::Loading {
                    progress: *progress,
                },
                (false, true, _) => DeckLoad::Empty,
            };
            let loop_start = cells.loop_start.load(Ordering::Relaxed);
            let loop_end = cells.loop_end.load(Ordering::Relaxed);
            // The decks warn together and only while the music is running out: a deck standing in a loop has no end to
            // warn about, and a paused one is not going to reach it.
            let end_warning = {
                let seconds = self.end_warning_seconds();
                let looping = self.loop_mode_of(index) || !self.active_loops_of(index).is_empty();
                let remaining = total.map_or(u64::MAX, |total| total.saturating_sub(frame));
                let horizon = f64::from(seconds) * f64::from(fixed.source_rate.max(1));
                seconds > 0.0
                    && attached
                    && cells.playing.load(Ordering::Relaxed)
                    && !looping
                    && remaining as f64 <= horizon
            };
            // Where the play head is in beats, and the tempo there: a track that changes tempo has no
            // single number to show, and a client must not have to guess which segment it is looking at.
            let (beat, local_bpm) = match fixed.grid.as_ref() {
                Some(grid) if attached && fixed.source_rate > 0 => {
                    let grid_rate = f64::from(fixed.source_rate);
                    (
                        Some(grid.beat_at(frame, grid_rate)),
                        Some(grid.bpm_at(frame)),
                    )
                }
                _ => (None, None),
            };
            let stem_mask =
                |bits: u8| std::array::from_fn(|lane| attached && bits & (1 << lane) != 0);
            decks.push(DeckSnapshot {
                stem_available: stem_mask(cells.stem_available.load(Ordering::Relaxed)),
                stem_selection: stem_mask(cells.stem_selection.load(Ordering::Relaxed)),
                // A range point is `None` until the DJ sets one: `EMPTY` is the absence, not a frame.
                start_point: (cells.range_start.load(Ordering::Relaxed) != EMPTY)
                    .then(|| dj_domain::SourceFrame(cells.range_start.load(Ordering::Relaxed))),
                stop_point: (cells.range_stop.load(Ordering::Relaxed) != EMPTY)
                    .then(|| dj_domain::SourceFrame(cells.range_stop.load(Ordering::Relaxed))),
                // Where the hand stands and whether it drives: the mixer's bank wrote these cells.
                hardware_fader: Some(f32::from_bits(cells.hand.load(Ordering::Relaxed))),
                fader_attached: cells.hand_attached.load(Ordering::Relaxed),
                // The effect as the strip has it: the patch is the mixer's, and it is published with the deck so the
                // shell reads the engine's state rather than its own last click.
                fx: dj_domain::FxPatch {
                    kind: dj_domain::FxKind::from_index(cells.fx_kind.load(Ordering::Relaxed))
                        .unwrap_or_default(),
                    amount: f32::from_bits(cells.fx_amount.load(Ordering::Relaxed)),
                    enabled: cells.fx_enabled.load(Ordering::Relaxed),
                },
                sends: std::array::from_fn(|section| {
                    f32::from_bits(self.sends[index][section].load(Ordering::Relaxed))
                }),
                underruns: cells.underruns.load(Ordering::Relaxed),
                deck: fixed.deck,
                cue: cells.cue.load(Ordering::Relaxed),
                load,
                playing: cells.playing.load(Ordering::Relaxed),
                metronome: cells.metronome.load(Ordering::Relaxed),
                clicks: cells.clicks.load(Ordering::Relaxed),
                beat,
                local_bpm,
                source_rate: fixed.source_rate,
                path: if attached { fixed.path.clone() } else { None },
                source_frame: SourceFrame(frame),
                remaining_frames: total.map(|total| total.saturating_sub(frame)),
                position_ratio: total
                    .filter(|total| *total > 0)
                    .map(|total| (frame as f32 / total as f32).clamp(0.0, 1.0)),
                track: if attached { fixed.track.clone() } else { None },
                analyzing: fixed.analyzing,
                analysis_lock: fixed.analysis_lock,
                waveform: if attached {
                    fixed.waveform.clone()
                } else {
                    None
                },
                loop_region: (loop_start != EMPTY && loop_end != EMPTY).then_some(FrameRange {
                    start: SourceFrame(loop_start),
                    end: SourceFrame(loop_end),
                }),
                end_warning,
                loop_mode: self.loop_mode_of(index),
                loop_press_seq: cells.loop_press_seq.load(Ordering::Relaxed),
                active_loops: self
                    .active_loops_of(index)
                    .into_iter()
                    .map(|(start, end)| FrameRange {
                        start: SourceFrame(start),
                        end: SourceFrame(end),
                    })
                    .collect(),
                pad_loops: {
                    let loops = self.pad_loops_of(index);
                    loops
                        .iter()
                        .map(|region| {
                            region.map(|(start, end)| FrameRange {
                                start: SourceFrame(start),
                                end: SourceFrame(end),
                            })
                        })
                        .collect()
                },
                cue_labels: {
                    let meta = self.cue_meta_of(index);
                    meta.iter().map(|(label, _)| label.clone()).collect()
                },
                cue_colors: {
                    let meta = self.cue_meta_of(index);
                    meta.iter().map(|(_, color)| color.clone()).collect()
                },
                hotcues: cells
                    .hotcues
                    .iter()
                    .map(|slot| {
                        let value = slot.load(Ordering::Relaxed);
                        (value != EMPTY).then_some(SourceFrame(value))
                    })
                    .collect(),
                levels: Levels {
                    peak_left: f32::from_bits(cells.peak_left.load(Ordering::Relaxed)),
                    peak_right: f32::from_bits(cells.peak_right.load(Ordering::Relaxed)),
                    held_left: f32::from_bits(cells.held_left.load(Ordering::Relaxed)),
                    held_right: f32::from_bits(cells.held_right.load(Ordering::Relaxed)),
                },
                linear_gain: f32::from_bits(cells.gain.load(Ordering::Relaxed)),
                auto_gain: fixed.auto_gain,
                auto_gain_db: fixed.auto_gain_db,
                auto_gain_correction_db: fixed.auto_gain_correction_db,
                tempo_ratio: f64::from_bits(cells.tempo.load(Ordering::Relaxed)),
                nudge: f32::from_bits(cells.nudge.load(Ordering::Relaxed)),
                slip: cells.slip.load(Ordering::Relaxed),
                reverse: cells.reverse.load(Ordering::Relaxed),
                cached: cells.cached.load(Ordering::Relaxed),
                cached_bytes: cells.cached_bytes.load(Ordering::Relaxed),
                slip_frame: {
                    let frame = cells.slip_frame.load(Ordering::Relaxed);
                    (frame != EMPTY).then_some(SourceFrame(frame))
                },
                fader: f32::from_bits(cells.fader.load(Ordering::Relaxed)),
                eq: EqGains {
                    low_db: f32::from_bits(cells.eq_low.load(Ordering::Relaxed)),
                    mid_db: f32::from_bits(cells.eq_mid.load(Ordering::Relaxed)),
                    high_db: f32::from_bits(cells.eq_high.load(Ordering::Relaxed)),
                },
                master: cells.master.load(Ordering::Relaxed),
                sync: sync_from_index(cells.sync.load(Ordering::Relaxed)),
                // Filled in below, where the master and the followers are both in hand.
                phase_error_ms: None,
                bar_error_beats: None,
            });
        }
        fill_phase_errors(&mut decks, self.beats_per_bar.load(Ordering::Relaxed));
        // What the render loop measured at the end of a block wins over what the snapshot works out from
        // numbers read at different moments: the first is a phase, the second is a phase plus a block.
        for (index, deck) in decks.iter_mut().enumerate() {
            let Some(cells) = self.decks.get(index) else {
                break;
            };
            let bits = cells.phase_error_ms.load(Ordering::Relaxed);
            if bits != u32::MAX && !deck.sync.is_off() {
                deck.phase_error_ms = Some(f64::from(f32::from_bits(bits)));
            }
        }
        // Which key the room is dancing to (owner's request, 26.11).
        let key_reference = choose_key_reference(decks.iter().map(|deck| {
            (
                deck.playing,
                deck.master,
                deck.track.as_ref().and_then(|track| track.key.as_deref()),
            )
        }));
        Snapshot {
            midi_clock: self.midi_clock_status(),
            link: self.link_status(),
            automix: self.automix.lock().ok().and_then(|held| held.clone()),
            plays: Vec::new(),
            recent_window_ms: 0,
            frame_hz: 0,
            library_revision: crate::meta::GRIDS_WRITTEN.load(Ordering::Relaxed),
            key_reference,
            // The four units as the mixer has them: read from the cells the publisher filled, so the shell shows the
            // engine's state and not its own last click.
            fx_sections: (0..dj_domain::FX_SECTIONS * dj_domain::FX_SLOTS)
                .map(|index| dj_domain::FxUnitSnapshot {
                    section: (index / dj_domain::FX_SLOTS) as u8,
                    slot: (index % dj_domain::FX_SLOTS) as u8,
                    patch: dj_domain::FxPatch {
                        kind: dj_domain::FxKind::from_index(
                            self.slot_kind[index].load(Ordering::Relaxed),
                        )
                        .unwrap_or_default(),
                        amount: f32::from_bits(self.slot_amount[index].load(Ordering::Relaxed)),
                        enabled: self.slot_enabled[index].load(Ordering::Relaxed),
                    },
                })
                .collect(),
            // The catalogue is the engine's own list: a kind added here is offered by the shell without the shell
            // being edited, and a kind that is not here is never offered.
            fx_catalogue: dj_domain::FxKind::ALL
                .iter()
                .map(|kind| {
                    let (latency, tail) = crate::fxcheck::catalogue_numbers()
                        .iter()
                        .find(|(listed, _, _)| listed == kind)
                        .map(|(_, latency, tail)| (*latency, *tail))
                        .unwrap_or((0, 0));
                    dj_domain::FxCatalogueEntry {
                        kind: *kind,
                        code: String::from(kind.code()),
                        name: String::from(kind.name()),
                        latency_frames: latency,
                        tail_frames: tail,
                    }
                })
                .collect(),
            // The monitoring bus is measured by the mixer, not by the cells: this snapshot reads the two knobs and
            // leaves the meter at rest.
            cue: dj_domain::Levels::default(),
            headphones: dj_domain::HeadphoneLevels {
                gain: f32::from_bits(self.cue_gain.load(Ordering::Relaxed)),
                mix: f32::from_bits(self.cue_mix.load(Ordering::Relaxed)),
            },
            // The page is not an atomic cell: it is written and read on the engine's own thread, under
            // the mutex that guards the import for the same reason.
            panel: *self.panel.lock().unwrap_or_else(|error| error.into_inner()),
            // The nudges a reader has not seen yet are handed over once: the sum is what the window applies, and the
            // cell starts from zero again.
            browser: {
                let mut guard = self
                    .browser
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                let mut state = guard.clone();
                state.step = std::mem::take(&mut guard.step);
                state.place_step = std::mem::take(&mut guard.place_step);
                state
            },
            // Handed over once, like the browser's nudges: a page of a thirty-thousand-track collection is eight
            // megabytes of JSON and a hundred and eighty milliseconds to encode, and the publisher is asked for a
            // snapshot twenty times a second. Republishing it every tick does not merely waste a core — it puts the
            // publisher three times behind real time, the socket queue grows without end, and the shell loses the
            // engine exactly when a genre filter makes the page big (owner's report, 02.12: filtering «often fails»,
            // and the window says "no engine"). One answer, one snapshot; a client that missed it asks again, which
            // the browser already does when an answer never arrives.
            //
            // The queue is what keeps two questions from eating each other: the oldest answer waiting goes out first,
            // and the answers behind it go out in the snapshots that follow.
            collection: Self::dequeue(
                &mut self
                    .collection
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()),
            ),
            playlists: self
                .playlists
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
            preview: self
                .preview
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_ref()
                .and_then(|preview| preview.state()),
            // Handed over once each: a row is small, but the same row twenty times a second is a redraw the
            // client does not need.
            rows_changed: {
                let mut queue = self
                    .rows_changed
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                std::mem::take(&mut *queue)
                    .iter()
                    .map(collection_row)
                    .collect()
            },
            // The same reason as the collection page: a playlist is a page too, and the same size.
            playlist_page: Self::dequeue(
                &mut self
                    .playlist_page
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()),
            ),
            playlist_plan: {
                let mut queue = self
                    .playlist_plan
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if queue.is_empty() {
                    None
                } else {
                    Some(queue.remove(0))
                }
            },
            genres: self
                .genres
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
            scripts: self
                .scripts
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
            script_definition: {
                let mut queue = self
                    .script_definition
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if queue.is_empty() {
                    None
                } else {
                    Some(queue.remove(0))
                }
            },
            import: self
                .import
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
            analysis: self
                .analysis
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
            model: self.model(),
            protocol: dj_domain::STATE_PROTOCOL.to_string(),
            cache_budget_bytes: self.cache_budget.load(Ordering::Relaxed),
            revision,
            epoch,
            audio_clock_samples: self.clock.load(Ordering::Acquire),
            sample_rate: rate,
            crossfader: f32::from_bits(self.crossfader.load(Ordering::Relaxed)),
            crossfader_curve: curve_at(self.curve.load(Ordering::Relaxed)),
            hamster: self.hamster.load(Ordering::Relaxed),
            master: dj_domain::Levels {
                peak_left: f32::from_bits(self.master_peak.load(Ordering::Relaxed)),
                peak_right: f32::from_bits(self.master_peak.load(Ordering::Relaxed)),
                held_left: f32::from_bits(self.master_held.load(Ordering::Relaxed)),
                held_right: f32::from_bits(self.master_held.load(Ordering::Relaxed)),
            },
            master_gain: f32::from_bits(self.master_gain.load(Ordering::Relaxed)),
            master_latency_frames: self.master_latency.load(Ordering::Relaxed),
            master_gain_reduction_db: f32::from_bits(self.master_reduction.load(Ordering::Relaxed)),
            recording: None,
            decks,
        }
    }
}

/// What a client thread hands to the render loop.
pub struct Submission {
    /// The command, with its deadline in device samples.
    pub command: ScheduledCommand,
    /// Where the ack goes; a client waits on it before reporting anything to the user.
    pub reply: Sender<Ack>,
}

/// A load the client thread hands to the loader, never to the audio callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRequest {
    /// Command the ack belongs to.
    pub command_id: CommandId,
    /// Deck to fill.
    pub deck: DeckId,
    /// Absolute path as the client spelled it.
    pub path: String,
}

/// What the loader asks the graph to do at its next block boundary.
/// What the command thread asks the preview player to do.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewRequest {
    /// What to do.
    pub action: dj_domain::PreviewAction,
}

pub enum GraphLoad {
    /// A prepared track is ready to be streamed. Boxed because the alternative is a 100-byte enum
    /// where every clear carries the payload of an attach.
    Attach(Box<PreparedTrack>),
    /// A preview is ready to play: the source was opened and warmed on the loader thread.
    Preview(Box<PreviewTrack>),
    /// Stop the preview; the graph gives the file back.
    PreviewStop,
    /// Move the preview's playhead, in source frames.
    PreviewSeek(u64),
    /// Empty the deck; the loader owned the decision, the graph owns the source.
    Clear {
        /// Target deck.
        deck: DeckId,
    },
    /// Material behind the playhead, reversed by the worker, for a deck that cannot walk its source
    /// backwards (a decoded track too large for the cache).
    ReverseWindow {
        /// Target deck.
        deck: DeckId,
        /// The file the window was read from: a deck that has moved on keeps its own material.
        path: std::path::PathBuf,
        /// Source frame the window begins at.
        start: u64,
        /// Forward material from `start`; the deck reverses it on the command thread.
        material: Vec<f32>,
        /// Synchronized lane material, omitted for unavailable or unreadable sidecars.
        stems: Box<[Option<Vec<f32>>; 4]>,
        /// Sidecars that were summed into each lane of that material.
        stem_paths: Box<StemPaths>,
    },
    /// A background-prepared loop buffer, with its seam already baked in.
    PreparedLoop {
        /// Target deck.
        deck: DeckId,
        /// File the loop was read from: a deck that moved on keeps its own material.
        path: std::path::PathBuf,
        /// Loop start in source frames.
        start: u64,
        /// Loop length in source frames.
        frames: u64,
        /// Source rate the region was measured in.
        sample_rate: u32,
        /// Capture policy the seam was baked with.
        config: dj_deck::LoopConfig,
        /// Original material, exactly `frames` stereo frames.
        material: Vec<f32>,
        /// Synchronized stem material for the lanes present in the request.
        stems: Box<[Option<Vec<f32>>; 4]>,
        /// Sidecars the stems were read from.
        stem_paths: Box<StemPaths>,
    },
    /// The cache finished building this track after the deck had already started streaming it.
    ///
    /// The loader attaches the stream first and builds the cache behind it, so a long file starts playing
    /// at once instead of after two decodes. The deck swaps sources on a block boundary without a reset.
    CacheReady {
        /// Target deck.
        deck: DeckId,
        /// The file the entry was built from: a deck that has moved on keeps its own source.
        path: std::path::PathBuf,
        /// The reader that plays the entry.
        source: Box<dyn DeckSource>,
    },
    /// A measurement started or finished for this deck (B02).
    SetAnalyzing {
        /// Target deck.
        deck: DeckId,
        /// Whether the deck is being measured now.
        analyzing: bool,
    },
    /// A new beat grid for a loaded track: the DJ asked for the tempo again (B02).
    SetGrid {
        /// Target deck.
        deck: DeckId,
        /// The grid, in source frames. Boxed: a grid of segments outweighs the other variants.
        grid: Box<BeatGrid>,
    },
    /// Cues just written for a file: update every deck still holding that exact path.
    AutoCues {
        /// The file whose saved cues changed.
        path: std::path::PathBuf,
        /// New cues only; occupied deck slots are never replaced.
        cues: Vec<dj_library::Cue>,
    },
}

/// A reversed window the graph asks the worker for.
///
/// Born in the audio callback, so it carries no owned buffers beyond the path it already knows: the
/// worker opens the file, seeks, reads and answers with [`GraphLoad::ReverseWindow`].
pub struct ReverseRequest {
    /// Deck that wants the material.
    pub deck: DeckId,
    /// File to read.
    pub path: std::path::PathBuf,
    /// Source frame the window begins at.
    pub start: u64,
    /// How many frames to read forward from `start`.
    pub frames: u64,
    /// Deck source rate; stem windows are resampled to this canonical timeline.
    pub sample_rate: u32,
    /// Sidecars summed into each lane, in Vocal, Drum, Bass, Other order.
    pub stem_paths: StemPaths,
}

/// What the loader hands back to the graph once the deck is playable.
pub struct PreparedTrack {
    /// Deck to fill.
    pub deck: DeckId,
    /// Ready-to-stream source; the decode window is already warm.
    pub source: Box<dyn DeckSource>,
    /// Prepared synchronized lanes in Vocal, Drum, Bass, Other order.
    pub stems: [Option<Box<dyn DeckSource>>; 4],
    /// Sidecars summed into each lane, for the reverse-window worker.
    pub stem_paths: StemPaths,
    /// Display metadata.
    pub track: Option<TrackMeta>,
    /// Static half of the snapshot for this deck.
    pub static_info: DeckStatic,
    /// Where the file is, so an edit knows what to write (DJP-DATA-006).
    pub path: Option<std::path::PathBuf>,
    /// The correction before the settings' share, in decibels — what the record beside the file keeps.
    ///
    /// `auto_gain_db` below is the level the deck runs at; this is what the file asked for, and it is the number
    /// that survives a changed share without a second decode (DJP-MEDIA-004).
    pub auto_gain_correction_db: Option<f32>,
    /// Cues recorded for this file, restored at attach.
    /// Start and stop of the track as its file remembered them; `None` when the DJ never set one.
    pub start: Option<u64>,
    pub stop: Option<u64>,
    pub cues: Vec<(u8, u64)>,
    /// Beat grid from the analysis, in source frames, replaced by the stored one when the file
    /// carries it (DJP-SYNC-003).
    pub grid: Option<BeatGrid>,
    /// Names and colours of those cues, restored at attach (DJP-DECK-003).
    pub cue_meta: Vec<(u8, Option<String>, Option<String>)>,
    /// Loops stored on pads, restored at attach (DJP-DECK-004).
    pub pad_loops: Vec<(u8, u64, u64)>,
    /// Loop recorded for this file.
    pub loop_region: Option<FrameRange>,
    /// Gain the channel opens with, from the file's own loudness (DJP-MIX-001 auto-gain).
    ///
    /// 1.0 when the file was not measured: a missing number must not silently attenuate a track.
    pub auto_gain: f32,
    /// The same correction in decibels; `None` when the level was not measured.
    pub auto_gain_db: Option<f32>,
    /// Key of this track in the PCM cache, when the deck reads from memory.
    ///
    /// The loader pins the entry while the deck holds the track: eviction must never take the material
    /// out from under a deck that is playing it, and an unpinned entry is what a closed deck releases.
    pub cache_key: Option<String>,
}

/// A change worth writing to the track's metadata file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaEdit {
    /// The file the deck holds.
    pub path: std::path::PathBuf,
    /// Cues as frames of the source file, slot and position.
    pub cues: Vec<(u8, u64)>,
    /// Names and colours of those cues, slot first; an absent half means "keep what is on disk".
    pub cue_meta: Vec<(u8, Option<String>, Option<String>)>,
    /// Loops on pads: slot, start and end in frames.
    pub pad_loops: Vec<(u8, u64, u64)>,
    /// The active loop as `(start, end)` frames.
    pub loop_region: Option<(u64, u64)>,
    /// Where the track starts for a hand, in source frames; `None` clears the point in the record.
    pub start: Option<u64>,
    /// The virtual finish AutoMix counts back from; `None` clears it.
    pub stop: Option<u64>,
}

/// A beat grid: the tempo and where its first beat sits (B02, DJP-SYNC-003).
///
/// The tempo a grid starts at when a track has none: what a deck shows before anything is measured.
const STARTING_BPM: f64 = 120.0;

/// Apply one edit to a grid, or refuse it.
///
/// One place, so the meaning of "half" is the same in the engine, in the file and in a test. The edits
/// are the DJ's: they are applied to the whole track, because a grid is how the whole track is read, and
/// a refusal (a shift off the start of the file, a tempo that is not a number) leaves the grid alone.
pub fn edit_grid(grid: Option<&BeatGrid>, edit: &GridEdit, source_rate: u32) -> Option<BeatGrid> {
    let Some(grid) = grid else {
        // A track whose tempo could not be measured has no grid, and the buttons that place a beat have
        // to work anyway: the measurement failed, so the DJ is the only source of a tempo. Placing a beat
        // starts a grid there at the number a deck shows when nothing has been measured; typing a tempo
        // starts it at the first frame, which is the reading the DJ then shifts onto the first kick.
        // Everything else reads a grid that exists — there is nothing to halve and nothing to move — and
        // is refused rather than invented.
        return match edit {
            GridEdit::Here { frame } | GridEdit::SnapStretch { frame } => {
                BeatGrid::single(STARTING_BPM, *frame).map(|grid| grid.with_beats_per_bar(4))
            }
            GridEdit::Tempo { bpm } | GridEdit::StretchTempo { bpm, .. } => {
                BeatGrid::single(*bpm, 0).map(|grid| grid.with_beats_per_bar(4))
            }
            _ => None,
        };
    };
    match edit {
        // The rate is the grid's own timebase, and a shift needs it only to know how wide a square of
        // four bars is: a grid that is shifted past the start of the file is rebased by whole squares
        // instead of stopping at zero.
        GridEdit::Shift { frames } => grid.shifted(*frames, f64::from(source_rate)),
        // На одиночной сетке путь остаётся прежним — со всей его арифметикой квадратов и перебазированием;
        // на сетке с участками двигается только тот, что под головой.
        GridEdit::ShiftStretch { frame, frames } => {
            if grid.is_single() {
                grid.shifted(*frames, f64::from(source_rate))
            } else {
                grid.with_stretch_shift(*frame, *frames)
            }
        }
        GridEdit::SnapStretch { frame } => {
            if grid.is_single() {
                let rate = f64::from(source_rate);
                let beat = grid.beat_at(*frame, rate).round();
                let placed = grid.frame_of_beat(beat, rate);
                if placed.is_finite() {
                    grid.shifted(((*frame) as f64 - placed).round() as i64, rate)
                } else {
                    None
                }
            } else {
                grid.with_stretch_snap(*frame, f64::from(source_rate))
            }
        }
        GridEdit::LevelStretch { frame, factor } => {
            if grid.is_single() {
                grid.retimed(grid.bpm() * *factor)
            } else {
                grid.with_stretch_level(*frame, *factor)
            }
        }
        GridEdit::Tempo { bpm } => grid.retimed(*bpm),
        GridEdit::Double => grid.retimed(grid.bpm() * 2.0),
        GridEdit::Half => grid.retimed(grid.bpm() / 2.0),
        // Участок под плейхедом: рука работает там, где уши, поэтому все три берут кадр, а не номер
        // строки в списке, которого DJ не видит.
        // Размер такта — решение DJ, а не измерение: оно правит только счёт, линии сетки не двигаются.
        GridEdit::Metre { beats } => {
            if (2..=8).contains(beats) {
                Some(grid.clone().with_beats_per_bar(*beats))
            } else {
                None
            }
        }
        GridEdit::Split { frame } => grid.split_at(*frame, f64::from(source_rate)),
        GridEdit::DropStretch { frame } => grid.without_stretch_at(*frame),
        GridEdit::StretchTempo { frame, bpm } => grid.with_stretch_tempo(*frame, *bpm),
        // The nearest beat, moved onto the frame: the shift is what the grid already knows how to do, so
        // the tempo, the numbering and the bar all stay where they are and only the place changes.
        GridEdit::Here { frame } => {
            let rate = f64::from(source_rate);
            let beat = grid.beat_at(*frame, rate).round();
            let at = grid.frame_of_beat(beat, rate);
            let delta = *frame as f64 - at;
            if !delta.is_finite() || delta.abs() > u64::MAX as f64 {
                return None;
            }
            grid.shifted(delta.round() as i64, rate)
        }
    }
}

/// What the loader tells the publisher, so the UI can show `Loading` and `Failed`.
#[derive(Debug, Clone)]
pub struct DeckUpdate {
    /// Deck the update is about.
    pub deck: DeckId,
    /// New static description.
    pub static_info: DeckStatic,
}

/// What the publisher learns between two frames, from the threads that own the slow work.
///
/// The render thread knows nothing of this: a measurement is a decode, so its answers arrive from
/// the worker, exactly like a load does. A grid update carries two numbers rather than a whole
/// description, because everything else about the track is unchanged.
#[derive(Debug, Clone)]
pub enum Published {
    /// A deck was loaded, emptied or failed: the whole description changes. Boxed, like an attach:
    /// the description carries strings and a waveform reference, and the other variants are two words.
    Deck(Box<DeckUpdate>),
    /// A tempo was measured again (B02): only the grid changes.
    Grid {
        /// Deck whose grid was replaced.
        deck: DeckId,
        /// The grid the measurement produced.
        grid: Box<BeatGrid>,
    },
    /// The DJ locked or unlocked this deck's grid.
    AnalysisLock {
        /// Deck whose track was locked.
        deck: DeckId,
        /// True when the grid is now locked.
        enabled: bool,
    },
    /// A measurement started or finished (B02): the deck says so while it runs.
    Analyzing {
        /// Deck being measured.
        deck: DeckId,
        /// Whether a measurement is running now.
        analyzing: bool,
    },
}

/// Build and cache the waveform for a file, returning the reference the UI needs.
///
/// Runs on the loader thread: it is a second decode of the file, which is exactly why it cannot
/// happen where the audio callback lives.
pub fn prepare_waveform(
    path: &std::path::Path,
    cache: &dj_analysis::WaveformCache,
) -> Result<dj_domain::Waveform, String> {
    let (peaks, _from_cache) = cache
        .get_or_analyse(path, dj_analysis::OVERVIEW_FRAMES_PER_BUCKET)
        .map_err(|err| err.to_string())?;
    let entry = cache.entry_for(path, peaks.frames_per_bucket);
    Ok(dj_domain::Waveform {
        path: entry.to_string_lossy().to_string(),
        frames_per_bucket: peaks.frames_per_bucket,
        buckets: u32::try_from(peaks.buckets.len()).unwrap_or(u32::MAX),
        sample_rate: peaks.sample_rate,
    })
}

/// Where a command has to go.
///
/// `Load` and `Eject` must not run in the audio callback: opening a file, decoding and building a
/// PCM cache take milliseconds to seconds, and the callback has 5.3 of them. The client thread
/// routes them to the loader, which is off the audio path by construction.
pub enum Routed {
    /// A name from the shared vocabulary: the command thread resolves it against the state it holds and submits what
    /// comes out, one command at a time, down the ordinary path.
    Action,
    /// Applied by the render loop at its next block boundary.
    Render,
    /// Handed to the loader; the state reports `Ready` when the deck is playable.
    Load(LoadRequest),
    /// Handed to a worker of its own: the preview opens a file and stops when told.
    Preview(PreviewRequest),
    /// Applied here, on the command thread: which deck a side drives is a choice, not a sound.
    PanelDeck {
        /// Which side of the panel.
        side: dj_domain::PanelSide,
        /// The deck it drives.
        deck: dj_domain::DeckId,
    },
    /// Applied here, on the command thread: whether a controller is there is a fact about the desk, not a sound.
    PanelPresent {
        /// Whether the panel's service is connected and driving.
        present: bool,
    },
    /// Applied here, on the command thread: the browser is a place in a list, not a sound.
    Browser(BrowserChange),
    /// Applied here, on the command thread: the recorder is switched, its writer keeps the file.
    Record,
    /// Handed to the loader, which asks the graph to clear the deck.
    Eject {
        /// Target deck.
        deck: DeckId,
    },
    /// Скачивание или удаление внешней модели: сеть и диск, никогда не аудио-поток.
    Model {
        /// Команда, которую надо подтвердить.
        command_id: u64,
        /// Что сделать.
        op: dj_domain::ModelOp,
    },
    /// Handed to the worker that measures tempo: a full decode, so never the callback.
    Analyze {
        /// Target deck.
        deck: DeckId,
        /// The file to measure.
        path: String,
    },
    /// Start adding files to the collection (DJP-MEDIA-004). The engine runs the batch: the
    /// collection is written by one process, and the browser only says what the DJ picked.
    Import {
        /// The command being answered.
        command_id: u64,
        /// Files and folders, as the browser spells them.
        paths: Vec<String>,
        /// The collection root to add them to.
        root: String,
        /// Run the batch on several workers.
        parallel: bool,
    },
    /// Stop the running import between files.
    ImportCancel {
        /// The command being answered.
        command_id: u64,
    },
    /// Answer the duplicate question the import is waiting on.
    ImportAnswer {
        /// The command being answered.
        command_id: u64,
        /// What to do with the file in question.
        answer: dj_domain::DuplicateAnswer,
    },
    /// Handed to the worker that measures a file which is not on a deck: it owns the file write.
    AnalyzeFile {
        /// The file to measure.
        path: String,
    },
    /// Handed to the worker that measures files off the deck: a batch, with its own progress.
    AnalyzeFiles {
        /// The files to measure.
        paths: Vec<String>,
        /// Spread the batch over several workers.
        parallel: bool,
    },
    /// Measure the detailed features: Base when missing, then the cheap deep-1 pass.
    DetailedFiles {
        /// The files to measure.
        paths: Vec<String>,
    },
    /// Create stems for each track without writing detailed-analysis metadata.
    CreateStems {
        /// The files to separate.
        paths: Vec<String>,
    },
    /// Build a playlist preview on a reader thread, without modifying the collection.
    PlaylistPlan {
        /// The command being answered.
        command_id: u64,
        /// Requested filters, hard duration bounds and target curve.
        request: dj_domain::PlaylistPlanRequest,
    },
    /// Assign generated hotcues to tracks with full deep analysis, off the client and audio threads.
    AutoCues {
        /// The command being answered.
        command_id: u64,
        /// The selected files.
        paths: Vec<String>,
    },
    /// Read a page of the collection (DJP-MEDIA-007): the engine owns the index, the browser asks.
    Query {
        /// The command being answered.
        command_id: u64,
        /// What to show.
        query: dj_domain::CollectionQuery,
    },
    /// An edit of the playlists (DJP-MEDIA-004): the index and the mirror, written together.
    Playlists {
        /// The command being answered.
        command_id: u64,
        /// What to do.
        op: dj_domain::PlaylistOp,
    },
    /// Read a page of one playlist (DJP-MEDIA-004).
    PlaylistQuery {
        /// The command being answered.
        command_id: u64,
        /// Which playlist, and what of it.
        query: dj_domain::PlaylistQuery,
    },
    /// The playlist player's gesture (owner's request, 03.12): the queue is read here, off the callback.
    AutoMix {
        /// The command being answered.
        command_id: u64,
        /// What to do.
        op: dj_domain::AutoMixOp,
    },
    /// Read the collection again from the files: the walk lives here, not in the browser.
    Rescan {
        /// The command being answered.
        command_id: u64,
        /// The folders to read.
        roots: Vec<String>,
    },
    /// Stop the running batch between files.
    AnalyzeStop,
    /// Lock or unlock this deck's grid: a decision the DJ makes, written into the file.
    SetAnalysisLock {
        /// Target deck.
        deck: DeckId,
        /// The file the deck holds.
        path: String,
        /// True to lock the grid, false to unlock it.
        enabled: bool,
    },
    /// Handed to the worker that edits grids: it owns the file write and the publication.
    EditGrid {
        /// Target deck.
        deck: DeckId,
        /// The file the deck holds.
        path: String,
        /// The edit the DJ made.
        edit: GridEdit,
    },
    /// Load, start, stop or remove a script.
    ///
    /// The registry owns the scripts and the states are published through the cells; the scheduler thread
    /// reads them and fires the events — nothing about a script reaches the audio path.
    Script {
        /// The command being answered.
        command_id: u64,
        /// What to do.
        op: dj_domain::ScriptOp,
    },
}

/// The question as the index spells it.
///
/// The two vocabularies are separate on purpose: the protocol is a promise to every client, the index is
/// a cache that can be rebuilt. One function is the whole translation, so a new sort key is one edit.
pub fn page_query(query: &dj_domain::CollectionQuery) -> dj_library::index::PageQuery {
    use dj_domain::CollectionSort;

    dj_library::index::PageQuery {
        roots: query.roots.iter().map(std::path::PathBuf::from).collect(),
        order: query
            .order
            .iter()
            .map(|order| {
                let column = match order.column {
                    CollectionSort::Artist => dj_library::index::OrderBy::Artist,
                    CollectionSort::Album => dj_library::index::OrderBy::Album,
                    CollectionSort::Title => dj_library::index::OrderBy::Title,
                    CollectionSort::Bpm => dj_library::index::OrderBy::Bpm,
                    CollectionSort::Key => dj_library::index::OrderBy::Key,
                    CollectionSort::Time => dj_library::index::OrderBy::Time,
                };
                (column, order.ascending)
            })
            .collect(),
        genres: query.genres.clone(),
        search: query.search.clone(),
        offset: query.offset,
        limit: query.limit,
        bpm_min: query.bpm_min,
        bpm_max: query.bpm_max,
        lock: query.lock,
        keys: query
            .keys
            .iter()
            .filter_map(|key| dj_domain::normalize_key(key))
            .collect(),
    }
}

/// One row as the wire spells it.
pub fn collection_row(row: &dj_library::TrackRow) -> dj_domain::CollectionRow {
    dj_domain::CollectionRow {
        fingerprint: row.fingerprint.clone(),
        path: row.path.clone(),
        artist: row.artist.clone(),
        title: row.title.clone(),
        album: row.album.clone(),
        genre: row.genre.clone(),
        year: row.year,
        bpm: row.bpm,
        musical_key: row.musical_key.clone(),
        rating: row.rating,
        duration_frames: row.duration_frames,
        sample_rate: row.sample_rate,
        analysis_lock: row.analysis_lock,
        bpm_trend: row.bpm_trend.clone(),
        analysis_level: row.analysis_level.clone(),
        last_played_ms: row.last_played_ms,
    }
}

/// What a browser command asks of the engine's browser state.
///
/// Nothing here touches audio: it is the window's place in a list, carried through the engine because the panel and the
/// window have no other channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserChange {
    /// Show the browser or fold it away.
    Open(bool),
    /// Fold it away if it is on screen, show it if it is not — decided where the state lives.
    Toggle,
    /// The row the cursor stands on.
    Cursor(Option<String>),
    /// Move the cursor a row down (positive) or up.
    Step(i32),
    /// Move the left block — collection, playlists, files and the playlist tree — a row down (positive) or up.
    PlaceStep(i32),
    /// Open or close the level the left block's cursor is on.
    PlaceToggle,
}

/// Decide where a command goes without applying it.
/// A command that may be applied at once: the name a press resolves into carries no schedule of its own.
///
/// The type lives in the domain crate, where a client cannot build one by hand — an id and a sample are a promise about
/// when a sound happens. Resolved commands keep the pressing id and take the next block, which is what a press means.
pub fn scheduled_now(id: u64, command: dj_domain::DjCommand) -> ScheduledCommand {
    ScheduledCommand {
        id,
        effective_sample: 0,
        command,
    }
}

pub fn route(command: &ScheduledCommand) -> Routed {
    match &command.command {
        // The name is resolved where the state lives, not here: the router only says whose it is.
        DjCommand::Action { .. } => Routed::Action,
        DjCommand::Preview(action) => Routed::Preview(PreviewRequest {
            action: action.clone(),
        }),
        DjCommand::Load { deck, path } => Routed::Load(LoadRequest {
            command_id: command.id,
            deck: *deck,
            path: path.clone(),
        }),
        DjCommand::PanelPresent { present } => Routed::PanelPresent { present: *present },
        DjCommand::PanelDeck { side, deck } => Routed::PanelDeck {
            side: *side,
            deck: *deck,
        },
        DjCommand::BrowserShow { open } => Routed::Browser(BrowserChange::Open(*open)),
        DjCommand::BrowserToggle => Routed::Browser(BrowserChange::Toggle),
        DjCommand::RecordToggle => Routed::Record,
        DjCommand::BrowserCursor { path } => {
            Routed::Browser(BrowserChange::Cursor(Some(path.clone())))
        }
        DjCommand::BrowserStep { delta } => Routed::Browser(BrowserChange::Step(*delta)),
        DjCommand::BrowserPlaceStep { delta } => Routed::Browser(BrowserChange::PlaceStep(*delta)),
        DjCommand::BrowserPlaceToggle => Routed::Browser(BrowserChange::PlaceToggle),
        DjCommand::Eject { deck } => Routed::Eject { deck: *deck },
        DjCommand::Import {
            paths,
            root,
            parallel,
        } => Routed::Import {
            command_id: command.id,
            paths: paths.clone(),
            root: root.clone(),
            parallel: *parallel,
        },
        DjCommand::Rescan { roots } => Routed::Rescan {
            command_id: command.id,
            roots: roots.clone(),
        },
        DjCommand::ImportCancel => Routed::ImportCancel {
            command_id: command.id,
        },
        DjCommand::ImportAnswer { answer } => Routed::ImportAnswer {
            command_id: command.id,
            answer: *answer,
        },
        DjCommand::Model { op } => Routed::Model {
            command_id: command.id,
            op: op.clone(),
        },
        DjCommand::AnalyzeTrack { path } => Routed::AnalyzeFile { path: path.clone() },
        DjCommand::AnalyzeTracks { paths, parallel } => Routed::AnalyzeFiles {
            paths: paths.clone(),
            parallel: *parallel,
        },
        DjCommand::AnalyzeDetailed { paths } => Routed::DetailedFiles {
            paths: paths.clone(),
        },
        DjCommand::CreateStems { paths } => Routed::CreateStems {
            paths: paths.clone(),
        },
        DjCommand::PlanPlaylist { request } => Routed::PlaylistPlan {
            command_id: command.id,
            request: request.clone(),
        },
        DjCommand::AutoCues { paths } => Routed::AutoCues {
            command_id: command.id,
            paths: paths.clone(),
        },
        DjCommand::AnalyzeCancel => Routed::AnalyzeStop,
        DjCommand::QueryCollection { query } => Routed::Query {
            command_id: command.id,
            query: query.clone(),
        },
        DjCommand::Playlists { op } => Routed::Playlists {
            command_id: command.id,
            op: op.clone(),
        },
        DjCommand::AutoMix { op } => Routed::AutoMix {
            command_id: command.id,
            op: op.clone(),
        },
        DjCommand::QueryPlaylist { query } => Routed::PlaylistQuery {
            command_id: command.id,
            query: query.clone(),
        },
        DjCommand::AnalyzeTempo { deck, path } => Routed::Analyze {
            deck: *deck,
            path: path.clone(),
        },
        DjCommand::EditGrid { deck, path, edit } => Routed::EditGrid {
            deck: *deck,
            path: path.clone(),
            edit: *edit,
        },
        DjCommand::SetAnalysisLock {
            deck,
            path,
            enabled,
        } => Routed::SetAnalysisLock {
            deck: *deck,
            path: path.clone(),
            enabled: *enabled,
        },
        DjCommand::Script { op } => Routed::Script {
            command_id: command.id,
            op: op.clone(),
        },
        _ => Routed::Render,
    }
}

/// The build this binary was made from (`commit[-dirty]`), for the greeting and the startup line.
pub const BUILD: &str = match option_env!("DJ_BUILD") {
    Some(stamp) => stamp,
    None => "unknown",
};

/// Open a file, make it playable at `rate` and describe it for the display (ADR-0008).
///
/// Runs on the loader thread. The PCM-cache decision is taken here, at load, from the file's
/// format — never in the middle of playback, where it would show up as a dropout.
/// The reader that plays a track from the cache, and the entry's key.
///
/// `None` when the cache does not want the file (disabled, lossless not asked for, over budget) or cannot
/// hold it. A refusal is not an error: the deck keeps streaming, which is what it was doing anyway.
pub fn cached_source(
    path: &std::path::Path,
    cache: &mut dj_codec::PcmCache,
) -> Option<(Box<dyn DeckSource>, String)> {
    match cache.prepare(path) {
        Ok(dj_codec::CacheOutcome::Built | dj_codec::CacheOutcome::Hit) => {}
        Ok(_) => return None,
        Err(error) => {
            eprintln!("dj-engine: the cache refused {}: {error}", path.display());
            return None;
        }
    }
    let info = match dj_codec::StreamDecoder::open(path) {
        Ok(decoder) => decoder.info().clone(),
        Err(error) => {
            eprintln!("dj-engine: no cache key for {}: {error}", path.display());
            return None;
        }
    };
    let key = match PcmCache::key_for(path, &info, cache.config()) {
        Ok(key) => key,
        Err(error) => {
            eprintln!("dj-engine: no cache key for {}: {error}", path.display());
            return None;
        }
    };
    match cache.open_reader(&key) {
        Ok(reader) => Some((
            Box::new(dj_deck::CachedReaderSource::new(reader)) as Box<dyn DeckSource>,
            key,
        )),
        Err(error) => {
            eprintln!(
                "dj-engine: the cache entry for {} cannot be read: {error}",
                path.display()
            );
            None
        }
    }
}

pub fn prepare_track(
    path: &std::path::Path,
    rate: u32,
    window_seconds: f64,
    auto_gain_share: f32,
    cache: Option<&mut dj_codec::PcmCache>,
) -> Result<PreparedTrack, String> {
    prepare_track_with_key(
        path,
        rate,
        window_seconds,
        auto_gain_share,
        cache,
        &KnownMeta::default(),
        true,
    )
}

type StemSources = [Option<Box<dyn DeckSource>>; 4];
/// Files summed into each UI lane, in Vocal, Drum, Bass, Other order: Other holds every lane that is
/// neither vocals, drums nor bass.
type StemPaths = [Vec<std::path::PathBuf>; 4];

fn prepare_stem_sources(
    track: &std::path::Path,
    config: PrefetchConfig,
    target_rate: u32,
    target_frames: Option<u64>,
) -> (StemSources, StemPaths) {
    let mut sources = std::array::from_fn(|_| None);
    let mut valid_lanes = std::array::from_fn(|_| Vec::new());
    let Some(target_frames) = target_frames else {
        return (sources, valid_lanes);
    };
    for (index, lanes) in stems::playback_stem_lanes(track).into_iter().enumerate() {
        let Some(first) = lanes.first() else {
            continue;
        };
        let mut reader = match stems::LaneReader::open(&lanes, config, target_rate) {
            Ok(reader) => reader,
            Err(error) => {
                eprintln!(
                    "dj-engine: stem lane {} unavailable: {error}",
                    first.display()
                );
                continue;
            }
        };
        if reader.sample_rate() != target_rate || reader.frames() != Some(target_frames) {
            eprintln!(
                "dj-engine: stem lane {} is not aligned with the original track; disabling it",
                first.display()
            );
            continue;
        }
        if let Err(error) =
            reader.wait_ready(config.window_frames, std::time::Duration::from_secs(60))
        {
            eprintln!(
                "dj-engine: stem lane {} did not become ready: {error}",
                first.display()
            );
            continue;
        }
        sources[index] = Some(Box::new(reader));
        valid_lanes[index] = lanes;
    }
    (sources, valid_lanes)
}

/// Prepare a track, told the key the file already records.
///
/// Measuring a key is a decode of the whole file. A track whose metadata already states one is not
/// measured again: the answer is in the file, and a load that pays four seconds for it is a load the
/// DJ waits through twice for nothing.
/// What the record beside a file already knows.
///
/// A load is a queue of full decodes — loudness, tempo, key, waveform — and every one of them that the
/// record can answer is a decode the DJ does not wait for. The record is the authority: a grid it holds is
/// the DJ's (or the detector's) earlier answer, and measuring again would only reproduce it.
#[derive(Debug, Clone, Default)]
pub struct KnownMeta {
    /// A key written by the DJ's ear or by another program: it outranks a measurement.
    pub key: Option<String>,
    /// The loudness correction measured earlier, in decibels, before the settings' share.
    pub auto_gain_db: Option<f32>,
    /// The record holds a grid: the deck does not need the file decoded to find the beat again.
    pub grid: bool,
}

/// Prepare a track, told whether it may measure what the record does not hold.
///
/// `measure` is the difference between an import and a load. An import has time and a queue: it decodes the file
/// once and the answers (tempo, key, loudness) go into the record, where every later load finds them. A load does
/// not: a file with no stored tempo would cost three full decodes before the deck could play, and the DJ waits
/// through them on the first beat of the set — the one moment a wait is worst. So a load measures nothing it was
/// not given, plays the track with no grid and no key, and the analysis happens where it belongs: the import, or
/// the Analyze command the DJ presses. The deck then reads the answers as soon as they are in the record.
pub fn prepare_track_with_key(
    path: &std::path::Path,
    rate: u32,
    window_seconds: f64,
    auto_gain_share: f32,
    cache: Option<&mut dj_codec::PcmCache>,
    known: &KnownMeta,
    measure: bool,
) -> Result<PreparedTrack, String> {
    let config = PrefetchConfig::for_sample_rate(rate, window_seconds);
    let mut prefetcher = Prefetcher::open(path, config).map_err(|err| err.to_string())?;
    let info = prefetcher.info().clone();
    prefetcher
        .wait_ready(config.window_frames, std::time::Duration::from_secs(60))
        .map_err(|err| err.to_string())?;
    let (stem_sources, stem_paths) =
        prepare_stem_sources(path, config, info.sample_rate, info.frames);

    let title = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("unknown")
        .to_string();
    let track = TrackMeta {
        title,
        artist: String::new(),
        duration_frames: info.frames,
        bpm: None,
        first_beat_frame: None,
        grid: None,
        key: None,
        analysis_lock: false,
    };
    let mut static_info = DeckStatic {
        deck: DeckId::A, // replaced by the caller, which knows the deck
        load: DeckLoad::Ready,
        track: Some(track.clone()),
        total_frames: info.frames,
        waveform: None, // filled by the caller, which knows the cache directory
        auto_gain: 1.0, // the loader fills it in below: this function knows samples, not levels
        auto_gain_db: None,
        auto_gain_correction_db: None,
        analyzing: false,
        analysis_lock: false, // the stored decision arrives with the metadata
        grid: None,           // filled in below, once the tempo is measured
        source_rate: info.sample_rate,
        path: Some(path.display().to_string()),
    };
    // Loudness is measured here, on the loader thread: it is a full decode of the file, and the audio
    // callback must never see it. A file that cannot be measured opens at unity and says nothing.
    //
    // The correction is a property of the master, not of the set, so once the record carries it the decode is
    // not repeated: the share from the settings is applied to the stored number instead. A record from an older
    // build has none, and then the file is measured as before.
    let correction_db = known.auto_gain_db.or_else(|| {
        if !measure {
            return None;
        }
        dj_analysis::loudness::analyse(path, auto_gain_share)
            .ok()
            .map(|loudness| loudness.correction_db)
    });
    let auto_gain = correction_db.map_or(1.0, |correction| {
        dj_analysis::loudness::gain_for(correction, auto_gain_share)
    });
    // The published number is the gain in force, not the correction the file asked for: the correction is
    // applied whole and the matched level is then taken down by the configured factor, so a snapshot that
    // showed only the correction would describe a gain the deck does not run at. A deck whose level was
    // not measured publishes no number; unity gain is not a correction of zero decibels.
    let auto_gain_db = correction_db.map(|_| 20.0 * auto_gain.max(1e-6).log10());
    // Tempo is measured here too: another full decode, on the thread that already owns one, and the
    // audio callback never sees it. A file whose tempo cannot be measured plays without a grid.
    // The measurement is expressed in the file's own frames — the decoder reads at the file's rate and
    // so does the deck, so a 44.1 kHz track keeps its grid in 44.1 kHz frames whatever the device runs at.
    // A grid in the record is an answer already given — by the detector earlier, or by the DJ's hand and then
    // locked. Measuring again would decode the whole file to reproduce it, and `meta::restore` would throw the
    // answer away a moment later anyway.
    let measured_tempo = if known.grid || !measure {
        None
    } else {
        crate::beatmodel::analyse(path)
    };
    let measured_grid = measured_tempo.and_then(|found| {
        let segments: Vec<BeatSegment> = found
            .segments
            .iter()
            .map(|segment| BeatSegment {
                frame: segment.first_beat_frame,
                beat: segment.beat,
                bpm: segment.bpm,
            })
            .collect();
        BeatGrid::from_segments(segments).map(|grid| grid.with_beats_per_bar(found.metre))
    });
    let mut track = track;
    if let Some(grid) = measured_grid.clone() {
        // One number stands for the track: the stretch that holds the most of it (owner's rule, 26.11).
        track.bpm = Some(grid.dominant_bpm(track.duration_frames));
        track.first_beat_frame = Some(grid.first_beat_frame());
        track.grid = Some(grid);
    }
    // The key is measured here as well, on the same thread and for the same reason: it is another full
    // decode of the file, and the audio callback must never see one. A key already stored in the file
    // outranks this answer — the caller restores it right after this returns.
    // The circle of fifths is how the owner reads a key (`11m` is G minor, `12d` is F major), so that is
    // the form the deck carries and the file stores. One notation, one source of truth: the name is for
    // a tooltip, not for the wire.
    track.key = match known.key.as_deref() {
        Some(known) => Some(known.to_owned()),
        // No key in the record and no licence to measure one: the deck plays the track unnamed, and the key appears
        // when the analysis has run where it belongs.
        None if !measure => None,
        None => dj_analysis::key::analyse(path)
            .ok()
            .flatten()
            .map(|key| key.traktor()),
    };
    static_info.track = Some(track.clone());
    static_info.grid = track.grid.clone();
    // The published deck description carries the correction too: the shell reads the snapshot, and a
    // snapshot that says "1.0" about a trimmed track hides the only place the number could be seen.
    static_info.auto_gain = auto_gain;
    static_info.auto_gain_correction_db = correction_db;
    static_info.auto_gain_db = auto_gain_db;

    // Where this deck will read from: memory when the cache accepts the file, the decode window
    // otherwise. The decision is taken here, on the loader thread, after the measurements that already
    // decoded the file — never in the middle of playback, where it would be a dropout.
    //
    // A cache that refuses (disabled, too large, not wanted) is not a failure: the file streams.
    let (source, cache_key): (Box<dyn DeckSource>, Option<String>) = match cache {
        Some(cache) => match cache.prepare(path) {
            Ok(dj_codec::CacheOutcome::Built | dj_codec::CacheOutcome::Hit) => {
                match PcmCache::key_for(path, &info, cache.config()) {
                    Ok(key) => match cache.open_reader(&key) {
                        Ok(reader) => (
                            Box::new(dj_deck::CachedReaderSource::new(reader)),
                            Some(key),
                        ),
                        Err(error) => {
                            eprintln!(
                                "dj-engine: the cache entry for {} cannot be read: {error}",
                                path.display()
                            );
                            (Box::new(prefetcher), None)
                        }
                    },
                    Err(error) => {
                        eprintln!("dj-engine: no cache key for {}: {error}", path.display());
                        (Box::new(prefetcher), None)
                    }
                }
            }
            Ok(_) => (Box::new(prefetcher), None),
            Err(error) => {
                eprintln!("dj-engine: the cache refused {}: {error}", path.display());
                (Box::new(prefetcher), None)
            }
        },
        None => (Box::new(prefetcher), None),
    };

    Ok(PreparedTrack {
        // Set by `restore` from the track's record once the file is read: a fresh path knows neither point.
        start: None,
        stop: None,
        deck: DeckId::A,
        auto_gain_correction_db: correction_db,
        source,
        stems: stem_sources,
        stem_paths,
        track: Some(track),
        grid: measured_grid,
        static_info,
        path: Some(path.to_path_buf()),
        // What the file remembers is read by the caller: this function knows samples, not sessions.
        cues: Vec::new(),
        cue_meta: Vec::new(),
        pad_loops: Vec::new(),
        loop_region: None,
        auto_gain,
        auto_gain_db,
        cache_key,
    })
}

/// Fold a stereo master block to mono on both main output channels.
///
/// This is the coherent mid sum made in the float domain: `(L + R) / 2`. The half gain is the standard
/// mono downmix coefficient — it keeps everything that is mixed to the centre and cannot push a legal
/// stereo pair (already held by the master limiter) over full scale. It runs on the preallocated master
/// buffer inside the callback, so it allocates nothing.
fn downmix_master_to_mono(master: &mut [f32]) {
    for frame in master.chunks_exact_mut(2) {
        let mono = 0.5 * (frame[0] + frame[1]);
        frame[0] = mono;
        frame[1] = mono;
    }
}

/// Decks → channel strips → master and cue, driven either by a device callback or by a null sink.
///
/// One implementation for both: the null sink paces itself and the device paces the callback, but
/// what happens inside a block — drain commands, render decks, mix, publish counters — is the same
/// code, so a bug cannot live in only one of the two paths.
/// The one recorder of this process.
///
/// It is a singleton for the same reason the state cells are: the audio callback, the command thread
/// and the publisher are different threads, and threading an `Arc` through every one of them would
/// make a file writer part of the engine's shape. Installed once at start; absent in a renderer that
/// records nothing (the A01 tone engine, most tests).
static RECORDER: std::sync::OnceLock<Arc<dj_recording::Recorder>> = std::sync::OnceLock::new();

/// Install the recorder the callback and the command thread will use.
pub fn install_recorder(recorder: Arc<dj_recording::Recorder>) {
    let _ = RECORDER.set(recorder);
}

/// The installed recorder, if this process records at all.
#[must_use]
pub fn recorder() -> Option<&'static Arc<dj_recording::Recorder>> {
    RECORDER.get()
}

/// How many quantized presses can wait for the next beat before the engine gives up and acts now.
const PENDING_LIMIT: usize = 16;

/// One performance action waiting for its deck to reach the next beat-grid line.
struct PendingCommand {
    /// Command id, so the deferred action keeps the identity its issuer knows.
    id: CommandId,
    /// The action itself; none of these variants owns a heap buffer.
    command: DjCommand,
    /// Which deck's play head has to reach the target.
    deck_index: usize,
    /// Source frame of the next grid line in the direction the deck plays.
    target_frame: u64,
    /// Where the play head stood on the previous block, to notice a loop wrapping past its end.
    last_frame: u64,
    /// True when the deck plays backwards and the target is behind the play head.
    reverse: bool,
}

pub struct EngineGraph {
    decks: Vec<Deck>,
    mixer: Mixer,
    submissions: Receiver<Submission>,
    cells: Arc<StateCells>,
    block: usize,
    clock: u64,
    /// The two global grid modes the window last set.
    grid_modes: GridModes,
    /// Quantized actions waiting for the play head to reach their grid line.
    pending: [Option<PendingCommand>; PENDING_LIMIT],
    scratch: Vec<f32>,
    /// Prepared tracks waiting for a block boundary; drained with `try_recv`, which allocates
    /// nothing.
    loads: Receiver<GraphLoad>,
    /// Sources taken off a deck, parked rather than freed in the callback. The vector is
    /// preallocated and released when the engine stops.
    retired: Vec<DeckSourceBundle>,
    /// Loads applied since start, so the report can say whether a load ever stalled a block.
    loads_applied: u64,
    cache_swaps: u64,
    /// Where an edit goes. The callback only sends; the writing happens on another thread, because
    /// a disk call in the audio path is the one thing DJP-NFR-001 forbids outright.
    meta: Option<std::sync::mpsc::Sender<MetaEdit>>,
    /// Path of the file on each deck, in deck order.
    paths: Vec<Option<std::path::PathBuf>>,
    /// Sidecars summed into each lane currently attached to a deck, in UI order.
    stem_paths: Vec<StemPaths>,
    /// Where a request for reversed material goes. `None` in a renderer with no worker (the A01
    /// tone engine, most tests): a deck then simply has to wait for material it will never get.
    reverse_worker: Option<std::sync::mpsc::Sender<ReverseRequest>>,
    /// Where a request for a prepared loop buffer goes; `None` keeps the online capture path.
    loop_worker: Option<std::sync::mpsc::Sender<LoopPrepRequest>>,
    /// Old loop buffers taken off a deck by a prepared install, parked until the engine stops.
    retired_loops: Vec<RetiredLoopBuffers>,
    /// Bytes the whole-track cache may hold, as configured. Zero when the cache is off.
    cache_budget: u64,
    /// The metronome's click generator: four voices mixed into the master bus and the headphones.
    metronome: metronome::Metronome,
    /// One block of rendered clicks, so the same signal reaches both buses without advancing the voices twice.
    click: Vec<f32>,
    /// Blocks since the last sync step: the loop runs every [`SYNC_BLOCKS`], not every block.
    sync_blocks: u32,
    /// What the sync loop remembers between steps: which decks were just moved.
    sync_memory: SyncMemory,
    /// Where the master goes when the DJ records it. The callback only hands it blocks (DJP-MIX-005).
    recorder: Option<Arc<dj_recording::Recorder>>,
    /// The preview's stream, when one plays: a source of its own, not a deck.
    preview: Option<Box<dyn DeckSource>>,
    /// How far the preview has read, in source frames: the bar's playhead.
    preview_position: u64,
    /// How long the preview's file is, in frames.
    preview_duration: u64,
    /// The preview's own volume, linear. Read the shared state for it: the UI owns the number.
    preview_shared: Option<Arc<PreviewShared>>,
    /// The playlist player's slot, when the engine has one: the joint is its business.
    automix: Option<Arc<automix::Slot>>,
    /// Live-safe settings read from the configuration file by the watcher; `None` in a bare test graph.
    live: Option<Arc<LiveSettings>>,
    /// The live master version the mixer already carries.
    live_master_version: u64,
    /// Fold the main output to mono on both channels at the final stage before the device.
    output_mono: bool,
    /// External OSC bridge (D17), when the engine started it.
    osc: Option<Arc<dj_ext::Bridge>>,
    /// MIDI clock bridge (DJP-SYNC-006), when the engine started it.
    midi_clock: Option<Arc<dj_midi::ClockBridge>>,
    /// The MIDI clock mode at the last block: entering slave clears the deck masters once.
    last_midi_mode: MidiClockMode,
    /// The Ableton Link bridge (D15), when the engine started it.
    link: Option<Arc<dj_link::LinkBridge>>,
    /// Whether Link was leading the decks at the last block.
    last_link_leads: bool,
    /// One block of preview material, so the bus is touched once and the source read once.
    preview_block: Vec<f32>,
}

impl EngineGraph {
    /// Build the graph for `block` frames per callback.
    pub fn new(
        decks: Vec<Deck>,
        mixer: Mixer,
        submissions: Receiver<Submission>,
        cells: Arc<StateCells>,
        block: usize,
        loads: Receiver<GraphLoad>,
    ) -> Self {
        let block = block.max(1);
        let decks_len = decks.len();
        let mixer_sample_rate = mixer.sample_rate();
        Self {
            decks,
            mixer,
            submissions,
            cells,
            block,
            clock: 0,
            grid_modes: GridModes::default(),
            pending: [const { None }; PENDING_LIMIT],
            scratch: vec![0.0f32; block * 2],
            loads,
            retired: Vec::with_capacity(16),
            loads_applied: 0,
            cache_swaps: 0,
            meta: None,
            reverse_worker: None,
            loop_worker: None,
            retired_loops: Vec::with_capacity(16),
            cache_budget: 0,
            paths: vec![None; decks_len],
            stem_paths: (0..decks_len)
                .map(|_| std::array::from_fn(|_| Vec::new()))
                .collect(),
            metronome: metronome::Metronome::new(mixer_sample_rate),
            click: vec![0.0f32; block * 2],
            sync_blocks: 0,
            sync_memory: SyncMemory::default(),
            recorder: None,
            preview: None,
            preview_position: 0,
            preview_duration: 0,
            preview_shared: None,
            automix: None,
            live: None,
            live_master_version: 0,
            output_mono: false,
            osc: None,
            midi_clock: None,
            last_midi_mode: MidiClockMode::Off,
            link: None,
            last_link_leads: false,
            preview_block: vec![0.0f32; block * 2],
        }
    }

    /// Hand the master to the recorder, whose writer keeps its own thread.
    #[must_use]
    pub fn with_recorder(mut self, recorder: Option<Arc<dj_recording::Recorder>>) -> Self {
        self.recorder = recorder;
        self
    }

    /// Hand the external OSC bridge (D17) the master/beat/bpm taps; `None` keeps the callback minimal.
    #[must_use]
    pub fn with_osc(mut self, osc: Option<Arc<dj_ext::Bridge>>) -> Self {
        self.osc = osc;
        self
    }

    /// Hand the MIDI clock bridge (DJP-SYNC-006) the leader's beat and tempo; `None` keeps the
    /// callback free of it.
    #[must_use]
    pub fn with_midi_clock(mut self, midi_clock: Option<Arc<dj_midi::ClockBridge>>) -> Self {
        self.midi_clock = midi_clock;
        self
    }

    /// Hand the Ableton Link bridge (D15) the leader's beat and tempo and let it lead sync.
    #[must_use]
    pub fn with_link(mut self, link: Option<Arc<dj_link::LinkBridge>>) -> Self {
        self.link = link;
        self
    }

    /// The playing deck whose grid drives the OSC beat and BPM: the explicit master when it plays,
    /// or the playing deck with the loudest channel meter (the policy comes from the live bridge).
    fn osc_source_index(&self) -> Option<usize> {
        let bridge = self.osc.as_ref()?;
        if !bridge.enabled() {
            return None;
        }
        if !bridge.bpm_loudest()
            && let Some(index) = self
                .decks
                .iter()
                .position(|deck| deck.master() && deck.is_playing() && deck.beat_grid().is_some())
        {
            return Some(index);
        }
        let meters = &self.mixer.meters().channels;
        let mut best: Option<usize> = None;
        let mut best_level = 0.0f32;
        for (index, deck) in self.decks.iter().enumerate() {
            if !deck.is_playing() || deck.beat_grid().is_none() {
                continue;
            }
            let level = meters.get(index).map_or(0.0, |meter| meter.rms);
            if best.is_none() || level > best_level {
                best = Some(index);
                best_level = level;
            }
        }
        best
    }

    /// The leader for the outgoing MIDI clock: the explicit master deck when it plays with a grid,
    /// otherwise the loudest playing deck with a grid (the same policy as OSC's master source).
    fn midi_clock_leader(&self) -> (bool, f64, f64) {
        let explicit = self
            .decks
            .iter()
            .position(|deck| deck.master() && deck.is_playing() && deck.beat_grid().is_some());
        let index = explicit.or_else(|| {
            let meters = &self.mixer.meters().channels;
            let mut best: Option<usize> = None;
            let mut best_level = 0.0f32;
            for (index, deck) in self.decks.iter().enumerate() {
                if !deck.is_playing() || deck.beat_grid().is_none() {
                    continue;
                }
                let level = meters.get(index).map_or(0.0, |meter| meter.rms);
                if best.is_none() || level > best_level {
                    best = Some(index);
                    best_level = level;
                }
            }
            best
        });
        let Some(index) = index else {
            return (false, 0.0, 0.0);
        };
        let deck = &self.decks[index];
        let Some(grid) = deck.beat_grid() else {
            return (false, 0.0, 0.0);
        };
        let rate = f64::from(deck.source_rate());
        if rate <= 0.0 {
            return (false, 0.0, 0.0);
        }
        let beat = grid.beat_at(deck.position(), rate);
        let bpm = grid.bpm_at(deck.position()) * deck.tempo_ratio();
        if beat.is_finite() && bpm.is_finite() && bpm > 0.0 {
            (true, beat, bpm)
        } else {
            (false, 0.0, 0.0)
        }
    }

    /// Report the block's beat crossing and heard BPM on the shared bridge atomics.
    fn publish_osc_timing(&self, source: Option<usize>, before: &[u64; MAX_DECKS], frames: usize) {
        let Some(bridge) = self.osc.as_ref().filter(|bridge| bridge.enabled()) else {
            return;
        };
        let Some(index) = source else {
            bridge.set_bpm(0.0);
            return;
        };
        let deck = &self.decks[index];
        let Some(grid) = deck.beat_grid() else {
            bridge.set_bpm(0.0);
            return;
        };
        let rate = f64::from(deck.source_rate());
        if metronome::beat_crossing(grid, rate, before[index], deck.position(), frames).is_some() {
            bridge.note_beat();
        }
        let bpm = if deck.is_playing() {
            grid.bpm_at(deck.position()) * deck.tempo_ratio()
        } else {
            0.0
        };
        bridge.set_bpm(bpm);
    }

    /// Fire a click on the beat every deck with a metronome crossed in this block, and mix the clicks
    /// in flight into the master bus.
    ///
    /// The bus is taken before the master gain and the limiter: a reference played beside the music is
    /// heard where the music is heard, and a loud mix does not clip because of it.
    fn click_on_the_beat(&mut self, before: &[u64; MAX_DECKS], frames: usize) {
        for (index, stood) in before.iter().enumerate().take(self.decks.len()) {
            let deck = &self.decks[index];
            if !deck.metronome() {
                continue;
            }
            let Some(grid) = deck.beat_grid() else {
                continue;
            };
            let rate = f64::from(deck.source_rate());
            let Some((offset, accent)) =
                metronome::beat_crossing(grid, rate, *stood, deck.position(), frames)
            else {
                continue;
            };
            if offset < frames {
                self.decks[index].note_click();
            }
            self.metronome.fire(offset, accent);
        }
        if !self.metronome.is_idle() {
            // Rendered once, added to both buses. A reference beat is only useful if the DJ hears it in the phones and
            // the room hears it too (owner's instruction, 23.11); mixing twice would advance each voice's envelope
            // twice, so the click would be half as loud and half as long in the second bus.
            let frames = frames.min(self.click.len() / 2);
            let click = &mut self.click[..frames * 2];
            click.fill(0.0);
            self.metronome.mix(click, frames);
            let (master, cue) = self.mixer.buses();
            for (index, sample) in click.iter().enumerate() {
                master[index] += sample;
                cue[index] += sample;
            }
        }
    }

    /// Send cue and loop edits to `sink`. Called before the stream starts: the callback never locks.
    /// Tell the graph the cache budget, so the state can say how full it is.
    pub fn with_cache_budget(mut self, bytes: u64) -> Self {
        self.cache_budget = bytes;
        self
    }

    /// Give the graph the worker that fills reversed windows for streamed tracks.
    pub fn with_reverse_worker(mut self, worker: std::sync::mpsc::Sender<ReverseRequest>) -> Self {
        self.reverse_worker = Some(worker);
        self
    }

    /// Give the graph the worker that prepares loop buffers off the audio thread.
    ///
    /// A deck with that worker no longer allocates its own capture buffer in the callback; it waits for
    /// the prepared copy and falls back to the decoder path if the worker is late.
    pub fn with_loop_worker(mut self, worker: std::sync::mpsc::Sender<LoopPrepRequest>) -> Self {
        self.loop_worker = Some(worker);
        for deck in &mut self.decks {
            deck.set_loop_capture(false);
        }
        self
    }

    pub fn with_meta_sink(mut self, sink: std::sync::mpsc::Sender<MetaEdit>) -> Self {
        self.meta = Some(sink);
        self
    }

    /// Hand the deck's cues and loop to the writer when a command changed them.
    ///
    /// Cheap on purpose: a lookup, a copy of eight slots and a send on a channel that never blocks,
    /// because this runs inside the callback.
    fn note_edit(&self, command: &ScheduledCommand) {
        let Some(sink) = self.meta.as_ref() else {
            return;
        };
        let deck_id = match &command.command {
            // A name or a colour is part of what the file remembers, so it is written the same way a
            // cue position is.
            DjCommand::Cue { deck, .. }
            // A Start or Stop point is part of what the file remembers: without this the deck held it and the
            // next load of the same track found nothing, which is exactly what the owner reported.
            | DjCommand::SetRangePoint { deck, .. }
            | DjCommand::SetCueMeta { deck, .. }
            | DjCommand::SetPadLoop { deck, .. }
            | DjCommand::SetLoop { deck, .. } => *deck,
            _ => return,
        };
        let Some(index) = self.decks.iter().position(|deck| deck.id() == deck_id) else {
            return;
        };
        let Some(path) = self.paths[index].clone() else {
            return;
        };
        let deck = &self.decks[index];
        let cues: Vec<(u8, u64)> = deck
            .hotcues()
            .iter()
            .enumerate()
            .filter_map(|(slot, frame)| frame.map(|frame| (slot as u8, frame)))
            .collect();
        let labels = deck.cue_labels();
        let colors = deck.cue_colors();
        let cue_meta: Vec<(u8, Option<String>, Option<String>)> = cues
            .iter()
            .map(|(slot, _)| {
                let index = usize::from(*slot);
                (
                    *slot,
                    labels.get(index).cloned().flatten(),
                    colors.get(index).cloned().flatten(),
                )
            })
            .collect();
        let loop_region = deck
            .loop_region()
            .map(|region| (region.start.0, region.end.0));
        let pad_loops: Vec<(u8, u64, u64)> = deck
            .pad_loops()
            .iter()
            .enumerate()
            .filter_map(|(slot, region)| {
                region.map(|region| (slot as u8, region.start.0, region.end.0))
            })
            .collect();
        // The deck's own state is what goes to disk, and the points came to the deck from the record at load:
        // writing them back here is what makes a set point survive the night and a cleared one stay cleared.
        let _ = sink.send(MetaEdit {
            path,
            cues,
            cue_meta,
            pad_loops,
            loop_region,
            start: deck.range_point(RangePoint::Start),
            stop: deck.range_point(RangePoint::Stop),
        });
    }

    /// Device-clock position after the last rendered block.
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// Decks, for a caller that needs to inspect them (tests, mostly).
    pub fn decks(&self) -> &[Deck] {
        &self.decks
    }

    /// How many prepared tracks were attached since start.
    pub fn loads_applied(&self) -> u64 {
        self.loads_applied
    }

    /// How many decks took their material from the track cache after starting on the stream.
    pub fn cache_swaps(&self) -> u64 {
        self.cache_swaps
    }

    /// Render one block into `master` and `cue`, interleaved stereo.
    ///
    /// Everything here runs inside the audio callback, so it allocates nothing, locks nothing, and
    /// never waits for a decoder: a deck that has no data renders silence and counts it.
    /// Where a deck's play head stands, in source frames.
    ///
    /// The callback is the only place that knows how much music went out, and a test that asks "did the whole
    /// callback play" has to read the same number the counter shows.
    pub fn deck_frames(&self, deck: DeckId) -> u64 {
        self.decks
            .iter()
            .find(|entry| entry.id() == deck)
            .map(|entry| entry.position())
            .unwrap_or(0)
    }

    pub fn render_pair(&mut self, master: &mut [f32], cue: &mut [f32], frames: usize) {
        // The device decides how many frames a callback carries, and it is not always the block the graph was built
        // for: WASAPI on the owner's machine delivers 1124 frames for a block of 256. Rendering only the first block
        // left the rest of the callback silent — the deck advanced a quarter of real time and the sound was a
        // quarter of the music (owner's machine, Windows, 2026-11-19). The buffer is filled in as many blocks as it
        // takes, so one callback is always one callback's worth of music.
        let block = self.block.max(1);
        let mut done = 0usize;
        while done < frames {
            let chunk = (frames - done).min(block);
            let from = done * 2;
            let to = from + chunk * 2;
            if to > master.len() || to > cue.len() {
                break;
            }
            // A quantized pending action is due on a grid frame, not on a block boundary: stop this
            // piece where the target is reached so the jump happens on the beat instead of after it.
            let chunk = self.pending_split(chunk).unwrap_or(chunk);
            let to = from + chunk * 2;
            self.render_chunk(&mut master[from..to], &mut cue[from..to]);
            done += chunk;
        }
        // The very last stage before the device: the main output as the room hears it. The mono sum keeps
        // both sides of the mix and sends the same signal on both main channels; the cue bus stays stereo.
        if self.output_mono {
            downmix_master_to_mono(&mut master[..frames * 2]);
        }
        // The OSC bridge taps what the room hears by default, after the mono fold and on the final
        // master buffer: no extra buffer and no work in the callback beyond the lock-free push.
        if let Some(bridge) = self.osc.as_ref()
            && bridge.enabled()
            && !bridge.source_pre_master()
        {
            bridge.push_audio(&master[..frames * 2], frames);
        }
        // The recorded master is the one the room hears: after the master gain, the slow level and the
        // processing, and after the last frame has been rendered.
        if let Some(recorder) = &self.recorder {
            recorder.push(&master[..frames * 2], frames);
        }
    }

    fn render_chunk(&mut self, master: &mut [f32], cue: &mut [f32]) {
        let frames = master.len() / 2;
        // The budget is a setting, not a measurement: one atomic store keeps the state honest.
        self.cells.set_cache_budget(self.cache_budget);
        self.cells.set_beats_per_bar(beats_per_bar(&self.decks));
        // A prepared track is attached here, at a block boundary: the decode already happened on
        // the loader thread, so this costs a pointer swap and the release of the old decoder.
        while let Ok(load) = self.loads.try_recv() {
            match load {
                GraphLoad::Preview(track) => {
                    // The file is already open and warm: the callback only takes the pointer.
                    self.preview = Some(track.source);
                    self.preview_position = 0;
                    self.preview_duration = track.duration_frames;
                }
                GraphLoad::PreviewStop => {
                    self.preview = None;
                    self.preview_position = 0;
                    if let Some(shared) = self.preview_shared.as_ref() {
                        shared.stop();
                    }
                }
                GraphLoad::PreviewSeek(frame) => {
                    if let Some(source) = self.preview.as_mut()
                        && let Ok(landed) = source.request_seek(frame)
                    {
                        self.preview_position = landed;
                        if let Some(shared) = self.preview_shared.as_ref() {
                            shared.set_position(landed);
                        }
                    }
                }
                GraphLoad::Attach(prepared) => {
                    if let Some(index) = self
                        .decks
                        .iter()
                        .position(|deck| deck.id() == prepared.deck)
                    {
                        let old = self.decks[index].take_source_bundle();
                        self.park_old(old);
                        self.stem_paths[index] = prepared.stem_paths;
                        self.decks[index].attach_with_stems(
                            prepared.source,
                            prepared.stems,
                            prepared.track,
                        );
                        // What the file remembered goes back on the deck, so a reload looks like a
                        // reload and not like a fresh track (DJP-DATA-006).
                        for (slot, frame) in prepared.cues {
                            self.decks[index].set_hotcue(usize::from(slot), frame);
                        }
                        self.cells.clear_cue_meta(index);
                        self.cells.clear_pad_loops(index);
                        for (slot, start, end) in &prepared.pad_loops {
                            self.decks[index].set_pad_loop(
                                usize::from(*slot),
                                Some(FrameRange {
                                    start: SourceFrame(*start),
                                    end: SourceFrame(*end),
                                }),
                            );
                            self.cells.set_pad_loop(
                                index,
                                usize::from(*slot),
                                Some((*start, *end)),
                            );
                        }
                        for (slot, label, color) in &prepared.cue_meta {
                            self.decks[index].set_cue_meta(
                                usize::from(*slot),
                                label.clone(),
                                color.clone(),
                            );
                            self.cells.set_cue_meta(
                                index,
                                usize::from(*slot),
                                label.clone(),
                                color.clone(),
                            );
                        }
                        // The two ends of the track: Stop is where AutoMix will count back from, and Start is
                        // where the playhead goes. A track whose file carries neither keeps the file's own
                        // beginning, so a deck loaded with an old record behaves as it always did.
                        match prepared.start {
                            Some(frame) => {
                                self.decks[index].store_range_point_at(RangePoint::Start, frame);
                            }
                            None => {
                                self.decks[index].delete_range_point(RangePoint::Start);
                            }
                        }
                        match prepared.stop {
                            Some(frame) => {
                                self.decks[index].store_range_point_at(RangePoint::Stop, frame);
                            }
                            None => {
                                self.decks[index].delete_range_point(RangePoint::Stop);
                            }
                        }
                        if prepared.start.is_some() {
                            // The load puts the playhead on Start, and the decoder with it.
                            let _ = self.decks[index].jump_range_point(RangePoint::Start);
                        }
                        let _ = self.decks[index].set_loop(prepared.loop_region);
                        // The track opens at its own level: a hot master and a quiet one then start
                        // from the same place, and a +6 dB EQ boost has room instead of the limiter.
                        // The measured correction is applied on top of the trim, not written into it.
                        self.decks[index].set_auto_gain(prepared.auto_gain, prepared.auto_gain_db);
                        self.paths[index] = prepared.path;
                        self.loads_applied += 1;
                        self.cells.note_applied(prepared.deck);
                    }
                }
                GraphLoad::ReverseWindow {
                    deck,
                    path,
                    start,
                    material,
                    stems,
                    stem_paths,
                } => {
                    if let Some(index) = self.decks.iter().position(|held| held.id() == deck)
                        && self.paths[index].as_ref() == Some(&path)
                        && self.stem_paths[index] == *stem_paths
                    {
                        let stem_refs = stems.each_ref().map(|lane| lane.as_deref());
                        self.decks[index]
                            .fill_reverse_window_with_stems(start, &material, stem_refs);
                    }
                }
                GraphLoad::PreparedLoop {
                    deck,
                    path,
                    start,
                    frames,
                    sample_rate,
                    config,
                    material,
                    stems,
                    stem_paths,
                } => {
                    if let Some(index) = self.decks.iter().position(|held| held.id() == deck)
                        && self.paths[index].as_ref() == Some(&path)
                        && self.stem_paths[index] == *stem_paths
                        && self.decks[index].source_rate() == sample_rate
                        && self.decks[index].loop_config() == config
                        && let Some(end) = start.checked_add(frames)
                        && let Some(region) = FrameRange::new(start, end)
                        && let Some(old) =
                            self.decks[index].install_prepared_loop(region, material, *stems)
                    {
                        self.retired_loops.push(old);
                    }
                }
                GraphLoad::CacheReady { deck, path, source } => {
                    // Only the track that is still loaded: a DJ who skipped on must not hear the previous
                    // track's memory under the new one.
                    if let Some(index) = self.decks.iter().position(|held| held.id() == deck)
                        && self.paths[index].as_ref() == Some(&path)
                        && let Some(old) = self.decks[index].swap_source_deferred(source)
                    {
                        self.park_old(Some(DeckSourceBundle {
                            original: old,
                            stems: std::array::from_fn(|_| None),
                        }));
                        self.cache_swaps += 1;
                    }
                }
                GraphLoad::SetAnalyzing { deck, analyzing } => {
                    if let Some(index) = self.decks.iter().position(|held| held.id() == deck) {
                        self.decks[index].set_analyzing(analyzing);
                    }
                }
                GraphLoad::SetGrid { deck, grid } => {
                    if let Some(index) = self.decks.iter().position(|held| held.id() == deck) {
                        self.decks[index].set_beat_grid(*grid);
                    }
                }
                GraphLoad::AutoCues { path, cues } => {
                    for index in 0..self.decks.len() {
                        if self.paths[index].as_ref() != Some(&path) {
                            continue;
                        }
                        for cue in &cues {
                            let slot = usize::from(cue.slot);
                            if slot >= HOTCUE_SLOTS
                                || self.decks[index].hotcues()[slot].is_some()
                                || !self.decks[index].set_hotcue(slot, cue.frame)
                            {
                                continue;
                            }
                            let label = cue.label.clone();
                            let color = cue.color.clone();
                            self.decks[index].set_cue_meta(slot, label.clone(), color.clone());
                            self.cells.set_cue_meta(index, slot, label, color);
                        }
                    }
                }
                GraphLoad::Clear { deck } => {
                    if let Some(index) = self
                        .decks
                        .iter()
                        .position(|candidate| candidate.id() == deck)
                    {
                        self.paths[index] = None;
                        self.stem_paths[index] = std::array::from_fn(|_| Vec::new());
                        let old = self.decks[index].take_source_bundle();
                        self.park_old(old);
                        self.decks[index].eject();
                        self.loads_applied += 1;
                        // Taking the track out answers the publication as well: an ejected deck is empty, not
                        // still loading.
                        self.cells.note_applied(deck);
                    }
                }
            }
        }

        // The active loop asks the loop preparer for a baked buffer at a block boundary, the same way
        // reversed material asks its worker; the callback never decodes or allocates the loop itself.
        if let Some(worker) = self.loop_worker.clone() {
            for index in 0..self.decks.len() {
                let Some(prep) = self.decks[index].loop_preparation_needed() else {
                    continue;
                };
                let Some(path) = self.paths.get(index).cloned().flatten() else {
                    continue;
                };
                let frames = prep.region.end.0.saturating_sub(prep.region.start.0);
                let _ = worker.send(LoopPrepRequest {
                    deck: self.decks[index].id(),
                    path,
                    start: prep.region.start.0,
                    frames,
                    sample_rate: prep.sample_rate,
                    config: prep.config,
                    stem_paths: self.stem_paths[index].clone(),
                });
            }
        }

        // A deck going backwards on a decoded source asks for the next window here, at a block
        // boundary: the send is the only thing that touches another thread, and it allocates nothing.
        if let Some(worker) = self.reverse_worker.clone() {
            for index in 0..self.decks.len() {
                let Some((start, frames)) = self.decks[index].reverse_window_needed() else {
                    continue;
                };
                let Some(path) = self.paths.get(index).cloned().flatten() else {
                    continue;
                };
                let _ = worker.send(ReverseRequest {
                    deck: self.decks[index].id(),
                    path,
                    start,
                    frames,
                    sample_rate: self.decks[index].source_rate(),
                    stem_paths: self.stem_paths[index].clone(),
                });
            }
        }

        self.run_due_pending();
        // Commands first: a command due at this sample is applied at this sample.
        while let Ok(submission) = self.submissions.try_recv() {
            let ack = self.dispatch_command(submission.command);
            let _ = submission.reply.send(ack);
        }

        // Sync is arithmetic on two decks and it has to see both at the same instant, which only the
        // callback can promise. A step every few blocks is the tick the planner was measured at, and it
        // is cheap enough not to need a thread of its own (DJP-SYNC-001/002).
        let midi_mode = self
            .midi_clock
            .as_ref()
            .map_or(MidiClockMode::Off, |bridge| bridge.mode());
        let link_mode = self
            .link
            .as_ref()
            .map_or(LinkMode::Off, |bridge| bridge.mode());
        let link_leads = link_mode == LinkMode::Sync;
        let external_leads = midi_mode == MidiClockMode::Slave || link_leads;
        if external_leads && !(self.last_midi_mode == MidiClockMode::Slave || self.last_link_leads)
        {
            // An external clock and a master deck must not pull against each other: entering an
            // external lead puts the deck masters down, and their buttons are locked in the window.
            for deck in &mut self.decks {
                deck.set_master(false);
            }
        }
        self.last_midi_mode = midi_mode;
        self.last_link_leads = link_leads;
        self.sync_blocks = (self.sync_blocks + 1) % SYNC_BLOCKS;
        if self.sync_blocks == 0 {
            let rate = f64::from(self.mixer.sample_rate());
            let seconds = if rate > 0.0 {
                (self.block * SYNC_BLOCKS as usize) as f64 / rate
            } else {
                0.05
            };
            if midi_mode == MidiClockMode::Slave {
                let reading = self
                    .midi_clock
                    .as_ref()
                    .and_then(|bridge| bridge.external_reading());
                sync_step_with(
                    &mut self.decks,
                    &mut self.sync_memory,
                    seconds,
                    SyncLead::External(reading),
                );
            } else if link_leads {
                let reading = self
                    .link
                    .as_ref()
                    .and_then(|bridge| bridge.external_reading());
                sync_step_with(
                    &mut self.decks,
                    &mut self.sync_memory,
                    seconds,
                    SyncLead::External(reading),
                );
            } else {
                sync_step(&mut self.decks, &mut self.sync_memory, seconds);
            }
        }
        let midi_wants_leader = self
            .midi_clock
            .as_ref()
            .is_some_and(|bridge| bridge.enabled());
        let link_wants_leader = self.link.as_ref().is_some_and(|bridge| bridge.enabled());
        if midi_wants_leader || link_wants_leader {
            let (playing, beat, bpm) = self.midi_clock_leader();
            if midi_wants_leader && let Some(bridge) = self.midi_clock.as_ref() {
                bridge.publish_leader(playing, beat, bpm);
            }
            if link_wants_leader && let Some(bridge) = self.link.as_ref() {
                bridge.publish_leader(playing, beat, bpm);
            }
        }

        self.apply_live_master();
        self.automix_step(frames);
        // Pick before `begin_block` clears the channels' block RMS: the loudest deck is judged by
        // the block the room just heard, not by a meter that is already zero for the new block.
        let osc_source = self.osc_source_index();
        self.mixer.begin_block(frames);
        // Where each deck stood when the block began: the metronome is placed by the beat the deck
        // crossed inside this block, and the crossing is only known from both ends of it.
        let mut before = [0u64; MAX_DECKS];
        for (index, stood) in before.iter_mut().enumerate().take(self.decks.len()) {
            *stood = self.decks[index].position();
            let deck = &mut self.decks[index];
            deck.render(&mut self.scratch[..frames * 2]);
            // The beat the echo and the roll live on: the deck's own tempo and pitch, in output seconds. Without a
            // grid there is still a beat — 120 BPM — and the log says so once per deck.
            let beat =
                Mixer::beat_seconds(deck.local_bpm().unwrap_or(120.0), deck.tempo_ratio() as f32);
            if let Some(seconds) = beat {
                self.mixer.set_deck_beat(index, seconds);
            }
            // The effect sits before the trim and before the fader: what the headphones hear is what it does, and the
            // fader still owns the room (DJP-FX-003, insert).
            self.mixer
                .process_fx(index, &mut self.scratch[..frames * 2], frames);
            self.mixer.mix_channel(index, &self.scratch[..frames * 2]);
        }
        self.publish_osc_timing(osc_source, &before, frames);
        self.click_on_the_beat(&before, frames);
        // The pre-master OSC option reads the summed bus before the master gain, sections and limiter;
        // the push is still only the lock-free ring and happens here, never a socket call.
        if let Some(bridge) = self.osc.as_ref()
            && bridge.enabled()
            && bridge.source_pre_master()
        {
            let bus = self.mixer.master_bus();
            bridge.push_audio(&bus[..frames * 2], frames);
        }
        self.mixer.finish_block();

        master[..frames * 2].copy_from_slice(&self.mixer.master()[..frames * 2]);
        master[frames * 2..].fill(0.0);

        let cue_frames = (cue.len() / 2).min(self.mixer.cue().len() / 2);
        cue[..cue_frames * 2].copy_from_slice(&self.mixer.cue()[..cue_frames * 2]);
        cue[cue_frames * 2..].fill(0.0);

        self.render_preview(master, cue, frames);

        self.clock += frames as u64;
        let external_lead = if midi_mode == MidiClockMode::Slave {
            Some(
                self.midi_clock
                    .as_ref()
                    .and_then(|bridge| bridge.external_reading()),
            )
        } else if link_leads {
            Some(
                self.link
                    .as_ref()
                    .and_then(|bridge| bridge.external_reading()),
            )
        } else {
            None
        };
        self.cells
            .publish_with_lead(&self.decks, &self.mixer, self.clock, external_lead);
    }
}

impl EngineGraph {
    /// Apply one command and publish the cells its change implies.
    ///
    /// Both ordinary submissions and deferred quantized commands go through here, so a quantized
    /// loop switch or beat jump reaches the state document exactly as an immediate one does.
    fn finish_command(&mut self, command: &ScheduledCommand) -> Ack {
        let ack = apply_with_modes(
            &mut self.decks,
            &mut self.mixer,
            command,
            self.clock,
            self.grid_modes,
        );
        // A cue or a loop is a decision the user made about this file, so it outlives the
        // session. The callback only hands the edit over; the writing thread does the disk work.
        self.note_edit(command);
        // The panel's Loop button: the count is what travels, and the window answers it with the function its own
        // button runs — one meaning for one press (owner's request, 25.11).
        if let DjCommand::LoopPress { deck } = &command.command
            && let Some(index) = self
                .decks
                .iter()
                .position(|candidate| candidate.id() == *deck)
        {
            self.cells.decks[index]
                .loop_press_seq
                .fetch_add(1, Ordering::Relaxed);
        }
        // A pad's name and colour are strings, so they cannot ride in a cell: the publisher gets
        // them from the cells' own map, written here on the command path.
        // A delete clears the pad's loop as well, so the published copy has to follow that too.
        if let DjCommand::Cue {
            deck,
            action: CueAction::Delete(slot),
        } = &command.command
            && let Some(index) = self
                .decks
                .iter()
                .position(|candidate| candidate.id() == *deck)
        {
            let region = self.decks[index]
                .pad_loops()
                .get(usize::from(*slot))
                .copied()
                .flatten()
                .map(|region| (region.start.0, region.end.0));
            self.cells.set_pad_loop(index, usize::from(*slot), region);
            // A deleted pad loses its name and colour too, and the snapshot has to say so.
            let label = self.decks[index].cue_labels()[usize::from(*slot)].clone();
            let color = self.decks[index].cue_colors()[usize::from(*slot)].clone();
            self.cells
                .write_cue_meta(index, usize::from(*slot), label, color);
        }
        if let DjCommand::SetPadLoop { deck, slot } = &command.command
            && let Some(index) = self
                .decks
                .iter()
                .position(|candidate| candidate.id() == *deck)
        {
            let region = self.decks[index]
                .pad_loops()
                .get(usize::from(*slot))
                .copied()
                .flatten()
                .map(|region| (region.start.0, region.end.0));
            self.cells.set_pad_loop(index, usize::from(*slot), region);
        }
        // An emptied deck advertises nothing: pads, names and loops all belong to the track that
        // just left, and a strip that keeps painting them is lying about what is loaded.
        if let DjCommand::Eject { deck } = &command.command
            && let Some(index) = self
                .decks
                .iter()
                .position(|candidate| candidate.id() == *deck)
        {
            self.cells.clear_pad_loops(index);
            self.cells.clear_cue_meta(index);
        }
        // The armed set moves with the mode, with a pad, and with the button's own loop, and it is
        // the whole set that the strip paints — not one region.
        if let Some(deck) = match &command.command {
            DjCommand::SetLoopMode { deck, .. }
            | DjCommand::SetPadLoop { deck, .. }
            | DjCommand::SetLoop { deck, .. }
            | DjCommand::LoopBeats { deck, .. }
            | DjCommand::LoopMove { deck, .. }
            | DjCommand::BeatJump { deck, .. }
            | DjCommand::Cue { deck, .. }
            | DjCommand::Load { deck, .. }
            | DjCommand::Eject { deck } => Some(*deck),
            _ => None,
        } && let Some(index) = self
            .decks
            .iter()
            .position(|candidate| candidate.id() == deck)
        {
            let armed = self.decks[index]
                .active_loops()
                .iter()
                .map(|region| (region.start.0, region.end.0))
                .collect();
            self.cells.set_active_loops(index, armed);
            self.cells
                .set_loop_mode(index, self.decks[index].loop_mode());
        }
        if let DjCommand::SetCueMeta {
            deck,
            slot,
            label,
            color,
        } = &command.command
            && let Some(index) = self
                .decks
                .iter()
                .position(|candidate| candidate.id() == *deck)
        {
            self.cells
                .set_cue_meta(index, usize::from(*slot), label.clone(), color.clone());
        }
        ack
    }

    /// Take one incoming command: update the modes, queue a quantized action, or apply it now.
    fn dispatch_command(&mut self, command: ScheduledCommand) -> Ack {
        match &command.command {
            DjCommand::SetGridModes { snap, quantize } => {
                self.grid_modes = GridModes {
                    snap: *snap,
                    quantize: *quantize,
                };
                return Ack::applied(command.id, self.clock);
            }
            DjCommand::Load { deck, .. } | DjCommand::Eject { deck } => {
                self.clear_pending_for(*deck);
            }
            _ => {}
        }
        if let Some((deck_index, target_frame, reverse)) = self.deferred_for(&command.command) {
            let id = command.id;
            if let Some(slot) = self.pending.iter_mut().find(|slot| slot.is_none()) {
                let last_frame = self.decks.get(deck_index).map(Deck::position).unwrap_or(0);
                *slot = Some(PendingCommand {
                    id,
                    command: command.command.clone(),
                    deck_index,
                    target_frame,
                    last_frame,
                    reverse,
                });
                return Ack::accepted(id);
            }
            // Sixteen presses waiting for one beat is already more than a hand can do; an honest
            // immediate application beats dropping the seventeenth press.
        }
        self.finish_command(&command)
    }

    /// Whether this action has to wait for the play head to reach the next beat-grid line.
    ///
    /// The target is the next grid line in the direction the deck plays. A deck standing still has
    /// no future line to reach, so its action is immediate; a deck without a grid cannot quantize.
    fn deferred_for(&self, command: &DjCommand) -> Option<(usize, u64, bool)> {
        let wanted = match command {
            DjCommand::BeatJump { quantize, .. } => self.grid_modes.quantize || *quantize,
            DjCommand::Cue {
                action: CueAction::Jump(_),
                ..
            }
            | DjCommand::SetRangePoint {
                action: PointAction::Jump,
                ..
            }
            | DjCommand::SetLoop { .. }
            | DjCommand::SetLoopMode { .. }
            | DjCommand::LoopBeats { .. }
            | DjCommand::LoopMove { .. } => self.grid_modes.quantize,
            _ => return None,
        };
        if !wanted {
            return None;
        }
        let deck_id = match command {
            DjCommand::Cue { deck, .. }
            | DjCommand::SetRangePoint { deck, .. }
            | DjCommand::SetLoop { deck, .. }
            | DjCommand::SetLoopMode { deck, .. }
            | DjCommand::LoopBeats { deck, .. }
            | DjCommand::LoopMove { deck, .. }
            | DjCommand::BeatJump { deck, .. } => *deck,
            _ => return None,
        };
        let deck_index = self
            .decks
            .iter()
            .position(|candidate| candidate.id() == deck_id)?;
        let deck = self.decks.get(deck_index)?;
        if !deck.is_playing() {
            return None;
        }
        let grid = deck.beat_grid()?;
        let rate = f64::from(deck.source_rate());
        if rate <= 0.0 {
            return None;
        }
        let here = deck.position();
        // Resizing or moving a loop that is already playing is immediate even with Quantize on:
        // the loop stays in force, so waiting for the next beat would read as a lagging control.
        // Creating a loop from a standing play head still quantizes.
        if matches!(
            command,
            DjCommand::LoopBeats { .. } | DjCommand::LoopMove { .. }
        ) && deck.loop_mode()
            && deck
                .active_loops()
                .iter()
                .any(|region| region.contains(SourceFrame(here)))
        {
            return None;
        }
        // A loop whose region already holds the play head (or whose end the head has just passed)
        // must be armed at once: the first wrap then belongs to the deck at region.end, on the
        // original decoder, and does not wait for a later beat or for the prepared copy.
        if let DjCommand::SetLoop {
            region: Some(region),
            ..
        } = command
            && (region.contains(SourceFrame(here)) || here >= region.end.0)
        {
            return None;
        }
        let beat = grid.beat_at(here, rate);
        if !beat.is_finite() {
            return None;
        }
        // Already on a line: the action is already on the beat and happens now.
        let nearest_frame = grid.frame_of_beat(beat.round(), rate);
        if !nearest_frame.is_finite() {
            return None;
        }
        if (here as f64 - nearest_frame).abs() <= 1.0 {
            return None;
        }
        let reverse = deck.reverse();
        let target_beat = if reverse {
            beat.floor()
        } else {
            beat.floor() + 1.0
        };
        let target = grid.frame_of_beat(target_beat, rate);
        if !target.is_finite() || target < 0.0 {
            return None;
        }
        let target_frame = target.round() as u64;
        if reverse {
            if target_frame >= here {
                return None;
            }
        } else if target_frame <= here {
            return None;
        }
        Some((deck_index, target_frame, reverse))
    }

    /// Output frames until the first pending action's grid line, when it falls inside this chunk.
    ///
    /// Pending commands are otherwise checked only at block boundaries, which puts a quantized
    /// beat jump up to a block late. Splitting the chunk at the crossing lets `run_due_pending`
    /// apply it on the target frame.
    fn pending_split(&self, limit: usize) -> Option<usize> {
        let mut earliest: Option<usize> = None;
        for pending in self.pending.iter().flatten() {
            let Some(deck) = self.decks.get(pending.deck_index) else {
                continue;
            };
            if !deck.is_playing() {
                continue;
            }
            let here = deck.position();
            let distance = if pending.reverse {
                here.saturating_sub(pending.target_frame)
            } else {
                pending.target_frame.saturating_sub(here)
            };
            if distance == 0 {
                continue;
            }
            let step = deck.playback_step();
            if step == 0.0 || !step.is_finite() {
                continue;
            }
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss
            )]
            let frames = ((distance as f64) / step).ceil().max(1.0) as usize;
            if frames < limit && earliest.is_none_or(|current| frames < current) {
                earliest = Some(frames);
            }
        }
        earliest
    }

    /// Apply every deferred action whose deck has reached its grid line.
    fn run_due_pending(&mut self) {
        for index in 0..PENDING_LIMIT {
            let Some((deck_index, target_frame, reverse, last_frame)) =
                self.pending[index].as_ref().map(|pending| {
                    (
                        pending.deck_index,
                        pending.target_frame,
                        pending.reverse,
                        pending.last_frame,
                    )
                })
            else {
                continue;
            };
            let due = match self.decks.get(deck_index) {
                Some(deck) => {
                    let here = deck.position();
                    let looping = deck.loop_mode()
                        && (!deck.active_loops().is_empty() || deck.loop_region().is_some());
                    let wrapped = looping
                        && if reverse {
                            here > last_frame
                        } else {
                            here < last_frame
                        };
                    let reached = if reverse {
                        here <= target_frame
                    } else {
                        here >= target_frame
                    };
                    if let Some(pending) = self.pending[index].as_mut() {
                        pending.last_frame = here;
                    }
                    reached || wrapped
                }
                None => false,
            };
            if !due {
                continue;
            }
            let Some(pending) = self.pending[index].take() else {
                continue;
            };
            let command = ScheduledCommand {
                id: pending.id,
                effective_sample: self.clock,
                command: pending.command,
            };
            let _ = self.finish_command(&command);
        }
    }

    /// Drop deferred actions aimed at a deck that is being unloaded or ejected.
    fn clear_pending_for(&mut self, deck: DeckId) {
        let deck_index = self
            .decks
            .iter()
            .position(|candidate| candidate.id() == deck);
        let Some(deck_index) = deck_index else {
            return;
        };
        for slot in &mut self.pending {
            if slot
                .as_ref()
                .is_some_and(|pending| pending.deck_index == deck_index)
            {
                *slot = None;
            }
        }
    }

    /// Give the graph the playlist player's slot: the joint is decided in the callback, from its own clock.
    pub fn with_automix(mut self, slot: std::sync::Arc<automix::Slot>) -> Self {
        self.automix = Some(slot);
        self
    }

    /// Hand the graph the live settings the file watcher updates.
    #[must_use]
    pub fn with_live_settings(mut self, live: Arc<LiveSettings>) -> Self {
        self.live = Some(live);
        self
    }

    /// Take a changed master processing from the atomics at a block boundary. The mixer was prepared for the worst
    /// case, so this only switches settings and indexing and never allocates.
    fn apply_live_master(&mut self) {
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let version = live.master_version();
        if version == self.live_master_version {
            return;
        }
        let (processing, auto_gain) = live.master_processing();
        self.mixer.set_master_processing(processing);
        self.mixer.set_master_auto_gain(auto_gain);
        self.output_mono = live.master_mono();
        self.live_master_version = version;
    }

    /// Put the incoming deck at the outgoing one's tempo and its next beat where that deck's beat is.
    ///
    /// The decision itself lives in `automix::beat_joint`, where it is tested without a sound card; this only
    /// carries it to the deck. The ratio is remembered on the slot, and the fade walks it back to one, so the
    /// track leaves the joint playing at the speed it was made at (owner's request, 03.12).
    fn match_beat(&mut self, slot: &automix::Slot, from: usize, to: usize) {
        let Some(master) = master_reading(&self.decks[from]) else {
            return;
        };
        let Some(grid) = self.decks[to].beat_grid().cloned() else {
            return;
        };
        let follower = DeckClock {
            grid: &grid,
            source_rate: f64::from(self.decks[to].source_rate()),
            frame: 0,
            ratio: 1.0,
        };
        let master_ratio = self.decks[from].tempo_ratio();
        let Some(joint) = automix::beat_joint(
            &master,
            master_ratio,
            &follower,
            slot.beat_match(),
            slot.beat_match_percent(),
        ) else {
            return;
        };
        self.decks[to].set_tempo_ratio(joint.ratio);
        if joint.start_frame > 0 {
            self.decks[to].seek(joint.start_frame);
        }
        slot.set_matched_ratio(joint.ratio);
        // Both decks walk their own slide over the same frames: the outgoing one towards the incoming track's
        // tempo, the incoming one back to its own. The same audible tempo at every frame, so no drift (03.12).
        slot.set_master_slide(master_ratio, joint.master_target_ratio);
        slot.note_joint_matched();
    }

    /// One block of the playlist player: where the faders stand, and when the joint begins.
    ///
    /// The start is decided here, from the sample clock, because it must land on an exact frame — a decision
    /// from the player's own thread would land somewhere within a hundred milliseconds (owner's request,
    /// 03.12: two tracks overlap by a chosen number of seconds, not by about that).
    fn automix_step(&mut self, frames: usize) {
        let Some(slot) = self.automix.clone() else {
            return;
        };
        if !slot.is_on() {
            return;
        }
        let (from, to) = (slot.from(), slot.to());
        if from >= self.decks.len() || to >= self.decks.len() || from == to {
            slot.stop();
            return;
        }
        let ready = matches!(self.decks[to].load_state(), dj_domain::DeckLoad::Ready)
            && !self.decks[to].is_playing();
        slot.mark_next_ready(ready);
        // The virtual finish comes first: a track whose DJ put a Stop point ends there, and the fade is counted
        // back from that point. A track without one ends where the file does, as it always has.
        let remaining = match self.decks[from].range_point(RangePoint::Stop) {
            Some(stop) => stop.saturating_sub(self.decks[from].position()),
            None => self.decks[from].remaining_frames().unwrap_or(u64::MAX),
        };
        slot.publish(from, remaining, self.clock);
        match slot.phase() {
            automix::Phase::Playing => {
                // Until the joint the outgoing channel stands open and the incoming one shut: the mode owns
                // both faders, and a hand left at 30 % must not decide how loud the fade begins.
                if slot.owns(from) {
                    self.mixer.set_fader_software(from, 1.0);
                }
                if slot.owns(to) {
                    self.mixer.set_fader_software(to, 0.0);
                }
                // The track a playthrough begins with is started here too: the loader has it ready a moment
                // after the start, and a start from the player's own thread would land off the frame grid.
                if slot.start_pending()
                    && matches!(self.decks[from].load_state(), dj_domain::DeckLoad::Ready)
                    && self.decks[from].play()
                {
                    slot.clear_start_pending();
                }
                let cut = slot.take_cut();
                let due = remaining <= slot.fade_frames() || cut;
                if due && ready {
                    // The beat first, the sound after: the incoming deck is put at the outgoing one's tempo,
                    // and its first beat is placed where the outgoing deck's beat already is. Both come from
                    // the sync planner, so a joint and a hand's sync agree about what "on the beat" means
                    // (owner's request, 03.12).
                    if slot.beat_match() {
                        self.match_beat(slot.as_ref(), from, to);
                    }
                    if self.decks[to].play() {
                        slot.publish_start(self.clock);
                        slot.set_phase(automix::Phase::Fading);
                    }
                }
            }
            automix::Phase::Fading => {
                let span = slot.fade_frames().max(1) as f32;
                let elapsed = self.clock.saturating_sub(slot.fade_started()) as f32;
                // The curve is read at the end of the block: the mixer walks the fader from where the last
                // block left it to this value, so the equal-power curve is a straight line inside a block.
                let t = ((elapsed + frames as f32) / span).clamp(0.0, 1.0);
                // A matched track walks from the outgoing tempo back to its own across the whole joint: it
                // leaves the fade playing at the speed it was made at, not at somebody else's.
                let matched = slot.matched_ratio();
                if (matched - 1.0).abs() > f64::EPSILON {
                    self.decks[to].set_tempo_ratio(automix::ratio_at(matched, f64::from(t)));
                }
                // And the outgoing deck walks the other end of the same road: it slows or hurries towards the
                // incoming track's own tempo while that track goes back to it, so the two hear one tempo for the
                // whole fade instead of sliding apart under it (owner's report, 03.12).
                let (master_from, master_to) = slot.master_slide();
                if (master_to - master_from).abs() > 1e-9 {
                    self.decks[from].set_tempo_ratio(automix::slide(
                        master_from,
                        master_to,
                        f64::from(t),
                    ));
                }
                let quarter = std::f32::consts::FRAC_PI_2;
                if slot.owns(from) {
                    self.mixer.set_fader_software(from, (t * quarter).cos());
                }
                if slot.owns(to) {
                    self.mixer.set_fader_software(to, (t * quarter).sin());
                }
                if elapsed >= span {
                    if (slot.matched_ratio() - 1.0).abs() > f64::EPSILON {
                        self.decks[to].set_tempo_ratio(1.0);
                    }
                    // The deck that faded out goes back to the speed its own fader asks for: it is silent now, and
                    // a deck left at the joint's tempo would be the wrong record the next time a hand starts it.
                    self.decks[from].set_tempo_ratio(slot.master_slide().0);
                    self.decks[from].pause();
                    self.mixer.set_fader_software(from, 0.0);
                    self.mixer.set_fader_software(to, 1.0);
                    slot.set_phase(automix::Phase::Playing);
                    slot.request_finish();
                }
            }
            automix::Phase::Off => {}
        }
    }

    /// Give the graph the preview state the window reads: the callback moves its playhead and stores it there.
    pub fn with_preview_shared(mut self, preview: Arc<PreviewShared>) -> Self {
        self.preview_shared = Some(preview);
        self
    }

    /// The preview: one source, a volume, and no processing at all.
    ///
    /// It goes to the monitor bus — the headphones — and to the master when the settings name no monitor,
    /// which is the owner's rule (02.12): the DJ must hear the track somewhere, and the room is the fallback,
    /// not the first choice. Nothing of the master processing touches it: the limiter, the maximizer and the
    /// level are for the mix, and a track being auditioned is not part of the mix.
    fn render_preview(&mut self, master: &mut [f32], cue: &mut [f32], frames: usize) {
        let Some(source) = self.preview.as_mut() else {
            return;
        };
        let wanted = frames.min(self.preview_block.len() / 2);
        let mut got = 0;
        while got < wanted {
            match source.read(&mut self.preview_block[got * 2..wanted * 2]) {
                Ok(0) | Err(_) => break,
                Ok(written) => got += written,
            }
        }
        self.preview_block[got * 2..wanted * 2].fill(0.0);
        let gain_db = self
            .preview_shared
            .as_ref()
            .map(|shared| shared.gain_db())
            .unwrap_or(0.0);
        let gain = 10f32.powf(gain_db / 20.0);
        let in_monitor = self
            .preview_shared
            .as_ref()
            .map(|shared| shared.in_monitor())
            .unwrap_or(true);
        let bus: &mut [f32] = if in_monitor { cue } else { master };
        for (out, sample) in bus.iter_mut().zip(&self.preview_block[..wanted * 2]) {
            // A sum of two full-scale signals does not have to clip: the preview is heard over the mix, so it
            // is added and clamped, and nothing else happens to it.
            *out = (*out + sample * gain).clamp(-1.0, 1.0);
        }
        self.preview_position +=
            (got as u64).min(self.preview_duration.saturating_sub(self.preview_position));
        if let Some(shared) = self.preview_shared.as_ref() {
            shared.set_position(self.preview_position);
        }
        // Only the end of the file stops the player. A short read is what a seek looks like from here — the
        // source was just flushed and its first block is smaller — so treating it as the end stopped the
        // preview the moment the DJ moved the playhead, and the bar then refused to be moved again
        // (owner's report, 02.12).
        if self.preview_position >= self.preview_duration {
            self.preview = None;
            if let Some(shared) = self.preview_shared.as_ref() {
                shared.stop();
            }
        }
    }

    /// Move the deck's source into the park, where it is freed after the run rather than inside a
    /// callback. Beyond the preallocated capacity the source is dropped instead, which is the
    /// lesser evil for an engine that ejects dozens of tracks in a session, not thousands.
    fn park_old(&mut self, old: Option<DeckSourceBundle>) {
        if let Some(old) = old
            && self.retired.len() < self.retired.capacity()
        {
            self.retired.push(old);
        }
    }
}

impl Renderer for EngineGraph {
    fn render(&mut self, master: &mut [f32], cue: &mut [f32], frames: usize) {
        self.render_pair(master, cue, frames);
    }
}

/// One batch of files the DJ asked to add to the collection.
pub struct ImportRequest {
    /// Files and folders, as the browser spells them.
    pub paths: Vec<String>,
    /// The collection root to add them to.
    pub root: String,
    /// Run the batch on several workers. Kept for the protocol: the engine runs one file at a time
    /// today, because a duplicate question pauses the batch anyway.
    pub parallel: bool,
}

/// What the client thread keeps of a running import: how to answer it and how to stop it.
pub struct ImportJob {
    /// Answers to the duplicate question the worker is waiting on.
    pub answers: Sender<dj_domain::DuplicateAnswer>,
    /// Set to stop the batch between files.
    pub cancel: Arc<AtomicBool>,
    /// False once the worker has finished, whatever the reason.
    pub running: Arc<AtomicBool>,
}

/// How many files a rescan walks at once: the machine's own count less two.
///
/// The two left alone are the ones the mix needs — the audio callback and the window's own thread. A rescan that takes
/// every core makes the music stutter, which is a worse answer than a rescan that is a little slower (owner's
/// instruction, 02.12: «количество потоков = количество процессоров минус два»).
#[must_use]
pub fn rescan_workers() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .saturating_sub(2)
        .max(1)
}

/// What one file of a rescan is asked to do: name it and identify it, and nothing more.
///
/// Returns whether the file's record was written. The walk itself owns no knowledge of tags, prints or grids — that
/// belongs to the engine's own paths — so the rule "walk the folders, stop when the DJ says so, rebuild the index at the
/// end" can be exercised without a disk full of music.
pub type RescanStep<'a> =
    &'a (dyn Fn(&std::path::Path, Option<&mut dj_library::Index>) -> bool + Sync);

/// Walk the folders the DJ asked to rescan, publishing progress and stopping between files when told.
///
/// The walk is the long half of the rescan, and it has to be interruptible: the DJ's Cancel answers nothing if the loop
/// never looks at the flag (owner's report, 27.11). A stopped walk **does** rebuild the index: the rebuild reads the
/// `.djmeta` records and decodes nothing, so it costs seconds, and without it the tracks the walk already identified
/// were on disk but invisible in the browser — a rescan the DJ stopped looked like a rescan that did nothing (owner's
/// question, 02.12). What a stop saves is the measuring, not the listing.
///
/// `running` is cleared here, not by the caller: the loop that answers a Cancel reads it to know whether there is
/// anything to stop.
pub fn run_rescan(
    roots: &[String],
    cells: &StateCells,
    cancel: &AtomicBool,
    running: &AtomicBool,
    workers: usize,
    step: RescanStep<'_>,
    index: Option<dj_library::Index>,
) {
    let folders: Vec<std::path::PathBuf> = roots.iter().map(std::path::PathBuf::from).collect();
    let files = dj_library::index::audio_files_under(&folders);
    let mut index = index;
    let total = files.len();
    cells.set_import(Some(dj_domain::ImportState {
        total,
        done: 0,
        placed: 0,
        skipped: 0,
        failed: 0,
        running: true,
        current: None,
        question: None,
    }));
    // One file per worker, and no worker waits for another: each takes the next file from a shared counter and gets on
    // with it. The step is the expensive half — a whole file is decoded for its identity — so the walk's speed is set by
    // how many of them run at once (owner's instruction, 02.12: «одна композиция на поток, потоков = процессоры минус
    // два»).
    let workers = workers.max(1).min(total.max(1));
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let placed = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    let publish = |current: &std::path::Path, done: usize, placed: usize, skipped: usize| {
        cells.set_import(Some(dj_domain::ImportState {
            total,
            done: done + 1,
            placed,
            skipped,
            failed: 0,
            running: true,
            current: Some(current.display().to_string()),
            question: None,
        }));
    };
    if workers == 1 {
        // One worker writes the index as it goes: the rows of the files it reached are in the database even when the DJ
        // stops the walk, which is what a stopped rescan has always left behind.
        for file in &files {
            if cancel.load(Ordering::Relaxed) {
                stopped.store(true, Ordering::Relaxed);
                break;
            }
            let at = done.load(Ordering::Relaxed);
            publish(
                file,
                at,
                placed.load(Ordering::Relaxed),
                skipped.load(Ordering::Relaxed),
            );
            if step(file, index.as_mut()) {
                placed.fetch_add(1, Ordering::Relaxed);
            } else {
                skipped.fetch_add(1, Ordering::Relaxed);
            }
            let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
            publish(
                file,
                finished,
                placed.load(Ordering::Relaxed),
                skipped.load(Ordering::Relaxed),
            );
        }
    } else {
        // Several workers, one database writer: the index is rebuilt below from the records the workers wrote. A
        // connection per worker would take turns failing on the same file — the records are the source anyway.
        let step_ref = step;
        let files_ref = &files;
        let next = &next;
        let done_ref = &done;
        let placed_ref = &placed;
        let skipped_ref = &skipped;
        let stopped_ref = &stopped;
        let publish_ref = &publish;
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(move || {
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            stopped_ref.store(true, Ordering::Relaxed);
                            break;
                        }
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(file) = files_ref.get(at) else {
                            break;
                        };
                        let started = done_ref.load(Ordering::Relaxed);
                        publish_ref(
                            file,
                            started,
                            placed_ref.load(Ordering::Relaxed),
                            skipped_ref.load(Ordering::Relaxed),
                        );
                        if step_ref(file, None) {
                            placed_ref.fetch_add(1, Ordering::Relaxed);
                        } else {
                            skipped_ref.fetch_add(1, Ordering::Relaxed);
                        }
                        let finished = done_ref.fetch_add(1, Ordering::Relaxed) + 1;
                        publish_ref(
                            file,
                            finished,
                            placed_ref.load(Ordering::Relaxed),
                            skipped_ref.load(Ordering::Relaxed),
                        );
                    }
                });
            }
        });
    }
    let stopped = stopped.load(Ordering::Relaxed);
    // The records are the source: the index is rebuilt from them, so the genre counts and the list both follow what the
    // files say now. This happens even when the walk was stopped. The rebuild reads records — it decodes no audio, needs
    // no measurement and takes seconds — so stopping the walk stops the expensive half and still leaves the DJ's list
    // holding every track the walk got through. A stopped rescan that wrote records nobody could see was the owner's
    // question of 02.12: «те композиции что уже обработались, добавятся в коллекцию?»
    if let Some(mut index) = index {
        match index.rebuild_from(&folders) {
            Ok(report) => crate::log::info(format!(
                "the rescan rebuilt the index: {} tracks, {} genre links{}",
                report.tracks,
                report.genres,
                if stopped {
                    " (the walk was stopped)"
                } else {
                    ""
                }
            )),
            Err(error) => {
                crate::log::error(format!("the rescan could not rebuild the index: {error}"))
            }
        }
    }
    let state = dj_domain::ImportState {
        total,
        done: done.load(Ordering::Relaxed),
        placed: placed.load(Ordering::Relaxed),
        skipped: skipped.load(Ordering::Relaxed),
        failed: 0,
        running: false,
        current: None,
        question: None,
    };
    if stopped {
        crate::log::info(format!(
            "the rescan was stopped after {} of {} files",
            state.done, total
        ));
    }
    running.store(false, Ordering::Relaxed);
    cells.set_import(Some(state));
}

/// A rescan in flight, as the engine's main loop sees it.
///
/// The walk has the same shape as an import's — files one after another, each writing a record — and the DJ's Cancel has
/// to reach it the way it reaches a batch. It did not: the walk held no flag at all, so the button answered nothing and
/// the collection went on being measured (owner's report, 27.11). `running` says whether a cancel has anything to stop;
/// a flag set after the walk has finished would make the panel say "stopping" for a job that no longer exists.
pub struct ScanJob {
    /// Set to stop the walk between files.
    pub cancel: Arc<AtomicBool>,
    /// False once the walk has finished, whether it walked everything or was stopped.
    pub running: Arc<AtomicBool>,
}

/// Add the DJ's files to the collection, publishing progress and asking about duplicates.
///
/// Runs on its own thread: a batch of files must not block the mix, and a question must not block the
/// audio either. The state goes to the publisher's cells, which is what the browser draws.
/// Put one imported track into the index, with the genres its tag carried.
///
/// The database is a cache over the metadata files: a failed write is reported and the import goes on.
/// Losing a row costs a rescan; failing an import costs the DJ his file.
fn write_index(index: Option<&mut dj_library::Index>, imported: &dj_library::import::Imported) {
    let Some(index) = index else {
        return;
    };
    let (row, genres) = dj_library::import::index_row(imported);
    if let Err(error) = index.upsert_with_genres(&row, &genres) {
        eprintln!("dj-engine: index write failed for {}: {error}", row.path);
    }
}

/// The folder an import writes into, and never a guess.
///
/// An empty root used to be taken as-is: the copies landed in whatever the engine's working directory was, and the
/// index kept their relative paths — so the collection list, which asks about absolute folders, stayed empty while
/// the files existed. A relative root is the same fault wearing a different face: it is made absolute here,
/// against the engine's own directory, and said out loud.
pub fn import_root(spelled: &str) -> std::path::PathBuf {
    let spelled = spelled.trim();
    if spelled.is_empty() {
        let fallback = dj_paths::collection_root().unwrap_or_else(|| std::path::PathBuf::from("."));
        eprintln!(
            "dj-engine: the import named no folder; the copies go to {}",
            fallback.display()
        );
        return fallback;
    }
    let path = std::path::PathBuf::from(spelled);
    if path.is_absolute() {
        return path;
    }
    let absolute = std::env::current_dir()
        .map(|cwd| cwd.join(&path))
        .unwrap_or(path);
    eprintln!(
        "dj-engine: the import folder {} is relative; reading it as {}",
        spelled,
        absolute.display()
    );
    absolute
}

pub fn run_import(
    request: ImportRequest,
    cells: Arc<StateCells>,
    answers: Receiver<dj_domain::DuplicateAnswer>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    after_place: Arc<dyn Fn(&std::path::Path) + Send + Sync>,
    mut index: Option<&mut dj_library::Index>,
) {
    let root = import_root(&request.root);
    let files = collect_audio(&request.paths);
    let mut state = dj_domain::ImportState {
        total: files.len(),
        done: 0,
        placed: 0,
        skipped: 0,
        failed: 0,
        running: true,
        current: None,
        question: None,
    };
    cells.set_import(Some(state.clone()));

    let mut catalog = dj_library::identity::Catalog::scan(&root);
    // What landed, and is waiting for the analysis an import cannot do itself.
    let mut placed: Vec<std::path::PathBuf> = Vec::new();
    for file in files {
        if cancel.load(Ordering::Relaxed) {
            crate::log::info(format!(
                "batch stopped after {} of {} files",
                state.placed + state.skipped,
                state.total
            ));
            break;
        }
        // The copy that landed, so the caller can finish what an import cannot: measuring the tempo
        // and the key of a file that arrived without them.
        let mut landed: Option<std::path::PathBuf> = None;
        state.current = Some(file.display().to_string());
        cells.set_import(Some(state.clone()));

        let mut policy = dj_library::import::Policy::Ask;
        loop {
            let lookup = |identity: &dj_library::identity::Identity| {
                catalog
                    .find(identity)
                    .map(|(path, found, verdict)| (path.to_path_buf(), found.clone(), verdict))
            };
            let outcome =
                dj_library::import::import_checked(&file, &root, now_ms(), lookup, policy);
            match outcome {
                Ok(dj_library::import::Outcome::Placed(imported)) => {
                    state.placed += 1;
                    crate::log::info(format!(
                        "import placed {} for {}",
                        imported.path.display(),
                        file.display()
                    ));
                    catalog.add(imported.path.clone(), imported.identity.clone());
                    write_index(index.as_deref_mut(), &imported);
                    landed = Some(imported.path.clone());
                    break;
                }
                Ok(dj_library::import::Outcome::Version { imported, .. }) => {
                    state.placed += 1;
                    catalog.add(imported.path.clone(), imported.identity.clone());
                    write_index(index.as_deref_mut(), &imported);
                    landed = Some(imported.path.clone());
                    break;
                }
                Ok(dj_library::import::Outcome::Replaced { imported, .. }) => {
                    state.placed += 1;
                    catalog.add(imported.path.clone(), imported.identity.clone());
                    landed = Some(imported.path.clone());
                    break;
                }
                Ok(dj_library::import::Outcome::Rejected { .. }) => {
                    state.skipped += 1;
                    crate::log::info(format!(
                        "import skipped {}: refused by the collection",
                        file.display()
                    ));
                    break;
                }
                Ok(dj_library::import::Outcome::Duplicate {
                    existing,
                    candidate,
                    verdict,
                    ..
                }) => {
                    if policy != dj_library::import::Policy::Ask {
                        state.skipped += 1;
                        break;
                    }
                    let existing_identity = catalog
                        .find(&candidate)
                        .map(|(_, found, _)| found.clone())
                        .unwrap_or_default();
                    state.question = Some(dj_domain::DuplicateQuestion {
                        incoming: track_facts(&file, &candidate),
                        existing: track_facts(&existing, &existing_identity),
                        agreement: agreement_of(&verdict),
                    });
                    cells.set_import(Some(state.clone()));
                    let answer = wait_for_answer(&answers, &cancel);
                    state.question = None;
                    cells.set_import(Some(state.clone()));
                    match answer {
                        Some(dj_domain::DuplicateAnswer::Skip) | None => {
                            state.skipped += 1;
                            break;
                        }
                        Some(dj_domain::DuplicateAnswer::Replace) => {
                            policy = dj_library::import::Policy::Replace;
                        }
                        Some(dj_domain::DuplicateAnswer::Add) => {
                            policy = dj_library::import::Policy::KeepBothUnmarked;
                        }
                        Some(dj_domain::DuplicateAnswer::AddMarked) => {
                            policy = dj_library::import::Policy::KeepBoth;
                        }
                    }
                }
                Err(_) => {
                    state.failed += 1;
                    break;
                }
            }
        }
        if let Some(path) = landed {
            placed.push(path);
        }
        state.done += 1;
        state.current = None;
        cells.set_import(Some(state.clone()));
    }

    // The analysis is the expensive half of an import — a tempo measurement and a key measurement,
    // two full decodes per file — and it is the only part that may run at once: the duplicate decision
    // above must stay one at a time, or two copies of one recording would both pass the check.
    if !placed.is_empty() {
        let workers = if request.parallel {
            dj_library::queue::threads_for(0).min(placed.len())
        } else {
            1
        }
        .max(1);
        if workers > 1 {
            state.current = Some(format!(
                "analysing {} files on {} threads",
                placed.len(),
                workers
            ));
            cells.set_import(Some(state.clone()));
        }
        if workers == 1 {
            for path in &placed {
                after_place(path);
            }
        } else {
            let queue = std::sync::Mutex::new(placed.into_iter());
            let hook = Arc::clone(&after_place);
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    let queue = &queue;
                    let hook = Arc::clone(&hook);
                    scope.spawn(move || {
                        loop {
                            let next = queue
                                .lock()
                                .unwrap_or_else(|error| error.into_inner())
                                .next();
                            let Some(path) = next else {
                                break;
                            };
                            hook(&path);
                        }
                    });
                }
            });
        }
    }

    state.running = false;
    state.current = None;
    // `placed` has already been handed to the analysis queue by here: the count is taken from the state,
    // which is the same number the window shows.
    crate::log::info(format!(
        "import finished in {}: {} placed, {} skipped, {} failed",
        root.display(),
        state.placed,
        state.skipped,
        state.failed
    ));
    cells.set_import(Some(state));
    running.store(false, Ordering::Relaxed);
}

/// Where an analysis writes: the store, the volume the mirror is filed under, and the collection root.
///
/// One value instead of three arguments: the worker needs all three together, and a signature of eight
/// is a signature nobody reads.
#[derive(Clone)]
pub struct AnalysisTarget {
    /// The metadata store the measurement is written through.
    pub store: dj_library::Store,
    /// The volume label the mirror is filed under.
    pub volume: String,
    /// The collection root the file belongs to.
    pub root: std::path::PathBuf,
}

/// Measure files that are not on a deck: tempo, key and loudness, written beside them (DJP-MEDIA-004).
///
/// A measurement is full decodes per file, so the batch runs on a worker and publishes its progress
/// the way an import does: a collection row that changes with no explanation is a row the DJ does not
/// trust. The files are independent — nothing is compared and nothing is asked — so `parallel` spreads
/// them over threads.
pub fn run_analysis(
    paths: Vec<String>,
    cells: Arc<StateCells>,
    target: AnalysisTarget,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    parallel: bool,
) {
    // The lock is the DJ's decision about the file, not about the button that sent the batch: a whole-collection
    // selection carries locked tracks with it, and a batch that measured them anyway would rewrite the very
    // numbers the lock exists to keep. The panel leaves them out of the selection; this is the second guard, where
    // the file is actually opened.
    let (locked, open): (Vec<String>, Vec<String>) = paths.into_iter().partition(|path| {
        crate::meta::analysis_locked(
            &target.store,
            &target.volume,
            &target.root,
            std::path::Path::new(path),
        )
    });
    if !locked.is_empty() {
        eprintln!(
            "dj-engine: the lock kept {} of {} files from being measured",
            locked.len(),
            locked.len() + open.len()
        );
    }
    let paths = open;
    let total = paths.len();
    // A batch is measured one file at a time and a long lossless file takes as long as it takes. Without these two
    // numbers a batch that is still working is indistinguishable from one that hung (owner's report, Windows,
    // 2026-11-20).
    crate::log::info(format!(
        "analysis batch: {} file(s), {}{}",
        total,
        if parallel {
            "parallel, "
        } else {
            "one at a time, "
        },
        paths.first().cloned().unwrap_or_default()
    ));
    let state = Arc::new(std::sync::Mutex::new(dj_domain::AnalyzeState {
        total,
        done: 0,
        grids: 0,
        keys: 0,
        measured: 0,
        tier: "base".to_string(),
        phase: "measure".to_string(),
        deep: 0,
        stems: 0,
        mood: 0,
        running: true,
        current: None,
    }));
    let publish = {
        let state = Arc::clone(&state);
        let cells = Arc::clone(&cells);
        move || {
            let snapshot = state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            cells.set_analysis(Some(snapshot));
        }
    };
    publish();

    // What the batch measured, by path: the record is written where the file lives, but the list is drawn from the
    // index, and an index that never hears about the measurement keeps the empty `BPM` and `Key` columns it had
    // (owner's report, Windows, 2026-11-20).
    let measured_paths: Arc<std::sync::Mutex<Vec<String>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    // The copy is for the one-queue path below: the two-queue path needs the list itself.
    let queue = std::sync::Mutex::new(paths.clone().into_iter());
    // Two queues are worth their complexity only where they buy something: the DJ ticked "parallel" and there is
    // more than one file. One file, or "one at a time", keeps the old path — grid then key in one worker, in order
    // (owner's instruction, 11.12).
    if parallel && total > 1 {
        let cores = dj_library::queue::threads_for(0).max(1);
        // The grid pass is held by the model: one session, and `Session::run(&mut self)` means no two threads can
        // ask it at once. More than a handful of workers there only queues them, so the rest of the cores go to the
        // key pass, which touches no model and scales with the machine.
        let grid_workers = (cores / 4).clamp(1, 4).min(total);
        let key_workers = (cores - grid_workers).max(1).min(total);
        crate::log::info(format!(
            "analysis passes: {grid_workers} grid worker(s) and {key_workers} key worker(s)"
        ));
        let files = Arc::new(paths);
        // Which pass has finished which file: 1 — the grid, 2 — the key, 3 — both, and `done` counts only 3.
        let passes: Arc<std::sync::Mutex<Vec<u8>>> =
            Arc::new(std::sync::Mutex::new(vec![0u8; total]));
        let grid_cursor = std::sync::Mutex::new(0usize);
        let key_cursor = std::sync::Mutex::new(0usize);
        std::thread::scope(|scope| {
            for _ in 0..grid_workers {
                let files = Arc::clone(&files);
                let passes = Arc::clone(&passes);
                let state = &state;
                let publish = &publish;
                let cancel = Arc::clone(&cancel);
                let target = target.clone();
                let measured_paths = Arc::clone(&measured_paths);
                let cursor = &grid_cursor;
                scope.spawn(move || {
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let Some(index) = take(cursor, files.len()) else {
                            break;
                        };
                        let path = files[index].clone();
                        {
                            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
                            guard.current = Some(path.clone());
                        }
                        publish();
                        let started = std::time::Instant::now();
                        let file = std::path::PathBuf::from(&path);
                        let measured = guarded(|| {
                            let grid = crate::meta::measure_grid(
                                &target.store,
                                &target.volume,
                                &target.root,
                                &file,
                                true,
                            );
                            let gain = crate::meta::measure_auto_gain(
                                &target.store,
                                &target.volume,
                                &target.root,
                                &file,
                                true,
                            );
                            grid || gain
                        });
                        crate::log::info(format!(
                            "grid of {} took {} ms",
                            file.display(),
                            started.elapsed().as_millis()
                        ));
                        if measured && let Ok(mut list) = measured_paths.lock() {
                            list.push(path);
                        }
                        finish(&passes, state, publish, index, 1, measured);
                    }
                });
            }
            for _ in 0..key_workers {
                let files = Arc::clone(&files);
                let passes = Arc::clone(&passes);
                let state = &state;
                let publish = &publish;
                let cancel = Arc::clone(&cancel);
                let target = target.clone();
                let measured_paths = Arc::clone(&measured_paths);
                let cursor = &key_cursor;
                scope.spawn(move || {
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let Some(index) = take(cursor, files.len()) else {
                            break;
                        };
                        let path = files[index].clone();
                        let started = std::time::Instant::now();
                        let file = std::path::PathBuf::from(&path);
                        let measured = guarded(|| {
                            crate::meta::measure_key(
                                &target.store,
                                &target.volume,
                                &target.root,
                                &file,
                                true,
                            )
                        });
                        crate::log::info(format!(
                            "key of {} took {} ms",
                            file.display(),
                            started.elapsed().as_millis()
                        ));
                        if measured && let Ok(mut list) = measured_paths.lock() {
                            list.push(path);
                        }
                        finish(&passes, state, publish, index, 2, measured);
                    }
                });
            }
        });
    } else {
        let workers = if parallel {
            dj_library::queue::threads_for(0).min(total)
        } else {
            1
        }
        .max(1);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let queue = &queue;
                let state = &state;
                let publish = &publish;
                let cancel = Arc::clone(&cancel);
                let target = target.clone();
                let measured_paths = Arc::clone(&measured_paths);
                scope.spawn(move || {
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let next = queue
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .next();
                        let Some(path) = next else {
                            break;
                        };
                        {
                            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
                            guard.current = Some(path.clone());
                        }
                        publish();
                        let file = std::path::PathBuf::from(&path);
                        let started = std::time::Instant::now();
                        let measured = guarded(|| {
                            crate::meta::analyze_file(
                                &target.store,
                                &target.volume,
                                &target.root,
                                &file,
                                true,
                            )
                        });
                        crate::log::info(format!(
                            "analysis of {} took {} ms",
                            file.display(),
                            started.elapsed().as_millis()
                        ));
                        if measured && let Ok(mut list) = measured_paths.lock() {
                            list.push(path.clone());
                        }
                        {
                            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
                            guard.done += 1;
                            guard.grids += 1;
                            guard.keys += 1;
                            if measured {
                                guard.measured += 1;
                            }
                        }
                        publish();
                    }
                });
            }
        });
    }

    // The batch is over: what it measured goes into the index, which is what the list asks about. One thread, after
    // the workers have stopped, because the index takes one writer at a time.
    // A file can be named twice here — the grid wrote a tempo and the key wrote a key — and the index wants it once.
    let mut measured = measured_paths
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    measured.sort();
    measured.dedup();
    if !measured.is_empty()
        && let Ok(mut index) = dj_library::Index::open_default()
    {
        for path in &measured {
            let file = std::path::Path::new(path);
            let Ok(loaded) = target.store.load(&target.volume, &target.root, file) else {
                continue;
            };
            let row = crate::meta::row_of(&loaded.meta, file);
            let genres = dj_library::genres::split(&row.genre);
            if let Err(error) = index.upsert_with_genres(&row, &genres) {
                eprintln!("dj-engine: index write after the analysis failed for {path}: {error}");
            }
        }
        crate::log::info(format!(
            "the analysis wrote {} of {} measured file(s) into the index",
            measured.len(),
            total
        ));
    }

    let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
    guard.running = false;
    guard.current = None;
    let finished = guard.clone();
    drop(guard);
    cells.set_analysis(Some(finished));
    running.store(false, Ordering::Relaxed);
}

/// The Detailed Analyzer's cheap pass: Base (when it is missing) and one decode for deep-1.
///
/// It runs one file at a time on purpose: this is an on-demand pass, and the stems/mood layers that
/// follow will be heavier still. The lock keeps a frozen file out of the batch, exactly as it does
/// for the Base pass.
pub fn run_detailed(
    paths: Vec<String>,
    cells: Arc<StateCells>,
    target: AnalysisTarget,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
) {
    let (locked, open): (Vec<String>, Vec<String>) = paths.into_iter().partition(|path| {
        crate::meta::analysis_locked(
            &target.store,
            &target.volume,
            &target.root,
            std::path::Path::new(path),
        )
    });
    if !locked.is_empty() {
        eprintln!(
            "dj-engine: the lock kept {} of {} files from the detailed pass",
            locked.len(),
            locked.len() + open.len()
        );
    }
    let total = open.len();
    crate::log::info(format!("detailed batch: {total} file(s)"));
    let state = Arc::new(std::sync::Mutex::new(dj_domain::AnalyzeState {
        total,
        done: 0,
        grids: 0,
        keys: 0,
        measured: 0,
        tier: "detailed".to_string(),
        phase: "base".to_string(),
        deep: 0,
        stems: 0,
        mood: 0,
        running: true,
        current: None,
    }));
    let publish = {
        let state = Arc::clone(&state);
        let cells = Arc::clone(&cells);
        move || {
            let snapshot = state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            cells.set_analysis(Some(snapshot));
        }
    };
    publish();

    for path in open {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let file = std::path::PathBuf::from(&path);
        {
            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
            guard.current = Some(path.clone());
            guard.phase = "base".to_string();
        }
        publish();
        // Decode once: Base (when missing) and deep-1 read the same mono signal.
        let decoded = dj_analysis::tempo::decode_mono(&file);
        if let Ok((mono, rate)) = &decoded {
            let _ = crate::meta::analyze_decoded_file(
                &target.store,
                &target.volume,
                &target.root,
                &file,
                mono,
                *rate,
                false,
            );
        }
        let meta = target
            .store
            .load(&target.volume, &target.root, &file)
            .ok()
            .map(|loaded| loaded.meta);
        let (key, confidence, grid) = meta
            .as_ref()
            .map(detailed_context)
            .unwrap_or((None, 0.0, None));
        {
            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
            guard.phase = "deep-1".to_string();
        }
        publish();
        let started = std::time::Instant::now();
        let measured = guarded(|| match decoded {
            Ok((mono, rate)) => {
                match dj_analysis::detailed::analyse_with_grid(&mono, rate, key, confidence, grid) {
                    Some(features) => {
                        let mut record = crate::meta::detailed_of(&features);
                        let model_grid = grid.map(|grid| dj_stemmodel::BeatGrid {
                            first_beat_seconds: grid.first_beat_seconds,
                            bpm: grid.bpm,
                            beats_per_bar: grid.beats_per_bar,
                        });
                        if let Some(stems) =
                            crate::stemmodel::analyse_with_grid(&mono, rate, model_grid)
                        {
                            record.vocal_score = Some(stems.vocal_score);
                            record.vocal_activity = Some(stems.vocal_activity);
                            record.stem_balance = Some(stems.stem_balance);
                            record.drum_onset_density = Some(stems.drum_onset_density);
                            record.harmonic_ratio = Some(stems.harmonic_ratio);
                            record.clean_intro = Some(stems.clean_intro);
                            record.clean_outro = Some(stems.clean_outro);
                            record.model = Some("deep-1+htdemucs_6s".to_string());
                        }
                        if let Some(split) = crate::duality::analyse(
                            &mono,
                            rate,
                            grid.map(|grid| dj_duality::BarGrid {
                                first_beat_seconds: grid.first_beat_seconds,
                                bpm: grid.bpm,
                                beats_per_bar: grid.beats_per_bar,
                            }),
                        ) {
                            record.lead_score = Some(split.lead_score);
                            record.backing_score = Some(split.backing_score);
                            record.lead_activity = Some(split.lead_activity);
                            record.backing_activity = Some(split.backing_activity);
                            record.model = Some("deep-1+htdemucs_6s+duality".to_string());
                        }
                        if let Some(mood) = crate::clap2model::analyse(&mono, rate) {
                            record.mood_clap2_label = Some(mood.label.to_string());
                            record.mood_clap2_scores = Some(mood.scores);
                            record.mood_clap2_margin = Some(mood.margin);
                            let (valence, arousal) = crate::clap2model::axes(mood.scores);
                            record.valence = Some(valence);
                            record.arousal = arousal;
                            record.mood_agreement =
                                Some(record.mood_proxy_label.as_deref() == Some(mood.label));
                            record.mood_model = Some("clap2-large-audioxl-s1B".to_string());
                        }
                        crate::meta::write_detailed(
                            &target.store,
                            &target.volume,
                            &target.root,
                            &file,
                            &record,
                        )
                        .unwrap_or(false)
                    }
                    None => false,
                }
            }
            Err(error) => {
                crate::log::error(format!("{}: {error}", file.display()));
                false
            }
        });
        crate::log::info(format!(
            "detailed of {} took {} ms",
            file.display(),
            started.elapsed().as_millis()
        ));
        {
            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
            guard.done += 1;
            guard.deep += 1;
            if measured {
                guard.measured += 1;
            }
        }
        publish();
    }

    let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
    guard.running = false;
    guard.current = None;
    guard.phase = "done".to_string();
    let finished = guard.clone();
    drop(guard);
    cells.set_analysis(Some(finished));
    running.store(false, Ordering::Relaxed);
}

/// Separate and persist the model stems without running any other analysis or touching metadata.
pub fn run_stem_creation(
    paths: Vec<String>,
    cells: Arc<StateCells>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
) {
    let total = paths.len();
    crate::log::info(format!("stem creation batch: {total} file(s)"));
    let state = Arc::new(std::sync::Mutex::new(dj_domain::AnalyzeState {
        total,
        done: 0,
        grids: 0,
        keys: 0,
        measured: 0,
        tier: "stems".to_string(),
        phase: "stems".to_string(),
        deep: 0,
        stems: 0,
        mood: 0,
        running: true,
        current: None,
    }));
    let publish = {
        let state = Arc::clone(&state);
        let cells = Arc::clone(&cells);
        move || {
            let snapshot = state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            cells.set_analysis(Some(snapshot));
        }
    };
    running.store(true, Ordering::Relaxed);
    publish();

    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let file = std::path::PathBuf::from(&path);
        {
            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
            guard.current = Some(path.clone());
            guard.phase = "stems".to_string();
        }
        publish();
        let started = std::time::Instant::now();
        let created = guarded(|| match dj_analysis::tempo::decode_stereo(&file) {
            Ok((stereo, rate)) => {
                let mono: Vec<f32> = stereo
                    .chunks_exact(2)
                    .map(|frame| (frame[0] + frame[1]) * 0.5)
                    .collect();
                match crate::stemmodel::analyse_with_grid_and_stems(&mono, &stereo, rate, None) {
                    Some((summary, audio)) => {
                        match crate::stems::write_flac_stems(&file, &audio, &summary.stem_balance) {
                            Ok(directory) => {
                                crate::log::info(format!(
                                    "created stem set: {}",
                                    directory.display()
                                ));
                                true
                            }
                            Err(error) => {
                                crate::log::error(format!(
                                    "{}: stem creation failed: {error}",
                                    file.display()
                                ));
                                false
                            }
                        }
                    }
                    None => {
                        crate::log::error(format!(
                            "{}: stem model unavailable; no stem files were created",
                            file.display()
                        ));
                        false
                    }
                }
            }
            Err(error) => {
                crate::log::error(format!("{}: {error}", file.display()));
                false
            }
        });
        crate::log::info(format!(
            "stem creation of {} took {} ms",
            file.display(),
            started.elapsed().as_millis()
        ));
        {
            let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
            guard.done += 1;
            if created {
                guard.stems += 1;
            }
        }
        publish();
    }

    let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
    guard.running = false;
    guard.current = None;
    guard.phase = "done".to_string();
    let finished = guard.clone();
    drop(guard);
    cells.set_analysis(Some(finished));
    running.store(false, Ordering::Relaxed);
}

/// Key, tempo confidence and grid derived from the stored Base record for the Detailed pass.
pub fn detailed_context(
    meta: &dj_library::TrackMeta,
) -> (
    Option<dj_analysis::Key>,
    f32,
    Option<dj_analysis::detailed::BeatGrid>,
) {
    let key = meta.key.as_deref().and_then(open_key);
    let confidence = meta.tempo_confidence.unwrap_or(0.0);
    let grid = meta.beatgrid.as_ref().and_then(|grid| {
        let rate = meta.fingerprint.sample_rate?;
        (grid.bpm.is_finite() && grid.bpm > 0.0 && rate > 0).then_some(
            dj_analysis::detailed::BeatGrid {
                first_beat_seconds: grid.first_beat_frame as f64 / f64::from(rate),
                bpm: grid.bpm,
                beats_per_bar: grid.beats_per_bar,
            },
        )
    });
    (key, confidence, grid)
}

/// The mode of the key Base stored (`9m`/`1d`). The tonic is irrelevant to the valence proxy.
fn open_key(text: &str) -> Option<dj_analysis::Key> {
    let mode = match text.as_bytes().last()? {
        b'm' => dj_analysis::Mode::Minor,
        b'd' => dj_analysis::Mode::Major,
        _ => return None,
    };
    Some(dj_analysis::Key {
        tonic: 0,
        mode,
        score: 0.0,
        margin: 0.0,
        tuning_hz: 440.0,
    })
}

/// The next file of a pass, or nothing when the list is through.
fn take(cursor: &std::sync::Mutex<usize>, total: usize) -> Option<usize> {
    let mut guard = cursor.lock().unwrap_or_else(|error| error.into_inner());
    if *guard >= total {
        return None;
    }
    let index = *guard;
    *guard += 1;
    Some(index)
}

/// One file that panics must not take the batch with it: the batch would keep `running` true for ever, the window
/// would stand still, and the next press would queue behind a dead worker (owner's report, Windows, 2026-11-20).
fn guarded(work: impl FnOnce() -> bool) -> bool {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(measured) => measured,
        Err(_) => {
            crate::log::error("a file panicked; the batch goes on");
            false
        }
    }
}

/// Mark one pass of one file as finished and say so: a file is `done` only when both passes have landed, and it is
/// `measured` once — however many of its passes wrote something.
fn finish(
    passes: &std::sync::Mutex<Vec<u8>>,
    state: &std::sync::Mutex<dj_domain::AnalyzeState>,
    publish: &impl Fn(),
    index: usize,
    pass: u8,
    measured: bool,
) {
    // 1 — the grid is through, 2 — the key is through, 4 — one of them wrote something.
    let (both, wrote) = {
        let mut flags = passes.lock().unwrap_or_else(|error| error.into_inner());
        flags[index] |= pass | if measured { 4 } else { 0 };
        (flags[index] & 3 == 3, flags[index] & 4 != 0)
    };
    {
        let mut guard = state.lock().unwrap_or_else(|error| error.into_inner());
        match pass {
            1 => guard.grids += 1,
            _ => guard.keys += 1,
        }
        if both {
            guard.done += 1;
            if wrote {
                guard.measured += 1;
            }
        }
    }
    publish();
}

/// The DJ's answer, or nothing while the batch is stopped: a stop is not a decision about the file.
fn wait_for_answer(
    answers: &Receiver<dj_domain::DuplicateAnswer>,
    cancel: &Arc<AtomicBool>,
) -> Option<dj_domain::DuplicateAnswer> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        match answers.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(answer) => return Some(answer),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
        }
    }
}

/// Every audio file the DJ pointed at, folders walked: what a batch actually tries.
pub fn collect_audio(paths: &[String]) -> Vec<std::path::PathBuf> {
    fn walk(directory: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                // The metadata folder holds records and `_duplicates` holds files the collection
                // refused: neither is music to add.
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                if name == ".djmeta" || name == "_duplicates" {
                    continue;
                }
                walk(&path, out);
                continue;
            }
            if is_audio(&path) {
                out.push(path);
            }
        }
    }

    let mut files = Vec::new();
    for path in paths {
        let path = std::path::PathBuf::from(path);
        if path.is_dir() {
            walk(&path, &mut files);
        } else if path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// True for the containers the decoder opens.
pub fn is_audio(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase())
            .as_deref(),
        Some("wav" | "flac" | "mp3" | "ogg" | "m4a" | "aiff" | "aif")
    )
}

/// What the duplicate dialog shows about one file.
pub fn track_facts(
    path: &std::path::Path,
    identity: &dj_library::identity::Identity,
) -> dj_domain::TrackFacts {
    dj_domain::TrackFacts {
        path: path.display().to_string(),
        name: path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default(),
        format: path
            .extension()
            .map(|extension| extension.to_string_lossy().to_uppercase())
            .unwrap_or_default(),
        sample_rate: identity.sample_rate,
        bits: identity.bits.unwrap_or(0),
        bitrate_kbps: identity
            .bitrate()
            .map(|bits| bits as f64 / 1000.0)
            .unwrap_or(0.0),
        duration_ms: identity.duration_ms,
        size_bytes: identity.bytes,
        lossless: identity.lossless,
    }
}

/// How much two fingerprints agree, from the verdict that already compared them.
fn agreement_of(verdict: &dj_library::identity::Verdict) -> f32 {
    match verdict {
        dj_library::identity::Verdict::Duplicate { agreement, .. }
        | dj_library::identity::Verdict::Version { agreement, .. } => *agreement as f32,
        dj_library::identity::Verdict::Different => 0.0,
    }
}

/// Wall clock in milliseconds, for the metadata a new copy carries.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod browser_toggle_tests {
    use super::*;
    use dj_domain::{DjCommand, ScheduledCommand};

    fn scheduled(command: DjCommand) -> ScheduledCommand {
        ScheduledCommand {
            id: 1,
            effective_sample: 0,
            command,
        }
    }

    #[test]
    fn a_toggle_is_routed_as_a_toggle() {
        let routed = route(&scheduled(DjCommand::BrowserToggle));
        assert!(matches!(routed, Routed::Browser(BrowserChange::Toggle)));
    }

    #[test]
    fn an_open_request_still_says_which_way() {
        let routed = route(&scheduled(DjCommand::BrowserShow { open: false }));
        match routed {
            Routed::Browser(BrowserChange::Open(open)) => assert!(!open),
            _ => panic!("an open request was not routed as one"),
        }
    }

    #[test]
    fn the_cells_remember_which_way_the_browser_is() {
        let cells = StateCells::new();
        let was = cells.browser_open();
        cells.set_browser_open(!was);
        assert_eq!(cells.browser_open(), !was);
        cells.set_browser_open(was);
        assert_eq!(cells.browser_open(), was);
    }
}

/// The scheduler's one wake: resolve each running script's next event against the deck it anchors on,
/// fire it through the ordinary engine command route, and report when to wake again.
///
/// This is the whole scheduler, minus the thread: the engine's main loop calls it on a timer, and tests
/// call it directly against a registry with a known deck. The engine never fires an event from the audio
/// thread — a script's actions go out as ordinary submissions, clamped to the next block, exactly like a
/// pad's press.
///
/// The wake is idempotent: a script with nothing due leaves the registry untouched and just says when to
/// look again.
pub fn scheduler_wake(
    registry: &std::sync::Arc<std::sync::Mutex<ScriptRegistry>>,
    cells: &std::sync::Arc<StateCells>,
    grids: &std::sync::Arc<std::sync::Mutex<Vec<Option<dj_domain::BeatGrid>>>>,
    rates: &std::sync::Arc<std::sync::Mutex<Vec<u32>>>,
    commands: &std::sync::mpsc::Sender<dj_domain::ScheduledCommand>,
    output_rate: u32,
) -> WakeReport {
    use std::time::Instant;

    let mut wake_at: Option<Instant> = None;
    let mut states_changed = false;
    let running: Vec<usize> = {
        let registry = registry.lock().unwrap_or_else(|error| error.into_inner());
        registry.running()
    };
    for index in running {
        // Clone what the resolution needs out of the entry without holding the lock across the
        // dispatch — the dispatch sends on the submission channel, which is a blocking operation.
        let (script_id, deck_id, next, rebase_to_anchor) = {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            let Some(entry) = registry.get_mut(index) else {
                continue;
            };
            let Some((_at, event)) = entry.next_event() else {
                continue;
            };
            (
                entry.script.id.clone(),
                entry.anchor(),
                Some(event.at.clone()),
                matches!(
                    entry.script.kind,
                    Some(dj_domain::ScriptKind::Global | dj_domain::ScriptKind::Linked)
                ),
            )
        };
        let Some(trigger) = next else {
            continue;
        };
        let Some(deck_id) = deck_id else {
            continue;
        };
        let index_deck = deck_id.index();
        let Some(view) = cells.deck_view(index_deck) else {
            // The anchor deck is gone: the script cannot fire honestly, and it does not get the
            // benefit of the doubt.
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(entry) = registry.get_mut(index)
                && entry.script.id == script_id
            {
                entry.fail(format!(
                    "grid_or_marker_lost: deck {deck_id:?} is not in the engine"
                ));
                states_changed = true;
            }
            continue;
        };
        if !view.attached {
            // The anchor deck lost its source (ejected): the script cannot fire honestly.
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(entry) = registry.get_mut(index)
                && entry.script.id == script_id
            {
                entry.fail(format!(
                    "grid_or_marker_lost: deck {deck_id:?} is not attached"
                ));
                states_changed = true;
            }
            continue;
        }
        let grid = grids
            .lock()
            .ok()
            .and_then(|grids| grids.get(index_deck).cloned().flatten());
        let source_rate = rates
            .lock()
            .ok()
            .and_then(|rates| rates.get(index_deck).copied())
            .unwrap_or(0);
        let clock = cells.clock();
        let forward = view.playing && view.attached && !view.reverse;
        let step = if forward && view.tempo_ratio > 0.0 && source_rate > 0 {
            view.tempo_ratio * f64::from(source_rate) / f64::from(output_rate)
        } else {
            0.0
        };
        let ctx = dj_automation::TriggerContext {
            frame: view.frame,
            source_rate,
            output_rate,
            clock,
            playing: forward,
            grid,
            hotcues: view.hotcues,
            loop_region: view.loop_region,
            range_start: view.range_start,
            range_stop: view.range_stop,
            step,
        };
        // Decide what the next event means right now.
        match dj_automation::resolve(&trigger, &ctx) {
            Ok(target) => {
                if dj_automation::due(&target, clock) {
                    // Fire it: the same resolve-and-submit path a pad's press takes.
                    let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
                    let Some(entry) = registry.get_mut(index) else {
                        continue;
                    };
                    if entry.script.id != script_id {
                        continue;
                    }
                    if let Some(fired) = entry.fire_due(&ctx) {
                        let mut state = cells.action_state();
                        state.browser_cursor = String::new();
                        state.browser_open = false;
                        for action in fired.actions {
                            let action = if rebase_to_anchor {
                                dj_automation::rebase_action(&action, deck_id)
                            } else {
                                action
                            };
                            let Some(parsed) = dj_controller_core::Action::parse(&action) else {
                                continue;
                            };
                            let resolved = dj_controller_core::resolve(parsed, &state);
                            for command in resolved {
                                let _ = commands.send(scheduled_now(0, command));
                            }
                        }
                        for command in fired.commands {
                            let command = if rebase_to_anchor {
                                dj_automation::rebase_command(command, deck_id)
                            } else {
                                command
                            };
                            let _ = commands.send(scheduled_now(0, command));
                        }
                        states_changed = true;
                    }
                } else {
                    // Wait for the deadline: the nearest target among the running scripts.
                    let deadline = Instant::now()
                        + std::time::Duration::from_nanos(
                            (target.effective_sample - clock).saturating_mul(1_000_000_000)
                                / u64::from(output_rate),
                        );
                    wake_at =
                        Some(wake_at.map_or(deadline, |current: Instant| current.min(deadline)));
                }
            }
            Err(dj_automation::Skipped::NotPlaying) => {
                // The deck is not moving — a pause, a hold on the platter, a reverse: the events wait
                // for the next Play, and the script waits with them. Not an accident.
                let wake = Instant::now() + std::time::Duration::from_millis(2);
                wake_at = Some(wake_at.map_or(wake, |current: Instant| current.min(wake)));
            }
            Err(_) => {
                // The target is unreachable on this deck (no grid, no cue, no loop, no range):
                // record the skip, keep the script alive.
                let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
                if let Some(entry) = registry.get_mut(index)
                    && entry.script.id == script_id
                {
                    entry.skip_next();
                    states_changed = true;
                }
            }
        }
    }
    if states_changed {
        let registry = registry.lock().unwrap_or_else(|error| error.into_inner());
        cells.set_scripts(registry.states());
    }
    WakeReport {
        wake: wake_at,
        states_changed,
    }
}

/// What one scheduler wake did: the next wake deadline, and whether the states moved.
#[derive(Debug, Clone)]
pub struct WakeReport {
    /// The earliest deadline among the running scripts, when the script has nothing due now.
    pub wake: Option<std::time::Instant>,
    /// Whether any script changed this wake.
    pub states_changed: bool,
}
