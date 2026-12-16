//! The actions a profile can bind an organ to.
//!
//! A profile is data: a table of `organ = "action"` pairs. The right side of that table has to be a small, closed
//! vocabulary the service can turn into engine commands without inventing meaning at read time — so it lives here,
//! spelled out, with a strict parser that refuses what it does not know (a typo in a profile must be an error at
//! load, never a silent dead button; owner's instruction, 28.11).
//!
//! The deck that an action names is packed into the action itself: `grid2 = "deck_b.hotcue_3"` means the second pad
//! asks deck B's third cue slot, and nothing about the organ's number is implied. That is the whole point of the
//! profile — the service stops deciding what a pad means by where it sits.

/// The lane names a profile spells after the deck: `deck_a.stem_voice` … `deck_a.stem_other`.
///
/// The order is the deck's: the four buttons of the Stem control, vocals first.
pub const STEM_LANE_NAMES: [&str; 4] = ["stem_voice", "stem_drum", "stem_bass", "stem_other"];

/// One destination a controller organ can be bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// The deck's transport, toggled by the press (the F1's play keys answer the deck's own state).
    DeckPlay {
        /// Which deck, `A` = 0 … `D` = 3.
        deck: u8,
    },
    /// A cue slot, told by what the deck holds: an empty slot stores a point, a filled one jumps to it, and an
    /// active loop is landed on the slot (the same rule the S4 pads live by).
    Hotcue {
        /// Which deck, `A` = 0 … `D` = 3.
        deck: u8,
        /// The slot, 1..=8.
        slot: u8,
    },
    /// A channel fader, absolute.
    ChannelFader {
        /// Which channel, `A` = 0 … `D` = 3.
        channel: u8,
    },
    /// The headphone gain.
    CueGain,
    /// The headphone's cue/master proportion.
    CueMix,
    /// The master gain.
    MasterGain,
    /// The browser's cursor: one row per twist.
    BrowserStep,
    /// Show the browser or fold it away.
    BrowserShow,
    /// Start or stop writing the master to a file (DJP-MIX-005).
    ///
    /// A toggle, like the browser's: the engine holds the flag, so the window's Rec button and a bound key
    /// cannot disagree about whether a recording is running.
    Record,
    /// Load the browser's cursor into the first stopped deck of the left pair, A then C.
    ///
    /// A hand that presses one key twice in a club wants the same thing twice: the next free deck of that side, not the
    /// deck of the other hand (owner's request, 29.11).
    LoadStoppedLeft,
    /// Load the browser's cursor into the first stopped deck of the right pair, B then D.
    LoadStoppedRight,
    /// Put the browser's cursor into this deck, whether it plays or not — the DJ named the deck.
    DeckLoad { deck: u8 },
    /// The deck's cue: jump to the main cue when it stands, store one when it does not.
    DeckCue { deck: u8 },
    /// SYNC as a switch: follow the master's beat when it is off, let go when it is on.
    DeckSync { deck: u8 },
    /// Take the lead (MASTER) on this deck.
    DeckMaster { deck: u8 },
    /// Play the deck backwards as a switch.
    DeckReverse { deck: u8 },
    /// Slip as a switch: the playhead keeps running under a loop or a scratch.
    DeckSlip { deck: u8 },
    /// One stem lane as a switch: the press adds the lane to what the deck plays, or takes it out again.
    ///
    /// A press is ignored, not refused, on a deck that holds no stems: the lane has no material to
    /// switch, and a hand reaching for a silent button should hear nothing (owner's rule, 14.12).
    DeckStem {
        /// Which deck, `A` = 0 … `D` = 3.
        deck: u8,
        /// Which lane: 0 vocals, 1 drums, 2 bass, 3 everything that is left.
        lane: u8,
    },
    /// The loop key: arm a loop and let go of it again.
    DeckLoop { deck: u8 },
    /// Jump a fixed number of beats forward or back.
    DeckBeatJump { deck: u8, forward: bool },
    /// Make the pad's loop the deck's loop, or take it away again.
    DeckPadLoop { deck: u8, slot: u8 },
    /// Bend the playing deck a little, the way the wheel does.
    DeckNudge { deck: u8, forward: bool },
    /// Turn the deck's jog wheel: relative ticks, negative is backward.
    DeckJog { deck: u8 },
    /// The jog platter's touch sensor: held while a hand rests on the top surface.
    DeckJogTouch { deck: u8 },
    /// The pitch fader as a level: the fader's travel, not a tempo in beats.
    DeckPitch { deck: u8 },
    /// The channel's monitor (PFL) as a switch.
    ChannelCue { channel: u8 },
    /// The channel's trim (gain) as a level: the knob at the top of the channel.
    ChannelGain { channel: u8 },
    /// One band of a channel's three-band equaliser, as a level. `band`: 0 low, 1 mid, 2 high.
    ChannelEq { channel: u8, band: u8 },
    /// The crossfader as a level: 0 is the left side, 1 the right.
    Crossfader,
    /// Walk the browser's left block — the collection, the playlists and the files — a row down or up.
    BrowserPlaceStep { down: bool },
    /// The same walk, in the direction the knob turned: a rail whose two keys both walked down is a rail nobody set up.
    BrowserPlaceStepByTurn,
    /// Open or close the level the left block's cursor stands on.
    BrowserPlaceToggle,
}

impl Action {
    /// Parses a profile's right-hand side: `deck_a.play`, `deck_b.hotcue_3`, `channel_fader_c`, `cue_gain`, …
    ///
    /// The spellings are frozen here — a profile written against this build must read the same next build, and a
    /// silent rename would be a hand that pushed the wrong button.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(text) = name.strip_prefix("deck_") {
            let deck = deck_index(text.get(..1)?)?;
            return match text.get(1..) {
                Some(".play") => Some(Action::DeckPlay { deck }),
                Some(".cue") => Some(Action::DeckCue { deck }),
                Some(".sync") => Some(Action::DeckSync { deck }),
                Some(".master") => Some(Action::DeckMaster { deck }),
                Some(".reverse") => Some(Action::DeckReverse { deck }),
                Some(".slip") => Some(Action::DeckSlip { deck }),
                Some(".stem_voice") => Some(Action::DeckStem { deck, lane: 0 }),
                Some(".stem_drum") => Some(Action::DeckStem { deck, lane: 1 }),
                Some(".stem_bass") => Some(Action::DeckStem { deck, lane: 2 }),
                Some(".stem_other") => Some(Action::DeckStem { deck, lane: 3 }),
                Some(".loop") => Some(Action::DeckLoop { deck }),
                Some(".load") => Some(Action::DeckLoad { deck }),
                Some(".beatjump_forward") => Some(Action::DeckBeatJump {
                    deck,
                    forward: true,
                }),
                Some(".beatjump_back") => Some(Action::DeckBeatJump {
                    deck,
                    forward: false,
                }),
                Some(".nudge_forward") => Some(Action::DeckNudge {
                    deck,
                    forward: true,
                }),
                Some(".nudge_back") => Some(Action::DeckNudge {
                    deck,
                    forward: false,
                }),
                Some(".jog") => Some(Action::DeckJog { deck }),
                Some(".jog_touch") => Some(Action::DeckJogTouch { deck }),
                Some(".pitch") => Some(Action::DeckPitch { deck }),
                Some(rest) => {
                    if let Some(slot) = rest.strip_prefix(".hotcue_") {
                        let slot = slot.parse::<u8>().ok()?;
                        return (1..=8)
                            .contains(&slot)
                            .then_some(Action::Hotcue { deck, slot });
                    }
                    let slot = rest.strip_prefix(".pad_loop_")?.parse::<u8>().ok()?;
                    (1..=8)
                        .contains(&slot)
                        .then_some(Action::DeckPadLoop { deck, slot })
                }
                None => None,
            };
        }
        if name == "crossfader" {
            return Some(Action::Crossfader);
        }
        if let Some(text) = name.strip_prefix("channel_gain_") {
            return Some(Action::ChannelGain {
                channel: deck_index(text)?,
            });
        }
        for (band, prefix) in ["channel_eq_low_", "channel_eq_mid_", "channel_eq_high_"]
            .iter()
            .enumerate()
        {
            if let Some(text) = name.strip_prefix(prefix) {
                return Some(Action::ChannelEq {
                    channel: deck_index(text)?,
                    band: band as u8,
                });
            }
        }
        if let Some(text) = name.strip_prefix("channel_cue_") {
            return Some(Action::ChannelCue {
                channel: deck_index(text)?,
            });
        }
        if let Some(letter) = name.strip_prefix("channel_fader_") {
            return Some(Action::ChannelFader {
                channel: deck_index(letter)?,
            });
        }
        match name {
            "cue_gain" => Some(Action::CueGain),
            "cue_mix" => Some(Action::CueMix),
            "master_gain" => Some(Action::MasterGain),
            "browser_step" => Some(Action::BrowserStep),
            "browser_show" => Some(Action::BrowserShow),
            "record" => Some(Action::Record),
            "load_stopped_left" => Some(Action::LoadStoppedLeft),
            "load_stopped_right" => Some(Action::LoadStoppedRight),
            "browser_place_step" => Some(Action::BrowserPlaceStepByTurn),
            "browser_place_step_down" => Some(Action::BrowserPlaceStep { down: true }),
            "browser_place_step_up" => Some(Action::BrowserPlaceStep { down: false }),
            "browser_place_toggle" => Some(Action::BrowserPlaceToggle),
            _ => None,
        }
    }

    /// The profile's spelling of this action, for round trips and for the status output.
    #[must_use]
    /// Whether a key can stand for this action.
    ///
    /// A key has no position, so everything that is a level — a channel or master fader, a trim, a band of the
    /// equaliser, the crossfader, the pitch fader, the headphone gain and its mix — is out: binding one would mean
    /// inventing a value the DJ never gave, and a key that jumps a fader to some number is a fader the DJ cannot trust.
    /// Everything else is a switch, a press or a jump, which is what a key is.
    pub fn discrete(self) -> bool {
        !matches!(
            self,
            Action::ChannelFader { .. }
                | Action::ChannelGain { .. }
                | Action::ChannelEq { .. }
                | Action::Crossfader
                | Action::CueGain
                | Action::CueMix
                | Action::MasterGain
                | Action::DeckPitch { .. }
                | Action::DeckJog { .. }
                | Action::DeckJogTouch { .. }
                // A turn of an encoder, not a press: the browser's place moves with the hand that spins it, and a key
                // has no direction to give. Same reason as a fader — no position, no binding.
                | Action::BrowserPlaceStepByTurn
        )
    }

    /// The names a key can be bound to, in the order the vocabulary declares them.
    ///
    /// One list, produced by the vocabulary itself: the window does not keep its own idea of what the application can
    /// do, and a new action appears in the settings page the moment it appears here.
    pub fn discrete_names() -> Vec<String> {
        let mut names = Vec::new();
        for deck in 0..4u8 {
            names.push(Action::DeckPlay { deck }.name());
            names.push(Action::DeckLoad { deck }.name());
            names.push(Action::DeckCue { deck }.name());
            names.push(Action::DeckSync { deck }.name());
            names.push(Action::DeckMaster { deck }.name());
            names.push(Action::DeckReverse { deck }.name());
            names.push(Action::DeckSlip { deck }.name());
            for lane in 0..4u8 {
                names.push(Action::DeckStem { deck, lane }.name());
            }
            names.push(Action::DeckLoop { deck }.name());
            names.push(
                Action::DeckBeatJump {
                    deck,
                    forward: true,
                }
                .name(),
            );
            names.push(
                Action::DeckBeatJump {
                    deck,
                    forward: false,
                }
                .name(),
            );
            names.push(
                Action::DeckNudge {
                    deck,
                    forward: true,
                }
                .name(),
            );
            names.push(
                Action::DeckNudge {
                    deck,
                    forward: false,
                }
                .name(),
            );
            for slot in 1..=8u8 {
                names.push(Action::Hotcue { deck, slot }.name());
                names.push(Action::DeckPadLoop { deck, slot }.name());
            }
        }
        for channel in 0..4u8 {
            names.push(Action::ChannelCue { channel }.name());
        }
        for action in [
            Action::CueGain,
            Action::CueMix,
            Action::MasterGain,
            Action::Crossfader,
            Action::BrowserStep,
            Action::BrowserShow,
            Action::BrowserPlaceStepByTurn,
            Action::BrowserPlaceToggle,
            Action::BrowserPlaceStep { down: true },
            Action::BrowserPlaceStep { down: false },
            Action::Record,
            Action::LoadStoppedLeft,
            Action::LoadStoppedRight,
        ] {
            if action.discrete() {
                names.push(action.name());
            }
        }
        names
    }

    pub fn name(self) -> String {
        match self {
            Action::DeckPlay { deck } => format!("deck_{}.play", deck_letter(deck)),
            Action::Hotcue { deck, slot } => format!("deck_{}.hotcue_{slot}", deck_letter(deck)),
            Action::ChannelFader { channel } => {
                format!("channel_fader_{}", deck_letter(channel))
            }
            Action::CueGain => "cue_gain".to_string(),
            Action::CueMix => "cue_mix".to_string(),
            Action::MasterGain => "master_gain".to_string(),
            Action::BrowserStep => "browser_step".to_string(),
            Action::BrowserShow => "browser_show".to_string(),
            Action::Record => "record".to_string(),
            Action::LoadStoppedLeft => "load_stopped_left".to_string(),
            Action::LoadStoppedRight => "load_stopped_right".to_string(),
            Action::DeckLoad { deck } => format!("deck_{}.load", deck_letter(deck)),
            Action::DeckCue { deck } => format!("deck_{}.cue", deck_letter(deck)),
            Action::DeckSync { deck } => format!("deck_{}.sync", deck_letter(deck)),
            Action::DeckMaster { deck } => format!("deck_{}.master", deck_letter(deck)),
            Action::DeckReverse { deck } => format!("deck_{}.reverse", deck_letter(deck)),
            Action::DeckSlip { deck } => format!("deck_{}.slip", deck_letter(deck)),
            Action::DeckStem { deck, lane } => format!(
                "deck_{}.{}",
                deck_letter(deck),
                STEM_LANE_NAMES[usize::from(lane.min(3))]
            ),
            Action::DeckLoop { deck } => format!("deck_{}.loop", deck_letter(deck)),
            Action::DeckBeatJump { deck, forward } => format!(
                "deck_{}.beatjump_{}",
                deck_letter(deck),
                if forward { "forward" } else { "back" }
            ),
            Action::DeckPadLoop { deck, slot } => {
                format!("deck_{}.pad_loop_{slot}", deck_letter(deck))
            }
            Action::DeckNudge { deck, forward } => format!(
                "deck_{}.nudge_{}",
                deck_letter(deck),
                if forward { "forward" } else { "back" }
            ),
            Action::DeckJog { deck } => format!("deck_{}.jog", deck_letter(deck)),
            Action::DeckJogTouch { deck } => {
                format!("deck_{}.jog_touch", deck_letter(deck))
            }
            Action::DeckPitch { deck } => format!("deck_{}.pitch", deck_letter(deck)),
            Action::ChannelCue { channel } => {
                format!("channel_cue_{}", deck_letter(channel))
            }
            Action::ChannelGain { channel } => {
                format!("channel_gain_{}", deck_letter(channel))
            }
            Action::ChannelEq { channel, band } => format!(
                "channel_eq_{}_{}",
                ["low", "mid", "high"]
                    .get(usize::from(band))
                    .unwrap_or(&"low"),
                deck_letter(channel)
            ),
            Action::Crossfader => "crossfader".to_string(),
            Action::BrowserPlaceStep { down } => if down {
                "browser_place_step_down"
            } else {
                "browser_place_step_up"
            }
            .to_string(),
            Action::BrowserPlaceStepByTurn => "browser_place_step".to_string(),
            Action::BrowserPlaceToggle => "browser_place_toggle".to_string(),
        }
    }
}

/// The letter of a deck or channel, `A` = 0.
#[must_use]
pub fn deck_letter(index: u8) -> char {
    match index {
        1 => 'b',
        2 => 'c',
        3 => 'd',
        _ => 'a',
    }
}

/// The index of the deck or channel a letter names; `None` for anything but `a..=d`.
#[must_use]
pub fn deck_index(letter: &str) -> Option<u8> {
    match letter {
        "a" => Some(0),
        "b" => Some(1),
        "c" => Some(2),
        "d" => Some(3),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_round_trips_through_its_name() {
        for deck in 0..4 {
            let play = Action::DeckPlay { deck };
            assert_eq!(Action::parse(&play.name()), Some(play));
            for slot in 1..=8 {
                let cue = Action::Hotcue { deck, slot };
                assert_eq!(Action::parse(&cue.name()), Some(cue));
            }
            let fader = Action::ChannelFader { channel: deck };
            assert_eq!(Action::parse(&fader.name()), Some(fader));
        }
        for action in [
            Action::CueGain,
            Action::CueMix,
            Action::MasterGain,
            Action::BrowserStep,
            Action::BrowserShow,
            Action::Record,
            Action::LoadStoppedLeft,
            Action::LoadStoppedRight,
            Action::BrowserPlaceStep { down: true },
            Action::BrowserPlaceStep { down: false },
            Action::BrowserPlaceToggle,
            Action::Crossfader,
        ] {
            assert_eq!(Action::parse(&action.name()), Some(action));
        }
    }

    #[test]
    fn every_action_of_every_deck_and_channel_speaks_and_reads_back() {
        // The whole dictionary, walked: a name that cannot be read back is a profile line that would work today and be
        // refused tomorrow, and the file format promises the opposite.
        let mut actions: Vec<Action> = Vec::new();
        for deck in 0..4u8 {
            actions.push(Action::DeckPlay { deck });
            actions.push(Action::DeckCue { deck });
            actions.push(Action::DeckSync { deck });
            actions.push(Action::DeckMaster { deck });
            actions.push(Action::DeckReverse { deck });
            actions.push(Action::DeckSlip { deck });
            for lane in 0..4u8 {
                actions.push(Action::DeckStem { deck, lane });
            }
            actions.push(Action::DeckLoop { deck });
            actions.push(Action::DeckLoad { deck });
            actions.push(Action::DeckPitch { deck });
            actions.push(Action::DeckBeatJump {
                deck,
                forward: true,
            });
            actions.push(Action::DeckBeatJump {
                deck,
                forward: false,
            });
            actions.push(Action::DeckNudge {
                deck,
                forward: true,
            });
            actions.push(Action::DeckNudge {
                deck,
                forward: false,
            });
            actions.push(Action::DeckJog { deck });
            actions.push(Action::DeckJogTouch { deck });
            for slot in 1..=8u8 {
                actions.push(Action::Hotcue { deck, slot });
                actions.push(Action::DeckPadLoop { deck, slot });
            }
            actions.push(Action::ChannelFader { channel: deck });
            actions.push(Action::ChannelCue { channel: deck });
            actions.push(Action::ChannelGain { channel: deck });
            for band in 0..3u8 {
                actions.push(Action::ChannelEq {
                    channel: deck,
                    band,
                });
            }
        }
        actions.extend([
            Action::CueGain,
            Action::CueMix,
            Action::MasterGain,
            Action::BrowserStep,
            Action::BrowserShow,
            Action::Record,
            Action::LoadStoppedLeft,
            Action::LoadStoppedRight,
            Action::Crossfader,
            Action::BrowserPlaceStep { down: true },
            Action::BrowserPlaceStep { down: false },
            Action::BrowserPlaceStepByTurn,
            Action::BrowserPlaceToggle,
        ]);
        for action in actions {
            let name = action.name();
            assert_eq!(
                Action::parse(&name),
                Some(action),
                "the name {name:?} does not read back as the action it came from"
            );
        }
    }

    #[test]
    fn half_a_name_is_refused_on_every_count() {
        // The refusals that a mistyped profile would hit: no deck E, no channel E, no ninth slot, no fourth equaliser
        // band, and no action spelled with a trailing separator.
        for bad in [
            "deck_e.play",
            "deck_a.pad_loop_9",
            "channel_fader_e",
            "channel_cue_e",
            "channel_gain_e",
            "channel_eq_low_e",
            "channel_eq_sideways_a",
            "channel_eq_low_0",
            "deck_a.",
            ".play",
            "deck_a.play.",
            "browser_step_",
            "browser_place_step_sideways",
            "crossfader_x",
        ] {
            assert_eq!(Action::parse(bad), None, "{bad:?} was taken for an action");
        }
    }

    #[test]
    fn a_typo_is_refused_rather_than_guessed() {
        for bad in [
            "deck_e.play",
            "deck_a",
            "deck_a.play_",
            "deck_a.hotcue_0",
            "deck_a.hotcue_9",
            "hotcue_a_1",
            "channel_fader_e",
            "channel_fadyer_a",
            "browserjump",
            "deck_a.cue_",
            "deck_a.synk",
            "deck_a.pad_loop_0",
            "channel_cue_e",
            "deck_a.hotcue_",
            "",
            " ",
        ] {
            assert_eq!(Action::parse(bad), None, "{bad:?}");
        }
    }
}
