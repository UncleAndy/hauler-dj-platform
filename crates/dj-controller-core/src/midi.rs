//! The organ names a MIDI profile spells.
//!
//! A MIDI controller has no fixed organ table — that is the whole point of generic support — so the organ is the
//! message itself: `midi.ch1.note.60`, `midi.ch2.cc.7`, `midi.any.pb`, `midi.ch10.pc.3`. The channel is 1-based in
//! the name (what a person reads in a manual) and 0-based in the message (what the wire byte carries); `any` matches
//! every channel, so one profile line works for a controller that sends on whichever channel it likes.
//!
//! The spelling is frozen: a profile written against this build must read the same in the next, and a silent rename
//! would put an action on the wrong knob.

/// What kind of MIDI message an organ listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiKind {
    /// A note key, `0..=127`. Press/release is the note going down and up.
    Note(u8),
    /// A continuous controller, `0..=127`, read as a level (`0…1`) or, for directional actions, as a relative encoder.
    ControlChange(u8),
    /// Pitch bend, 14-bit signed, read as a level (`0…1`, centre `0.5`).
    PitchBend,
    /// Program change, `0..=127`, a button.
    ProgramChange(u8),
}

/// One MIDI organ: which channel (`None` = any) and which message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiOrgan {
    /// Channel `0..=15`, or `None` for `any`.
    pub channel: Option<u8>,
    /// The message the organ listens to.
    pub kind: MidiKind,
}

impl MidiOrgan {
    /// Parses the profile's spelling: `midi.ch1.note.60`, `midi.any.cc.7`, `midi.ch1.pb`, `midi.ch1.pc.2`.
    ///
    /// Strict: a wrong channel (`ch0`, `ch17`), a number above `127`, a trailing part, or a family prefix other than
    /// `midi.` is `None`, never a best-effort guess.
    pub fn parse(key: &str) -> Option<Self> {
        let rest = key.strip_prefix("midi.")?;
        let mut parts = rest.split('.');
        let channel_part = parts.next()?;
        let channel = if channel_part == "any" {
            None
        } else {
            let number = channel_part.strip_prefix("ch")?.parse::<u8>().ok()?;
            let zero_based = number.checked_sub(1)?;
            if zero_based >= 16 {
                return None;
            }
            Some(zero_based)
        };
        let kind = match parts.next()? {
            "note" => MidiKind::Note(seven_bit(parts.next()?)?),
            "cc" => MidiKind::ControlChange(seven_bit(parts.next()?)?),
            "pc" => MidiKind::ProgramChange(seven_bit(parts.next()?)?),
            "pb" => MidiKind::PitchBend,
            _ => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        Some(Self { channel, kind })
    }

    /// The profile's spelling of this organ.
    #[must_use]
    pub fn name(&self) -> String {
        let channel = match self.channel {
            Some(index) => format!("ch{}", index + 1),
            None => "any".to_string(),
        };
        match self.kind {
            MidiKind::Note(note) => format!("midi.{channel}.note.{note}"),
            MidiKind::ControlChange(cc) => format!("midi.{channel}.cc.{cc}"),
            MidiKind::PitchBend => format!("midi.{channel}.pb"),
            MidiKind::ProgramChange(program) => format!("midi.{channel}.pc.{program}"),
        }
    }

    /// Whether this organ listens to that message on that channel.
    #[must_use]
    pub fn matches(&self, channel: u8, kind: MidiKind) -> bool {
        self.channel.is_none_or(|own| own == channel) && self.kind == kind
    }
}

/// A profile line that names the Shift organ: `midi.shift = "midi.ch1.note.60"`.
///
/// The value is an ordinary organ spelling (without `midi.shift+`); the service turns that organ's events into
/// `midi.shift` presses, which the shared command builder already treats as the Shift modifier.
pub const SHIFT_SETTING: &str = "midi.shift";

/// Parses the value of [`SHIFT_SETTING`].
pub fn parse_shift_setting(value: &str) -> Option<MidiOrgan> {
    MidiOrgan::parse(value.trim())
}

fn seven_bit(text: &str) -> Option<u8> {
    let value = text.parse::<u8>().ok()?;
    (value <= 127).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_organ_kind_round_trips_through_its_spelling() {
        for organ in [
            MidiOrgan {
                channel: Some(0),
                kind: MidiKind::Note(60),
            },
            MidiOrgan {
                channel: Some(15),
                kind: MidiKind::Note(0),
            },
            MidiOrgan {
                channel: Some(1),
                kind: MidiKind::ControlChange(7),
            },
            MidiOrgan {
                channel: None,
                kind: MidiKind::ControlChange(127),
            },
            MidiOrgan {
                channel: Some(9),
                kind: MidiKind::PitchBend,
            },
            MidiOrgan {
                channel: None,
                kind: MidiKind::ProgramChange(5),
            },
        ] {
            let text = organ.name();
            assert_eq!(MidiOrgan::parse(&text), Some(organ), "{text}");
        }
    }

    #[test]
    fn the_channel_in_the_name_is_one_based_and_the_message_is_zero_based() {
        let organ =
            MidiOrgan::parse("midi.ch1.note.60").unwrap_or_else(|| panic!("ch1 does not parse"));
        assert_eq!(organ.channel, Some(0));
        assert!(organ.matches(0, MidiKind::Note(60)));
        assert!(!organ.matches(1, MidiKind::Note(60)));
        let any = MidiOrgan::parse("midi.any.cc.7").unwrap_or_else(|| panic!("any does not parse"));
        assert!(any.matches(5, MidiKind::ControlChange(7)));
    }

    #[test]
    fn wrong_spellings_are_refused() {
        for text in [
            "ch1.note.60",
            "midi.ch0.note.60",
            "midi.ch17.note.60",
            "midi.ch1.note.128",
            "midi.ch1.cc.128",
            "midi.ch1.cc",
            "midi.ch1.pb.1",
            "midi.ch1.note.60.extra",
            "midi.chx.note.60",
            "midi.",
            "",
        ] {
            assert_eq!(MidiOrgan::parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_shift_setting_names_an_ordinary_organ() {
        assert_eq!(
            parse_shift_setting("midi.ch1.note.60"),
            Some(MidiOrgan {
                channel: Some(0),
                kind: MidiKind::Note(60)
            })
        );
        assert_eq!(parse_shift_setting("deck_a.play"), None);
    }
}
