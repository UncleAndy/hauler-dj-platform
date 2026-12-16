//! What a MIDI message asks of the engine through a profile.
//!
//! The transport (`dj_midi`) delivers a [`MidiMessage`]; the profile (`organ = action`) names the organs. This module
//! joins the two without touching a device or the engine: a message becomes zero or one [`MidiControl`], with the
//! organ spelling the shared `f1_commands` builder already understands.
//!
//! Three kinds of value, and each behaves the way a hand expects:
//!
//! - a **level action** (fader, trim, EQ, pitch, crossfader, gain/mix) bound to a CC or the wheel is a level `0…1` and
//!   may be coalesced: a fast hand wants the position it stopped at, not every step on the way;
//! - a **directional action** (`browser_step`, `browser_place_step`) bound to a CC is a relative encoder: the low and
//!   high halves of the 7-bit value are negative and positive steps (centre 64 is still), and every step is sent;
//! - a **switch** bound to a CC triggers on the crossing of the half-way point, not on every value above it: a knob
//!   turned from 0 to 127 asks once, not sixty times.

use std::collections::{BTreeMap, BTreeSet};

use dj_controller_core::lighting::{Blink, Colour, Rule};
use dj_controller_core::midi::{
    MidiColour, MidiKind, MidiOrgan, SHIFT_SETTING, parse_lamp_organ, parse_palette_setting,
    parse_shift_setting,
};
use dj_controller_core::{Action, ControlEvent};
use dj_midi::{MidiMessage, OutMessage};

/// One control event and whether its command may be coalesced with the next one of the same organ.
#[derive(Debug, Clone, PartialEq)]
pub struct MidiControl {
    /// What the shared command builder consumes (`midi.ch1.cc.7 = 0.5`, `midi.shift = 1.0`).
    pub event: ControlEvent,
    /// `true` for a continuous level (a fader/knob position the engine only needs the latest of).
    pub coalesce: bool,
}

/// The Shift organ a profile names, if it names one (`midi.shift = "midi.ch1.note.60"`).
#[must_use]
pub fn shift_organ(bindings: &BTreeMap<String, String>) -> Option<MidiOrgan> {
    bindings
        .get(SHIFT_SETTING)
        .and_then(|value| parse_shift_setting(value))
}

/// Turns one MIDI message into the control event the profile asks for, or nothing when no line binds it.
///
/// `pressed` remembers the last state of every switch bound to a continuous controller, so crossing the middle fires
/// once; the caller keeps it for the life of the port.
pub fn controls_for(
    message: MidiMessage,
    bindings: &BTreeMap<String, String>,
    shift: Option<MidiOrgan>,
    pressed: &mut BTreeMap<String, bool>,
) -> Vec<MidiControl> {
    let (channel, kind, level, raw_cc, button_level) = match message {
        MidiMessage::NoteOn { channel, note, .. } => {
            (channel, MidiKind::Note(note), 1.0_f32, None, Some(true))
        }
        MidiMessage::NoteOff { channel, note } => {
            (channel, MidiKind::Note(note), 0.0_f32, None, Some(false))
        }
        MidiMessage::ControlChange {
            channel,
            controller,
            value,
        } => (
            channel,
            MidiKind::ControlChange(controller),
            f32::from(value) / 127.0,
            Some(value),
            None,
        ),
        MidiMessage::PitchBend { channel, value } => (
            channel,
            MidiKind::PitchBend,
            (f32::from(value) + 8192.0) / 16383.0,
            None,
            None,
        ),
        MidiMessage::ProgramChange { channel, program } => (
            channel,
            MidiKind::ProgramChange(program),
            1.0,
            None,
            Some(true),
        ),
    };

    // The Shift organ is a setting, not a binding: its events become the modifier the shared builder already knows.
    if let Some(organ) = shift
        && organ.matches(channel, kind)
    {
        let is_cc = matches!(kind, MidiKind::ControlChange(_));
        let event = if is_cc {
            let Some(event) =
                transition(pressed, "midi.shift".to_string(), level > 0.5, "midi.shift")
            else {
                return Vec::new();
            };
            event
        } else {
            ControlEvent::button("midi.shift", button_level.unwrap_or(false))
        };
        return vec![MidiControl {
            event,
            coalesce: false,
        }];
    }

    let Some((organ, action_text)) = find_binding(bindings, channel, kind) else {
        return Vec::new();
    };
    let action = Action::parse(&action_text);
    let is_relative = raw_cc.is_some()
        && matches!(
            action,
            Some(Action::BrowserStep | Action::BrowserPlaceStepByTurn)
        );
    if is_relative {
        let Some(value) = raw_cc else {
            return Vec::new();
        };
        let step = relative_delta(value);
        if step == 0 {
            return Vec::new();
        }
        return vec![MidiControl {
            event: ControlEvent::level(organ, step as f32),
            coalesce: false,
        }];
    }
    let is_level = action.is_some_and(|action| !action.discrete());
    match kind {
        MidiKind::ControlChange(_) | MidiKind::PitchBend if is_level => {
            vec![MidiControl {
                event: ControlEvent::level(organ, level.clamp(0.0, 1.0)),
                coalesce: true,
            }]
        }
        MidiKind::Note(_) | MidiKind::ProgramChange(_) => vec![MidiControl {
            event: ControlEvent::button(organ, button_level.unwrap_or(false)),
            coalesce: false,
        }],
        // A switch on a continuous controller: only the crossing of the middle is a press or a release.
        MidiKind::ControlChange(_) | MidiKind::PitchBend => {
            let Some(event) = transition(pressed, organ.clone(), level > 0.5, &organ) else {
                return Vec::new();
            };
            vec![MidiControl {
                event,
                coalesce: false,
            }]
        }
    }
}

/// The event for a switch on a continuous controller: emits the transition only, remembering the last state.
fn transition(
    pressed: &mut BTreeMap<String, bool>,
    key: String,
    now: bool,
    organ: &str,
) -> Option<ControlEvent> {
    let previous = pressed.get(&key).copied().unwrap_or(false);
    if previous == now {
        return None;
    }
    pressed.insert(key, now);
    Some(ControlEvent::button(organ, now))
}

/// The signed step of a relative encoder: centre 64 is still, 1..63 forward, 65..127 backward (two's complement).
#[must_use]
pub fn relative_delta(value: u8) -> i32 {
    match value {
        0 | 64 => 0,
        1..=63 => i32::from(value),
        65..=127 => i32::from(value) - 128,
        _ => 0,
    }
}

/// Finds the profile line for this message: the channel it came on first, then a line that names `any` channel.
fn find_binding(
    bindings: &BTreeMap<String, String>,
    channel: u8,
    kind: MidiKind,
) -> Option<(String, String)> {
    for candidate_channel in [Some(channel & 0x0f), None] {
        let organ = MidiOrgan {
            channel: candidate_channel,
            kind,
        };
        let name = organ.name();
        if let Some(action) = bindings.get(&name) {
            return Some((name, action.clone()));
        }
    }
    None
}

/// The colour palette a MIDI profile carries: how each colour reaches the wire.
pub fn palette_from_bindings(bindings: &BTreeMap<String, String>) -> BTreeMap<Colour, MidiColour> {
    let mut palette = BTreeMap::new();
    for (key, value) in bindings {
        if let Some(Ok((colour, patch))) = parse_palette_setting(key, value) {
            palette.insert(colour, patch);
        }
    }
    palette
}

/// The wire message for one lamp colour on one output organ.
///
/// The base organ supplies channel, kind and number; the palette entry shifts status/control and chooses the value.
/// Without a palette entry: `off` is 0 and every other colour is 127. A palette that pushes the number or status out
/// of range yields nothing, never a wrapped byte.
fn lamp_message(
    organ: &MidiOrgan,
    colour: Colour,
    palette: &BTreeMap<Colour, MidiColour>,
) -> Option<OutMessage> {
    let patch = palette.get(&colour).copied().unwrap_or_default();
    let value = patch
        .value
        .unwrap_or(if colour == Colour::Off { 0 } else { 127 });
    let base_channel = organ.channel?;
    match organ.kind {
        MidiKind::Note(note) => {
            let note = u8::try_from(i16::from(note) + patch.control_delta)
                .ok()
                .filter(|note| *note <= 127)?;
            let status =
                u8::try_from(0x90_i16 + i16::from(base_channel) + patch.status_delta).ok()?;
            match status & 0xf0 {
                0x80 => Some(OutMessage::NoteOff {
                    channel: status & 0x0f,
                    note,
                }),
                0x90 => Some(OutMessage::NoteOn {
                    channel: status & 0x0f,
                    note,
                    value,
                }),
                _ => None,
            }
        }
        MidiKind::ControlChange(controller) => {
            let controller = u8::try_from(i16::from(controller) + patch.control_delta)
                .ok()
                .filter(|controller| *controller <= 127)?;
            let status =
                u8::try_from(0xb0_i16 + i16::from(base_channel) + patch.status_delta).ok()?;
            if status & 0xf0 != 0xb0 {
                return None;
            }
            Some(OutMessage::ControlChange {
                channel: status & 0x0f,
                controller,
                value,
            })
        }
        MidiKind::PitchBend | MidiKind::ProgramChange(_) => None,
    }
}

/// The whole MIDI lamp frame from the profile rules and the program's state.
///
/// One lamp shows one event: `lamp_for` picks the heaviest rule that holds. A lamp with no holding rule is dark; a
/// blinking one is dark in the off half of its 250 ms cycle. Organ keys are the profile's short spelling
/// (`ch1.note.60`), and every rule's organ appears in the frame even when dark, so the caller can turn off what was
/// lit before.
pub fn lamp_frame(
    rules: &[Rule],
    palette: &BTreeMap<Colour, MidiColour>,
    state: &crate::DeckFactsShared,
    connected: bool,
    blink_on: bool,
) -> BTreeMap<String, OutMessage> {
    let organs: BTreeSet<&str> = rules.iter().map(|rule| rule.organ.as_str()).collect();
    let mut frame = BTreeMap::new();
    for organ in organs {
        let Some(parsed) = parse_lamp_organ(organ) else {
            continue;
        };
        let colour = match crate::lamp_for(rules, organ, state, connected) {
            Some((_colour, Blink::Blink)) if !blink_on => Colour::Off,
            Some((colour, _)) => colour,
            None => Colour::Off,
        };
        if let Some(message) = lamp_message(&parsed, colour, palette) {
            frame.insert(organ.to_string(), message);
        }
    }
    frame
}

/// Sends only the lamp messages that differ from the last frame and remembers what went out.
///
/// The first frame sends every rule's organ (usually dark) so a controller cannot keep lights from a previous run.
/// A failed send is returned at once and that organ is not remembered as sent; the caller may stop the lights while
/// the input keeps working. Organs that left the rules are forgotten.
pub fn send_lamp_changes<F>(
    last: &mut BTreeMap<String, OutMessage>,
    now: &BTreeMap<String, OutMessage>,
    mut send: F,
) -> Result<usize, String>
where
    F: FnMut(OutMessage) -> Result<(), String>,
{
    let mut sent = 0;
    for (organ, message) in now {
        if last.get(organ) == Some(message) {
            continue;
        }
        send(*message)?;
        last.insert(organ.clone(), *message);
        sent += 1;
    }
    last.retain(|organ, _| now.contains_key(organ));
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeckFactsShared;

    fn bindings(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(organ, action)| ((*organ).to_string(), (*action).to_string()))
            .collect()
    }

    #[test]
    fn a_cc_bound_to_a_fader_is_a_level_that_may_be_coalesced() {
        let map = bindings(&[("midi.ch1.cc.7", "channel_fader_a")]);
        let mut pressed = BTreeMap::new();
        let out = controls_for(
            MidiMessage::ControlChange {
                channel: 0,
                controller: 7,
                value: 64,
            },
            &map,
            None,
            &mut pressed,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].event.control, "midi.ch1.cc.7");
        assert!((out[0].event.value - 64.0 / 127.0).abs() < 1e-6);
        assert!(out[0].coalesce);
    }

    #[test]
    fn a_cc_bound_to_a_switch_fires_only_when_it_crosses_the_middle() {
        let map = bindings(&[("midi.ch1.cc.20", "deck_a.play")]);
        let mut pressed = BTreeMap::new();
        let send = |value, pressed: &mut BTreeMap<String, bool>| {
            controls_for(
                MidiMessage::ControlChange {
                    channel: 0,
                    controller: 20,
                    value,
                },
                &map,
                None,
                pressed,
            )
        };
        assert_eq!(
            send(10, &mut pressed).len(),
            0,
            "below the middle is silent"
        );
        let down = send(127, &mut pressed);
        assert_eq!(down.len(), 1);
        assert_eq!(down[0].event.control, "midi.ch1.cc.20");
        assert!(down[0].event.value > 0.5);
        assert_eq!(
            send(100, &mut pressed).len(),
            0,
            "still above the middle is not a second press"
        );
        let up = send(0, &mut pressed);
        assert_eq!(up.len(), 1);
        assert!(up[0].event.value <= 0.5);
    }

    #[test]
    fn a_cc_bound_to_the_browser_is_a_relative_encoder_with_signed_steps() {
        let map = bindings(&[("midi.ch1.cc.10", "browser_step")]);
        let mut pressed = BTreeMap::new();
        let step = |value, pressed: &mut BTreeMap<String, bool>| {
            controls_for(
                MidiMessage::ControlChange {
                    channel: 0,
                    controller: 10,
                    value,
                },
                &map,
                None,
                pressed,
            )
        };
        assert_eq!(step(1, &mut pressed)[0].event.value, 1.0);
        assert_eq!(step(65, &mut pressed)[0].event.value, -63.0);
        assert_eq!(step(127, &mut pressed)[0].event.value, -1.0);
        assert_eq!(step(64, &mut pressed).len(), 0, "the centre is still");
        assert!(
            !step(2, &mut pressed)[0].coalesce,
            "a step is never coalesced away"
        );
    }

    #[test]
    fn notes_are_presses_and_releases() {
        let map = bindings(&[("midi.ch2.note.60", "deck_b.cue")]);
        let mut pressed = BTreeMap::new();
        let down = controls_for(
            MidiMessage::NoteOn {
                channel: 1,
                note: 60,
                velocity: 100,
            },
            &map,
            None,
            &mut pressed,
        );
        assert_eq!(down[0].event.control, "midi.ch2.note.60");
        assert!(down[0].event.value > 0.5);
        let up = controls_for(
            MidiMessage::NoteOff {
                channel: 1,
                note: 60,
            },
            &map,
            None,
            &mut pressed,
        );
        assert!(up[0].event.value <= 0.5);
    }

    #[test]
    fn an_any_channel_line_answers_a_message_on_any_channel() {
        let map = bindings(&[("midi.any.note.36", "deck_a.play")]);
        let mut pressed = BTreeMap::new();
        let out = controls_for(
            MidiMessage::NoteOn {
                channel: 9,
                note: 36,
                velocity: 1,
            },
            &map,
            None,
            &mut pressed,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].event.control, "midi.any.note.36");
    }

    #[test]
    fn an_unbound_message_asks_for_nothing() {
        let map = bindings(&[("midi.ch1.cc.7", "channel_fader_a")]);
        let mut pressed = BTreeMap::new();
        assert!(
            controls_for(
                MidiMessage::ControlChange {
                    channel: 0,
                    controller: 8,
                    value: 100
                },
                &map,
                None,
                &mut pressed
            )
            .is_empty()
        );
    }

    #[test]
    fn the_shift_setting_turns_its_organ_into_the_modifier() {
        let map = bindings(&[("midi.shift", "midi.ch1.note.60")]);
        let shift = shift_organ(&map);
        assert!(shift.is_some());
        let mut pressed = BTreeMap::new();
        let down = controls_for(
            MidiMessage::NoteOn {
                channel: 0,
                note: 60,
                velocity: 127,
            },
            &map,
            shift,
            &mut pressed,
        );
        assert_eq!(down.len(), 1);
        assert_eq!(down[0].event.control, "midi.shift");
        assert!(down[0].event.value > 0.5);
        let up = controls_for(
            MidiMessage::NoteOff {
                channel: 0,
                note: 60,
            },
            &map,
            shift,
            &mut pressed,
        );
        assert_eq!(up[0].event.control, "midi.shift");
        assert!(up[0].event.value <= 0.5);
    }

    #[test]
    fn pitch_bend_is_a_level_from_zero_to_one_with_the_centre_halfway() {
        let map = bindings(&[("midi.ch1.pb", "deck_a.pitch")]);
        let mut pressed = BTreeMap::new();
        let centre = controls_for(
            MidiMessage::PitchBend {
                channel: 0,
                value: 0,
            },
            &map,
            None,
            &mut pressed,
        );
        assert!((centre[0].event.value - 0.5).abs() < 1e-3);
        let top = controls_for(
            MidiMessage::PitchBend {
                channel: 0,
                value: 8191,
            },
            &map,
            None,
            &mut pressed,
        );
        assert!((top[0].event.value - 1.0).abs() < 1e-4);
        assert!(top[0].coalesce);
    }

    #[test]
    fn the_shared_builder_turns_midi_controls_into_engine_commands() {
        use crate::{DeckFactsShared, F1Modifiers, f1_commands};
        let map = bindings(&[
            ("midi.ch1.note.60", "deck_a.play"),
            ("midi.ch1.cc.7", "channel_fader_a"),
            ("midi.ch1.cc.10", "browser_step"),
        ]);
        let state = DeckFactsShared::default();
        let mut pressed = BTreeMap::new();

        let play = controls_for(
            MidiMessage::NoteOn {
                channel: 0,
                note: 60,
                velocity: 127,
            },
            &map,
            None,
            &mut pressed,
        );
        assert_eq!(
            f1_commands(&play[0].event, &mut F1Modifiers::new(false), &state, &map),
            vec![dj_domain::DjCommand::Play {
                deck: dj_domain::DeckId::A,
                enabled: true
            }]
        );

        let fader = controls_for(
            MidiMessage::ControlChange {
                channel: 0,
                controller: 7,
                value: 64,
            },
            &map,
            None,
            &mut pressed,
        );
        let commands = f1_commands(&fader[0].event, &mut F1Modifiers::new(false), &state, &map);
        assert!(matches!(
            commands.first(),
            Some(dj_domain::DjCommand::SetChannelFader { position, .. })
                if (*position - 64.0 / 127.0).abs() < 1e-6
        ));

        let step = controls_for(
            MidiMessage::ControlChange {
                channel: 0,
                controller: 10,
                value: 1,
            },
            &map,
            None,
            &mut pressed,
        );
        assert_eq!(
            f1_commands(&step[0].event, &mut F1Modifiers::new(false), &state, &map),
            vec![dj_domain::DjCommand::BrowserStep { delta: 1 }]
        );
    }

    #[test]
    fn relative_delta_reads_both_halves() {
        assert_eq!(relative_delta(64), 0);
        assert_eq!(relative_delta(0), 0);
        assert_eq!(relative_delta(1), 1);
        assert_eq!(relative_delta(63), 63);
        assert_eq!(relative_delta(65), -63);
        assert_eq!(relative_delta(127), -1);
    }

    #[test]
    fn a_lamp_frame_lights_the_playing_note_and_goes_dark_when_stopped() {
        let rules = vec![Rule {
            organ: "ch1.note.60".to_string(),
            event: dj_controller_core::lighting::Event::Playing(0),
            colour: Colour::Green,
            mode: Blink::Steady,
        }];
        let palette = BTreeMap::new();
        let mut state = DeckFactsShared::default();
        let dark = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            dark.get("ch1.note.60"),
            Some(&OutMessage::NoteOn {
                channel: 0,
                note: 60,
                value: 0
            })
        );
        state.playing[0] = true;
        let lit = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            lit.get("ch1.note.60"),
            Some(&OutMessage::NoteOn {
                channel: 0,
                note: 60,
                value: 127
            })
        );
    }

    #[test]
    fn a_palette_changes_value_and_control_and_off_can_be_black_not_zero() {
        let mut palette = BTreeMap::new();
        palette.insert(
            Colour::Red,
            MidiColour {
                status_delta: 0,
                control_delta: 0,
                value: Some(5),
            },
        );
        palette.insert(
            Colour::Orange,
            MidiColour {
                status_delta: 0,
                control_delta: 36,
                value: Some(127),
            },
        );
        palette.insert(
            Colour::Off,
            MidiColour {
                status_delta: -16,
                control_delta: 0,
                value: None,
            },
        );
        let rules = vec![
            Rule {
                organ: "ch1.note.0".to_string(),
                event: dj_controller_core::lighting::Event::Playing(0),
                colour: Colour::Red,
                mode: Blink::Steady,
            },
            Rule {
                organ: "ch1.note.1".to_string(),
                event: dj_controller_core::lighting::Event::Playing(0),
                colour: Colour::Orange,
                mode: Blink::Steady,
            },
        ];
        let mut state = DeckFactsShared::default();
        state.playing[0] = true;
        let lit = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            lit.get("ch1.note.0"),
            Some(&OutMessage::NoteOn {
                channel: 0,
                note: 0,
                value: 5
            })
        );
        assert_eq!(
            lit.get("ch1.note.1"),
            Some(&OutMessage::NoteOn {
                channel: 0,
                note: 37,
                value: 127
            })
        );
        state.playing[0] = false;
        let dark = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            dark.get("ch1.note.0"),
            Some(&OutMessage::NoteOff {
                channel: 0,
                note: 0
            })
        );
    }

    #[test]
    fn a_blinking_rule_is_dark_in_the_off_half_of_its_cycle() {
        let rules = vec![Rule {
            organ: "ch1.cc.7".to_string(),
            event: dj_controller_core::lighting::Event::Playing(0),
            colour: Colour::Green,
            mode: Blink::Blink,
        }];
        let palette = BTreeMap::new();
        let mut state = DeckFactsShared::default();
        state.playing[0] = true;
        let on = lamp_frame(&rules, &palette, &state, true, true);
        let off = lamp_frame(&rules, &palette, &state, true, false);
        assert_eq!(
            on.get("ch1.cc.7"),
            Some(&OutMessage::ControlChange {
                channel: 0,
                controller: 7,
                value: 127
            })
        );
        assert_eq!(
            off.get("ch1.cc.7"),
            Some(&OutMessage::ControlChange {
                channel: 0,
                controller: 7,
                value: 0
            })
        );
    }

    #[test]
    fn the_heaviest_rule_wins_and_loop_uses_the_snapshot_fact() {
        let rules = vec![
            Rule {
                organ: "ch1.note.60".to_string(),
                event: dj_controller_core::lighting::Event::Playing(0),
                colour: Colour::Green,
                mode: Blink::Steady,
            },
            Rule {
                organ: "ch1.note.60".to_string(),
                event: dj_controller_core::lighting::Event::EndWarning(0),
                colour: Colour::Red,
                mode: Blink::Steady,
            },
            Rule {
                organ: "ch1.note.61".to_string(),
                event: dj_controller_core::lighting::Event::LoopActive(0),
                colour: Colour::Yellow,
                mode: Blink::Steady,
            },
        ];
        let palette = BTreeMap::new();
        let mut state = DeckFactsShared::default();
        state.playing[0] = true;
        state.end_warning[0] = true;
        state.active_loop[0] = true;
        let frame = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            frame.get("ch1.note.60"),
            Some(&OutMessage::NoteOn {
                channel: 0,
                note: 60,
                value: 127
            })
        );
        assert_eq!(
            frame.get("ch1.note.61"),
            Some(&OutMessage::NoteOn {
                channel: 0,
                note: 61,
                value: 127
            })
        );
    }

    #[test]
    fn a_profile_palette_parses_from_its_bindings() {
        let map = bindings(&[
            ("midi.lights.colours.red", "value:5"),
            ("midi.lights.ch1.note.60.playing_a", "red"),
        ]);
        let palette = palette_from_bindings(&map);
        assert_eq!(
            palette.get(&Colour::Red).and_then(|patch| patch.value),
            Some(5)
        );
    }

    #[test]
    fn lamp_changes_send_the_first_frame_only_what_changed_and_survive_a_failed_send() {
        let mut last = BTreeMap::new();
        let mut first = BTreeMap::new();
        first.insert(
            "ch1.note.60".to_string(),
            OutMessage::NoteOn {
                channel: 0,
                note: 60,
                value: 0,
            },
        );
        let mut sent = Vec::new();
        assert_eq!(
            send_lamp_changes(&mut last, &first, |message| {
                sent.push(message);
                Ok(())
            }),
            Ok(1)
        );
        assert_eq!(sent.len(), 1);
        // The same frame sends nothing.
        assert_eq!(
            send_lamp_changes(&mut last, &first, |_| {
                sent.push(OutMessage::NoteOff {
                    channel: 0,
                    note: 0,
                });
                Ok(())
            }),
            Ok(0)
        );
        // A changed value sends once; a failed send is returned and not remembered.
        let mut lit = first.clone();
        lit.insert(
            "ch1.note.60".to_string(),
            OutMessage::NoteOn {
                channel: 0,
                note: 60,
                value: 127,
            },
        );
        let error = send_lamp_changes(&mut last, &lit, |_| Err("port gone".to_string()));
        assert_eq!(error, Err("port gone".to_string()));
        assert_eq!(last.get("ch1.note.60"), first.get("ch1.note.60"));
        assert_eq!(
            send_lamp_changes(&mut last, &lit, |_| Ok(())),
            Ok(1),
            "the retry sends the changed value"
        );
    }
}
