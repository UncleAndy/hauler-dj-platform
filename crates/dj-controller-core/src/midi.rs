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

/// A colour palette entry of a MIDI profile: how a named colour is put on the wire.
///
/// The base organ of a lamp rule says channel, kind and number. A palette entry may shift the status byte (`status-16`
/// turns Note On into Note Off), shift the control/note number (`control+36` is how Xone K2 selects amber instead of
/// red) and choose the value (`value:4` is the black of Launchpad Mini). No field means the default: 127 for a colour,
/// 0 for off.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MidiColour {
    /// Added to the status byte of the base organ.
    pub status_delta: i16,
    /// Added to the control/note number of the base organ.
    pub control_delta: i16,
    /// Explicit value, or `None` for the default 127/0.
    pub value: Option<u8>,
    /// A full SysEx template (`F0 ... F7`) instead of a short channel message.
    pub sysex: Option<SysexTemplate>,
}

/// One piece of a SysEx palette template: a literal byte or a placeholder filled from the
/// lamp organ and the chosen colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysexPart {
    /// Literal byte (`00..7f`, or the `f0`/`f7` delimiters).
    Byte(u8),
    /// The number of the lamp's Note or Control Change.
    Control,
    /// The channel of the lamp (`0..15`, the wire byte).
    Channel,
    /// Red channel of the colour, scaled to seven bits (`rgb >> 1`).
    Red,
    /// Green channel of the colour, scaled to seven bits.
    Green,
    /// Blue channel of the colour, scaled to seven bits.
    Blue,
}

/// A SysEx palette template: `F0 ... F7` with optional `{control}`, `{channel}`, `{r}`, `{g}`, `{b}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysexTemplate {
    /// Template parts in wire order.
    pub parts: Vec<SysexPart>,
}

impl SysexTemplate {
    /// Renders the template for one lamp organ and colour.
    #[must_use]
    pub fn render(
        &self,
        channel: u8,
        number: u8,
        colour: crate::lighting::Colour,
    ) -> Option<Vec<u8>> {
        if self.parts.len() > 64 {
            return None;
        }
        let rgb = colour.rgb();
        let mut bytes = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let byte = match part {
                SysexPart::Byte(value) => *value,
                SysexPart::Control => number & 0x7f,
                SysexPart::Channel => channel & 0x0f,
                SysexPart::Red => rgb[0] >> 1,
                SysexPart::Green => rgb[1] >> 1,
                SysexPart::Blue => rgb[2] >> 1,
            };
            bytes.push(byte);
        }
        Some(bytes)
    }
}

impl MidiColour {
    /// Parses `[status+Δ] [control+Δ] [value:N]` or a `sysex:<template>`; strict about tokens,
    /// ranges and duplicates.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if let Some(template) = text.strip_prefix("sysex:") {
            return parse_sysex_template(template).map(|sysex| Self {
                sysex: Some(sysex),
                ..Self::default()
            });
        }
        let mut colour = Self::default();
        let mut seen_status = false;
        let mut seen_control = false;
        let mut seen_value = false;
        for token in text.split_whitespace() {
            if let Some(rest) = token.strip_prefix("value:") {
                if seen_value {
                    return Err(format!("a colour names value once, not twice: {text:?}"));
                }
                let value: u8 = rest
                    .parse()
                    .ok()
                    .filter(|value| *value <= 127)
                    .ok_or_else(|| format!("value wants 0…127, not {rest:?}"))?;
                colour.value = Some(value);
                seen_value = true;
            } else if let Some(rest) = token.strip_prefix("status") {
                if seen_status {
                    return Err(format!("a colour names status once, not twice: {text:?}"));
                }
                colour.status_delta = parse_delta(rest)
                    .ok_or_else(|| format!("status wants +N or -N (0…127), not {token:?}"))?;
                seen_status = true;
            } else if let Some(rest) = token.strip_prefix("control") {
                if seen_control {
                    return Err(format!("a colour names control once, not twice: {text:?}"));
                }
                colour.control_delta = parse_delta(rest)
                    .ok_or_else(|| format!("control wants +N or -N (0…127), not {token:?}"))?;
                seen_control = true;
            } else {
                return Err(format!(
                    "a colour descriptor is [status+Δ] [control+Δ] [value:N], not {token:?}"
                ));
            }
        }
        if !seen_status && !seen_control && !seen_value {
            return Err("a colour descriptor wants status+Δ, control+Δ or value:N".to_string());
        }
        Ok(colour)
    }
}

/// Parses the bytes after `sysex:`: hex data bytes and placeholders `{control}`, `{channel}`,
/// `{r}`, `{g}`, `{b}`. The message must start with `f0`, end with `f7`, and stay within 64 bytes.
fn parse_sysex_template(text: &str) -> Result<SysexTemplate, String> {
    let mut parts = Vec::new();
    for token in text.split_whitespace() {
        let part = match token {
            "{control}" | "{note}" => SysexPart::Control,
            "{channel}" => SysexPart::Channel,
            "{r}" | "{red}" => SysexPart::Red,
            "{g}" | "{green}" => SysexPart::Green,
            "{b}" | "{blue}" => SysexPart::Blue,
            other if other.starts_with('{') => {
                return Err(format!("unknown SysEx placeholder: {other:?}"));
            }
            other => {
                if other.len() != 2 || !other.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Err(format!("a SysEx byte is two hex digits, not {other:?}"));
                }
                let byte = u8::from_str_radix(other, 16)
                    .map_err(|_| format!("a SysEx byte is two hex digits, not {other:?}"))?;
                if byte > 0x7f && byte != 0xf0 && byte != 0xf7 {
                    return Err(format!(
                        "a SysEx data byte is 00..7f (f0/f7 only as delimiters), not {other:?}"
                    ));
                }
                SysexPart::Byte(byte)
            }
        };
        parts.push(part);
    }
    if parts.len() < 2 || parts.len() > 64 {
        return Err(format!(
            "a SysEx template has 2..64 bytes, not {}",
            parts.len()
        ));
    }
    if parts.first() != Some(&SysexPart::Byte(0xf0)) || parts.last() != Some(&SysexPart::Byte(0xf7))
    {
        return Err("a SysEx template starts with f0 and ends with f7".to_string());
    }
    for (index, part) in parts.iter().enumerate() {
        if let SysexPart::Byte(byte) = part
            && ((*byte == 0xf0 && index != 0) || (*byte == 0xf7 && index + 1 != parts.len()))
        {
            return Err("f0 and f7 are allowed only at the ends of a SysEx template".to_string());
        }
    }
    Ok(SysexTemplate { parts })
}

fn parse_delta(text: &str) -> Option<i16> {
    let bytes = text.as_bytes();
    let (negative, number) = match bytes.first()? {
        b'+' => (false, &text[1..]),
        b'-' => (true, &text[1..]),
        _ => return None,
    };
    let amount: u16 = number.parse().ok()?;
    if amount > 127 {
        return None;
    }
    let amount = amount as i16;
    Some(if negative { -amount } else { amount })
}

/// Recognises `midi.lights.colours.<colour> = <descriptor>`; `None` for any other line.
///
/// The palette is per profile: the same `green` may be a velocity on one controller and a control-number offset on
/// another. Unknown colour names and malformed descriptors are errors, never ignored lines.
pub fn parse_palette_setting(
    key: &str,
    value: &str,
) -> Option<Result<(crate::lighting::Colour, MidiColour), String>> {
    let key = key.trim();
    let body = key.find("lights.").map_or(key, |at| &key[at..]);
    let rest = body.strip_prefix("lights.colours.")?;
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(Err("a palette line needs a colour name".to_string()));
    }
    let Some(colour) = crate::lighting::Colour::parse(rest) else {
        return Some(Err(format!("no such colour: {rest:?}")));
    };
    Some(MidiColour::parse(value).map(|descriptor| (colour, descriptor)))
}

/// The MIDI organ a lamp rule names, `ch1.note.60` or `ch1.cc.7` in the lamp key.
///
/// A MIDI lamp organ is a concrete channel and a Note or CC; `any`, pitch bend and program change are not lamps.
/// The long spelling `midi.lights.midi.ch1...` is refused so one organ has one spelling.
pub fn parse_lamp_organ(organ: &str) -> Option<MidiOrgan> {
    let organ = organ.trim();
    if organ.is_empty() || organ.starts_with("midi.") {
        return None;
    }
    let parsed = MidiOrgan::parse(&format!("midi.{organ}"))?;
    let _ = parsed.channel?;
    match parsed.kind {
        MidiKind::Note(_) | MidiKind::ControlChange(_) => Some(parsed),
        MidiKind::PitchBend | MidiKind::ProgramChange(_) => None,
    }
}

/// A profile line that names the Shift organ: `midi.shift = "midi.ch1.note.60"`.
///
/// The value is an ordinary organ spelling (without `midi.shift+`); the service turns that organ's events into
/// `midi.shift` presses, which the shared command builder already treats as the Shift modifier.
pub const SHIFT_SETTING: &str = "midi.shift";

/// Parses the value of [`SHIFT_SETTING`] as one organ or a comma-separated list.
pub fn parse_shift_organs(value: &str) -> Option<Vec<MidiOrgan>> {
    let mut organs = Vec::new();
    for piece in value.split(',') {
        let piece = piece.trim();
        if piece.is_empty() {
            return None;
        }
        organs.push(MidiOrgan::parse(piece)?);
    }
    (!organs.is_empty()).then_some(organs)
}

/// Parses one Shift organ (the first of `parse_shift_organs`); kept for callers that only
/// need the old single-organ spelling.
pub fn parse_shift_setting(value: &str) -> Option<MidiOrgan> {
    parse_shift_organs(value).and_then(|mut organs| (!organs.is_empty()).then(|| organs.remove(0)))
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

    #[test]
    fn a_colour_descriptor_carries_status_control_and_value() {
        assert_eq!(
            MidiColour::parse("value:5"),
            Ok(MidiColour {
                status_delta: 0,
                control_delta: 0,
                value: Some(5),
                sysex: None
            })
        );
        assert_eq!(
            MidiColour::parse("status-16 control+36 value:127"),
            Ok(MidiColour {
                status_delta: -16,
                control_delta: 36,
                value: Some(127),
                sysex: None
            })
        );
        for bad in [
            "",
            "value:128",
            "control",
            "control+",
            "status+x",
            "value:5 value:6",
            "red",
        ] {
            assert!(MidiColour::parse(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn a_sysex_palette_template_parses_and_renders() {
        let descriptor = MidiColour::parse("sysex:f0 00 20 29 02 18 0b {control} {r} {g} {b} f7")
            .unwrap_or_else(|why| panic!("{why}"));
        let Some(template) = descriptor.sysex.as_ref() else {
            panic!("a SysEx template");
        };
        assert_eq!(
            template.render(0, 0x2b, crate::lighting::Colour::Red),
            Some(vec![
                0xf0, 0x00, 0x20, 0x29, 0x02, 0x18, 0x0b, 0x2b, 0x7f, 0, 0, 0xf7
            ])
        );
        assert_eq!(
            template.render(0, 0x2b, crate::lighting::Colour::Green),
            Some(vec![
                0xf0, 0x00, 0x20, 0x29, 0x02, 0x18, 0x0b, 0x2b, 0, 0x7f, 0, 0xf7
            ])
        );
        for bad in [
            "sysex:",
            "sysex:00 20 f7",
            "sysex:f0 {wat} f7",
            "sysex:f0 80 f7",
            "sysex:f0 00 f7 f0 00 f7",
        ] {
            assert!(MidiColour::parse(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn a_palette_line_names_a_colour_and_leaves_other_lines_alone() {
        let parsed = parse_palette_setting("midi.lights.colours.red", "value:5");
        assert_eq!(
            parsed,
            Some(Ok((
                crate::lighting::Colour::Red,
                MidiColour {
                    status_delta: 0,
                    control_delta: 0,
                    value: Some(5),
                    sysex: None
                }
            )))
        );
        assert!(matches!(
            parse_palette_setting("midi.lights.colours.chartreuse", "value:5"),
            Some(Err(_))
        ));
        assert_eq!(
            parse_palette_setting("midi.lights.ch1.note.60.playing_a", "green"),
            None
        );
        assert_eq!(parse_palette_setting("f1.lights.hotcue", "green"), None);
    }

    #[test]
    fn a_lamp_organ_is_a_concrete_note_or_cc_without_the_midi_prefix() {
        assert_eq!(
            parse_lamp_organ("ch1.note.60"),
            Some(MidiOrgan {
                channel: Some(0),
                kind: MidiKind::Note(60)
            })
        );
        assert_eq!(
            parse_lamp_organ("ch2.cc.7"),
            Some(MidiOrgan {
                channel: Some(1),
                kind: MidiKind::ControlChange(7)
            })
        );
        for bad in [
            "midi.ch1.note.60",
            "ch1.pb",
            "ch1.pc.5",
            "any.note.60",
            "ch17.note.1",
            "",
        ] {
            assert_eq!(parse_lamp_organ(bad), None, "{bad:?}");
        }
    }
}
