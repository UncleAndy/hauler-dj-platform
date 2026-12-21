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
//! - a **directional action** (`browser_step`, `browser_place_step`, `deck_*.jog`) bound to a CC is a relative encoder:
//!   the low and high halves of the 7-bit value are negative and positive steps (centre 64 is still), and every step is
//!   sent; a jog also treats centre as the hand letting go;
//! - a **switch** bound to a CC triggers on the crossing of the half-way point, not on every value above it: a knob
//!   turned from 0 to 127 asks once, not sixty times.

use std::collections::{BTreeMap, BTreeSet};

use dj_controller_core::lighting::{
    Blink, Colour, Event, LightSetting, Rule, Setting, ValueEvent, ValueRule,
};
use dj_controller_core::midi::{
    MidiColour, MidiKind, MidiOrgan, SHIFT_SETTING, parse_lamp_organ, parse_palette_setting,
    parse_shift_organs,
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
    /// The deck a relative jog or its touch sensor belongs to, so the worker can turn ticks into
    /// a rate and keep a touched platter held.
    pub jog_deck: Option<u8>,
    /// `true` for the platter touch sensor, `false` for relative jog rotation.
    pub jog_touch: bool,
}

/// Profile settings that describe controller-local layers (`midi.layers`, `midi.layer_select`).
#[derive(Debug, Clone, Copy, Default)]
pub struct LayerSettings {
    /// Number of layers (1 means no layer switching).
    pub count: u8,
    /// The organ that cycles layers, if any.
    pub select: Option<MidiOrgan>,
}

/// Reads the layer settings from a profile.
#[must_use]
pub fn layers_from_bindings(bindings: &BTreeMap<String, String>) -> LayerSettings {
    let count = bindings
        .get("midi.layers")
        .and_then(|value| value.trim().parse::<u8>().ok())
        .filter(|count| (1..=8).contains(count))
        .unwrap_or(1);
    let select = bindings
        .get("midi.layer_select")
        .and_then(|value| MidiOrgan::parse(value.trim()));
    LayerSettings { count, select }
}

/// The bindings of one layer: layer-qualified keys lose their `layerN.` segment when they belong
/// to the active layer, and keys of other layers disappear. Global keys (palette, refresh, shift
/// and unqualified bindings) stay in every layer.
#[must_use]
pub fn bindings_for_layer(
    bindings: &BTreeMap<String, String>,
    layer: u8,
) -> BTreeMap<String, String> {
    let mut view = BTreeMap::new();
    for (key, value) in bindings {
        if key == "midi.layers" || key == "midi.layer_select" {
            continue;
        }
        if let Some(rest) = key.strip_prefix("midi.lights.layer") {
            if let Some((number, rest)) = rest.split_once('.')
                && number.parse::<u8>().ok() == Some(layer)
            {
                view.insert(format!("midi.lights.{rest}"), value.clone());
            }
            continue;
        }
        if let Some(rest) = key.strip_prefix("midi.layer") {
            if let Some((number, rest)) = rest.split_once('.')
                && number.parse::<u8>().ok() == Some(layer)
            {
                view.insert(format!("midi.{rest}"), value.clone());
            }
            continue;
        }
        view.insert(key.clone(), value.clone());
    }
    view
}

/// Whether an input message is a press of the layer selector (NoteOn or ProgramChange).
#[must_use]
pub fn layer_selector_pressed(message: MidiMessage, organ: &MidiOrgan) -> bool {
    let Some(channel) = organ.channel else {
        return false;
    };
    match (message, organ.kind) {
        (
            MidiMessage::NoteOn {
                channel: got,
                note,
                velocity,
            },
            MidiKind::Note(want),
        ) => got == channel && note == want && velocity > 0,
        (
            MidiMessage::ProgramChange {
                channel: got,
                program,
            },
            MidiKind::ProgramChange(want),
        ) => got == channel && program == want,
        _ => false,
    }
}

/// One 14-bit CC pair: the MSB organ carries the action, the LSB organ is its low seven bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair14 {
    /// Most significant byte (the bound CC).
    pub msb: MidiOrgan,
    /// Least significant byte.
    pub lsb: MidiOrgan,
}

/// Reads `midi.pair14.<lsb organ> = "midi.<msb organ>"` lines from a profile.
#[must_use]
pub fn pair14_from_bindings(bindings: &BTreeMap<String, String>) -> Vec<Pair14> {
    let mut pairs = Vec::new();
    for (key, value) in bindings {
        let Some(rest) = key.strip_prefix("midi.pair14.") else {
            continue;
        };
        let Some(lsb) = MidiOrgan::parse(&format!("midi.{rest}")) else {
            continue;
        };
        let Some(msb) = MidiOrgan::parse(value.trim()) else {
            continue;
        };
        if matches!(lsb.kind, MidiKind::ControlChange(_))
            && matches!(msb.kind, MidiKind::ControlChange(_))
            && lsb.channel.is_some()
            && lsb.channel == msb.channel
            && lsb != msb
        {
            pairs.push(Pair14 { msb, lsb });
        }
    }
    pairs
}

/// Turns a CC byte of a declared 14-bit pair into a level event once both halves are known.
#[must_use]
pub fn pair14_controls(
    message: MidiMessage,
    pairs: &[Pair14],
    state: &mut BTreeMap<String, (Option<u8>, Option<u8>)>,
) -> Vec<MidiControl> {
    let MidiMessage::ControlChange {
        channel,
        controller,
        value,
    } = message
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pair in pairs {
        let Some(pair_channel) = pair.msb.channel else {
            continue;
        };
        if pair_channel != channel {
            continue;
        }
        let (msb_controller, lsb_controller) = match (pair.msb.kind, pair.lsb.kind) {
            (MidiKind::ControlChange(msb), MidiKind::ControlChange(lsb)) => (msb, lsb),
            _ => continue,
        };
        let key = pair.msb.name();
        let entry = state.entry(key.clone()).or_insert((None, None));
        if controller == msb_controller {
            entry.0 = Some(value);
        } else if controller == lsb_controller {
            entry.1 = Some(value);
        } else {
            continue;
        }
        if let (Some(msb), Some(lsb)) = *entry {
            let fourteen = (u16::from(msb) << 7) | u16::from(lsb);
            out.push(MidiControl {
                event: ControlEvent::level(key, f32::from(fourteen) / 16_383.0),
                coalesce: true,
                jog_deck: None,
                jog_touch: false,
            });
        }
    }
    out
}

/// The Shift organs a profile names (`midi.shift = "midi.ch1.note.60, midi.ch1.cc.1"`).
#[must_use]
pub fn shift_organs(bindings: &BTreeMap<String, String>) -> Vec<MidiOrgan> {
    bindings
        .get(SHIFT_SETTING)
        .and_then(|value| parse_shift_organs(value))
        .unwrap_or_default()
}

/// Turns one MIDI message into the control event the profile asks for, or nothing when no line binds it.
///
/// `pressed` remembers the last state of every switch bound to a continuous controller, so crossing the middle fires
/// once; the caller keeps it for the life of the port.
pub fn controls_for(
    message: MidiMessage,
    bindings: &BTreeMap<String, String>,
    shift: &[MidiOrgan],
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
        // Clock, transport and song position are not profile organs: the bridge reads them, the controller ignores.
        MidiMessage::Clock
        | MidiMessage::Start
        | MidiMessage::Continue
        | MidiMessage::Stop
        | MidiMessage::SongPosition { .. } => return Vec::new(),
    };

    // The Shift organ(s) are a setting, not a binding: their events become the modifier the shared builder knows.
    if shift.iter().any(|organ| organ.matches(channel, kind)) {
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
            jog_deck: None,
            jog_touch: false,
        }];
    }

    let Some((organ, action_text)) = find_binding(bindings, channel, kind) else {
        return Vec::new();
    };
    let action = Action::parse(&action_text);
    let (jog_deck, jog_touch) = match action {
        Some(Action::DeckJog { deck }) => (Some(deck), false),
        Some(Action::DeckJogTouch { deck }) => (Some(deck), true),
        _ => (None, false),
    };
    let is_relative = raw_cc.is_some()
        && matches!(
            action,
            Some(Action::BrowserStep | Action::BrowserPlaceStepByTurn | Action::DeckJog { .. })
        );
    if is_relative {
        let Some(value) = raw_cc else {
            return Vec::new();
        };
        let step = relative_delta(value);
        if step == 0 {
            // A relative jog is held while it turns: centre on release tells the deck to let go.
            if jog_deck.is_some() && !jog_touch {
                return vec![MidiControl {
                    event: ControlEvent::level(organ, 0.0),
                    coalesce: false,
                    jog_deck,
                    jog_touch,
                }];
            }
            return Vec::new();
        }
        return vec![MidiControl {
            event: ControlEvent::level(organ, step as f32),
            coalesce: false,
            jog_deck,
            jog_touch,
        }];
    }
    let is_level = action.is_some_and(|action| !action.discrete());
    match kind {
        MidiKind::ControlChange(_) | MidiKind::PitchBend if is_level => {
            vec![MidiControl {
                event: ControlEvent::level(organ, level.clamp(0.0, 1.0)),
                coalesce: true,
                jog_deck,
                jog_touch,
            }]
        }
        MidiKind::Note(_) | MidiKind::ProgramChange(_) => vec![MidiControl {
            event: ControlEvent::button(organ, button_level.unwrap_or(false)),
            coalesce: false,
            jog_deck,
            jog_touch,
        }],
        // A switch on a continuous controller: only the crossing of the middle is a press or a release.
        MidiKind::ControlChange(_) | MidiKind::PitchBend => {
            let Some(event) = transition(pressed, organ.clone(), level > 0.5, &organ) else {
                return Vec::new();
            };
            vec![MidiControl {
                event,
                coalesce: false,
                jog_deck,
                jog_touch,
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

/// The profile's `midi.lights.refresh_ms` setting, or zero when the panel only needs changes.
#[must_use]
pub fn refresh_ms_from_bindings(bindings: &BTreeMap<String, String>) -> u64 {
    for (key, value) in bindings {
        if let Some(Ok(Setting::Light(LightSetting::RefreshMs(period)))) =
            Setting::parse(key, value)
        {
            return u64::from(period);
        }
    }
    0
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
    let patch = palette.get(&colour).cloned().unwrap_or_default();
    let value = patch
        .value
        .unwrap_or(if colour == Colour::Off { 0 } else { 127 });
    let base_channel = organ.channel?;
    if let Some(template) = &patch.sysex {
        let number = match organ.kind {
            MidiKind::Note(note) => note,
            MidiKind::ControlChange(controller) => controller,
            MidiKind::PitchBend | MidiKind::ProgramChange(_) => return None,
        };
        return template
            .render(base_channel, number, colour)
            .map(OutMessage::SysEx);
    }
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

/// The same eight hues `DeckPanel.qml` paints an unpainted cue with, in slot order.
const CUE_SLOT_RGB: [[u8; 3]; 8] = [
    [0xff, 0x4d, 0x4d],
    [0xff, 0x9f, 0x1a],
    [0x7c, 0xf0, 0x3d],
    [0x00, 0xe0, 0xc6],
    [0x3d, 0x9b, 0xff],
    [0xb0, 0x7b, 0xff],
    [0xff, 0x5c, 0xc8],
    [0xff, 0xff, 0xff],
];

/// Whether the profile's palette gives a controller more than an on/off lamp.
///
/// A palette with one shared non-off value is a monochrome panel: its pad colour cannot be seen by the controller, so
/// the rule's own colour is what goes on the wire. A palette that uses SysEx RGB templates, or maps the colours to
/// different values/controls, is a colour-capable pad and follows the cue's own colour.
fn palette_supports_colour(palette: &BTreeMap<Colour, MidiColour>) -> bool {
    let fallback = MidiColour::default();
    let mut first: Option<&MidiColour> = None;
    for colour in Colour::all() {
        if colour == Colour::Off {
            continue;
        }
        let patch = palette.get(&colour).unwrap_or(&fallback);
        if patch.sysex.is_some() {
            return true;
        }
        match first {
            None => first = Some(patch),
            Some(previous) if previous != patch => return true,
            _ => {}
        }
    }
    false
}

/// The palette colour closest to an RGB value; only colours the profile can actually put on the wire are considered.
fn nearest_palette_colour(rgb: [u8; 3], palette: &BTreeMap<Colour, MidiColour>) -> Colour {
    let distance = |colour: Colour| {
        let [red, green, blue] = colour.rgb();
        let dr = i64::from(rgb[0]) - i64::from(red);
        let dg = i64::from(rgb[1]) - i64::from(green);
        let db = i64::from(rgb[2]) - i64::from(blue);
        dr * dr + dg * dg + db * db
    };
    let mut candidates: Vec<Colour> = palette
        .keys()
        .copied()
        .filter(|colour| *colour != Colour::Off)
        .collect();
    if candidates.is_empty() {
        candidates = Colour::all()
            .into_iter()
            .filter(|colour| *colour != Colour::Off)
            .collect();
    }
    candidates
        .into_iter()
        .min_by_key(|colour| distance(*colour))
        .unwrap_or(Colour::White)
}

/// The colour a hotcue pad should show when the controller can take a colour: the cue's own colour, the loop's amber
/// over it, or the slot's hue for a cue the file never painted — the same precedence as the window's pads.
fn hotcue_pad_colour(
    state: &crate::DeckFactsShared,
    deck: u8,
    slot: u8,
    palette: &BTreeMap<Colour, MidiColour>,
) -> Option<Colour> {
    let deck = usize::from(deck).min(3);
    let slot = usize::from(slot).min(7);
    if state.loops[deck][slot] {
        return Some(nearest_palette_colour([0xff, 0xd4, 0x00], palette));
    }
    if !state.cues[deck][slot] {
        return None;
    }
    let rgb = state.cue_rgb[deck][slot];
    let rgb = if rgb == [0, 0, 0] {
        CUE_SLOT_RGB[slot]
    } else {
        rgb
    };
    Some(nearest_palette_colour(rgb, palette))
}

/// The whole MIDI lamp frame from the profile rules and the program's state.
///
/// One lamp shows one event: the heaviest rule that holds wins. A lamp with no holding rule is dark; a blinking one is
/// dark in the off half of its 250 ms cycle. Organ keys are the profile's short spelling (`ch1.note.60`), and every
/// rule's organ appears in the frame even when dark, so the caller can turn off what was lit before. On a colour-capable
/// palette a hotcue pad follows the cue's own colour, like the window's pads do.
pub fn lamp_frame(
    rules: &[Rule],
    palette: &BTreeMap<Colour, MidiColour>,
    state: &crate::DeckFactsShared,
    connected: bool,
    blink_on: bool,
) -> BTreeMap<String, OutMessage> {
    let organs: BTreeSet<&str> = rules.iter().map(|rule| rule.organ.as_str()).collect();
    let colourful = palette_supports_colour(palette);
    let mut frame = BTreeMap::new();
    for organ in organs {
        let Some(parsed) = parse_lamp_organ(organ) else {
            continue;
        };
        let winning = rules
            .iter()
            .filter(|rule| rule.organ == organ && crate::rule_holds(rule.event, state, connected))
            .max_by_key(|rule| rule.event.weight());
        let colour = match winning {
            None => Colour::Off,
            Some(rule) => {
                let base = match rule.event {
                    Event::Hotcue(deck, slot) if colourful => {
                        hotcue_pad_colour(state, deck, slot, palette).unwrap_or(rule.colour)
                    }
                    _ => rule.colour,
                };
                if rule.mode == Blink::Blink && !blink_on {
                    Colour::Off
                } else {
                    base
                }
            }
        };
        if let Some(message) = lamp_message(&parsed, colour, palette) {
            frame.insert(organ.to_string(), message);
        }
    }
    frame
}

/// The value lamps a profile carries (`midi.lights.<organ>.<position|vu>_<deck> = level`).
#[must_use]
pub fn value_rules(bindings: &BTreeMap<String, String>) -> Vec<ValueRule> {
    let mut rules = Vec::new();
    for (key, value) in bindings {
        if let Some(Ok(Setting::Value(rule))) = Setting::parse(key, value) {
            rules.push(rule);
        }
    }
    rules
}

/// The frame of value lamps: 0…1 becomes the 7-bit wire value 0…127; an organ missing its
/// channel or kind is skipped rather than sent on the wrong channel.
#[must_use]
pub fn value_frame(
    rules: &[ValueRule],
    state: &crate::DeckFactsShared,
) -> BTreeMap<String, OutMessage> {
    let mut frame = BTreeMap::new();
    for rule in rules {
        let Some(organ) = parse_lamp_organ(&rule.organ) else {
            continue;
        };
        let Some(channel) = organ.channel else {
            continue;
        };
        let value = match rule.event {
            ValueEvent::Position(deck) => state.position[usize::from(deck).min(3)],
            ValueEvent::Vu(deck) => state.vu[usize::from(deck).min(3)],
        };
        let value = (value.clamp(0.0, 1.0) * 127.0).round() as u8;
        let message = match organ.kind {
            MidiKind::Note(note) => OutMessage::NoteOn {
                channel,
                note,
                value,
            },
            MidiKind::ControlChange(controller) => OutMessage::ControlChange {
                channel,
                controller,
                value,
            },
            MidiKind::PitchBend | MidiKind::ProgramChange(_) => continue,
        };
        frame.insert(rule.organ.clone(), message);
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
        send(message.clone())?;
        last.insert(organ.clone(), message.clone());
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
            &[],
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
                &[],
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
                &[],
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
    fn a_cc_bound_to_a_jog_is_a_relative_encoder_and_centre_releases_the_hand() {
        let map = bindings(&[("midi.ch1.cc.34", "deck_a.jog")]);
        let state = DeckFactsShared::default();
        let mut pressed = BTreeMap::new();
        let cc = |value: u8, pressed: &mut BTreeMap<String, bool>| {
            controls_for(
                MidiMessage::ControlChange {
                    channel: 0,
                    controller: 34,
                    value,
                },
                &map,
                &[],
                pressed,
            )
        };
        let forward = cc(2, &mut pressed);
        assert_eq!(
            crate::f1_commands(
                &forward[0].event,
                &mut crate::F1Modifiers::new(false),
                &state,
                &map,
            ),
            vec![dj_domain::DjCommand::Hand {
                deck: dj_domain::DeckId::A,
                speed: 2.0 * crate::JOG_FRAMES_PER_TICK,
                held: true,
            }]
        );
        let backward = cc(127, &mut pressed);
        assert_eq!(
            crate::f1_commands(
                &backward[0].event,
                &mut crate::F1Modifiers::new(false),
                &state,
                &map,
            ),
            vec![dj_domain::DjCommand::Hand {
                deck: dj_domain::DeckId::A,
                speed: -crate::JOG_FRAMES_PER_TICK,
                held: true,
            }]
        );
        let release = cc(64, &mut pressed);
        assert_eq!(
            crate::f1_commands(
                &release[0].event,
                &mut crate::F1Modifiers::new(false),
                &state,
                &map,
            ),
            vec![dj_domain::DjCommand::Hand {
                deck: dj_domain::DeckId::A,
                speed: 0.0,
                held: false,
            }]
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
            &[],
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
            &[],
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
            &[],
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
                &[],
                &mut pressed
            )
            .is_empty()
        );
    }

    #[test]
    fn the_shift_setting_turns_its_organ_into_the_modifier() {
        let map = bindings(&[("midi.shift", "midi.ch1.note.60")]);
        let shift = shift_organs(&map);
        assert!(!shift.is_empty());
        let mut pressed = BTreeMap::new();
        let down = controls_for(
            MidiMessage::NoteOn {
                channel: 0,
                note: 60,
                velocity: 127,
            },
            &map,
            &shift,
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
            &shift,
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
            &[],
            &mut pressed,
        );
        assert!((centre[0].event.value - 0.5).abs() < 1e-3);
        let top = controls_for(
            MidiMessage::PitchBend {
                channel: 0,
                value: 8191,
            },
            &map,
            &[],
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
            &[],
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
            &[],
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
            &[],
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
                sysex: None,
            },
        );
        palette.insert(
            Colour::Orange,
            MidiColour {
                status_delta: 0,
                control_delta: 36,
                value: Some(127),
                sysex: None,
            },
        );
        palette.insert(
            Colour::Off,
            MidiColour {
                status_delta: -16,
                control_delta: 0,
                value: None,
                sysex: None,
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
    fn a_colour_palette_lights_a_hotcue_pad_in_the_cue_colour() {
        let mut palette = BTreeMap::new();
        let sysex = MidiColour::parse("sysex:f0 00 20 29 02 18 0b {control} {r} {g} {b} f7")
            .unwrap_or_else(|why| panic!("{why}"));
        for colour in Colour::all() {
            palette.insert(colour, sysex.clone());
        }
        let rules = vec![Rule {
            organ: "ch1.note.43".to_string(),
            event: Event::Hotcue(0, 0),
            colour: Colour::Yellow,
            mode: Blink::Steady,
        }];
        let mut state = DeckFactsShared::default();
        state.cues[0][0] = true;
        state.cue_rgb[0][0] = [0x00, 0x00, 0xff];
        let frame = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            frame.get("ch1.note.43"),
            Some(&OutMessage::SysEx(vec![
                0xf0, 0x00, 0x20, 0x29, 0x02, 0x18, 0x0b, 43, 0, 0, 0x7f, 0xf7
            ]))
        );
        state.cue_rgb[0][0] = [0, 0, 0];
        let fallback = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            fallback.get("ch1.note.43"),
            Some(&OutMessage::SysEx(vec![
                0xf0, 0x00, 0x20, 0x29, 0x02, 0x18, 0x0b, 43, 0x7f, 0x33, 0x33, 0xf7
            ]))
        );
    }

    #[test]
    fn a_monochrome_palette_keeps_the_rule_colour() {
        let mut palette = BTreeMap::new();
        for colour in Colour::all() {
            let value = if colour == Colour::Off { 0 } else { 1 };
            palette.insert(
                colour,
                MidiColour {
                    value: Some(value),
                    ..MidiColour::default()
                },
            );
        }
        let rules = vec![Rule {
            organ: "ch1.note.43".to_string(),
            event: Event::Hotcue(0, 0),
            colour: Colour::Yellow,
            mode: Blink::Steady,
        }];
        let mut state = DeckFactsShared::default();
        state.cues[0][0] = true;
        state.cue_rgb[0][0] = [0xff, 0x00, 0x00];
        let frame = lamp_frame(&rules, &palette, &state, true, true);
        assert_eq!(
            frame.get("ch1.note.43"),
            Some(&OutMessage::NoteOn {
                channel: 0,
                note: 43,
                value: 1
            })
        );
    }

    #[test]
    fn a_refresh_period_is_read_from_the_profile() {
        let map = bindings(&[
            ("midi.lights.refresh_ms", "300"),
            ("midi.ch1.note.60", "deck_a.play"),
        ]);
        assert_eq!(refresh_ms_from_bindings(&map), 300);
        assert_eq!(refresh_ms_from_bindings(&bindings(&[])), 0);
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

    #[test]
    fn a_sysex_palette_reaches_the_wire_through_lamp_message() {
        let palette = palette_from_bindings(&bindings(&[(
            "midi.lights.colours.red",
            "sysex:f0 00 20 29 02 18 0b {control} {r} {g} {b} f7",
        )]));
        let organ = match parse_lamp_organ("ch1.note.43") {
            Some(organ) => organ,
            None => panic!("ch1.note.43 is a lamp organ"),
        };
        assert_eq!(
            lamp_message(&organ, Colour::Red, &palette),
            Some(OutMessage::SysEx(vec![
                0xf0, 0x00, 0x20, 0x29, 0x02, 0x18, 0x0b, 43, 0x7f, 0, 0, 0xf7
            ]))
        );
    }

    #[test]
    fn layers_strip_only_the_active_layer_and_keep_global_keys() {
        let map = bindings(&[
            ("midi.layers", "2"),
            ("midi.layer_select", "midi.ch1.note.0"),
            ("midi.layer0.ch1.note.43", "deck_a.hotcue_1"),
            ("midi.layer1.ch1.note.43", "deck_a.hotcue_7"),
            ("midi.lights.layer0.ch1.note.43.hotcue_1_a", "red"),
            ("midi.lights.layer1.ch1.note.43.hotcue_7_a", "green"),
            ("midi.lights.colours.red", "value:1"),
        ]);
        let settings = layers_from_bindings(&map);
        assert_eq!(settings.count, 2);
        let zero = bindings_for_layer(&map, 0);
        assert_eq!(
            zero.get("midi.ch1.note.43").map(String::as_str),
            Some("deck_a.hotcue_1")
        );
        assert_eq!(
            zero.get("midi.lights.ch1.note.43.hotcue_1_a")
                .map(String::as_str),
            Some("red")
        );
        assert_eq!(
            zero.get("midi.lights.colours.red").map(String::as_str),
            Some("value:1")
        );
        assert!(!zero.contains_key("midi.layer_select"));
        let one = bindings_for_layer(&map, 1);
        assert_eq!(
            one.get("midi.ch1.note.43").map(String::as_str),
            Some("deck_a.hotcue_7")
        );
        assert_eq!(
            one.get("midi.lights.ch1.note.43.hotcue_7_a")
                .map(String::as_str),
            Some("green")
        );
    }

    #[test]
    fn value_lamps_map_position_and_vu_to_seven_bits() {
        let rules = value_rules(&bindings(&[("midi.lights.ch1.cc.2.position_a", "level")]));
        let mut state = crate::DeckFactsShared::default();
        state.position[0] = 0.5;
        let frame = value_frame(&rules, &state);
        assert_eq!(
            frame.get("ch1.cc.2"),
            Some(&OutMessage::ControlChange {
                channel: 0,
                controller: 2,
                value: 64,
            })
        );
    }

    #[test]
    fn a_14_bit_cc_pair_combines_its_two_halves() {
        let map = bindings(&[
            ("midi.ch1.cc.1", "channel_fader_a"),
            ("midi.pair14.ch1.cc.33", "midi.ch1.cc.1"),
        ]);
        let pairs = pair14_from_bindings(&map);
        assert_eq!(pairs.len(), 1);
        let mut state = BTreeMap::new();
        let lsb = pair14_controls(
            MidiMessage::ControlChange {
                channel: 0,
                controller: 33,
                value: 64,
            },
            &pairs,
            &mut state,
        );
        assert!(lsb.is_empty());
        let both = pair14_controls(
            MidiMessage::ControlChange {
                channel: 0,
                controller: 1,
                value: 64,
            },
            &pairs,
            &mut state,
        );
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].event.control, "midi.ch1.cc.1");
        assert!((both[0].event.value - 0.5).abs() < 0.01);
        assert!(both[0].coalesce);
    }
}
