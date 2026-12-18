//! One place where a name becomes commands.
//!
//! A profile writes `hotcue_a_1 = "pod_b.hotcue_3"`, and the right-hand side is a name from the closed vocabulary in
//! `actions.rs`. Until now that name became commands inside the controller service, and the window kept its own table
//! for the seventeen names it could do — two implementations of one meaning, drifting apart one press at a time.
//!
//! This module is the single one. It takes the action and the little state a press depends on (is the deck playing, is
//! it master, is slip on, where is the browser's cursor) and answers with the commands the engine already understands.
//! The service fills the state from the snapshot it already reads; the engine will fill it from the cells it already
//! owns. Neither keeps a table of its own.

use crate::Action;
use dj_domain::{CueAction, DeckId, DjCommand, SyncMode};

/// What a press needs to know about the moment it happens.
///
/// Only state that changes what a press *means*: a play key starts or stops depending on the deck, a sync key follows or
/// lets go, a cue key stores or jumps depending on whether the slot is filled. Everything else — the tempo, the grid,
/// the level — is the engine's business and is not copied here.
#[derive(Debug, Clone, Default)]
pub struct ActionState {
    /// Whether each deck is playing, `A` = 0 … `D` = 3.
    pub playing: [bool; 4],
    /// Whether each deck is the master.
    pub master: [bool; 4],
    /// Whether slip is on, per deck.
    pub slip: [bool; 4],
    /// Whether the material plays backwards, per deck.
    pub reverse: [bool; 4],
    /// Whether each channel listens in the headphones (PFL).
    pub channel_cue: [bool; 4],
    /// Whether the master is being written to a file.
    pub recording: bool,
    /// Whether the browser is on screen.
    pub browser_open: bool,
    /// Where the browser's cursor stands: what a load takes.
    pub browser_cursor: String,
    /// Which hotcue slots hold a point, per deck. A filled slot jumps, an empty one stores — the rule the pads live by.
    pub hotcues: [[bool; 9]; 4],
    /// Which stem lanes the deck has material for, in Vocal, Drum, Bass, Other order. A lane with no
    /// material is not switched at all: the press belongs to nothing.
    pub stem_available: [[bool; 4]; 4],
    /// Which lanes the deck plays now, in the same order: a press turns one of them over.
    pub stem_selection: [[bool; 4]; 4],
}

fn deck_id(deck: u8) -> DeckId {
    match deck {
        1 => DeckId::B,
        2 => DeckId::C,
        3 => DeckId::D,
        _ => DeckId::A,
    }
}

fn channel_index(deck: u8) -> usize {
    usize::from(deck.min(3))
}

/// The commands a name stands for, or none when the name is a level (a key has no position).
pub fn resolve(action: Action, state: &ActionState) -> Vec<DjCommand> {
    match action {
        Action::DeckPlay { deck } => vec![DjCommand::Play {
            deck: deck_id(deck),
            enabled: !state.playing[channel_index(deck)],
        }],
        Action::DeckLoad { deck } => vec![DjCommand::Load {
            deck: deck_id(deck),
            path: state.browser_cursor.clone(),
        }],
        Action::DeckCue { deck } => {
            // The deck's own cue: the first slot. A filled slot jumps, an empty one stores the point under the head.
            let index = channel_index(deck);
            let filled = state.hotcues[index].first().copied().unwrap_or(false);
            vec![DjCommand::Cue {
                deck: deck_id(deck),
                action: if filled {
                    CueAction::Jump(0)
                } else {
                    CueAction::Set(0)
                },
            }]
        }
        Action::Hotcue { deck, slot } => {
            let index = channel_index(deck);
            let filled = state.hotcues[index]
                .get(usize::from(slot.min(8)))
                .copied()
                .unwrap_or(false);
            vec![DjCommand::Cue {
                deck: deck_id(deck),
                action: if filled {
                    CueAction::Jump(slot)
                } else {
                    CueAction::Set(slot)
                },
            }]
        }
        Action::DeckSync { deck } => vec![DjCommand::Sync {
            deck: deck_id(deck),
            mode: SyncMode::Beat,
        }],
        Action::DeckMaster { deck } => vec![DjCommand::Master {
            deck: deck_id(deck),
        }],
        Action::DeckReverse { deck } => vec![DjCommand::SetReverse {
            deck: deck_id(deck),
            enabled: !state.reverse[channel_index(deck)],
        }],
        Action::DeckSlip { deck } => vec![DjCommand::SetSlip {
            deck: deck_id(deck),
            enabled: !state.slip[channel_index(deck)],
        }],
        Action::DeckStem { deck, lane } => {
            let index = channel_index(deck);
            let lane = usize::from(lane.min(3));
            // No stems on the deck, no command: the name is ignored rather than refused, because a
            // refusal would name a press that had nothing to do in the first place.
            if !state.stem_available[index][lane] {
                return Vec::new();
            }
            let mut selection = state.stem_selection[index];
            selection[lane] = !selection[lane];
            vec![DjCommand::SetStemSelection {
                deck: deck_id(deck),
                selection,
            }]
        }
        Action::DeckLoop { deck } => vec![DjCommand::LoopBeats {
            deck: deck_id(deck),
            beats: 4.0,
        }],
        Action::DeckBeatJump { deck, forward } => vec![DjCommand::BeatJump {
            deck: deck_id(deck),
            beats: if forward { 4.0 } else { -4.0 },
            quantize: true,
        }],
        Action::DeckNudge { deck, forward } => vec![DjCommand::Nudge {
            deck: deck_id(deck),
            amount: if forward { 0.02 } else { -0.02 },
        }],
        // A jog turn is relative and has no key that could supply its speed; the controller service
        // answers it from the relative step directly. The touch sensor is a hold, not a key either.
        Action::DeckJog { .. } | Action::DeckJogTouch { .. } => Vec::new(),
        Action::DeckPadLoop { deck, slot } => vec![DjCommand::SetPadLoop {
            deck: deck_id(deck),
            slot,
        }],
        Action::ChannelCue { channel } => vec![DjCommand::SetChannelCue {
            deck: deck_id(channel),
            on: !state.channel_cue[channel_index(channel)],
        }],
        Action::Record => vec![DjCommand::RecordToggle],
        Action::BrowserShow => vec![DjCommand::BrowserShow {
            open: !state.browser_open,
        }],
        Action::BrowserStep => vec![DjCommand::BrowserStep { delta: 1 }],
        Action::BrowserPlaceStep { down } => vec![DjCommand::BrowserPlaceStep {
            delta: if down { 1 } else { -1 },
        }],
        Action::BrowserPlaceToggle => vec![DjCommand::BrowserPlaceToggle],
        Action::LoadStoppedLeft | Action::LoadStoppedRight => {
            let left = matches!(action, Action::LoadStoppedLeft);
            // The next stopped deck of that side, in the order a hand expects: A then C, B then D.
            for candidate in if left { [0u8, 2] } else { [1u8, 3] } {
                if !state.playing[channel_index(candidate)] {
                    return vec![DjCommand::Load {
                        deck: deck_id(candidate),
                        path: state.browser_cursor.clone(),
                    }];
                }
            }
            Vec::new()
        }
        // Levels: a key has no position, so a binding to one is refused when the file is read, and a press made anyway
        // does nothing rather than inventing a value.
        Action::ChannelFader { .. }
        | Action::ChannelGain { .. }
        | Action::ChannelEq { .. }
        | Action::Crossfader
        | Action::CueGain
        | Action::CueMix
        | Action::MasterGain
        | Action::DeckPitch { .. } => Vec::new(),
        // A turn of an encoder, not a press: the browser's place moves with the hand that spins it, and a key has no
        // direction to give. Discrete enough to be named, not enough to be bound.
        Action::BrowserPlaceStepByTurn => Vec::new(),
    }
}
