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
    /// Load the browser's cursor into the first stopped deck of the left pair, A then C.
    ///
    /// A hand that presses one key twice in a club wants the same thing twice: the next free deck of that side, not the
    /// deck of the other hand (owner's request, 29.11).
    LoadStoppedLeft,
    /// Load the browser's cursor into the first stopped deck of the right pair, B then D.
    LoadStoppedRight,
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
                Some(rest) => {
                    let slot = rest.strip_prefix(".hotcue_")?.parse::<u8>().ok()?;
                    (1..=8)
                        .contains(&slot)
                        .then_some(Action::Hotcue { deck, slot })
                }
                None => None,
            };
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
            "load_stopped_left" => Some(Action::LoadStoppedLeft),
            "load_stopped_right" => Some(Action::LoadStoppedRight),
            _ => None,
        }
    }

    /// The profile's spelling of this action, for round trips and for the status output.
    #[must_use]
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
            Action::LoadStoppedLeft => "load_stopped_left".to_string(),
            Action::LoadStoppedRight => "load_stopped_right".to_string(),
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
            Action::LoadStoppedLeft,
            Action::LoadStoppedRight,
        ] {
            assert_eq!(Action::parse(&action.name()), Some(action));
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
            "deck_a.cue",
            "deck_a.hotcue_",
            "",
            " ",
        ] {
            assert_eq!(Action::parse(bad), None, "{bad:?}");
        }
    }
}
