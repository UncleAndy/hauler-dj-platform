//! The controller service.
//!
//! A separate process on purpose (ADR-0006): USB work must not share a thread with the audio callback, and restarting
//! the window must not cost the controller. It reads; it does not write. The screens and the motors are later, and the
//! motors are behind a decision that has not been made.
//!
//! `--replay` closes the other half of the path: a file of control events goes through the binding table into the
//! engine, as the same commands a hand would send. That is how the path is tested without a device — the driver's own
//! bytes are the only part a controller adds.
//!
//! **Off by default.** The setting `controller.enabled` in `config.toml` decides whether the service does anything at
//! all; while it is off — which is what a fresh install has — this program says so and exits successfully, so the
//! program behaves exactly as it did before controllers existed.
//!
//! ```text
//! dj-controller --status              what the setting says and what is plugged in
//! dj-controller --list                every HID node this system has, marking ours
//! dj-controller --capture out.txt     read reports into a file, nothing sent to the device
//! dj-controller --replay events.txt --engine <endpoint>
//!                                     turn control events into engine commands
//! ```
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use std::fs::File;
use std::io::{BufWriter, Write};
use std::process::ExitCode;

use dj_bridge::{ClientMessage, ServerMessage};
use dj_controller_core::{ControlEvent, Driver, Mapping, PitchFader};
use dj_controller_s4mk3::{NAME, PRODUCT, S4Mk3, VENDOR};
use dj_hid::write::ReportSink;
use dj_hid::{DeviceInfo, HidTransport, Transport};

mod midi;

/// One controller family this build can claim: its identity on the bus, and whether it drives decks.
///
/// The settings name devices by these sections (`[controller.s4mk3]`, `[controller.f1]`, …), and the service starts
/// one worker per family whose section is present. `drives_decks` is the family allowed to tell the window a deck
/// panel is here: the transport buttons fold away while a deck-driving controller is alive, and a mixer (Z1) or a
/// pad bank (F1) must never fold them by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// Native Instruments Traktor Kontrol S4 MK3.
    S4Mk3,
    /// Native Instruments Traktor Kontrol Z1 — a two-channel mixer.
    Z1,
    /// Native Instruments Traktor Kontrol F1 — sixteen RGB pads, four knobs, four faders, an encoder.
    F1,
    /// Any MIDI controller: not a HID family, so it has no VID/PID; its organs come from the profile.
    Midi,
}

impl Family {
    /// The vendor every Traktor Kontrol family shares.
    const VENDOR: u16 = 0x17cc;

    /// Every family this build knows, in the order the settings' sections are written.
    const ALL: [Family; 3] = [Family::S4Mk3, Family::Z1, Family::F1];

    /// The name the settings' section uses (the `family` of `--capture --family <name>`).
    #[must_use]
    fn name(self) -> &'static str {
        match self {
            Self::S4Mk3 => "s4mk3",
            Self::Z1 => "z1",
            Self::F1 => "f1",
            Self::Midi => "midi",
        }
    }

    /// The product id the family's HID node carries; the vendor is `Family::VENDOR`.
    #[must_use]
    fn product(self) -> u16 {
        match self {
            Self::S4Mk3 => 0x1720,
            Self::Z1 => 0x1210,
            Self::F1 => 0x1120,
            Self::Midi => 0,
        }
    }

    /// The family behind a settings name, or `None` if this build does not claim it yet.
    ///
    /// The X1 has no entry here on purpose: its transport (HID or MIDI) is decided by the probe on the living
    /// hardware, and until then a settings section of `x1` names a family the service honestly cannot read.
    #[must_use]
    fn by_name(name: &str) -> Option<Self> {
        match name {
            "s4mk3" => Some(Self::S4Mk3),
            "z1" => Some(Self::Z1),
            "f1" => Some(Self::F1),
            "midi" => Some(Self::Midi),
            _ => None,
        }
    }
}

/// The nodes a registered instance may use: the ones its physical path names, or every node of its family when the
/// instance is the family's only one (validation guarantees the family appears once when `physical` is absent, so a
/// lone instance can never argue over two hands).
fn pick_instance_nodes<'a>(
    devices: &'a [DeviceInfo],
    instance: &dj_config::Device,
) -> Result<Vec<&'a DeviceInfo>, String> {
    let Some(family) = Family::by_name(instance.family.name()) else {
        return Err(format!(
            "{}: the family {} has no driver in this build",
            instance.name,
            instance.family.name()
        ));
    };
    let ours: Vec<&DeviceInfo> = devices
        .iter()
        .filter(|device| device.is(Family::VENDOR, family.product()))
        .collect();
    match instance.physical.as_deref() {
        Some(wanted) => {
            let picked: Vec<&DeviceInfo> = ours
                .iter()
                .copied()
                .filter(|device| device.physical.as_deref() == Some(wanted))
                .collect();
            if picked.is_empty() {
                Err(format!(
                    "{} ({}): no {} node at {wanted} is plugged in",
                    instance.name,
                    family.name(),
                    family.name()
                ))
            } else {
                Ok(picked)
            }
        }
        None => Ok(ours),
    }
}

/// The families that have a registered device — the devices this run should serve, one worker per instance.
fn device_plans(config: &dj_config::ControllerSettings) -> Vec<Family> {
    config
        .devices()
        .iter()
        .filter(|device| device.enabled)
        .filter_map(|device| Family::by_name(device.family.name()))
        .collect()
}

#[cfg(test)]
mod family_tests {
    use super::*;

    #[test]
    fn every_known_family_round_trips_through_its_section_name() {
        for family in Family::ALL {
            let name = family.name();
            assert_eq!(Family::by_name(name), Some(family), "{name}");
        }
        assert_eq!(
            Family::by_name("x1"),
            None,
            "the X1 waits for its transport probe"
        );
    }

    #[test]
    fn the_families_are_told_apart_by_their_product_ids() {
        let mut ids: Vec<u16> = Family::ALL.iter().map(|family| family.product()).collect();
        ids.dedup();
        assert_eq!(ids.len(), Family::ALL.len());
    }

    #[test]
    fn capture_picks_the_node_of_the_family_the_argument_names() {
        let s4 =
            DeviceInfo::from_parts(0x17cc, 0x1720, b"/dev/hidraw3".to_vec(), Some("S4 MK3"), 3);
        let f1 = DeviceInfo::from_parts(0x17cc, 0x1120, b"/dev/hidraw8".to_vec(), Some("F1"), 1);
        let stranger = DeviceInfo::from_parts(0x1234, 0x5678, b"/dev/hidraw9".to_vec(), None, 0);
        let devices = [s4, f1, stranger];
        let picked = devices
            .iter()
            .find(|device| device.is(Family::VENDOR, Family::F1.product()));
        assert_eq!(picked.map(|device| device.product), Some(0x1120));
        let picked = devices
            .iter()
            .find(|device| device.is(Family::VENDOR, Family::S4Mk3.product()));
        assert_eq!(picked.map(|device| device.product), Some(0x1720));
        assert!(
            devices
                .iter()
                .all(|device| !device.is(Family::VENDOR, Family::Z1.product())),
            "no Z1 node here"
        );
    }

    #[test]
    fn an_instance_takes_the_nodes_its_physical_path_names() {
        let mut f1a =
            DeviceInfo::from_parts(0x17cc, 0x1120, b"/dev/hidraw8".to_vec(), Some("F1"), 1);
        f1a.physical = Some("usb-0000:00:14.0-8/input0".to_string());
        let mut f1b =
            DeviceInfo::from_parts(0x17cc, 0x1120, b"/dev/hidraw9".to_vec(), Some("F1"), 1);
        f1b.physical = Some("usb-0000:00:14.0-9/input0".to_string());
        let nodes = [f1a, f1b];
        let left = dj_config::Device {
            name: "f1-left".to_string(),
            family: dj_config::DeviceFamily::F1,
            physical: Some("usb-0000:00:14.0-8/input0".to_string()),
            profile: None,
            enabled: true,
        };
        let picked = pick_instance_nodes(&nodes, &left).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].path.display().to_string(), "/dev/hidraw8");
        // The family's only instance without a physical path takes every node of its family.
        let solo = dj_config::Device {
            name: "f1".to_string(),
            family: dj_config::DeviceFamily::F1,
            physical: None,
            profile: None,
            enabled: true,
        };
        let picked = pick_instance_nodes(&nodes, &solo).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(picked.len(), 2);
        // A path that is not plugged in is an error, never a silent empty hand.
        let missing = dj_config::Device {
            name: "f1-away".to_string(),
            family: dj_config::DeviceFamily::F1,
            physical: Some("usb-0000:00:14.0-7/input0".to_string()),
            profile: None,
            enabled: true,
        };
        assert!(pick_instance_nodes(&nodes, &missing).is_err());
    }

    #[test]
    fn plans_name_the_families_the_devices_claim() {
        let mut config = dj_config::Config::default();
        config.controller.enabled = true;
        config.controller.devices.push(dj_config::Device {
            name: "s4mk3".to_string(),
            family: dj_config::DeviceFamily::S4Mk3,
            physical: None,
            profile: None,
            enabled: true,
        });
        config.controller.devices.push(dj_config::Device {
            name: "f1".to_string(),
            family: dj_config::DeviceFamily::F1,
            physical: None,
            profile: None,
            enabled: true,
        });
        let plans = device_plans(&config.controller);
        assert_eq!(
            plans.iter().map(|family| family.name()).collect::<Vec<_>>(),
            vec!["s4mk3", "f1"]
        );
    }
}

const USAGE: &str = "dj-controller --status [--family <s4mk3|z1|f1>] | --list | --capture <file> [--reports <n>] [--family <s4mk3|z1|f1>] | --replay <file> [--engine <endpoint>] | --screen-preview <file.ppm> [--panel left|right] | --lights-sweep [--from N] [--to M] [--colour C] [--interval MS] [--body-only] [--send] | --lights-map <file> [--from N] [--to M] [--colour C] [--send] | --lights-colours <byte> --colours 4,8,12 [--interval MS] [--send] | --lights-demo [--interval MS] [--send] | --lights-show --engine <endpoint> | --lights-fill <code> [--send] | --lights-night [--rest <code>] [--send] | --lights-bright <byte> [--colour N] [--rounds N] [--send] | --lights-colour-walk [<byte>|left|right|all] [--shift] [--interval MS] [--send] | --lights-pick [<byte>|left|right|all] [--out <file>] [--interval MS] [--send] | --screen-from --engine <endpoint> --out <file.ppm> [--panel left|right] | --screen-send [--engine <endpoint>] [--panel left|right] | --screen-off | --screens-driver [--check] | --farewell | --farewell-preview <file.ppm> | --lights-off | --ring-probe | --serve --engine <endpoint> | --inputs-watch [--seconds N] | --node-rates [--seconds N] | --wheel-init [--seconds N] | --inputs-learn [--out <file>] [--inputs <file>] | --pads-probe | --pads-colour <rrggbb> [--pads-seconds N] | --pads-walk [--pads-seconds N] | --pads-ramp <rrggbb> | --pads-ramp-walk | --pad-set <pad>:<rrggbb> … | --devices | --midi-ports | --midi-listen [--port <name>] [--seconds N] | --midi-send <organ> <value> [--port <name>] | --organs [--family <s4mk3|f1|midi>] | --profile <list|show|copy|remove> --family <name> [--name <profile>] [--new-name <profile>] | --device <add|rename|remove|set-profile|set-enabled|list> [--name <device>] [--new-name <device>] [--family <s4mk3|z1|f1|x1>] [--physical <path>] [--with-profile <profile>] [--enabled true|false] [--settings <file>]";

/// The F1's input worker: a second source of commands, kept apart from the S4's loop on purpose.
///
/// The F1 is a pad bank, not a deck panel: it never declares the panel's presence (the window's transport buttons
/// stay put), and it owns no pitch-fader state of its own — its pads ask about the decks (cues, loops), its faders
/// and play keys say where the decks and the mix should go, and its knobs reach for the headphone and master buses.
/// What every organ asks is the device's profile (`f1.grid1 = "deck_a.hotcue_1"`), not this function: the mapping is
/// data (owner's request, 28.11) and this function only turns a bound action into the engine's command.
fn deck_id(index: u8) -> dj_domain::DeckId {
    match index {
        1 => dj_domain::DeckId::B,
        2 => dj_domain::DeckId::C,
        3 => dj_domain::DeckId::D,
        _ => dj_domain::DeckId::A,
    }
}

/// What a bound pad asks, by what the deck holds (the same rule the S4 pads live by).
fn f1_hotcue_command(
    deck: dj_domain::DeckId,
    slot: u8,
    store: bool,
    state: &DeckFactsShared,
) -> Option<dj_domain::DjCommand> {
    let index = deck_index(deck);
    let slot_index = slot.saturating_sub(1);
    if store {
        return Some(dj_domain::DjCommand::Cue {
            deck,
            action: dj_domain::CueAction::Set(slot_index),
        });
    }
    if state.cues[index][usize::from(slot_index)] || state.loops[index][usize::from(slot_index)] {
        Some(dj_domain::DjCommand::Cue {
            deck,
            action: dj_domain::CueAction::Jump(slot_index),
        })
    } else if state.active_loop[index] {
        Some(dj_domain::DjCommand::SetPadLoop {
            deck,
            slot: slot_index,
        })
    } else {
        Some(dj_domain::DjCommand::Cue {
            deck,
            action: dj_domain::CueAction::Set(slot_index),
        })
    }
}

/// Shift as the profile wants it: down while held, or held down by the lock until the next press.
///
/// The lock is a line of the profile (`f1.modes.shift_lock = on`), so it belongs to the instrument: a DJ working a
/// modifier chord with one hand sets it on that controller and not on the other. `down` is the key's own position,
/// which is what tells a fresh press from the one that is already holding Shift down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct F1Modifiers {
    shift: bool,
    down: bool,
    lock: bool,
}

impl F1Modifiers {
    fn new(lock: bool) -> Self {
        Self {
            shift: false,
            down: false,
            lock,
        }
    }

    /// The Shift key changed: with the lock on, one press holds it down and the next lets it go.
    fn shift_key(&mut self, pressed: bool) {
        if pressed && !self.down {
            self.shift = if self.lock { !self.shift } else { true };
        }
        if !pressed && !self.lock {
            self.shift = false;
        }
        self.down = pressed;
    }
}

/// Source frames one relative jog tick moves: a DDJ-class platter is 720 ticks a turn, and one
/// turn at 33⅓ rpm is 1.8 seconds of 48 kHz material — `48000 * 1.8 / 720 = 120` frames a tick.
/// The worker turns ticks per second into a hand speed, so a half turn moves half a turn of audio.
const JOG_FRAMES_PER_TICK: f64 = 120.0;

fn f1_commands(
    event: &dj_controller_core::ControlEvent,
    modifiers: &mut F1Modifiers,
    state: &DeckFactsShared,
    bindings: &std::collections::BTreeMap<String, String>,
) -> Vec<dj_domain::DjCommand> {
    let control = event.control.as_str();
    let mut commands = Vec::with_capacity(1);
    // Shift is a modifier, not a bound organ: a profile may bind "f1.shift+grid9" to something of its own, and that
    // binding wins while Shift is down; without one the press keeps the plain store rule below.
    // The family is part of the organ's name (`f1.grid1`, `s4mk3.panel.view`): one command builder serves every panel,
    // so a profile line means the same thing whichever controller wrote it (owner's instruction, 29.11).
    let (family, rest) = control.split_once('.').unwrap_or(("", control));
    if rest == "shift" {
        modifiers.shift_key(event.value > 0.5);
        return commands;
    }
    let shifted = modifiers.shift && !family.is_empty();
    let spelling = if shifted {
        bindings
            .get(&format!("{family}.shift+{rest}"))
            .or_else(|| bindings.get(control))
    } else {
        bindings.get(control)
    };
    let Some(spelling) = spelling else {
        if event.value > 0.5 {
            println!("dj-controller: {control} is not bound yet; nothing asked for");
        }
        return commands;
    };
    let Some(action) = dj_controller_core::Action::parse(spelling) else {
        // Verified when the profile was loaded; reaching here would be a bug in the profile library, and silence
        // would be worse than saying it.
        println!("dj-controller: {control} asks for {spelling:?}, which this build cannot do");
        return commands;
    };
    match action {
        // The transport goes to the deck the binding names; only the press asks, the release is nothing.
        dj_controller_core::Action::DeckPlay { deck } if event.value > 0.5 => {
            let deck = deck_id(deck);
            let index = deck_index(deck);
            commands.push(dj_domain::DjCommand::Play {
                deck,
                enabled: !state.playing[index],
            });
        }
        // A pad follows what the deck holds; shift turns it into the plain store.
        dj_controller_core::Action::Hotcue { deck, slot } if event.value > 0.5 => {
            if let Some(command) = f1_hotcue_command(deck_id(deck), slot, modifiers.shift, state) {
                commands.push(command);
            }
        }
        // The faders are channel faders: the level a hand rides during a mix.
        dj_controller_core::Action::ChannelFader { channel } => {
            commands.push(dj_domain::DjCommand::SetChannelFader {
                deck: deck_id(channel),
                position: event.value,
            });
        }
        // The knobs reach for the headphone and master buses.
        dj_controller_core::Action::CueGain => {
            commands.push(dj_domain::DjCommand::SetCueGain {
                linear_gain: event.value,
            });
        }
        dj_controller_core::Action::CueMix => {
            commands.push(dj_domain::DjCommand::SetCueMix { mix: event.value });
        }
        dj_controller_core::Action::MasterGain => {
            commands.push(dj_domain::DjCommand::SetMasterGain {
                linear_gain: event.value,
            });
        }
        // The browser: one row per twist, and the push asks for the opposite of what the window shows.
        dj_controller_core::Action::BrowserStep => {
            // The step comes from the driver as the distance the hand turned, already signed: one detent is one row, and
            // a flick of several detents is several rows, in the direction of that flick.
            let step = event.value.round() as i32;
            if step != 0 {
                commands.push(dj_domain::DjCommand::BrowserStep { delta: step });
            }
        }
        // The deck's own keys: each one asks the engine for what the S4's panel asks for with the same key, so a profile
        // can put any of them on any controller (owner's request, 29.11).
        dj_controller_core::Action::DeckCue { deck } if event.value > 0.5 => {
            let index = usize::from(deck);
            let action = if state.cues[index][0] || state.loops[index][0] {
                dj_domain::CueAction::Jump(0)
            } else {
                dj_domain::CueAction::Set(0)
            };
            commands.push(dj_domain::DjCommand::Cue {
                deck: deck_id(deck),
                action,
            });
        }
        dj_controller_core::Action::DeckSync { deck } if event.value > 0.5 => {
            let index = usize::from(deck);
            let mode = if state.synced.get(index).copied().unwrap_or(false) {
                dj_domain::SyncMode::Off
            } else {
                dj_domain::SyncMode::Beat
            };
            commands.push(dj_domain::DjCommand::Sync {
                deck: deck_id(deck),
                mode,
            });
        }
        dj_controller_core::Action::DeckMaster { deck } if event.value > 0.5 => {
            commands.push(dj_domain::DjCommand::Master {
                deck: deck_id(deck),
            });
        }
        dj_controller_core::Action::DeckReverse { deck } if event.value > 0.5 => {
            let index = usize::from(deck);
            commands.push(dj_domain::DjCommand::SetReverse {
                deck: deck_id(deck),
                enabled: !state.reversed.get(index).copied().unwrap_or(false),
            });
        }
        dj_controller_core::Action::DeckSlip { deck } if event.value > 0.5 => {
            let index = usize::from(deck);
            commands.push(dj_domain::DjCommand::SetSlip {
                deck: deck_id(deck),
                enabled: !state.slipped.get(index).copied().unwrap_or(false),
            });
        }
        dj_controller_core::Action::DeckLoop { deck } if event.value > 0.5 => {
            commands.push(dj_domain::DjCommand::LoopPress {
                deck: deck_id(deck),
            });
        }
        dj_controller_core::Action::DeckBeatJump { deck, forward } if event.value > 0.5 => {
            // Four beats is the jump the panel's own keys take when nothing says otherwise.
            let beats = if forward { 4.0 } else { -4.0 };
            commands.push(dj_domain::DjCommand::BeatJump {
                deck: deck_id(deck),
                beats,
                quantize: true,
            });
        }
        dj_controller_core::Action::DeckPadLoop { deck, slot } if event.value > 0.5 => {
            commands.push(dj_domain::DjCommand::SetPadLoop {
                deck: deck_id(deck),
                slot,
            });
        }
        dj_controller_core::Action::DeckLoad { deck } if event.value > 0.5 => {
            if let Some(path) = state.browser_cursor.clone() {
                commands.push(dj_domain::DjCommand::Load {
                    deck: deck_id(deck),
                    path,
                });
            }
        }
        dj_controller_core::Action::DeckNudge { deck, forward } if event.value > 0.5 => {
            commands.push(dj_domain::DjCommand::Nudge {
                deck: deck_id(deck),
                amount: if forward { 0.5 } else { -0.5 },
            });
        }
        // The jog wheel is a hand on the record: relative ticks set its speed, and centre (zero)
        // is the release. The engine releases a silent hand by itself after a quarter of a second,
        // so a missed release cannot leave a deck held for ever.
        dj_controller_core::Action::DeckJog { deck } => {
            // The worker turns relative steps into ticks per second, so the deck moves by the
            // rotation rather than by how fast the mouse events happened to arrive.
            let tick_rate = f64::from(event.value);
            if tick_rate == 0.0 {
                commands.push(dj_domain::DjCommand::Hand {
                    deck: deck_id(deck),
                    speed: 0.0,
                    held: false,
                });
            } else {
                commands.push(dj_domain::DjCommand::Hand {
                    deck: deck_id(deck),
                    speed: tick_rate * JOG_FRAMES_PER_TICK,
                    held: true,
                });
            }
        }
        // The platter's touch sensor stops the motor while the hand rests on the top and lets it
        // carry on when the hand lifts, even if the platter did not move.
        dj_controller_core::Action::DeckJogTouch { deck } => {
            commands.push(dj_domain::DjCommand::Hand {
                deck: deck_id(deck),
                speed: 0.0,
                held: event.value > 0.5,
            });
        }
        dj_controller_core::Action::ChannelCue { channel } if event.value > 0.5 => {
            let index = usize::from(channel);
            commands.push(dj_domain::DjCommand::SetChannelCue {
                deck: deck_id(channel),
                on: !state.monitoring.get(index).copied().unwrap_or(false),
            });
        }
        dj_controller_core::Action::BrowserPlaceStep { down } if event.value > 0.5 => {
            commands.push(dj_domain::DjCommand::BrowserPlaceStep {
                delta: if down { 1 } else { -1 },
            });
        }
        dj_controller_core::Action::BrowserPlaceToggle if event.value > 0.5 => {
            commands.push(dj_domain::DjCommand::BrowserPlaceToggle);
        }
        // The mixer's knobs: trim and the three EQ bands, each a level over the knob's own travel.
        dj_controller_core::Action::ChannelGain { channel } => {
            let linear_gain = (event.value.clamp(0.0, 1.0) * 2.0).clamp(0.0, 4.0);
            commands.push(dj_domain::DjCommand::SetChannelGain {
                deck: deck_id(channel),
                linear_gain,
            });
        }
        dj_controller_core::Action::ChannelEq { channel, band } => {
            let level = f64::from(event.value.clamp(0.0, 1.0));
            // The knob's centre is unity: the lower half travels down to silence, the upper half up to the boost.
            let gain_db = if level < 0.5 {
                f64::from(dj_domain::EQ_FLOOR_DB) * (1.0 - level / 0.5)
            } else {
                f64::from(dj_domain::EQ_BOOST_DB) * ((level - 0.5) / 0.5)
            } as f32;
            let band = match band {
                1 => dj_domain::EqBand::Mid,
                2 => dj_domain::EqBand::High,
                _ => dj_domain::EqBand::Low,
            };
            commands.push(dj_domain::DjCommand::SetChannelEq {
                deck: deck_id(channel),
                band,
                gain_db,
            });
        }
        dj_controller_core::Action::Crossfader => {
            commands.push(dj_domain::DjCommand::SetCrossfader {
                position: event.value.clamp(0.0, 1.0),
            });
        }
        // A pitch fader is a level: the fader's own travel, mapped onto the deck's tempo range of ±8 %.
        // Moving the fader down is faster and up is slower (the usual pitch-fader sense).
        dj_controller_core::Action::DeckPitch { deck } => {
            let ratio = 1.0 + (0.5 - f64::from(event.value.clamp(0.0, 1.0))) * 0.16;
            commands.push(dj_domain::DjCommand::SetTempoRatio {
                deck: deck_id(deck),
                ratio,
            });
        }
        // Loading into a stopped deck of one side: the cursor's row goes to the first deck of that pair that is standing
        // still, A then C on the left and B then D on the right.
        dj_controller_core::Action::LoadStoppedLeft if event.value > 0.5 => {
            if let Some(command) =
                load_into_stopped(state, &[dj_domain::DeckId::A, dj_domain::DeckId::C])
            {
                commands.push(command);
            }
        }
        dj_controller_core::Action::LoadStoppedRight if event.value > 0.5 => {
            if let Some(command) =
                load_into_stopped(state, &[dj_domain::DeckId::B, dj_domain::DeckId::D])
            {
                commands.push(command);
            }
        }
        dj_controller_core::Action::BrowserPlaceStepByTurn => {
            let step = event.value.round() as i32;
            if step != 0 {
                commands.push(dj_domain::DjCommand::BrowserPlaceStep { delta: step });
            }
        }
        dj_controller_core::Action::Record if event.value > 0.5 => {
            // The engine owns the flag: a key bound to Rec starts the recording, the next press stops it.
            commands.push(dj_domain::DjCommand::RecordToggle);
        }
        dj_controller_core::Action::BrowserShow if event.value > 0.5 => {
            // The press toggles the browser, and the engine decides which way: this worker has no snapshots on a rig
            // without a deck panel, so a local "current state" was always the initial one and every press asked for
            // the same thing (owner's report, 29.11: first press nothing, second folded it away, then silence).
            commands.push(dj_domain::DjCommand::BrowserToggle);
        }
        _ => {}
    }
    commands
}

/// The row under the browser's cursor, going into the first deck of `order` that stands still.
///
/// Nothing is loaded while every deck of that side plays: a load that cuts the track the room is dancing to is the one
/// mistake a key must not be able to make, and the engine refuses it anyway — this just does not ask.
fn load_into_stopped(
    state: &DeckFactsShared,
    order: &[dj_domain::DeckId],
) -> Option<dj_domain::DjCommand> {
    let path = state.browser_cursor.clone()?;
    let deck = order
        .iter()
        .copied()
        .find(|deck| !state.playing[deck.index()])?;
    Some(dj_domain::DjCommand::Load { deck, path })
}

/// Sends what must go out at once; a command that cannot reach the engine is said aloud, and the link is dropped so
/// the next send starts fresh.
fn f1_send(link: &mut Option<EngineLink>, endpoint: &str, commands: &[dj_domain::DjCommand]) {
    send_named(link, endpoint, "F1", commands);
}

/// Sends commands for any controller family, naming the source in the log so a refusal says who asked.
fn send_named(
    link: &mut Option<EngineLink>,
    endpoint: &str,
    whose: &str,
    commands: &[dj_domain::DjCommand],
) {
    if commands.is_empty() {
        return;
    }
    if link.is_none() {
        match EngineLink::connect(endpoint) {
            Ok(open) => *link = Some(open),
            Err(reason) => {
                println!("dj-controller: the {whose} cannot reach the engine yet: {reason}");
                return;
            }
        }
    }
    let Some(open) = link.as_mut() else {
        return;
    };
    for command in commands {
        if let Err(reason) = open.send(command) {
            println!("dj-controller: the {whose}'s word did not reach the engine: {reason}");
            *link = None;
            return;
        }
    }
}

/// Flushes the newest level of every moving control: a fast hand makes the engine a present of the position it
/// stopped at, not the whole staircase it travelled.
fn f1_flush(
    pending: &mut std::collections::HashMap<String, dj_domain::DjCommand>,
    link: &mut Option<EngineLink>,
    endpoint: &str,
) {
    flush_named(pending, link, endpoint, "F1");
}

/// Sends the newest level of every moving control, naming the family in the log.
fn flush_named(
    pending: &mut std::collections::HashMap<String, dj_domain::DjCommand>,
    link: &mut Option<EngineLink>,
    endpoint: &str,
    whose: &str,
) {
    if pending.is_empty() {
        return;
    }
    let commands: Vec<dj_domain::DjCommand> = pending.drain().map(|(_, command)| command).collect();
    send_named(link, endpoint, whose, &commands);
}

/// Reads one MIDI input and sends what the profile asks for, until the port goes away.
///
/// Presence is declared the same way the F1's is: the window folds its deck buttons away only while the engine knows
/// a controller is here, and the engine drops that word when this connection ends.
fn midi_worker(
    name: String,
    endpoint: String,
    playing: Playing,
    bindings: std::collections::BTreeMap<String, String>,
    port: Option<String>,
) {
    let input = match dj_midi::open_input(port.as_deref()) {
        Ok(input) => input,
        Err(reason) => {
            println!("dj-controller: midi: {name}: {reason}; it asks for nothing");
            return;
        }
    };
    println!(
        "dj-controller: {name} is read from MIDI input {:?}",
        input.name()
    );
    let layer_settings = midi::layers_from_bindings(&bindings);
    let pair14 = midi::pair14_from_bindings(&bindings);
    let mut pair14_state = std::collections::BTreeMap::new();
    let mut active_layer = 0u8;
    let mut view = midi::bindings_for_layer(&bindings, active_layer);
    let mut shift = midi::shift_organs(&view);
    let mut rules = lamp_rules(&view);
    let mut palette = midi::palette_from_bindings(&view);
    let mut value_rules = midi::value_rules(&view);
    let refresh_ms = midi::refresh_ms_from_bindings(&view);
    let mut output = if rules.is_empty() && value_rules.is_empty() {
        None
    } else {
        match dj_midi::open_output_for_input(input.name()) {
            Ok(device) => {
                println!(
                    "dj-controller: {name} lights through MIDI output {:?}, {} rule(s)",
                    device.name(),
                    rules.len()
                );
                Some(device)
            }
            Err(reason) => {
                println!("dj-controller: midi: {name}: {reason}; input works without lights");
                None
            }
        }
    };
    let mut last_frame: std::collections::BTreeMap<String, dj_midi::OutMessage> =
        std::collections::BTreeMap::new();
    let lights_began = std::time::Instant::now();
    let mut modifiers = F1Modifiers::new(false);
    let mut pressed: std::collections::BTreeMap<String, bool> = std::collections::BTreeMap::new();
    let mut link: Option<EngineLink> = None;
    let mut pending: std::collections::HashMap<String, dj_domain::DjCommand> =
        std::collections::HashMap::new();
    let mut last_flush = std::time::Instant::now();
    let mut last_refresh = std::time::Instant::now();
    let mut said_present_at: Option<std::time::Instant> = None;
    // When each deck's jog last spoke: a relative encoder sends distance, and the hand speed is
    // distance over the time between reports. Reset on release (centre) so a new grab starts fresh.
    let mut jog_last: [Option<std::time::Instant>; 4] = [None; 4];
    // A platter touch sensor is a held state, not an event: the engine gives a silent hand back
    // after 250 ms, so a touched deck has to be kept alive by a heartbeat until the hand lifts.
    let mut jog_touched: [bool; 4] = [false; 4];
    let mut jog_speed: [f64; 4] = [0.0; 4];
    let mut jog_last_tick: [Option<std::time::Instant>; 4] = [None; 4];
    let mut jog_last_sent: [Option<std::time::Instant>; 4] = [None; 4];
    loop {
        for index in 0..4 {
            if !jog_touched[index] {
                continue;
            }
            let now = std::time::Instant::now();
            let due = jog_last_sent[index].is_none_or(|at| {
                now.saturating_duration_since(at) >= std::time::Duration::from_millis(100)
            });
            if due {
                let moving = jog_last_tick[index].is_some_and(|at| {
                    now.saturating_duration_since(at) <= std::time::Duration::from_millis(60)
                });
                let speed = if moving { jog_speed[index] } else { 0.0 };
                send_named(
                    &mut link,
                    &endpoint,
                    "MIDI",
                    &[dj_domain::DjCommand::Hand {
                        deck: deck_id(index as u8),
                        speed,
                        held: true,
                    }],
                );
                jog_last_sent[index] = Some(now);
            }
        }
        if (!rules.is_empty() || !value_rules.is_empty()) && output.is_some() {
            if refresh_ms > 0
                && last_refresh.elapsed() >= std::time::Duration::from_millis(refresh_ms)
            {
                last_frame.clear();
                last_refresh = std::time::Instant::now();
            }
            let frame = playing.lock().ok().map(|state| {
                let blink_on = (lights_began.elapsed().as_millis() / 250).is_multiple_of(2);
                let mut frame =
                    midi::lamp_frame(&rules, &palette, &state, state.connected, blink_on);
                frame.extend(midi::value_frame(&value_rules, &state));
                frame
            });
            if let Some(frame) = frame {
                let mut failed = None;
                if let Some(device) = output.as_mut()
                    && let Err(reason) =
                        midi::send_lamp_changes(&mut last_frame, &frame, |message| {
                            device.send(message)
                        })
                {
                    failed = Some(reason);
                }
                if let Some(reason) = failed {
                    println!(
                        "dj-controller: midi: {name}: {reason}; lights stopped, input still works"
                    );
                    output = None;
                }
            }
        }
        if link.is_none()
            && said_present_at.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(1))
        {
            said_present_at = Some(std::time::Instant::now());
            send_named(
                &mut link,
                &endpoint,
                "MIDI",
                &[dj_domain::DjCommand::PanelPresent { present: true }],
            );
        }
        let raw = match input.recv_timeout(std::time::Duration::from_millis(10)) {
            Ok(raw) => raw,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if last_flush.elapsed() >= std::time::Duration::from_millis(10) {
                    flush_named(&mut pending, &mut link, &endpoint, "MIDI");
                    last_flush = std::time::Instant::now();
                }
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                println!(
                    "dj-controller: {name}: the MIDI input stopped answering; no more presses"
                );
                return;
            }
        };
        let Some(message) = dj_midi::parse(&raw) else {
            continue;
        };
        if layer_settings.count > 1
            && let Some(selector) = layer_settings.select
            && midi::layer_selector_pressed(message, &selector)
        {
            active_layer = (active_layer + 1) % layer_settings.count;
            view = midi::bindings_for_layer(&bindings, active_layer);
            shift = midi::shift_organs(&view);
            rules = lamp_rules(&view);
            palette = midi::palette_from_bindings(&view);
            value_rules = midi::value_rules(&view);
            last_frame.clear();
            continue;
        }
        let mut controls = midi::pair14_controls(message, &pair14, &mut pair14_state);
        controls.extend(midi::controls_for(message, &view, &shift, &mut pressed));
        if let Ok(state) = playing.lock() {
            for mut control in controls {
                if let Some(deck) = control.jog_deck {
                    let index = usize::from(deck.min(3));
                    let now = std::time::Instant::now();
                    if control.jog_touch {
                        let touched = control.event.value > 0.5;
                        jog_touched[index] = touched;
                        jog_speed[index] = 0.0;
                        jog_last_tick[index] = None;
                        jog_last[index] = None;
                        jog_last_sent[index] = if touched { Some(now) } else { None };
                    } else if control.event.value == 0.0 {
                        jog_touched[index] = false;
                        jog_speed[index] = 0.0;
                        jog_last_tick[index] = None;
                        jog_last[index] = None;
                        jog_last_sent[index] = None;
                    } else {
                        let elapsed = jog_last[index]
                            .map(|last| now.saturating_duration_since(last).as_secs_f64())
                            .filter(|elapsed| *elapsed > 0.0)
                            .unwrap_or(0.016);
                        jog_last[index] = Some(now);
                        // A pause longer than the engine's hand silence is a new grab, not one giant step.
                        let dt = elapsed.clamp(0.004, 0.25);
                        control.event.value = (f64::from(control.event.value) / dt) as f32;
                        if jog_touched[index] {
                            jog_speed[index] = f64::from(control.event.value) * JOG_FRAMES_PER_TICK;
                            jog_last_tick[index] = Some(now);
                            jog_last_sent[index] = Some(now);
                        }
                    }
                }
                let commands = f1_commands(&control.event, &mut modifiers, &state, &bindings);
                if control.coalesce {
                    for command in commands {
                        pending.insert(control.event.control.clone(), command);
                    }
                } else {
                    send_named(&mut link, &endpoint, "MIDI", &commands);
                }
            }
        }
        if last_flush.elapsed() >= std::time::Duration::from_millis(10) {
            flush_named(&mut pending, &mut link, &endpoint, "MIDI");
            last_flush = std::time::Instant::now();
        }
    }
}

/// Reads the F1 and sends what a hand asked for, until the device goes away.
///
/// Errors are said once and then swallowed: a device that stops answering must not take the service with it.
/// The F1's light port, opened once for the greeting: reading and writing are separate handles, and a panel that
/// cannot be written is reported and then left alone (its presses still work).
fn f1_lights_sink(nodes: &[DeviceInfo]) -> Option<dj_hid::write::HidSink> {
    use dj_hid::write::HidSink;
    let node = nodes.first()?;
    match HidSink::open(node) {
        Ok(sink) => Some(sink),
        Err(error) => {
            println!(
                "dj-controller: {} cannot be lit: {error}; its presses still work",
                node.path.display()
            );
            None
        }
    }
}

/// How this controller's panel lights, as its profile asks: the colour of a cue's pad, of a loop's pad and of
/// everything at rest, the level of the keys, and whether idle keys glow at all.
///
/// These are the profile's own lines (`f1.lights.hotcue = green`), not the engine's settings: two controllers side by
/// side can carry two palettes, and the file that binds a key is the file that says what it looks like (owner's
/// design, 29.11). A profile that says nothing keeps the panel's first layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct F1Lights {
    hotcue: dj_controller_core::lighting::Colour,
    loop_: dj_controller_core::lighting::Colour,
    resting: dj_controller_core::lighting::Colour,
    brightness: u8,
    night: bool,
    /// Shift stays down after one press (`modes.shift_lock`): a modifier chord with one hand.
    shift_lock: bool,
}

impl Default for F1Lights {
    fn default() -> Self {
        use dj_controller_core::lighting::Colour;
        Self {
            hotcue: Colour::Green,
            loop_: Colour::Yellow,
            resting: Colour::White,
            // The resting light is a sign of life in a dark booth, not illumination (owner's request, 28.11).
            brightness: 0x18,
            night: true,
            shift_lock: false,
        }
    }
}

impl F1Lights {
    /// Reads the profile's lighting lines, leaving the default wherever the profile is silent.
    fn from_bindings(bindings: &std::collections::BTreeMap<String, String>) -> Self {
        use dj_controller_core::lighting::{LightSetting, ModeSetting, Setting};
        let mut lights = Self::default();
        for (key, value) in bindings {
            match Setting::parse(key, value) {
                Some(Ok(Setting::Light(setting))) => match setting {
                    LightSetting::Hotcue(colour) => lights.hotcue = colour,
                    LightSetting::Loop(colour) => lights.loop_ = colour,
                    LightSetting::Resting(colour) => lights.resting = colour,
                    LightSetting::Brightness(level) => lights.brightness = level,
                    LightSetting::Night(on) => lights.night = on,
                    LightSetting::RefreshMs(_) => {}
                },
                Some(Ok(Setting::Mode(ModeSetting::ShiftLock(on)))) => lights.shift_lock = on,
                _ => {}
            }
        }
        lights
    }
}

/// Which pads carry a cue or a loop, as `grid3=A5` lines: what the panel is showing, said in one place.
/// The letter of a deck for a line a person reads.
fn deck_letter_of(deck: u8) -> char {
    match deck {
        1 => 'B',
        2 => 'C',
        3 => 'D',
        _ => 'A',
    }
}

fn f1_shown_pads(
    bindings: &std::collections::BTreeMap<String, String>,
    state: &DeckFactsShared,
) -> Vec<String> {
    let mut shown = Vec::new();
    for (organ, action) in bindings {
        let Some(pad) = organ
            .strip_prefix("f1.grid")
            .and_then(|number| number.parse::<usize>().ok())
        else {
            continue;
        };
        if !(1..=16).contains(&pad) {
            continue;
        }
        let Some(dj_controller_core::Action::Hotcue { deck, slot }) =
            dj_controller_core::Action::parse(action)
        else {
            continue;
        };
        let index = usize::from(deck);
        let slot = usize::from(slot).saturating_sub(1);
        let has_cue = state
            .cues
            .get(index)
            .and_then(|row| row.get(slot))
            .copied()
            .unwrap_or(false);
        let has_loop = state
            .loops
            .get(index)
            .and_then(|row| row.get(slot))
            .copied()
            .unwrap_or(false);
        if has_cue || has_loop {
            let [red, green, blue] = if has_cue || has_loop {
                state.cue_rgb[index][slot]
            } else {
                [0, 0, 0]
            };
            // Where the colour came from: `src=` names the file's own spelling, `src=absent` means the slot palette
            // painted it, `src=unread <text>` means the engine sent something the service does not parse.
            let source = match state.cue_text[index][slot].as_deref() {
                None => "absent".to_string(),
                Some(text) if hex_rgb(text).is_some() => text.to_string(),
                Some(text) => format!("unread {text}"),
            };
            shown.push(format!(
                "grid{pad}={}{}{} #{red:02x}{green:02x}{blue:02x} src={source}",
                deck_letter_of(deck),
                slot + 1,
                if has_loop { " loop" } else { "" }
            ));
        }
    }
    shown.sort();
    shown
}

/// The panel's light: every key softly lit, and every pad whose organ is bound to a cue of the loaded track painted in
/// that cue's own colour.
///
/// The pads are RGB keys with a profile behind them (`f1.grid1 = deck_a.hotcue_1`), so what a pad shows is the point the
/// DJ stored there — a track's coloured cues light the grid exactly as they light the deck's own pads (owner's report,
/// 29.11: the cues were loaded and the pads stayed at the resting colour).
#[cfg(test)]
fn f1_packet_for(
    bindings: &std::collections::BTreeMap<String, String>,
    state: &DeckFactsShared,
) -> [u8; dj_controller_f1::lights::LIGHTS_LEN] {
    f1_packet_with(bindings, state, false, true, true)
}

/// The same frame, saying whether Shift is held down by the lock: a lock nobody can see is a lock the DJ forgets, and
/// the next pad press would then mean something else. The key is lit at a readable level, not at the resting one.
fn f1_packet_with(
    bindings: &std::collections::BTreeMap<String, String>,
    state: &DeckFactsShared,
    shift_held: bool,
    blink_on: bool,
    connected: bool,
) -> [u8; dj_controller_f1::lights::LIGHTS_LEN] {
    use dj_controller_f1::lights::{
        Rgb, greeting, lights_packet, paint_button, paint_pad, paint_play,
    };
    let lights = F1Lights::from_bindings(bindings);
    let mut packet = lights_packet();
    if lights.night {
        // The resting light is dim on purpose: the colour says what is idle, the level says it must not blind a DJ in
        // the dark. Pads get the colour at that level, not the colour at full (owner's request, 28.11).
        let [red, green, blue] = lights.resting.rgb();
        let dim =
            |value: u8| (u16::from(panel_level(value)) * u16::from(lights.brightness) / 0x7f) as u8;
        greeting(
            &mut packet,
            Rgb::new(dim(red), dim(green), dim(blue)),
            lights.brightness,
        );
    }
    if shift_held {
        // The command keys are named in the panel's own order: browse, size, type, reverse, shift, capture, quant, sync.
        paint_button(&mut packet, 4, lights.brightness.max(0x40));
    }
    // The profile's own lamp rules come last, over everything: a pad whose lamp answers «the deck is playing» says that,
    // and a lamp that blinks is dark in the half of its cycle that is off (owner's design, 29.11).
    let rules = lamp_rules(bindings);
    if !rules.is_empty() {
        use dj_controller_core::lighting::{Blink, Colour};
        for pad in 1..=16usize {
            if let Some((colour, mode)) = lamp_for(&rules, &format!("grid{pad}"), state, connected)
            {
                let [red, green, blue] = if mode == Blink::Steady || blink_on {
                    colour.rgb()
                } else {
                    [0, 0, 0]
                };
                paint_pad(
                    &mut packet,
                    pad,
                    Rgb::new(panel_level(red), panel_level(green), panel_level(blue)),
                );
            }
        }
        // The command keys and the play keys carry one level each: their rule says lit or dark, and blinks the same way.
        let keys = [
            "browse", "size", "type", "reverse", "shift", "capture", "quant", "sync",
        ];
        for (index, organ) in keys.iter().enumerate() {
            if let Some((colour, mode)) = lamp_for(&rules, organ, state, connected) {
                let lit = (mode == Blink::Steady || blink_on) && colour != Colour::Off;
                paint_button(&mut packet, index, if lit { 0x40 } else { 0 });
            }
        }
        for key in 0..4usize {
            if let Some((colour, mode)) =
                lamp_for(&rules, &format!("play{}", key + 1), state, connected)
            {
                let lit = (mode == Blink::Steady || blink_on) && colour != Colour::Off;
                paint_play(&mut packet, key, if lit { 0x40 } else { 0 });
            }
        }
    }
    for (organ, action) in bindings {
        let Some(pad) = organ
            .strip_prefix("f1.grid")
            .and_then(|number| number.parse::<usize>().ok())
        else {
            continue;
        };
        if !(1..=16).contains(&pad) {
            continue;
        }
        let Some(dj_controller_core::Action::Hotcue { deck, slot }) =
            dj_controller_core::Action::parse(action)
        else {
            continue;
        };
        let index = usize::from(deck);
        let slot = usize::from(slot).saturating_sub(1);
        // A pad stands for a point or for a loop the track carries in that slot: the engine publishes the two apart, and
        // a file whose hotcues are loops would otherwise leave half the grid at the resting light.
        let has_cue = state
            .cues
            .get(index)
            .and_then(|row| row.get(slot))
            .copied()
            .unwrap_or(false);
        let has_loop = state
            .loops
            .get(index)
            .and_then(|row| row.get(slot))
            .copied()
            .unwrap_or(false);
        if has_cue || has_loop {
            // A point the DJ never painted wears the colour its own slot has in the window's palette: the same eight
            // colours, in the same order, so a pad and the deck's cue button never disagree about what "cue 3" looks
            // like. A loop wears the window's yellow, and points never do (owner's report, 29.11).
            let [mut red, mut green, mut blue] = state.cue_rgb[index][slot];
            if red | green | blue == 0 {
                [red, green, blue] = if has_loop {
                    lights.loop_.rgb()
                } else {
                    lights.hotcue.rgb()
                };
            }
            paint_pad(
                &mut packet,
                pad,
                Rgb::new(panel_level(red), panel_level(green), panel_level(blue)),
            );
        }
    }
    packet
}

/// Send the panel's light once.
fn f1_paint(
    sink: &mut Option<dj_hid::write::HidSink>,
    bindings: &std::collections::BTreeMap<String, String>,
    playing: &Playing,
    dump: bool,
    shift_held: bool,
    blink_on: bool,
    connected: bool,
) {
    use dj_hid::write::ReportSink;
    let Some(sink) = sink else {
        return;
    };
    let packet = match playing.lock() {
        Ok(state) => f1_packet_with(bindings, &state, shift_held, blink_on, connected),
        Err(_) => return,
    };
    // The pads' bytes as the panel will read them (blue, red, green per pad, from byte 25): what the service believes
    // it is showing, so a pad that looks wrong can be traced to the report rather than to the eye. Said once per change
    // of frame, not every 400 ms.
    if dump {
        let first_pads: String = (0..5)
            .map(|pad| {
                let at = 25 + pad * 3;
                format!(
                    "grid{}={:02x},{:02x},{:02x}",
                    pad + 1,
                    packet[at],
                    packet[at + 1],
                    packet[at + 2]
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        println!("dj-controller: f1: report {first_pads}");
    }
    let _ = sink.send(&packet);
}

fn f1_loop(
    reports: std::sync::mpsc::Receiver<Vec<u8>>,
    endpoint: &str,
    playing: Playing,
    bindings: &std::collections::BTreeMap<String, String>,
    mut sink: Option<dj_hid::write::HidSink>,
) {
    let mut driver = dj_controller_f1::F1::new();
    let mut link: Option<EngineLink> = None;
    // The profile decides whether Shift stays down (its own line `f1.modes.shift_lock`).
    let mut modifiers = F1Modifiers::new(F1Lights::from_bindings(bindings).shift_lock);
    let mut pending: std::collections::HashMap<String, dj_domain::DjCommand> =
        std::collections::HashMap::new();
    let mut last_flush = std::time::Instant::now();
    let mut last_rest = std::time::Instant::now();
    // The blink's own clock: a lamp that blinks must blink whether or not anything changed.
    let began = std::time::Instant::now();
    let mut last_shown: Vec<String> = Vec::new();
    // The window folds its deck buttons away while a panel is here, and the engine learns that from the panel's own
    // service over the connection that carries its presses: the S4's path has said it for months, and the F1's never
    // did, so the switch «Hide deck buttons with a controller» did nothing on an F1 (owner's report, 29.11). Said once a
    // second until the engine takes it; the engine drops it when this connection ends, so a killed service leaves no
    // hidden buttons behind.
    let mut said_present_at: Option<std::time::Instant> = None;
    loop {
        if link.is_none()
            && said_present_at.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(1))
        {
            said_present_at = Some(std::time::Instant::now());
            f1_send(
                &mut link,
                endpoint,
                &[dj_domain::DjCommand::PanelPresent { present: true }],
            );
        }
        // The resting light is renewed on the same thread that reads the presses: the panel must stay lit even when
        // nothing is pressed, which is most of a dark booth's night.
        if last_rest.elapsed() >= std::time::Duration::from_millis(120) {
            let shown_now = match playing.lock() {
                Ok(state) => f1_shown_pads(bindings, &state),
                Err(_) => Vec::new(),
            };
            let changed = shown_now != last_shown;
            // Blink twice a second, and say whether the engine link is up: a lamp that answers «connected» must go out the
            // moment the link does, not at the next change of a pad's colour.
            let blink_on = (began.elapsed().as_millis() / 250).is_multiple_of(2);
            f1_paint(
                &mut sink,
                bindings,
                &playing,
                changed,
                modifiers.shift,
                blink_on,
                link.is_some(),
            );
            if let Ok(state) = playing.lock() {
                let shown = f1_shown_pads(bindings, &state);
                if changed {
                    println!(
                        "dj-controller: f1: pads {}",
                        if shown.is_empty() {
                            "at rest".to_string()
                        } else {
                            shown.join(", ")
                        }
                    );
                    last_shown = shown;
                }
            }
            last_rest = std::time::Instant::now();
        }
        let report = match reports.recv_timeout(std::time::Duration::from_millis(10)) {
            Ok(report) => report,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if last_flush.elapsed() >= std::time::Duration::from_millis(10) {
                    f1_flush(&mut pending, &mut link, endpoint);
                    last_flush = std::time::Instant::now();
                }
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                println!("dj-controller: the F1 stopped answering; no more presses");
                return;
            }
        };
        if let Ok(state) = playing.lock() {
            for event in driver.feed(&report) {
                let commands = f1_commands(&event, &mut modifiers, &state, bindings);
                if event.control.starts_with("f1.fader") || event.control.starts_with("f1.knob") {
                    for command in commands {
                        pending.insert(event.control.clone(), command);
                    }
                } else {
                    f1_send(&mut link, endpoint, &commands);
                }
            }
        }
        if last_flush.elapsed() >= std::time::Duration::from_millis(10) {
            f1_flush(&mut pending, &mut link, endpoint);
            last_flush = std::time::Instant::now();
        }
    }
}

/// One channel that carries every F1 node's reports; a node is only ever read, never written (read-only probe rule).
fn f1_reader(devices: &[DeviceInfo]) -> Result<std::sync::mpsc::Receiver<Vec<u8>>, String> {
    if devices.is_empty() {
        return Err("no F1 node was offered by this system's HID transport".to_string());
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    for device in devices {
        let inner = spawn_reader(device)?;
        let sender = sender.clone();
        std::thread::spawn(move || {
            for report in inner {
                if sender.send(report).is_err() {
                    return;
                }
            }
        });
    }
    Ok(receiver)
}

#[cfg(test)]
mod f1_worker_tests {
    use super::*;

    fn events(control: &str) -> dj_controller_core::ControlEvent {
        dj_controller_core::ControlEvent::button(control, true)
    }

    fn load_bindings(action: &str) -> &'static std::collections::BTreeMap<String, String> {
        use std::sync::OnceLock;
        static LEFT: OnceLock<std::collections::BTreeMap<String, String>> = OnceLock::new();
        static RIGHT: OnceLock<std::collections::BTreeMap<String, String>> = OnceLock::new();
        let cell = if action == "load_stopped_left" {
            &LEFT
        } else {
            &RIGHT
        };
        cell.get_or_init(|| {
            let mut map = std::collections::BTreeMap::new();
            map.insert("f1.browse".to_string(), action.to_string());
            map
        })
    }

    fn bindings() -> &'static std::collections::BTreeMap<String, String> {
        use std::sync::OnceLock;
        static MAP: OnceLock<std::collections::BTreeMap<String, String>> = OnceLock::new();
        MAP.get_or_init(|| {
            dj_profiles::Library::builtin("f1")
                .unwrap_or_else(|| panic!("the f1 default profile is compiled in"))
                .bindings
        })
    }

    #[test]
    fn a_key_bound_to_record_toggles_the_recording() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("f1.browse".to_string(), "record".to_string());
        let pressed = f1_commands(
            &events("f1.browse"),
            &mut F1Modifiers::new(false),
            &DeckFactsShared::default(),
            &bindings,
        );
        assert_eq!(pressed, vec![dj_domain::DjCommand::RecordToggle]);
        // The release says nothing: a button that acts on both edges records twice per press.
        let released = dj_controller_core::ControlEvent::button("f1.browse", false);
        assert!(
            f1_commands(
                &released,
                &mut F1Modifiers::new(false),
                &DeckFactsShared::default(),
                &bindings
            )
            .is_empty()
        );
    }

    #[test]
    fn a_pad_follows_what_the_deck_holds() {
        let mut state = DeckFactsShared::default();
        // An empty deck A: the pad stores a cue point.
        let commands = f1_commands(
            &events("f1.grid1"),
            &mut F1Modifiers::new(false),
            &state,
            bindings(),
        );
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::Cue {
                deck: dj_domain::DeckId::A,
                action: dj_domain::CueAction::Set(0)
            }]
        );
        // A slot that holds a cue: the pad jumps to it.
        state.cues[0][0] = true;
        let commands = f1_commands(
            &events("f1.grid1"),
            &mut F1Modifiers::new(false),
            &state,
            bindings(),
        );
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::Cue {
                deck: dj_domain::DeckId::A,
                action: dj_domain::CueAction::Jump(0)
            }]
        );
        // A deck with an active loop: the empty pad takes it.
        let mut state = DeckFactsShared::default();
        state.active_loop[0] = true;
        let commands = f1_commands(
            &events("f1.grid2"),
            &mut F1Modifiers::new(false),
            &state,
            bindings(),
        );
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::SetPadLoop {
                deck: dj_domain::DeckId::A,
                slot: 1
            }]
        );
        // Pads 9–16 sit on deck B, and shift turns the press into a plain store.
        let state = DeckFactsShared::default();
        let mut modifiers = F1Modifiers {
            shift: true,
            down: true,
            lock: false,
        };
        let commands = f1_commands(&events("f1.grid9"), &mut modifiers, &state, bindings());
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::Cue {
                deck: dj_domain::DeckId::B,
                action: dj_domain::CueAction::Set(0)
            }]
        );
    }

    #[test]
    fn the_play_keys_ask_the_deck_what_it_is_doing() {
        let mut state = DeckFactsShared::default();
        state.playing[0] = true;
        state.playing[1] = false;
        let commands = f1_commands(
            &events("f1.play1"),
            &mut F1Modifiers::new(false),
            &state,
            bindings(),
        );
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::Play {
                deck: dj_domain::DeckId::A,
                enabled: false
            }]
        );
        let commands = f1_commands(
            &events("f1.play2"),
            &mut F1Modifiers::new(false),
            &state,
            bindings(),
        );
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::Play {
                deck: dj_domain::DeckId::B,
                enabled: true
            }]
        );
        // A release is nothing.
        let release = dj_controller_core::ControlEvent::button("f1.play1", false);
        assert!(f1_commands(&release, &mut F1Modifiers::new(false), &state, bindings()).is_empty());
    }

    #[test]
    fn the_faders_and_knobs_find_their_bus() {
        let state = DeckFactsShared::default();
        let level = dj_controller_core::ControlEvent::level("f1.fader3", 0.625);
        let commands = f1_commands(&level, &mut F1Modifiers::new(false), &state, bindings());
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::SetChannelFader {
                deck: dj_domain::DeckId::C,
                position: 0.625
            }]
        );
        let knob = dj_controller_core::ControlEvent::level("f1.knob2", 0.5);
        assert_eq!(
            f1_commands(&knob, &mut F1Modifiers::new(false), &state, bindings()),
            vec![dj_domain::DjCommand::SetCueMix { mix: 0.5 }]
        );
        let knob = dj_controller_core::ControlEvent::level("f1.knob3", 0.8);
        assert_eq!(
            f1_commands(&knob, &mut F1Modifiers::new(false), &state, bindings()),
            vec![dj_domain::DjCommand::SetMasterGain { linear_gain: 0.8 }]
        );
    }

    #[test]
    fn the_full_action_list_speaks_the_engine_register() {
        fn one(action: &str) -> std::collections::BTreeMap<String, String> {
            let mut map = std::collections::BTreeMap::new();
            map.insert("f1.browse".to_string(), action.to_string());
            map
        }
        let mut state = DeckFactsShared::default();
        let press = dj_controller_core::ControlEvent::button("f1.browse", true);
        let one_command = |action: &str, state: &DeckFactsShared| {
            let map = one(action);
            let commands = f1_commands(&press, &mut F1Modifiers::new(false), state, &map);
            assert_eq!(commands.len(), 1, "{action} asked for {commands:?}");
            commands[0].clone()
        };
        // SYNC is a switch: on when it was off, off when it was on.
        assert_eq!(
            one_command("deck_a.sync", &state),
            dj_domain::DjCommand::Sync {
                deck: dj_domain::DeckId::A,
                mode: dj_domain::SyncMode::Beat
            }
        );
        state.synced[0] = true;
        assert_eq!(
            one_command("deck_a.sync", &state),
            dj_domain::DjCommand::Sync {
                deck: dj_domain::DeckId::A,
                mode: dj_domain::SyncMode::Off
            }
        );
        // The same for REV and SLIP, which the panel also keeps as switches.
        assert_eq!(
            one_command("deck_b.reverse", &state),
            dj_domain::DjCommand::SetReverse {
                deck: dj_domain::DeckId::B,
                enabled: true
            }
        );
        assert_eq!(
            one_command("deck_b.slip", &state),
            dj_domain::DjCommand::SetSlip {
                deck: dj_domain::DeckId::B,
                enabled: true
            }
        );
        // The monitor is a switch of the channel, judged by what the engine says it is.
        assert_eq!(
            one_command("channel_cue_c", &state),
            dj_domain::DjCommand::SetChannelCue {
                deck: dj_domain::DeckId::C,
                on: true
            }
        );
        state.monitoring[2] = true;
        assert_eq!(
            one_command("channel_cue_c", &state),
            dj_domain::DjCommand::SetChannelCue {
                deck: dj_domain::DeckId::C,
                on: false
            }
        );
        // A loop key asks for a loop, a pad loop names its slot, a beat jump is four beats its way.
        assert_eq!(
            one_command("deck_a.loop", &state),
            dj_domain::DjCommand::LoopPress {
                deck: dj_domain::DeckId::A
            }
        );
        assert_eq!(
            one_command("deck_a.pad_loop_3", &state),
            dj_domain::DjCommand::SetPadLoop {
                deck: dj_domain::DeckId::A,
                slot: 3
            }
        );
        assert_eq!(
            one_command("deck_a.beatjump_back", &state),
            dj_domain::DjCommand::BeatJump {
                deck: dj_domain::DeckId::A,
                beats: -4.0,
                quantize: true
            }
        );
        // The pitch fader is a level: the ends of its travel are the deck's ±8 %, with the bottom fastest.
        let bottom = dj_controller_core::ControlEvent::level("f1.fader1", 0.0);
        let mut map = std::collections::BTreeMap::new();
        map.insert("f1.fader1".to_string(), "deck_a.pitch".to_string());
        match f1_commands(&bottom, &mut F1Modifiers::new(false), &state, &map).as_slice() {
            [dj_domain::DjCommand::SetTempoRatio { ratio, .. }] => {
                assert!(
                    (ratio - 1.08).abs() < 1e-9,
                    "the bottom of the fader is {ratio}"
                )
            }
            other => panic!("the pitch fader asked for {other:?}"),
        }
    }

    #[test]
    fn a_pad_shows_a_loop_point_as_well_as_a_cue() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("f1.grid3".to_string(), "deck_a.hotcue_3".to_string());
        let mut state = DeckFactsShared::default();
        // The engine publishes a loop apart from a cue: the pad still stands for it.
        state.loops[0][2] = true;
        state.cue_rgb[0][2] = [0x00, 0x7f, 0x00];
        let packet = f1_packet_for(&bindings, &state);
        let third = 25 + 2 * 3;
        assert_eq!(
            &packet[third..third + 3],
            &[0x00, 0x00, 0x3f],
            "a loop point left its pad at the resting light"
        );
        let shown = f1_shown_pads(&bindings, &state);
        assert_eq!(shown, vec!["grid3=A3 loop #007f00 src=absent".to_string()]);
    }

    #[test]
    fn a_point_without_a_written_colour_wears_its_slot_colour() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("f1.grid3".to_string(), "deck_a.hotcue_3".to_string());
        let mut state = DeckFactsShared::default();
        state.cues[0][2] = true;
        let packet = f1_packet_for(&bindings, &state);
        // A point the file never painted wears the profile's hotcue colour — green unless the profile says otherwise.
        let third = 25 + 2 * 3;
        assert_eq!(
            &packet[third..third + 3],
            &[0x00, 0x00, 0x7f],
            "a cue without a colour did not take the profile's cue colour"
        );
        // The same slot as a loop wears the profile's loop colour.
        state.loops[0][2] = true;
        let packet = f1_packet_for(&bindings, &state);
        assert_eq!(
            &packet[third..third + 3],
            &[0x00, 0x7f, 0x7f],
            "a loop without a colour did not take the profile's loop colour"
        );
        // And the profile's word is what the pad follows: a red cue, a blue loop.
        let mut lights = bindings;
        lights.insert("f1.lights.hotcue".to_string(), "red".to_string());
        lights.insert("f1.lights.loop".to_string(), "blue".to_string());
        let packet = f1_packet_for(&lights, &state);
        assert_eq!(
            &packet[third..third + 3],
            &[0x7f, 0x00, 0x00],
            "the loop's colour from the profile is not on the pad"
        );
        state.loops[0][2] = false;
        let packet = f1_packet_for(&lights, &state);
        assert_eq!(
            &packet[third..third + 3],
            &[0x00, 0x7f, 0x00],
            "the cue's colour from the profile is not on the pad"
        );
    }

    #[test]
    fn a_colour_is_scaled_into_the_range_the_panel_answers() {
        // Above 0x7f this panel puts a key out rather than dimming it (owner's probe, 29.11: half the pads went dark),
        // so the file's 0…255 is scaled into 0…0x7f and the brightest white is 0x7f, not 0xff.
        assert_eq!(panel_level(0xff), 0x7f);
        assert_eq!(panel_level(0xcc), 0x65);
        assert_eq!(panel_level(0x00), 0x00);
        assert_eq!(ramp_step(16, 0xff), 0xff, "the ramp itself runs to full");
        assert_eq!(panel_level(ramp_step(16, 0xff)), 0x7f);
    }

    #[test]
    fn a_lamp_answers_the_deck_it_watches() {
        // `f1.lights.grid1.playing_a = green`: the pad says the deck is running, and goes dark when it stands.
        let mut bindings = bindings().clone();
        bindings.insert("f1.lights.grid1.playing_a".to_string(), "green".to_string());
        let mut state = DeckFactsShared::default();
        let dark = f1_packet_with(&bindings, &state, false, true, true);
        let first = 25;
        // Nothing holds, so the pad keeps the resting light — not the lamp's colour.
        assert_eq!(
            &dark[first..first + 3],
            &[0x18, 0x18, 0x18],
            "a standing deck lit its pad with the lamp's colour"
        );
        state.playing[0] = true;
        let lit = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            &lit[first..first + 3],
            &[0x00, 0x00, 0x7f],
            "a running deck did not light its pad"
        );
    }

    #[test]
    fn the_end_of_the_track_wins_over_the_ordinariness() {
        // Two rules hold at once; the warning is the one the DJ must see, and it blinks.
        let mut bindings = bindings().clone();
        bindings.insert("f1.grid2".to_string(), "deck_a.hotcue_2".to_string());
        bindings.insert("f1.lights.grid2.playing_a".to_string(), "green".to_string());
        bindings.insert(
            "f1.lights.grid2.end_warning_a".to_string(),
            "red/blink".to_string(),
        );
        let mut state = DeckFactsShared::default();
        state.playing[0] = true;
        state.end_warning[0] = true;
        let second = 25 + 3;
        let on = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            &on[second..second + 3],
            &[0x00, 0x7f, 0x00],
            "the warning did not paint the pad red"
        );
        let off = f1_packet_with(&bindings, &state, false, false, true);
        assert_eq!(
            &off[second..second + 3],
            &[0x00, 0x00, 0x00],
            "the blinking lamp stayed lit in its dark half"
        );
        // With the warning gone the ordinary rule is back.
        state.end_warning[0] = false;
        let ordinary = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            &ordinary[second..second + 3],
            &[0x00, 0x00, 0x7f],
            "the playing rule did not take over again"
        );
    }

    #[test]
    fn a_dark_lamp_has_no_colour_and_a_key_is_one_level() {
        let mut bindings = bindings().clone();
        bindings.insert("f1.lights.grid3.connected".to_string(), "off".to_string());
        bindings.insert("f1.lights.play1.connected".to_string(), "aqua".to_string());
        let state = DeckFactsShared::default();
        let packet = f1_packet_with(&bindings, &state, false, true, true);
        let third = 25 + 2 * 3;
        assert_eq!(
            &packet[third..third + 3],
            &[0x00, 0x00, 0x00],
            "a lamp told `off` was painted"
        );
        // Play keys carry brightness, not colour: `aqua` means lit. The first key is the report's last pair.
        assert_eq!(packet[79], 0x40, "the play key's lamp stayed dark");
        // Without the engine link the «connected» lamp goes out.
        let unlinked = f1_packet_with(&bindings, &state, false, true, false);
        assert_eq!(
            unlinked[79], 0x18,
            "the lamp of a dead link kept its own level instead of falling back to the resting one"
        );
    }

    #[test]
    fn a_lamp_answers_the_headphones() {
        // `f1.lights.play1.monitoring_a = aqua`: the key lamps the channel A phones state, and goes out when A leaves.
        let mut bindings = bindings().clone();
        bindings.insert(
            "f1.lights.play1.monitoring_a".to_string(),
            "aqua".to_string(),
        );
        let mut state = DeckFactsShared::default();
        let quiet = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            quiet[79], 0x18,
            "the lamp lit although A is not in the headphones"
        );
        state.monitoring[0] = true;
        let cued = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            cued[79], 0x40,
            "the lamp stayed dark although A is in the headphones"
        );
        state.monitoring[0] = false;
        let left = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            left[79], 0x18,
            "the lamp stayed lit after A left the headphones"
        );
    }

    #[test]
    fn a_standing_deck_with_a_track_is_paused() {
        let mut bindings = bindings().clone();
        bindings.insert("f1.lights.grid4.paused_a".to_string(), "blue".to_string());
        let mut state = DeckFactsShared::default();
        let fourth = 25 + 3 * 3;
        // An empty deck is not paused — there is nothing to be paused.
        let empty = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            &empty[fourth..fourth + 3],
            &[0x18, 0x18, 0x18],
            "an empty deck was read as paused"
        );
        state.cue_text[0][0] = Some("#ff0000".to_string());
        let loaded = f1_packet_with(&bindings, &state, false, true, true);
        assert_eq!(
            &loaded[fourth..fourth + 3],
            &[0x7f, 0x00, 0x00],
            "a loaded, standing deck did not read as paused"
        );
    }

    #[test]
    fn the_ramp_runs_from_dark_to_full() {
        assert_eq!(ramp_step(1, 0xff), 0x00, "pad 1 is the dark end");
        assert_eq!(ramp_step(16, 0xff), 0xff, "pad 16 is the full colour");
        assert_eq!(ramp_step(16, 0x00), 0x00, "a channel that is off stays off");
        assert!(
            ramp_step(9, 0xff) > ramp_step(8, 0xff),
            "the steps rise towards the sixteenth pad"
        );
    }

    #[test]
    fn a_pad_set_says_which_pad_and_which_colour() {
        assert_eq!(parse_pad_set("3:ff0000"), Ok((3, [0xff, 0x00, 0x00])));
        assert_eq!(
            parse_pad_set("16:#00e0c6"),
            Ok((16, [0x00, 0xe0, 0xc6])),
            "a hash is allowed too"
        );
        assert!(parse_pad_set("0:ff0000").is_err(), "pads start at one");
        assert!(parse_pad_set("17:ff0000").is_err(), "the F1 has sixteen");
        assert!(
            parse_pad_set("3").is_err(),
            "a pad without a colour is not one"
        );
        assert!(
            parse_pad_set("3:red").is_err(),
            "a colour is six hex digits"
        );
    }

    #[test]
    fn a_colour_is_read_the_way_files_spell_it() {
        assert_eq!(hex_rgb("#cc1122"), Some([0xcc, 0x11, 0x22]));
        assert_eq!(hex_rgb("  #00ff7f "), Some([0x00, 0xff, 0x7f]));
        assert_eq!(
            hex_rgb("cc1122"),
            Some([0xcc, 0x11, 0x22]),
            "a probe is typed without the hash"
        );
        assert_eq!(hex_rgb("#cc112"), None, "a short colour is not one");
        assert_eq!(hex_rgb("#gg1122"), None, "not hexadecimal");
    }

    #[test]
    fn a_pad_shows_the_colour_of_the_cue_it_is_bound_to() {
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("f1.grid1".to_string(), "deck_a.hotcue_1".to_string());
        bindings.insert("f1.grid2".to_string(), "deck_a.hotcue_2".to_string());
        let mut state = DeckFactsShared::default();
        state.cues[0][0] = true;
        state.cue_rgb[0][0] = [0xcc, 0x11, 0x22];
        let packet = f1_packet_for(&bindings, &state);
        // Pads start at byte 25 of the report (the F1's own layout), and a pad is three bytes in blue-green-red order.
        // The report spells a colour as blue, red, green, and the file's 0xcc becomes 0x65 in the panel's 0…0x7f range.
        let first = 25;
        assert_eq!(
            &packet[first..first + 3],
            &[0x10, 0x65, 0x08],
            "the cue's colour is not on its pad"
        );
        // An empty slot keeps the resting light: white at the profile's brightness (0x18 of 0x7f), in the report's
        // blue-red-green order.
        let second = first + 3;
        assert_eq!(
            &packet[second..second + 3],
            &[0x18, 0x18, 0x18],
            "an empty cue left its pad painted"
        );
    }

    #[test]
    fn the_mixer_knobs_speak_the_engine_register() {
        let state = DeckFactsShared::default();
        let knob = |value: f32, action: &str| -> Vec<dj_domain::DjCommand> {
            let mut map = std::collections::BTreeMap::new();
            map.insert("f1.knob1".to_string(), action.to_string());
            let event = dj_controller_core::ControlEvent::level("f1.knob1", value);
            f1_commands(&event, &mut F1Modifiers::new(false), &state, &map)
        };
        // Trim: the centre of the knob is unity, the ends are silence and twice that.
        match knob(0.5, "channel_gain_b").as_slice() {
            [dj_domain::DjCommand::SetChannelGain { deck, linear_gain }] => {
                assert_eq!(*deck, dj_domain::DeckId::B);
                assert!((linear_gain - 1.0).abs() < 1e-6, "centre is {linear_gain}");
            }
            other => panic!("the trim asked for {other:?}"),
        }
        // EQ: centre is 0 dB, the bottom is the floor, the top is the boost.
        let db = |value: f32, band: &str| -> f32 {
            match knob(value, band).as_slice() {
                [dj_domain::DjCommand::SetChannelEq { gain_db, .. }] => *gain_db,
                other => panic!("the eq asked for {other:?}"),
            }
        };
        assert!(
            db(0.5, "channel_eq_mid_c").abs() < 1e-6,
            "eq centre is not unity"
        );
        assert!((db(0.0, "channel_eq_low_a") - dj_domain::EQ_FLOOR_DB).abs() < 1e-3);
        assert!((db(1.0, "channel_eq_high_a") - dj_domain::EQ_BOOST_DB).abs() < 1e-3);
        match knob(0.75, "channel_eq_high_a").as_slice() {
            [dj_domain::DjCommand::SetChannelEq { band, .. }] => {
                assert_eq!(*band, dj_domain::EqBand::High)
            }
            other => panic!("the eq band asked for {other:?}"),
        }
        // The crossfader is the fader's own travel.
        match knob(0.25, "crossfader").as_slice() {
            [dj_domain::DjCommand::SetCrossfader { position }] => {
                assert!((position - 0.25).abs() < 1e-6, "crossfader is {position}")
            }
            other => panic!("the crossfader asked for {other:?}"),
        }
    }

    #[test]
    fn a_load_goes_to_the_first_stopped_deck_of_its_side() {
        let mut state = DeckFactsShared {
            browser_cursor: Some("/music/a.flac".to_string()),
            ..DeckFactsShared::default()
        };
        let left = dj_controller_core::ControlEvent::button("f1.browse", true);
        match f1_commands(
            &left,
            &mut F1Modifiers::new(false),
            &state,
            load_bindings("load_stopped_left"),
        ) {
            commands if commands.len() == 1 => match &commands[0] {
                dj_domain::DjCommand::Load { deck, path } => {
                    assert_eq!(*deck, dj_domain::DeckId::A);
                    assert_eq!(path, "/music/a.flac");
                }
                other => panic!("the left key asked for {other:?}"),
            },
            other => panic!("the left key asked for {other:?}"),
        }
        match f1_commands(
            &left,
            &mut F1Modifiers::new(false),
            &state,
            load_bindings("load_stopped_right"),
        ) {
            commands if commands.len() == 1 => match &commands[0] {
                dj_domain::DjCommand::Load { deck, .. } => assert_eq!(*deck, dj_domain::DeckId::B),
                other => panic!("the right key asked for {other:?}"),
            },
            other => panic!("the right key asked for {other:?}"),
        }
        // A playing deck is skipped: the same key takes the next deck of its side.
        state.playing[0] = true;
        match f1_commands(
            &left,
            &mut F1Modifiers::new(false),
            &state,
            load_bindings("load_stopped_left"),
        ) {
            commands if commands.len() == 1 => match &commands[0] {
                dj_domain::DjCommand::Load { deck, .. } => assert_eq!(*deck, dj_domain::DeckId::C),
                other => panic!("with A playing the left key asked for {other:?}"),
            },
            other => panic!("with A playing the left key asked for {other:?}"),
        }
        state.playing[1] = true;
        match f1_commands(
            &left,
            &mut F1Modifiers::new(false),
            &state,
            load_bindings("load_stopped_right"),
        ) {
            commands if commands.len() == 1 => match &commands[0] {
                dj_domain::DjCommand::Load { deck, .. } => assert_eq!(*deck, dj_domain::DeckId::D),
                other => panic!("with B playing the right key asked for {other:?}"),
            },
            other => panic!("with B playing the right key asked for {other:?}"),
        }
    }

    #[test]
    fn a_load_with_every_deck_of_the_side_playing_asks_for_nothing() {
        let mut state = DeckFactsShared {
            browser_cursor: Some("/music/a.flac".to_string()),
            ..DeckFactsShared::default()
        };
        state.playing[1] = true;
        state.playing[3] = true;
        let right = dj_controller_core::ControlEvent::button("f1.browse", true);
        assert!(
            f1_commands(
                &right,
                &mut F1Modifiers::new(false),
                &state,
                load_bindings("load_stopped_right")
            )
            .is_empty()
        );
        state.browser_cursor = None;
        assert!(
            f1_commands(
                &right,
                &mut F1Modifiers::new(false),
                &state,
                load_bindings("load_stopped_right")
            )
            .is_empty()
        );
    }

    #[test]
    fn the_encoder_steps_and_the_push_toggles_the_browser() {
        let state = DeckFactsShared::default();
        // The driver turns a position delta into a step: three detents one way are three rows that way.
        let twist = dj_controller_core::ControlEvent::level("f1.encoder", -3.0);
        assert_eq!(
            f1_commands(&twist, &mut F1Modifiers::new(false), &state, bindings()),
            vec![dj_domain::DjCommand::BrowserStep { delta: -3 }]
        );
        // The push asks for a toggle, not a direction: this worker holds no snapshot on a rig without a deck panel, and
        // the engine is the one that knows whether the browser is on screen.
        let push = events("f1.select_push");
        assert_eq!(
            f1_commands(&push, &mut F1Modifiers::new(false), &state, bindings()),
            vec![dj_domain::DjCommand::BrowserToggle]
        );
    }

    #[test]
    fn the_s4_plays_from_its_own_profile() {
        // The S4 is on a profile like the F1: its compiled-in layout names every control the protocol carries, and a
        // key the layout binds is answered through the same command builder the F1 uses (owner's instruction, 29.11).
        let Some(layout) = dj_profiles::Library::builtin("s4mk3") else {
            panic!("the S4 has no compiled-in layout");
        };
        let state = DeckFactsShared::default();
        let play = f1_commands(
            &events("s4mk3.deck_a.play_pause"),
            &mut F1Modifiers::new(false),
            &state,
            &layout.bindings,
        );
        assert_eq!(
            play,
            vec![dj_domain::DjCommand::Play {
                deck: dj_domain::DeckId::A,
                enabled: true
            }],
            "PLAY on deck A does not ask the engine to play"
        );
        // A filled hotcue slot jumps to it, an empty one stores a point — the panel's own rule, kept by the profile.
        let mut state = DeckFactsShared::default();
        state.cues[0][2] = true;
        let jump = f1_commands(
            &events("s4mk3.deck_a.hotcue3"),
            &mut F1Modifiers::new(false),
            &state,
            &layout.bindings,
        );
        assert!(
            matches!(jump.first(), Some(dj_domain::DjCommand::Cue { .. })),
            "a hotcue key on the S4 asks for nothing: {jump:?}"
        );
    }

    #[test]
    fn the_deck_keys_ask_for_what_the_panel_asks_of_them() {
        let mut layout = bindings().clone();
        // LOAD, the bend keys, PFL and the rail's keys: each is one line of a profile, and each has to turn into the
        // engine's own command.
        for (organ, action) in [
            ("f1.grid1", "deck_a.load"),
            ("f1.play1", "deck_a.nudge_forward"),
            ("f1.play2", "deck_a.nudge_back"),
            ("f1.grid2", "channel_cue_a"),
            ("f1.grid3", "browser_place_step_up"),
            ("f1.grid4", "browser_place_step_down"),
            ("f1.grid5", "browser_place_toggle"),
        ] {
            layout.insert(organ.to_string(), action.to_string());
        }
        // LOAD takes the row under the cursor: with no cursor there is nothing to load, and the command is silence (the
        // panel is told so by the deck staying empty).
        let state = DeckFactsShared {
            browser_cursor: Some("/music/a.flac".to_string()),
            ..DeckFactsShared::default()
        };
        let load = f1_commands(
            &events("f1.grid1"),
            &mut F1Modifiers::new(false),
            &state,
            &layout,
        );
        assert!(
            matches!(load.first(), Some(dj_domain::DjCommand::Load { .. })),
            "LOAD asked for {load:?}"
        );
        for (organ, forward) in [("f1.play1", true), ("f1.play2", false)] {
            let commands = f1_commands(
                &events(organ),
                &mut F1Modifiers::new(false),
                &state,
                &layout,
            );
            assert!(
                matches!(
                    commands.first(),
                    Some(dj_domain::DjCommand::Nudge { amount, .. })
                        if (*amount > 0.0) == forward
                ),
                "{organ} asked for {commands:?}"
            );
        }
        // PFL is a switch against what the channel does now, not against a guess.
        let mut monitoring = DeckFactsShared::default();
        let on = f1_commands(
            &events("f1.grid2"),
            &mut F1Modifiers::new(false),
            &monitoring,
            &layout,
        );
        assert!(
            matches!(
                on.first(),
                Some(dj_domain::DjCommand::SetChannelCue { on: true, .. })
            ),
            "the empty channel's PFL asked for {on:?}"
        );
        monitoring.monitoring[0] = true;
        let off = f1_commands(
            &events("f1.grid2"),
            &mut F1Modifiers::new(false),
            &monitoring,
            &layout,
        );
        assert!(
            matches!(
                off.first(),
                Some(dj_domain::DjCommand::SetChannelCue { on: false, .. })
            ),
            "a channel already in the headphones asked for {off:?}"
        );
        // The rail's fixed directions, and its open/close.
        for (organ, down) in [("f1.grid3", false), ("f1.grid4", true)] {
            let commands = f1_commands(
                &events(organ),
                &mut F1Modifiers::new(false),
                &state,
                &layout,
            );
            assert!(
                matches!(
                    commands.first(),
                    // Walking up the rail is a step towards the top of the list, which is a negative delta.
                    Some(dj_domain::DjCommand::BrowserPlaceStep { delta }) if (*delta < 0) != down
                ),
                "{organ} asked for {commands:?}"
            );
        }
    }

    #[test]
    fn the_s4_mixer_speaks_through_its_profile() {
        let Some(layout) = dj_profiles::Library::builtin("s4mk3") else {
            panic!("the S4 has no layout");
        };
        let state = DeckFactsShared::default();
        let fader = dj_controller_core::ControlEvent::level("s4mk3.channel_a.fader", 0.25);
        let commands = f1_commands(
            &fader,
            &mut F1Modifiers::new(false),
            &state,
            &layout.bindings,
        );
        assert!(
            matches!(
                commands.first(),
                Some(dj_domain::DjCommand::SetChannelFader { position, .. })
                    if (*position - 0.25).abs() < 0.01
            ),
            "the S4's channel fader asked for {commands:?}"
        );
        let eq = dj_controller_core::ControlEvent::level("s4mk3.channel_b.eq_low", 0.0);
        let commands = f1_commands(&eq, &mut F1Modifiers::new(false), &state, &layout.bindings);
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, dj_domain::DjCommand::SetChannelEq { .. })),
            "the S4's equaliser asked for {commands:?}"
        );
        let cross = dj_controller_core::ControlEvent::level("s4mk3.mixer.crossfader", 0.0);
        let commands = f1_commands(
            &cross,
            &mut F1Modifiers::new(false),
            &state,
            &layout.bindings,
        );
        assert_eq!(
            commands,
            vec![dj_domain::DjCommand::SetCrossfader { position: 0.0 }],
            "the S4's crossfader does not reach the engine"
        );
    }

    #[test]
    fn the_s4_browser_walks_from_its_profile() {
        let Some(layout) = dj_profiles::Library::builtin("s4mk3") else {
            panic!("the S4 has no compiled-in layout");
        };
        let state = DeckFactsShared::default();
        // A turn: the driver says which way, the profile says what a turn does — one row of the list, per detent.
        let right = dj_controller_core::ControlEvent::level("s4mk3.panel.encoder", 1.0);
        assert_eq!(
            f1_commands(
                &right,
                &mut F1Modifiers::new(false),
                &state,
                &layout.bindings
            ),
            vec![dj_domain::DjCommand::BrowserStep { delta: 1 }]
        );
        // The S4's branch turns the driver's "zero means left" into a signed step before the profile sees it; the step
        // below is that normalised value.
        let left = dj_controller_core::ControlEvent::level("s4mk3.panel.encoder_right", -1.0);
        assert_eq!(
            f1_commands(
                &left,
                &mut F1Modifiers::new(false),
                &state,
                &layout.bindings
            ),
            vec![dj_domain::DjCommand::BrowserStep { delta: -1 }],
            "the right knob's left turn is a step of zero — the knob would not walk"
        );
        // The VIEW key asks the engine to toggle the list, and a knob press loads into a stopped deck of its own side.
        let view = events("s4mk3.panel.view");
        assert_eq!(
            f1_commands(
                &view,
                &mut F1Modifiers::new(false),
                &state,
                &layout.bindings
            ),
            vec![dj_domain::DjCommand::BrowserToggle]
        );
        let press = events("s4mk3.panel.encoder_press");
        let commands = f1_commands(
            &press,
            &mut F1Modifiers::new(false),
            &state,
            &layout.bindings,
        );
        assert!(
            commands.is_empty() || matches!(commands[0], dj_domain::DjCommand::Load { .. }),
            "a knob press asks for something other than a load: {commands:?}"
        );
        // With Shift the same knobs walk the rail, in the direction of the turn.
        let mut shifted = F1Modifiers::new(false);
        shifted.shift = true;
        let rail = dj_controller_core::ControlEvent::level("s4mk3.panel.encoder", -1.0);
        assert_eq!(
            f1_commands(&rail, &mut shifted, &state, &layout.bindings),
            vec![dj_domain::DjCommand::BrowserPlaceStep { delta: -1 }]
        );
    }

    #[test]
    fn shift_marks_the_faders_buttons_meaning() {
        // f1.shift не шлёт команд, а меняет модификатор.
        let state = DeckFactsShared::default();
        let mut modifiers = F1Modifiers::new(false);
        let press = events("f1.shift");
        assert!(f1_commands(&press, &mut modifiers, &state, bindings()).is_empty());
        assert!(modifiers.shift);
        let release = dj_controller_core::ControlEvent::button("f1.shift", false);
        let _ = f1_commands(&release, &mut modifiers, &state, bindings());
        assert!(!modifiers.shift);
    }

    #[test]
    fn the_shift_lock_holds_shift_down_until_the_next_press() {
        // `f1.modes.shift_lock = on`: one press holds Shift, the release does not drop it, the next press lets it go —
        // a modifier chord that takes one hand (owner's design, 29.11).
        let state = DeckFactsShared::default();
        let mut modifiers = F1Modifiers::new(true);
        let press = events("f1.shift");
        let release = dj_controller_core::ControlEvent::button("f1.shift", false);
        let _ = f1_commands(&press, &mut modifiers, &state, bindings());
        assert!(modifiers.shift, "the press did not hold Shift down");
        let _ = f1_commands(&release, &mut modifiers, &state, bindings());
        assert!(modifiers.shift, "the release dropped a held Shift");
        let _ = f1_commands(&press, &mut modifiers, &state, bindings());
        assert!(!modifiers.shift, "the second press did not let Shift go");
        let _ = f1_commands(&release, &mut modifiers, &state, bindings());
        assert!(!modifiers.shift, "the lock came back on its own");
    }

    #[test]
    fn the_profile_turns_the_shift_lock_on() {
        let mut bindings = bindings().clone();
        assert!(!F1Lights::from_bindings(&bindings).shift_lock);
        bindings.insert("f1.modes.shift_lock".to_string(), "on".to_string());
        assert!(F1Lights::from_bindings(&bindings).shift_lock);
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dj-controller: {error}");
            ExitCode::from(2)
        }
    }
}

fn run(arguments: &[String]) -> Result<(), String> {
    // `--actions` prints the vocabulary a profile — and now a key — can name. The window reads this list instead of
    // keeping its own: an action the service knows and the settings page does not is a key nobody can bind.
    if arguments.iter().any(|argument| argument == "--actions") {
        for name in dj_controller_core::Action::discrete_names() {
            println!("{name}");
        }
        return Ok(());
    }

    let mut mode = Mode::Status;
    // `--check` reads better before or after the command it modifies, and a flag whose meaning depends on word order is a
    // flag that will be written the other way by the next person.
    let mut screens_check = false;
    // Set only in the copy Windows starts for the install (`--elevated`), and the file it writes its answer into.
    let mut screens_elevated = false;
    let mut screens_report: Option<String> = None;
    let mut reports = 200_usize;
    let mut engine: Option<String> = None;
    let mut sweep_from = 0usize;
    let mut sweep_to = dj_controller_s4mk3::lights::LIGHTS_LENGTH - 1;
    let mut sweep_colour = 4u8;
    let mut sweep_interval_ms = 800u64;
    let mut sweep_body_only = false;
    let mut sweep_send = false;
    let mut sweep_colours: Vec<u8> = vec![4];
    let mut rest_colour: Option<dj_controller_s4mk3::Colour> = None;
    let mut night = false;
    let mut rounds = 3usize;
    // How long a colour probe holds the panel: long enough to walk over to the controller and look.
    let mut pads_seconds = 6.0f32;
    // `--pad-set` may be given once per pad: the colours collect until a flag that is not one of them arrives.
    let mut pad_sets: Vec<(u8, [u8; 3])> = Vec::new();
    let mut shifted = false;
    let mut pick_out: Option<String> = None;
    let mut screen_panel = dj_controller_s4mk3::Screen::Left;
    let mut inputs_map: Option<String> = None;
    let mut family: Option<Family> = None;
    let mut watch_seconds = 30.0_f32;
    let mut device_name: Option<String> = None;
    let mut device_family_name: Option<String> = None;
    let mut midi_port: Option<String> = None;
    let mut settings: Option<String> = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--status" => mode = Mode::Status,
            "--list" => mode = Mode::List,
            "--family" => {
                let Some(name) = arguments.get(index + 1) else {
                    return Err(format!("--family wants a name. {USAGE}"));
                };
                family = Some(Family::by_name(name).ok_or_else(|| {
                    format!(
                        "--family: no controller called {name:?}; this build knows s4mk3, z1, f1 and midi"
                    )
                })?);
                // The same word names the family of a device being added: `--device add ... --family s4mk3`
                // is one sentence, and reading only the first half made the window's Use switch add nothing
                // (owner's report, 01.12).
                if let Mode::Device { family: slot, .. } = &mut mode {
                    *slot = Some(name.clone());
                }
                device_family_name = Some(name.clone());
                index += 1;
            }
            "--profile" => {
                let Some(sub) = arguments.get(index + 1) else {
                    return Err(format!("--profile wants list|show|copy|remove. {USAGE}"));
                };
                if !matches!(
                    sub.as_str(),
                    "list" | "show" | "copy" | "remove" | "save" | "new"
                ) {
                    return Err(format!(
                        "--profile: no such action {sub:?}; this build knows list, show, copy and remove"
                    ));
                }
                mode = Mode::Profile {
                    action: sub.clone(),
                    name: None,
                    new_name: None,
                    bindings: None,
                };
                index += 1;
            }
            "--name" => {
                let Some(name) = arguments.get(index + 1) else {
                    return Err(format!("--name wants a profile or device name. {USAGE}"));
                };
                if let Mode::Profile { name: slot, .. } = &mut mode {
                    *slot = Some(name.clone());
                }
                if let Mode::Device { name: slot, .. } = &mut mode {
                    *slot = Some(name.clone());
                }
                index += 1;
            }
            "--physical" => {
                let Some(name) = arguments.get(index + 1) else {
                    return Err(format!("--physical wants a USB path. {USAGE}"));
                };
                if let Mode::Device { physical: slot, .. } = &mut mode {
                    *slot = Some(name.clone());
                }
                index += 1;
            }
            "--enabled" => {
                let Some(value) = arguments.get(index + 1) else {
                    return Err(format!("--enabled wants true or false. {USAGE}"));
                };
                let parsed = match value.as_str() {
                    "true" | "on" | "1" => true,
                    "false" | "off" | "0" => false,
                    _ => {
                        return Err(format!(
                            "--enabled: {value:?} is not true or false. {USAGE}"
                        ));
                    }
                };
                if let Mode::Device { enabled: slot, .. } = &mut mode {
                    *slot = Some(parsed);
                }
                index += 1;
            }
            "--with-profile" => {
                let Some(name) = arguments.get(index + 1) else {
                    return Err(format!("--with-profile wants a profile name. {USAGE}"));
                };
                if let Mode::Device {
                    with_profile: slot, ..
                } = &mut mode
                {
                    *slot = Some(name.clone());
                }
                index += 1;
            }
            "--bindings" => {
                let Some(text) = arguments.get(index + 1) else {
                    return Err(format!(
                        "--bindings wants organ=action|organ2=action2. {USAGE}"
                    ));
                };
                if let Mode::Profile { bindings: slot, .. } = &mut mode {
                    *slot = Some(text.clone());
                }
                index += 1;
            }
            "--new-name" => {
                let Some(name) = arguments.get(index + 1) else {
                    return Err(format!("--new-name wants a profile name. {USAGE}"));
                };
                if let Mode::Profile { new_name: slot, .. } = &mut mode {
                    *slot = Some(name.clone());
                }
                if let Mode::Device { new_name: slot, .. } = &mut mode {
                    *slot = Some(name.clone());
                }
                index += 1;
            }
            "--organs" => mode = Mode::Organs,
            "--devices" => mode = Mode::DeviceScan,
            // The file the caller is looking at. The window passes its own, so a session started with
            // `--settings` edits that file and not the default one (owner's report, 01.12).
            "--settings" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--settings wants a file name. {USAGE}"));
                };
                settings = Some(path.clone());
                index += 1;
            }
            "--device" => {
                let Some(sub) = arguments.get(index + 1) else {
                    return Err(format!(
                        "--device wants add|rename|remove|set-profile|set-enabled|list, or the name of a registered controller. {USAGE}"
                    ));
                };
                if is_device_action(sub) {
                    mode = Mode::Device {
                        action: sub.clone(),
                        name: None,
                        new_name: None,
                        family: device_family_name.clone(),
                        physical: None,
                        with_profile: None,
                        enabled: None,
                    };
                } else if device_action_flags_follow(arguments, index) {
                    // Flags that only a `--device` subcommand takes, with a subcommand nobody knows: that is a
                    // typo, and it used to be read as a device's name and pass silently (owner's report, 01.12:
                    // the Use switch saved nothing and the row read "off" after a restart).
                    return Err(format!(
                        "--device: no such action {sub:?}; it takes add|rename|remove|set-profile|set-enabled|list. {USAGE}"
                    ));
                } else {
                    // The other reading of `--device <name>`: status and capture look at one instance's node.
                    device_name = Some(sub.clone());
                }
                index += 1;
            }
            "--replay" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--replay wants a file name. {USAGE}"));
                };
                mode = Mode::Replay(path.clone());
                index += 1;
            }
            "--engine" => {
                let Some(endpoint) = arguments.get(index + 1) else {
                    return Err(format!("--engine wants an endpoint. {USAGE}"));
                };
                engine = Some(endpoint.clone());
                index += 1;
            }
            // The screens on Windows: the interface is a vendor bulk one, and Windows hands it to the vendor's driver.
            // This is the one command that asks for the driver package to be bound, and it says what it found first.
            "--screens-driver" => {
                mode = Mode::ScreensDriver {
                    check: screens_check,
                };
            }
            "--check" => {
                screens_check = true;
                if let Mode::ScreensDriver { check } = &mut mode {
                    *check = true;
                }
            }
            // Internal, and absent from the usage line on purpose: a person never types these. `--screens-driver`
            // starts an elevated copy of itself, and that copy is the one carrying `--elevated` plus the file it
            // writes its answer into (its own console closes with it, and the answer has to reach the DJ's).
            "--elevated" => screens_elevated = true,
            "--report" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--report wants a file name. {USAGE}"));
                };
                screens_report = Some(path.clone());
                index += 1;
            }
            "--lights-demo" => mode = Mode::LightsDemo,
            "--lights-show" => mode = Mode::LightsShow,
            "--lights-night" => {
                night = true;
                mode = Mode::LightsShow;
            }
            "--rest" => {
                let Some(name) = arguments.get(index + 1) else {
                    return Err(format!("--rest wants a colour name. {USAGE}"));
                };
                rest_colour = Some(
                    dj_controller_s4mk3::lights::colour_by_name(name)
                        .ok_or_else(|| format!("--rest: no colour called {name:?}"))?,
                );
                index += 1;
            }
            "--rounds" => {
                rounds = arguments
                    .get(index + 1)
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| "--rounds wants a number".to_string())?;
                index += 1;
            }
            "--lights-colour-walk" => {
                // The word after the flag is optional: no argument means the whole panel, which is how a button that
                // ignores colour is spotted — it stays as it is while everything around it changes.
                let what = match arguments.get(index + 1).map(String::as_str) {
                    Some(value)
                        if value == "left"
                            || value == "right"
                            || value == "all"
                            || value.parse::<u8>().is_ok() =>
                    {
                        index += 1;
                        value.to_string()
                    }
                    _ => "all".to_string(),
                };
                mode = Mode::LightsColourWalk(what);
            }
            "--shift" => shifted = true,
            "--lights-off" => mode = Mode::LightsOff,
            "--ring-probe" => mode = Mode::RingProbe,
            // The F1's lights are a probe like the S4's ring is: the panel's own numbering is asked, not guessed.
            "--pads-probe" => mode = Mode::PadsProbe,
            "--pads-walk" => {
                mode = Mode::PadsColour {
                    colour: None,
                    walk: true,
                    seconds: pads_seconds,
                }
            }
            "--pad-set" => {
                let Some(arg) = arguments.get(index + 1) else {
                    return Err(format!("--pad-set wants <pad>:<rrggbb>. {USAGE}"));
                };
                index += 1;
                let (pad, colour) = parse_pad_set(arg)?;
                pad_sets.push((pad, colour));
                mode = Mode::PadsSet {
                    colours: pad_sets.clone(),
                    seconds: pads_seconds,
                };
            }
            "--pads-ramp" => {
                let Some(arg) = arguments.get(index + 1) else {
                    return Err(format!("--pads-ramp wants six hex digits. {USAGE}"));
                };
                index += 1;
                let colour = hex_rgb(arg)
                    .ok_or_else(|| format!("--pads-ramp wants six hex digits, not {arg:?}"))?;
                mode = Mode::PadsRamp {
                    colour: Some(colour),
                    walk: false,
                    seconds: pads_seconds,
                }
            }
            "--pads-ramp-walk" => {
                mode = Mode::PadsRamp {
                    colour: None,
                    walk: true,
                    seconds: pads_seconds,
                }
            }
            "--pads-colour" => {
                let Some(arg) = arguments.get(index + 1) else {
                    return Err(format!("--pads-colour wants six hex digits. {USAGE}"));
                };
                index += 1;
                let colour = hex_rgb(arg)
                    .ok_or_else(|| format!("--pads-colour wants six hex digits, not {arg:?}"))?;
                mode = Mode::PadsColour {
                    colour: Some(colour),
                    walk: false,
                    seconds: pads_seconds,
                }
            }
            "--pads-seconds" => {
                let Some(arg) = arguments.get(index + 1) else {
                    return Err(format!("--pads-seconds wants a number. {USAGE}"));
                };
                index += 1;
                pads_seconds = arg
                    .parse::<f32>()
                    .map_err(|_| format!("--pads-seconds wants a number, not {arg:?}"))?;
            }
            "--organ-detect" => mode = Mode::OrganDetect { seconds: 8.0 },
            "--serve" => mode = Mode::Serve,
            "--midi-ports" => mode = Mode::MidiPorts,
            "--midi-listen" => mode = Mode::MidiListen,
            "--midi-send" => {
                let Some(organ) = arguments.get(index + 1) else {
                    return Err(format!("--midi-send wants <organ> <value>. {USAGE}"));
                };
                let Some(value) = arguments.get(index + 2) else {
                    return Err(format!("--midi-send wants <organ> <value>. {USAGE}"));
                };
                let value: u8 = value
                    .parse()
                    .ok()
                    .filter(|parsed| *parsed <= 127)
                    .ok_or_else(|| {
                        format!("--midi-send wants a value 0…127, not {value:?}. {USAGE}")
                    })?;
                mode = Mode::MidiSend {
                    organ: organ.clone(),
                    value,
                };
                index += 2;
            }
            "--port" => {
                let Some(name) = arguments.get(index + 1) else {
                    return Err(format!("--port wants a MIDI input port name. {USAGE}"));
                };
                midi_port = Some(name.clone());
                index += 1;
            }
            "--inputs-watch" => mode = Mode::InputsWatch,
            "--node-rates" => mode = Mode::NodeRates,
            "--wheel-init" => mode = Mode::WheelInit,
            "--inputs-learn" => mode = Mode::InputsLearn,
            "--inputs" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--inputs wants a map file. {USAGE}"));
                };
                inputs_map = Some(path.clone());
                index += 1;
            }
            "--seconds" => {
                let Some(text) = arguments.get(index + 1) else {
                    return Err(format!("--seconds wants a number. {USAGE}"));
                };
                watch_seconds = text
                    .parse::<f32>()
                    .map_err(|_| format!("--seconds wants a number of seconds, got {text}"))?;
                index += 1;
            }
            "--screen-from" => mode = Mode::ScreenFrom,
            "--screen-send" => mode = Mode::ScreenSend,
            "--screen-off" => mode = Mode::ScreenOff,
            "--farewell" => mode = Mode::Farewell,
            "--farewell-preview" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--farewell-preview wants a file name. {USAGE}"));
                };
                mode = Mode::FarewellPreview(path.clone());
                index += 1;
            }
            "--panel" => {
                let Some(side) = arguments.get(index + 1) else {
                    return Err(format!("--panel wants left or right. {USAGE}"));
                };
                screen_panel = match side.as_str() {
                    "left" => dj_controller_s4mk3::Screen::Left,
                    "right" => dj_controller_s4mk3::Screen::Right,
                    other => return Err(format!("--panel wants left or right, got {other}")),
                };
                index += 1;
            }
            "--out" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--out wants a file name. {USAGE}"));
                };
                pick_out = Some(path.clone());
                index += 1;
            }
            "--lights-pick" => {
                let what = match arguments.get(index + 1).map(String::as_str) {
                    Some(value)
                        if value == "left"
                            || value == "right"
                            || value == "all"
                            || value.parse::<u8>().is_ok() =>
                    {
                        index += 1;
                        value.to_string()
                    }
                    _ => "all".to_string(),
                };
                mode = Mode::LightsPick(what);
            }
            "--lights-bright" => {
                let Some(byte) = arguments.get(index + 1) else {
                    return Err(format!("--lights-bright wants a byte number. {USAGE}"));
                };
                let byte: u8 = byte
                    .parse()
                    .map_err(|_| format!("--lights-bright wants a byte number, got {byte}"))?;
                mode = Mode::LightsBright(byte);
                index += 1;
            }
            "--lights-fill" => {
                let Some(code) = arguments.get(index + 1) else {
                    return Err(format!("--lights-fill wants a code. {USAGE}"));
                };
                let code: u8 = code
                    .parse()
                    .map_err(|_| format!("--lights-fill wants one byte, got {code}"))?;
                mode = Mode::LightsFill(code);
                index += 1;
            }
            "--lights-map" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--lights-map wants a file name. {USAGE}"));
                };
                mode = Mode::LightsMap(path.clone());
                index += 1;
            }
            "--lights-colours" => {
                let Some(byte) = arguments.get(index + 1) else {
                    return Err(format!("--lights-colours wants a byte number. {USAGE}"));
                };
                let byte: usize = byte
                    .parse()
                    .map_err(|_| format!("--lights-colours wants a byte number, got {byte}"))?;
                mode = Mode::LightsColours(byte);
                index += 1;
            }
            "--colours" => {
                let Some(list) = arguments.get(index + 1) else {
                    return Err(format!("--colours wants a list like 4,8,12. {USAGE}"));
                };
                sweep_colours = dj_controller_s4mk3::lights::colours(list)?;
                index += 1;
            }
            // The sweep's own parameters are flags of their own: a person types them in whatever order reads well, and
            // an option that only works after one particular command is a trap (`--lights-map map.txt --from 0` used to
            // fail on `--from`).
            "--from" => {
                sweep_from = arguments
                    .get(index + 1)
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| "--from wants a byte number".to_string())?;
                index += 1;
            }
            "--to" => {
                sweep_to = arguments
                    .get(index + 1)
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| "--to wants a byte number".to_string())?;
                index += 1;
            }
            "--colour" => {
                sweep_colour = arguments
                    .get(index + 1)
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| "--colour wants a colour code".to_string())?;
                index += 1;
            }
            "--interval" => {
                sweep_interval_ms = arguments
                    .get(index + 1)
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| "--interval wants milliseconds".to_string())?;
                index += 1;
            }
            "--body-only" => sweep_body_only = true,
            "--send" => sweep_send = true,
            "--lights-sweep" => mode = Mode::LightsSweep,
            "--screen-preview" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--screen-preview wants a file name. {USAGE}"));
                };
                let mut panel = dj_controller_s4mk3::Screen::Left;
                let mut step = 1;
                if arguments.get(index + 2).map(String::as_str) == Some("--panel") {
                    panel = match arguments.get(index + 3).map(String::as_str) {
                        Some("right") => dj_controller_s4mk3::Screen::Right,
                        Some("left") | None => dj_controller_s4mk3::Screen::Left,
                        Some(other) => {
                            return Err(format!("--panel wants left or right, got {other}"));
                        }
                    };
                    step = 3;
                }
                mode = Mode::ScreenPreview(path.clone(), panel);
                index += step;
            }
            "--capture" => {
                let Some(path) = arguments.get(index + 1) else {
                    return Err(format!("--capture wants a file name. {USAGE}"));
                };
                mode = Mode::Capture(path.clone());
                index += 1;
            }
            "--reports" => {
                let Some(count) = arguments.get(index + 1) else {
                    return Err(format!("--reports wants a number. {USAGE}"));
                };
                reports = count
                    .parse()
                    .map_err(|_| format!("--reports wants a number, got {count}"))?;
                index += 1;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}. {USAGE}")),
        }
        index += 1;
    }

    // Drawing a screen needs neither the device nor the switch: it is how the design is looked at before anything is
    // sent, so it answers even while controller support is off.
    if let Mode::ScreenPreview(path, panel) = &mode {
        return screen_preview(path, *panel);
    }
    // A frame taken from a live engine is the same picture from real numbers: it is written to a file and nothing is
    // sent, so it answers while controller support is off, like the preview above.
    if matches!(mode, Mode::ScreenFrom) {
        return screen_from(engine.as_deref(), pick_out.as_deref(), screen_panel);
    }
    // A dry sweep prints the frames it would send: that needs neither the switch nor a node, and it is how the sweep is
    // tested. Sending is a write to a device, so that half waits for the switch like everything else.
    let dry_sweep = Sweep {
        from: sweep_from,
        to: sweep_to,
        colour: sweep_colour,
        colours: sweep_colours.clone(),
        interval_ms: sweep_interval_ms,
        body_only: sweep_body_only,
    };
    if matches!(mode, Mode::LightsSweep) && !sweep_send {
        return lights_sweep(&[], &dry_sweep, false);
    }
    // The map has a dry half too: it prints the bytes it would light, which is how it is checked without a device.
    if let Mode::LightsFill(code) = mode
        && !sweep_send
    {
        return lights_fill(&[], code, false, sweep_body_only);
    }
    if let Mode::LightsPick(what) = mode.clone()
        && !sweep_send
    {
        return lights_pick(
            &[],
            &what,
            pick_out.as_deref(),
            sweep_interval_ms,
            false,
            sweep_body_only,
        );
    }
    if let Mode::LightsColourWalk(what) = mode.clone()
        && !sweep_send
    {
        return lights_colour_walk(
            &[],
            &what,
            shifted,
            sweep_interval_ms,
            false,
            sweep_body_only,
        );
    }
    if let Mode::LightsBright(byte) = mode
        && !sweep_send
    {
        return lights_bright(
            &[],
            byte,
            sweep_colour,
            rounds,
            sweep_interval_ms,
            false,
            sweep_body_only,
        );
    }
    if matches!(mode, Mode::LightsDemo) && !sweep_send {
        return lights_demo(&[], &dry_sweep, false);
    }
    if let Mode::LightsMap(path) = &mode
        && !sweep_send
    {
        return lights_map(&[], path, &dry_sweep);
    }

    let sweep = Sweep {
        from: sweep_from,
        to: sweep_to,
        colour: sweep_colour,
        colours: sweep_colours.clone(),
        interval_ms: sweep_interval_ms,
        body_only: sweep_body_only,
    };

    // What a mode cannot work without is checked before the switch, not after it: a machine with controller support off
    // (a fresh install, and the integration run on a machine with no settings at all) answered `--serve` with "nothing to
    // do" and exit code 0 — a service nobody started, to a caller that asked for one (owner's CI report, 25.11).
    if engine.is_none()
        && let Some(flag) = mode_wanting_an_engine(&mode)
    {
        return Err(format!("{flag} wants --engine <endpoint>. {USAGE}"));
    }

    // The driver of the screens' interface is a property of the machine, not of a setting: the copy that runs this
    // command is the copy whose screens never opened, and "controller support is off" is a normal state of exactly that
    // copy (a fresh install). So this mode answers before the settings are read — it opens no panel and lights nothing.
    // The arm in the switch below stays because a switch has to name every mode.
    if let Mode::ScreensDriver { check } = &mode {
        let devices = HidTransport::new().enumerate().unwrap_or_default();
        return screens_driver(
            *check,
            screens_elevated,
            screens_report.as_deref().map(std::path::Path::new),
            &devices,
        );
    }

    let settings_path = settings.as_deref().map(std::path::PathBuf::from);
    let (config, file) = dj_config::Config::load_or_default(settings_path.as_deref())
        .map_err(|error| format!("the settings file cannot be read: {error}"))?;
    // The profile files and the device list are files, not the panel: they answer whether controller support is on or
    // off. With the switch off the window could not read a profile back nor list the controllers it is offering the
    // switch for — and a setting written to a profile would look lost on the next start (owner's report, 29.11).
    // What a device is made of is a fact about the hardware, not about the switch: the window offers a profile's
    // controls while controller support may be off, and an editor that answers nothing would look broken.
    let files_only = matches!(
        mode,
        Mode::Profile { .. }
            | Mode::Device { .. }
            | Mode::DeviceScan
            | Mode::Organs
            | Mode::MidiPorts
            | Mode::MidiListen
            | Mode::MidiSend { .. }
    );
    if !config.controller.enabled && !files_only {
        // The important line: with the setting off, nothing is opened and nothing is started.
        println!(
            "dj-controller: controller support is off in {}; nothing to do",
            file.map_or_else(
                || "the settings".to_string(),
                |path| path.display().to_string()
            )
        );
        return Ok(());
    }

    // The settings name devices by sections; with none of them present, the switch is on but nothing is claimed —
    // the same words the launcher prints before spawning us, here on the service's own log.
    let plans = device_plans(&config.controller);
    if plans.is_empty() && !files_only {
        println!(
            "dj-controller: controller support is on, but no settings section names a device; nothing to do"
        );
        return Ok(());
    }

    // Profiles live in the data directory; the window and the command line both work with the same files, and the
    // service loads one profile per registered instance at start (a profile change takes a restart, like every other
    // controller setting).
    let profiles: Option<dj_profiles::Library> =
        dj_paths::profiles_dir().map(dj_profiles::Library::new);

    // `--device` names a registered instance: status and capture then look at its node alone.
    let chosen_device = device_name
        .as_deref()
        .map(|name| {
            config
                .controller
                .devices()
                .iter()
                .find(|device| device.name == name)
                .ok_or_else(|| {
                    let known = config
                        .controller
                        .devices()
                        .iter()
                        .map(|device| device.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    if known.is_empty() {
                        "--device: the settings register no controllers at all; name one under [[controller.devices]]"
                            .to_string()
                    } else {
                        format!("--device: no controller named {name:?}; the settings register: {known}")
                    }
                })
        })
        .transpose()?;

    // The colours the panel shows are settings: the file decides, and `--rest` overrides one of them for a night of
    // trying colours out. Each family keeps its own settings in its own section; a run without the S4 section has no
    // S4 panel to light, so the defaults are the honest answer.
    let s4 = config.controller.s4mk3.as_ref();
    let default_lights = dj_config::ControllerLights::default();
    let default_fx = dj_config::ControllerFx::default();
    let lights = s4.map(|section| &section.lights).unwrap_or(&default_lights);
    let fx = s4.map(|section| &section.fx).unwrap_or(&default_fx);
    let mut palette = palette_from(lights, fx);
    // The palette line is talk for the service that lights the panel — not for the human-facing stores whose output
    // the settings window parses line by line ("palette hotcue …" once became a controller; a doubled ''default'' was
    // the old CLI printing it twice — owner's live reports). Only the panel jobs may speak it.
    if matches!(mode, Mode::Serve | Mode::LightsShow) {
        println!(
            "dj-controller: palette hotcue {:?}, loop {:?}, resting {:?}, night {}",
            palette.hotcue, palette.loop_, palette.resting, lights.night
        );
    }
    if let Some(resting) = rest_colour {
        palette.resting = resting;
    }
    // The night mode is a setting, and `--lights-night` only forces it on for one run: a service started by the
    // application has no flags, and the panel it lights must be the panel the settings describe.
    if lights.night {
        night = true;
    }

    let transport = HidTransport::new();
    let devices = transport
        .enumerate()
        .map_err(|error| format!("the HID nodes cannot be listed: {error}"))?;
    match mode {
        Mode::Status => status(&devices, family.unwrap_or(Family::S4Mk3), chosen_device),
        Mode::ScreensDriver { check } => screens_driver(
            check,
            screens_elevated,
            screens_report.as_deref().map(std::path::Path::new),
            &devices,
        ),
        Mode::List => {
            list(&devices);
            Ok(())
        }
        Mode::Organs => {
            organs(family.unwrap_or(Family::S4Mk3));
            Ok(())
        }
        Mode::DeviceScan => {
            devices_scan(&devices, config.controller.devices());
            Ok(())
        }
        Mode::Capture(path) => capture(
            &transport,
            &devices,
            &path,
            reports,
            family.unwrap_or(Family::S4Mk3),
            chosen_device,
        ),
        Mode::Replay(path) => replay(&path, engine.as_deref()),
        Mode::ScreenPreview(path, panel) => screen_preview(&path, panel),
        Mode::LightsMap(path) => lights_map(&devices, &path, &sweep),
        Mode::LightsColours(byte) => lights_colours(&devices, byte, &sweep),
        Mode::LightsDemo => lights_demo(&devices, &sweep, sweep_send),
        Mode::LightsShow => {
            // The S4's own profile carries the DJ's lamp rules; the panel paints them over the palette (owner's
            // instruction, 02.12: «у S4 должна быть возможность описать Lamp Rules так же, как у F1»).
            let rules = lamp_rules(&s4_profile_bindings(
                profiles.as_ref(),
                config.controller.devices(),
            ));
            lights_show(
                &devices,
                engine.as_deref(),
                sweep_body_only,
                night || lights.night,
                &palette,
                None,
                &rules,
            )
        }
        Mode::LightsFill(code) => lights_fill(&devices, code, sweep_send, sweep_body_only),
        Mode::LightsOff => lights_off(&devices),
        Mode::RingProbe => ring_probe(&devices),
        Mode::PadsProbe => pads_probe(&devices),
        Mode::PadsColour {
            colour,
            walk,
            seconds,
        } => pads_colour(&devices, colour, walk, seconds),
        Mode::PadsRamp {
            colour,
            walk,
            seconds,
        } => pads_ramp(&devices, colour, walk, seconds),
        Mode::PadsSet { colours, seconds } => pads_set(&devices, &colours, seconds),
        Mode::OrganDetect { seconds } => organ_detect(
            &devices,
            seconds,
            family,
            chosen_device,
            midi_port.as_deref(),
        ),
        Mode::MidiPorts => midi_ports(),
        Mode::MidiListen => midi_listen(midi_port.as_deref(), watch_seconds),
        Mode::MidiSend { organ, value } => midi_send(midi_port.as_deref(), &organ, value),
        Mode::Serve => {
            // The service serves every family the build knows: the S4 MK3 has the deck panel and the lights, and the F1
            // has its pads, its play keys and its resting light. A build asked for a family it does not have says so;
            // an F1-only rig used to be refused here, and its panel stayed dark because the service never started
            // (owner's report, 29.11: "this build serves only the S4 MK3, and the settings claim f1").
            if !plans
                .iter()
                .any(|family| matches!(family, Family::S4Mk3 | Family::F1 | Family::Midi))
            {
                println!(
                    "dj-controller: this build serves the S4 MK3 and the F1, and the settings claim {}; nothing to do",
                    plans
                        .iter()
                        .map(|family| family.name())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                return Ok(());
            }
            serve(
                &devices,
                engine.as_deref(),
                ServeOptions {
                    body_only: sweep_body_only,
                    night,
                    palette: &palette,
                    inputs_file: inputs_map.as_deref(),
                    plans: &plans,
                    devices: config.controller.devices(),
                    profiles: profiles.as_ref(),
                    taste: PanelTaste {
                        pfl: s4.map(|section| section.pfl).unwrap_or_default(),
                        scratch_scale: s4.map(|section| section.scratch_scale).unwrap_or(8.0),
                        nudge_scale: s4.map(|section| section.nudge_scale).unwrap_or(4.0e-4),
                    },
                },
            )
        }
        Mode::Profile {
            action,
            name,
            new_name,
            bindings,
        } => run_profile(
            &action,
            family,
            name.as_deref(),
            new_name.as_deref(),
            bindings.as_deref(),
        ),
        Mode::Device {
            action,
            name,
            new_name,
            family,
            physical,
            with_profile,
            enabled,
        } => run_device(DeviceEdit {
            action: &action,
            name: name.as_deref(),
            new_name: new_name.as_deref(),
            family: family.as_deref(),
            physical: physical.as_deref(),
            with_profile: with_profile.as_deref(),
            enabled,
            path: settings_path
                .clone()
                .or_else(dj_config::Config::default_path)
                .ok_or("no config directory; the devices list cannot be edited")?,
        }),
        Mode::InputsWatch => inputs_watch(&devices, watch_seconds),
        Mode::NodeRates => node_rates(&devices, watch_seconds),
        Mode::WheelInit => wheel_init(&devices, watch_seconds),
        Mode::InputsLearn => inputs_learn(&devices, pick_out.as_deref()),
        Mode::ScreenFrom => screen_from(engine.as_deref(), pick_out.as_deref(), screen_panel),
        Mode::ScreenSend => screen_send(engine.as_deref(), screen_panel),
        Mode::ScreenOff => screen_off(),
        Mode::Farewell => farewell(),
        Mode::FarewellPreview(path) => farewell_preview(&path),
        Mode::LightsPick(what) => lights_pick(
            &devices,
            &what,
            pick_out.as_deref(),
            sweep_interval_ms,
            sweep_send,
            sweep_body_only,
        ),
        Mode::LightsColourWalk(what) => lights_colour_walk(
            &devices,
            &what,
            shifted,
            sweep_interval_ms,
            sweep_send,
            sweep_body_only,
        ),
        Mode::LightsBright(byte) => lights_bright(
            &devices,
            byte,
            sweep_colour,
            rounds,
            sweep_interval_ms,
            sweep_send,
            sweep_body_only,
        ),
        Mode::LightsSweep => lights_sweep(&devices, &sweep, sweep_send),
    }
}

#[derive(Debug, Clone)]
enum Mode {
    Status,
    List,
    Capture(String),
    Replay(String),
    ScreenPreview(String, dj_controller_s4mk3::Screen),
    LightsSweep,
    LightsMap(String),
    LightsColours(usize),
    LightsDemo,
    LightsShow,
    LightsFill(u8),
    LightsBright(u8),
    LightsColourWalk(String),
    LightsPick(String),
    ScreenFrom,
    ScreenSend,
    ScreenOff,
    Farewell,
    FarewellPreview(String),
    LightsOff,
    RingProbe,
    PadsProbe,
    /// Paint every pad one colour (`--pads-colour rrggbb`) or walk the pure channels (`--pads-walk`), so a pad whose
    /// channel has died, and a report whose channels are not the ones the notes name, can both be told apart by eye.
    PadsColour {
        /// The colour to paint; `None` with `walk` set walks the channels instead.
        colour: Option<[u8; 3]>,
        walk: bool,
        seconds: f32,
    },
    /// The same colour on all sixteen pads at sixteen brightness steps, or that ramp for each pure channel in turn: the
    /// panel's own gradation, read off the keys instead of assumed.
    /// One colour per named pad (`--pad-set 3:ff0000`), any number of pads: the probe for a single key's colour, where
    /// the ramp is for a whole row.
    PadsSet {
        /// Each pad and the colour it should wear.
        colours: Vec<(u8, [u8; 3])>,
        seconds: f32,
    },
    PadsRamp {
        /// The colour to ramp; `None` with `walk` set ramps red, green, blue and white one after another.
        colour: Option<[u8; 3]>,
        walk: bool,
        seconds: f32,
    },
    OrganDetect {
        seconds: f64,
    },
    Serve,
    MidiPorts,
    MidiListen,
    /// Send one short MIDI message to an output port: `--midi-send midi.ch1.note.60 127 [--port <input>]`.
    MidiSend {
        organ: String,
        value: u8,
    },
    InputsWatch,
    NodeRates,
    WheelInit,
    InputsLearn,
    /// Work with the profile files of a family: `--profile list|show|copy|remove`.
    Profile {
        action: String,
        name: Option<String>,
        new_name: Option<String>,
        bindings: Option<String>,
    },
    /// Add, rename, remove, re-profile or switch a registered device: `--device <add|rename|remove|set-profile|set-enabled|list>`.
    /// The controls of one family, named as the driver names them: `--organs --family s4mk3`. The window's editor
    /// offers exactly these, so a profile cannot be written for a control the device does not have — the hand-typed
    /// list drifted into `channel_a.fader`, which no driver has ever read (owner's report, 02.12).
    Organs,
    DeviceScan,
    Device {
        action: String,
        name: Option<String>,
        new_name: Option<String>,
        family: Option<String>,
        physical: Option<String>,
        with_profile: Option<String>,
        enabled: Option<bool>,
    },
    /// Bind the screens' interface to WinUSB, or say what is missing. Windows only, and never guessed at elsewhere.
    ScreensDriver {
        check: bool,
    },
}

/// Write one screen as a picture a person can open, and say how big the frame would be.
///
/// The design has to be approved by an eye before it goes to a device: a screen verified only by sending bytes is a
/// screen nobody has seen.
fn screen_preview(path: &str, panel: dj_controller_s4mk3::Screen) -> Result<(), String> {
    let (canvas, frame) = dj_controller_s4mk3::screen::sample_frame(panel)
        .map_err(|error| format!("the frame does not fit the panel: {error:?}"))?;
    std::fs::write(path, canvas.to_ppm()).map_err(|error| format!("{path}: {error}"))?;
    let side = match panel {
        dj_controller_s4mk3::Screen::Left => "left",
        dj_controller_s4mk3::Screen::Right => "right",
    };
    println!(
        "dj-controller: {path}: {}x{} pixels; the same picture is {} bytes as a frame for the {side} panel",
        canvas.width(),
        canvas.height(),
        frame.len()
    );
    Ok(())
}

/// Ask the controller which control each byte of the lights report lights up.
///
/// A sweep is the only honest way to learn the map: the protocol notes name the report and the colours but not the
/// per-control bytes, and a copied table would be somebody else's table. One byte at a time, one control at a time, and
/// a person watches and writes down what lit.
///
/// Without `--send` nothing is sent: the frames are printed, which is what makes this testable without a device and
/// without a `udev` rule.
fn lights_sweep(devices: &[DeviceInfo], sweep: &Sweep, send: bool) -> Result<(), String> {
    let (from, to, colour, interval_ms) = (sweep.from, sweep.to, sweep.colour, sweep.interval_ms);
    let reports = dj_controller_s4mk3::lights::sweep(from, to, colour);
    if reports.is_empty() {
        return Err(format!(
            "nothing to sweep: bytes {from}..{to} of a {} byte report",
            dj_controller_s4mk3::lights::LIGHTS_LENGTH
        ));
    }
    let with_id = !sweep.body_only;
    if !send {
        println!(
            "dj-controller: {} reports, {} bytes each on the wire; nothing is sent without --send",
            reports.len(),
            reports[0].wire(with_id).len()
        );
        for (byte, report) in (from..).zip(reports.iter()) {
            println!(
                "dj-controller: byte {byte}: report {} body {} byte {byte} = {colour}",
                report.id,
                report.body.len()
            );
        }
        return Ok(());
    }

    let ours = devices
        .iter()
        .find(|device| device.is(VENDOR, PRODUCT))
        .ok_or_else(|| format!("no {NAME} on this machine"))?;
    let mut sink = dj_hid::write::HidSink::open(ours)
        .map_err(|error| format!("the lights need a writable node: {error}"))?;
    println!(
        "dj-controller: sending {} reports to {}, {} ms apart; watch which control lights",
        reports.len(),
        ours.path.display(),
        interval_ms
    );
    for (byte, report) in (from..).zip(reports.iter()) {
        sink.send(&report.wire(with_id))
            .map_err(|error| format!("byte {byte}: {error}"))?;
        println!("dj-controller: byte {byte}");
        std::thread::sleep(std::time::Duration::from_millis(interval_ms));
    }
    // Leave the panel dark rather than with one light on.
    let _ = sink.send(&dj_controller_s4mk3::lights::LightsReport::dark().wire(with_id));
    println!(
        "dj-controller: done; the sweep lights nothing on its own, so a dark panel is the end of it"
    );
    Ok(())
}

/// What a sweep is: which bytes, in which colour, how fast, and whether the identifier goes first.
///
/// A struct rather than a dozen arguments: the callers differ in one or two fields and would otherwise read as a wall of
/// identical positions.
struct Sweep {
    from: usize,
    to: usize,
    colour: u8,
    colours: Vec<u8>,
    interval_ms: u64,
    body_only: bool,
}

/// Walk the bytes and write down what a person sees.
///
/// The map is not something a document can give: it is what the controller shows when one byte is lit. So the sweep
/// asks, one byte at a time, and appends the answer to a file. An empty answer means "nothing lit" and is not written:
/// an absence in the file is how a missing light is recorded.
fn lights_map(devices: &[DeviceInfo], path: &str, sweep: &Sweep) -> Result<(), String> {
    let (from, to, colour, interval_ms) = (sweep.from, sweep.to, sweep.colour, sweep.interval_ms);
    if from > to {
        return Err(format!("the sweep starts at {from} and ends at {to}"));
    }
    let with_id = !sweep.body_only;
    if devices.is_empty() {
        // The dry half: the bytes, in order, and nothing sent. This is what makes the map tool testable without the
        // controller, and what a person can run to see the range before committing to a session.
        println!(
            "dj-controller: would write the map to {path}: bytes {from}..{to} in colour {colour}, {} bytes on the wire; nothing is sent",
            from_to_width(sweep)
        );
        for byte in from..=to {
            println!("dj-controller: byte {byte} — would ask what lit up");
        }
        return Ok(());
    }
    let mut sink = open_lights(devices)?;
    println!(
        "dj-controller: writing the map to {path}. For each byte type what lit up (empty means nothing); \"done\" stops"
    );
    let mut stdin = std::io::BufReader::new(std::io::stdin());
    for byte in from..=to {
        let Some(report) = dj_controller_s4mk3::lights::LightsReport::one(byte, colour) else {
            break;
        };
        sink.send(&report.wire(with_id))
            .map_err(|error| format!("byte {byte}: {error}"))?;
        println!("dj-controller: byte {byte} — what lit up?");
        let mut answer = String::new();
        std::io::BufRead::read_line(&mut stdin, &mut answer)
            .map_err(|error| format!("reading the answer: {error}"))?;
        let answer = answer.trim();
        if answer == "done" {
            break;
        }
        if let Some(line) = dj_controller_s4mk3::lights::map_line(byte, answer) {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|error| format!("{path}: {error}"))?;
            file.write_all(line.as_bytes())
                .map_err(|error| format!("{path}: {error}"))?;
        }
        std::thread::sleep(std::time::Duration::from_millis(interval_ms));
    }
    let _ = sink.send(&dj_controller_s4mk3::lights::LightsReport::dark().wire(with_id));
    println!("dj-controller: done; the panel is dark again");
    Ok(())
}

/// One byte in several colours: the question the first sweep cannot answer.
///
/// A byte that looks the same in every colour sets "on", not a colour; a byte whose body changes with the code sets the
/// colour itself; a byte that only lights at some codes is a brightness. A person watching says which it was.
fn lights_colours(devices: &[DeviceInfo], byte: usize, sweep: &Sweep) -> Result<(), String> {
    let with_id = !sweep.body_only;
    let mut sink = open_lights(devices)?;
    for colour in &sweep.colours {
        let report =
            dj_controller_s4mk3::lights::LightsReport::one(byte, *colour).ok_or_else(|| {
                format!(
                    "byte {byte} is outside a {} byte report",
                    dj_controller_s4mk3::lights::LIGHTS_LENGTH
                )
            })?;
        sink.send(&report.wire(with_id))
            .map_err(|error| format!("colour {colour}: {error}"))?;
        println!("dj-controller: byte {byte} = colour {colour}");
        std::thread::sleep(std::time::Duration::from_millis(sweep.interval_ms));
    }
    let _ = sink.send(&dj_controller_s4mk3::lights::LightsReport::dark().wire(with_id));
    println!("dj-controller: done; the panel is dark again");
    Ok(())
}

/// Walk every base colour on one control, in both states.
///
/// A green that changes brightness says nothing about blue: each colour is its own pair of codes, and the table is only
/// worth trusting once a person has seen all eighteen.
fn lights_colour_walk(
    devices: &[DeviceInfo],
    what: &str,
    shifted: bool,
    interval_ms: u64,
    send: bool,
    body_only: bool,
) -> Result<(), String> {
    let bytes = dj_controller_s4mk3::lights::bytes_for(what)?;
    let steps = dj_controller_s4mk3::lights::colour_walk(shifted);
    let with_id = !body_only;
    if !send || devices.is_empty() {
        println!(
            "dj-controller: would walk {} steps over {} bytes ({what}):",
            steps.len(),
            bytes.len()
        );
        for step in steps.iter().take(6) {
            println!(
                "dj-controller: code {} — {} {}",
                step.code, step.colour, step.state
            );
        }
        println!("dj-controller: … и так далее по всей таблице цветов");
        return Ok(());
    }
    let mut sink = open_lights(devices)?;
    for step in &steps {
        let report = dj_controller_s4mk3::lights::fill_only(step.code, &bytes);
        sink.send(&report.wire(with_id))
            .map_err(|error| format!("code {}: {error}", step.code))?;
        println!(
            "dj-controller: code {} — {} {}, {} bytes",
            step.code,
            step.colour,
            step.state,
            bytes.len()
        );
        std::thread::sleep(std::time::Duration::from_millis(interval_ms));
    }
    let _ = sink.send(&dj_controller_s4mk3::lights::LightsReport::dark().wire(with_id));
    println!("dj-controller: done; the panel is dark again");
    Ok(())
}

/// Show every colour in both states and let the person say which one the panel should rest at.
///
/// Choosing a resting colour by looking is the only way that produces a panel somebody wants: the table says "white" and
/// "honey", but whether white is too much in a dark booth is not in the table. Each colour is shown faint and bright, then
/// the walk asks; "y" records it, and the walk carries on so a second candidate can be compared against the first.
fn lights_pick(
    devices: &[DeviceInfo],
    what: &str,
    out: Option<&str>,
    interval_ms: u64,
    send: bool,
    body_only: bool,
) -> Result<(), String> {
    let bytes = dj_controller_s4mk3::lights::bytes_for(what)?;
    let steps = dj_controller_s4mk3::lights::colour_walk(false);
    if !send || devices.is_empty() {
        println!(
            "dj-controller: would show {} colours over {} bytes and ask after each; nothing is sent",
            steps.len() / 2,
            bytes.len()
        );
        for step in steps.iter().step_by(2) {
            println!(
                "dj-controller: {} — faint {} / bright {}",
                step.colour,
                step.code,
                step.code + 2
            );
        }
        return Ok(());
    }

    let mut sink = open_lights(devices)?;
    let with_id = !body_only;
    let mut stdin = std::io::BufReader::new(std::io::stdin());
    let mut chosen: Vec<(u8, &'static str)> = Vec::new();
    for pair in steps.chunks(2) {
        let (faint, bright_step) = (&pair[0], &pair[1]);
        sink.send(&dj_controller_s4mk3::lights::fill_only(faint.code, &bytes).wire(with_id))
            .map_err(|error| format!("{}: {error}", faint.colour))?;
        std::thread::sleep(std::time::Duration::from_millis(interval_ms));
        sink.send(&dj_controller_s4mk3::lights::fill_only(bright_step.code, &bytes).wire(with_id))
            .map_err(|error| format!("{}: {error}", bright_step.colour))?;
        println!(
            "dj-controller: {} (faint {}, bright {}) — взять в фон? [y/N]",
            faint.colour, faint.code, bright_step.code
        );
        let mut answer = String::new();
        std::io::BufRead::read_line(&mut stdin, &mut answer)
            .map_err(|error| format!("reading the answer: {error}"))?;
        if answer.trim().eq_ignore_ascii_case("y") {
            chosen.push((faint.code, faint.colour));
        }
        std::thread::sleep(std::time::Duration::from_millis(interval_ms));
    }
    let _ = sink.send(&dj_controller_s4mk3::lights::LightsReport::dark().wire(with_id));

    if chosen.is_empty() {
        println!("dj-controller: nothing chosen; the panel is dark again");
        return Ok(());
    }
    println!("dj-controller: выбрано:");
    let mut text = String::new();
    for (code, name) in &chosen {
        println!("dj-controller: {code} — {name}");
        if let Some(line) = dj_controller_s4mk3::lights::pick_line(*code, name) {
            text.push_str(&line);
        }
    }
    if let Some(path) = out {
        std::fs::write(path, text).map_err(|error| format!("{path}: {error}"))?;
        println!("dj-controller: записано в {path}");
    } else {
        println!("dj-controller: чтобы это не потерялось, добавьте --out <file>");
    }
    Ok(())
}

/// Check on the device that brightness is an offset to the colour code.
///
/// One control, the same colour twice: base and base + 2. If the panel shows one colour changing its brightness, the
/// encoding is right; if it shows two colours, brightness lives elsewhere and nothing should depend on it yet.
fn lights_bright(
    devices: &[DeviceInfo],
    byte: u8,
    colour: u8,
    rounds: usize,
    interval_ms: u64,
    send: bool,
    body_only: bool,
) -> Result<(), String> {
    let reports = dj_controller_s4mk3::lights::brightness_probe(byte, colour, rounds);
    let with_id = !body_only;
    let faint = dj_controller_s4mk3::lights::dim(colour);
    let strong = dj_controller_s4mk3::lights::bright(colour);
    if !send || devices.is_empty() {
        println!(
            "dj-controller: would alternate byte {byte} between code {faint} and {strong}, {} times; nothing is sent",
            reports.len() / 2
        );
        return Ok(());
    }
    let mut sink = open_lights(devices)?;
    for (index, report) in reports.iter().enumerate() {
        sink.send(&report.wire(with_id))
            .map_err(|error| format!("step {index}: {error}"))?;
        println!(
            "dj-controller: {}",
            if index % 2 == 0 { faint } else { strong }
        );
        std::thread::sleep(std::time::Duration::from_millis(interval_ms));
    }
    let _ = sink.send(&dj_controller_s4mk3::lights::LightsReport::dark().wire(with_id));
    Ok(())
}

/// Put one colour code into every byte of the lights report.
///
/// This is the question about the dark: the owner wants the panel to glow faintly everywhere and light the active
/// control brighter, and the only way to find a faint code is to fill the whole panel with it and look. One report, all
/// ninety-four bytes, one code — a code that is invisible in a lit room may be exactly right in a booth.
fn lights_fill(
    devices: &[DeviceInfo],
    code: u8,
    send: bool,
    body_only: bool,
) -> Result<(), String> {
    let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
    report.body.iter_mut().for_each(|byte| *byte = code);
    let with_id = !body_only;
    if !send || devices.is_empty() {
        println!(
            "dj-controller: would fill all {} bytes with code {code}; {} bytes on the wire; nothing is sent",
            report.body.len(),
            report.wire(with_id).len()
        );
        return Ok(());
    }
    let mut sink = open_lights(devices)?;
    sink.send(&report.wire(with_id))
        .map_err(|error| format!("the panel did not take the fill: {error}"))?;
    println!(
        "dj-controller: all {} bytes are code {code}; look at the panel, then 'dj-controller --lights-fill 0 --send' to clear",
        report.body.len()
    );
    Ok(())
}

/// The panel's own taste, in one place: how the headphone button behaves, and the two numbers only a capture supplies.
///
/// Bundled so `serve` and `inputs_loop` keep a readable argument list rather than growing one argument per knob the panel
/// gains.
struct PanelTaste {
    pfl: dj_config::PflMode,
    scratch_scale: f64,
    nudge_scale: f64,
}

/// The service the application runs: the panel's lights and the panel's buttons, in one process.
///
/// Two jobs and one device: the lights come from the engine's snapshots, the presses go back to the engine as commands.
/// Reading and writing the same HID node from two processes would split the reports between them, so the reading happens
/// on a thread of this process and the writing stays where it was.
/// Everything a `--serve` run needs from its caller, so the function itself stays findable.
struct ServeOptions<'a> {
    body_only: bool,
    night: bool,
    palette: &'a dj_controller_s4mk3::lights::Palette,
    inputs_file: Option<&'a str>,
    plans: &'a [Family],
    devices: &'a [dj_config::Device],
    profiles: Option<&'a dj_profiles::Library>,
    taste: PanelTaste,
}

fn serve(
    devices: &[DeviceInfo],
    engine: Option<&str>,
    options: ServeOptions<'_>,
) -> Result<(), String> {
    let Some(endpoint) = engine else {
        return Err(format!("--serve wants --engine <endpoint>. {USAGE}"));
    };
    // Which file is doing the serving: the log a person reads must not leave them guessing which build answered
    // ("I rebuilt and nothing changed" is a question about a path).
    println!(
        "dj-controller: serving from {}",
        std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| "(my own path is unknown)".to_string())
    );
    // The panel streams the wheels at ~500 Hz only after the jog-light init: without it report 3 comes at 4 Hz and every
    // scratch is four samples a second (owner's measurement, 25.11). Sent once, before anything is read.
    send_wheel_init(devices);
    let map = load_inputs(options.inputs_file)?;
    if map.is_empty() {
        println!(
            "dj-controller: no control has been learned yet, so presses ask for nothing; \
             learn them with --inputs-learn"
        );
    }
    let playing: Playing = std::sync::Arc::new(std::sync::Mutex::new(DeckFactsShared::default()));
    // The service is the process, not a launcher of threads: a worker that is still reading (the F1's, when the rig has
    // no deck panel) would be killed the moment this function returned, and the panel went dark right after wiring up
    // (owner's report, 29.11 — the F1 branch printed its steps and then the process was gone).
    let mut workers: Vec<std::thread::JoinHandle<()>> = Vec::new();
    // The effect each select key loads, distilled from the palette's (index, colour) pairs: the press handler needs the
    // effect, the lights need the colour.
    let fx_effects = options
        .palette
        .fx_keys
        .map(|(kind, _)| dj_domain::FxKind::from_index(kind).unwrap_or(dj_domain::FxKind::Filter));
    let s4_bindings = s4_profile_bindings(options.profiles, options.devices);
    if !map.is_empty() && options.plans.contains(&Family::S4Mk3) {
        // Opening the nodes takes a moment, and the panel must light at once: the search happens on the same thread that
        // will then read the presses. The learned map belongs to the S4's panel: on a rig where the settings claim only
        // the F1 it produced a wall of "no S4 node was offered" lines and read nothing (owner's report, 29.11).
        let devices = devices.to_vec();
        let endpoint = endpoint.to_string();
        let state = std::sync::Arc::clone(&playing);
        let bindings = s4_bindings.clone();
        std::thread::spawn(move || match pick_talkative(&devices) {
            Ok((nodes, reports)) => {
                println!(
                    "dj-controller: presses are read from {}",
                    nodes
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                inputs_loop(
                    reports,
                    &endpoint,
                    map,
                    state,
                    fx_effects,
                    options.taste,
                    &bindings,
                );
            }
            Err(reason) => println!("dj-controller: {reason}; presses ask for nothing"),
        });
    }
    // The F1 is a second source of commands, on a loop of its own. It never declares the panel's presence: its pads
    // and play keys drive decks, but the window's transport row belongs to the deck panel's word, not to a pad bank's.
    println!(
        "dj-controller: f1: plans [{}], {} F1 node(s), {} enabled instance(s)",
        options
            .plans
            .iter()
            .map(|family| family.name())
            .collect::<Vec<_>>()
            .join(", "),
        devices
            .iter()
            .filter(|device| device.is(Family::VENDOR, Family::F1.product()))
            .count(),
        options
            .devices
            .iter()
            .filter(|device| device.family.name() == "f1" && device.enabled)
            .count()
    );
    if options.plans.contains(&Family::F1) {
        let nodes: Vec<DeviceInfo> = devices
            .iter()
            .filter(|device| device.is(Family::VENDOR, Family::F1.product()))
            .cloned()
            .collect();
        if nodes.is_empty() {
            println!(
                "dj-controller: the settings claim an F1, but no F1 node is plugged in; the F1 stays idle"
            );
        } else {
            // One worker per registered instance: a second F1 is a second hand, with its own node and its own
            // profile. A hand whose node is missing or whose profile is unreadable stays idle — and says why.
            let instances: Vec<&dj_config::Device> = options
                .devices
                .iter()
                .filter(|device| device.family.name() == "f1" && device.enabled)
                .collect();
            for instance in instances {
                println!(
                    "dj-controller: f1: instance {:?}, family {}, physical {:?}, enabled {}",
                    instance.name,
                    instance.family.name(),
                    instance.physical,
                    instance.enabled
                );
                let node_refs = match pick_instance_nodes(&nodes, instance) {
                    Ok(picked) => picked,
                    Err(reason) => {
                        println!("dj-controller: {reason}; this hand stays idle");
                        continue;
                    }
                };
                println!("dj-controller: f1: {} node(s) picked", node_refs.len());
                let profile_name = instance.profile.as_deref().unwrap_or("default").to_string();
                let bindings = match options.profiles {
                    Some(library) => match library.load("f1", &profile_name) {
                        Ok(profile) => profile.bindings,
                        Err(error) => {
                            println!(
                                "dj-controller: {}'s profile {profile_name:?} cannot be read: {error}; this hand stays idle",
                                instance.name
                            );
                            continue;
                        }
                    },
                    None => {
                        println!(
                            "dj-controller: no data directory for profiles; {} stays idle",
                            instance.name
                        );
                        continue;
                    }
                };
                println!(
                    "dj-controller: f1: profile {profile_name:?}, {} binding(s)",
                    bindings.len()
                );
                let nodes = node_refs.into_iter().cloned().collect::<Vec<DeviceInfo>>();
                let endpoint = endpoint.to_string();
                let state = std::sync::Arc::clone(&playing);
                let name = instance.name.clone();
                workers.push(std::thread::spawn(move || {
                    println!("dj-controller: f1: opening the reader for {name}");
                    let reports = match f1_reader(&nodes) {
                        Ok(reports) => reports,
                        Err(reason) => {
                            println!("dj-controller: {reason}; {name} asks for nothing");
                            return;
                        }
                    };
                    println!("dj-controller: f1: reader open for {name}");
                    println!(
                        "dj-controller: {name} ({profile_name}) is read from {}",
                        nodes
                            .iter()
                            .map(|node| node.path.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    // The panel stays softly lit while the program has it (owner's request, 29.11): the DJ works in
                    // the dark, and a controller that is wired but dark reads as one that is not there.
                    let mut sink = f1_lights_sink(&nodes);
                    if sink.is_some() {
                        println!("dj-controller: {name}: the panel rests lit");
                    }
                    f1_paint(&mut sink, &bindings, &state, false, false, true, false);
                    f1_loop(reports, &endpoint, state, &bindings, sink);
                }));
            }
        }
    }
    // Generic MIDI controllers: one worker per registered instance and port. The organs, actions and state questions
    // are the same `f1_commands` path every family uses; only the transport is new.
    let midi_instances: Vec<&dj_config::Device> = options
        .devices
        .iter()
        .filter(|device| device.family.name() == "midi" && device.enabled)
        .collect();
    for instance in midi_instances {
        let profile_name = resolved_midi_profile(instance, None);
        println!(
            "dj-controller: midi: instance {:?}, family {}, physical {:?}, enabled {}",
            instance.name,
            instance.family.name(),
            instance.physical,
            instance.enabled
        );
        let bindings = match options.profiles {
            Some(library) => match library.load("midi", &profile_name) {
                Ok(profile) => profile.bindings,
                Err(error) => {
                    println!(
                        "dj-controller: {}'s profile {profile_name:?} cannot be read: {error}; this controller stays idle",
                        instance.name
                    );
                    continue;
                }
            },
            None => {
                println!(
                    "dj-controller: no data directory for profiles; {} stays idle",
                    instance.name
                );
                continue;
            }
        };
        println!(
            "dj-controller: midi: profile {profile_name:?}, {} binding(s)",
            bindings.len()
        );
        let name = instance.name.clone();
        let port = instance.physical.clone();
        let endpoint = endpoint.to_string();
        let state = std::sync::Arc::clone(&playing);
        workers.push(std::thread::spawn(move || {
            midi_worker(name, endpoint, state, bindings, port);
        }));
    }
    // The F1's keys ask the engine's state questions — "load into a stopped deck of my side", "which profile does the
    // browser show" — and on a rig without a deck panel nothing was collecting that state: the lights loop, the only
    // place that did, runs for the S4 alone (owner's report, 29.11: the loading keys did nothing).
    if options.plans.contains(&Family::F1) || options.plans.contains(&Family::Midi) {
        let endpoint = endpoint.to_string();
        let state = std::sync::Arc::clone(&playing);
        workers.push(std::thread::spawn(move || facts_show(&endpoint, state)));
    }
    // The screens are a thread of their own: a frame is a hundred and fifty kilobytes and a HID read is a few bytes,
    // and a slow write must never hold a press back (owner's request, 25.11).
    {
        let endpoint = endpoint.to_string();
        let state = std::sync::Arc::clone(&playing);
        std::thread::spawn(move || screens_show(&endpoint, &state));
    }
    // A refused report stops the lights, not the service. Presses and screens are threads of their own, and a service
    // that exits because one report was not taken takes the buttons and the screens with it — exactly what the owner saw
    // on Windows: one refused meter report ended everything, and the panel looked dead (28.11). The lighting belongs to
    // the deck panel: without the S4's section there is no panel to light.
    if options.plans.contains(&Family::S4Mk3) {
        // The S4's profile carries the DJ's own lamp rules: the palette says the ordinary news, and these come over it.
        let rules = lamp_rules(&s4_profile_bindings(options.profiles, options.devices));
        if let Err(reason) = lights_show(
            devices,
            Some(endpoint),
            options.body_only,
            options.night,
            options.palette,
            Some(&playing),
            &rules,
        ) {
            println!(
                "dj-controller: the lights stopped: {reason}; presses and screens keep running"
            );
        }
    }
    // A worker runs for as long as the panel is on the bus: joining it is what makes the service live exactly that
    // long, instead of exiting the moment the last thread was started.
    for worker in workers {
        let _ = worker.join();
    }
    Ok(())
}

/// Keep the two screens showing the decks while the engine publishes.
///
/// Five frames a second: a full screen is 153 620 bytes, so two of them at five a second is about 1,5 MB/s — a sixth of
/// what thirty frames a second would ask of the same cable. A frame is only sent when the picture has changed, so a
/// paused deck costs nothing (DJP-NFR-001: the audio path never waits on this).
fn screens_show(endpoint: &str, playing: &Playing) {
    let mut panels = match dj_controller_s4mk3::panels::Panels::open() {
        Ok(panels) => panels,
        Err(reason) => {
            println!("dj-controller: no screens: {reason}");
            return;
        }
    };
    println!(
        "dj-controller: the screens are drawn on interface {}",
        panels.interface_number()
    );
    let (mut client, _welcome) = match dj_bridge::connect_with_timeout(
        std::path::Path::new(endpoint),
        Some(std::time::Duration::from_secs(2)),
    ) {
        Ok(connected) => connected,
        Err(reason) => {
            println!("dj-controller: the screens cannot reach the engine: {reason}");
            return;
        }
    };
    let interval = std::time::Duration::from_millis(200);
    let mut last_drawn = std::time::Instant::now()
        .checked_sub(interval)
        .unwrap_or_else(std::time::Instant::now);
    // What each panel showed last: a picture that has not changed is not sent again.
    let mut drawn: [Option<Vec<u16>>; 2] = [None, None];
    // A frozen picture has two causes that look identical from the outside — a thread that stopped and a panel that takes
    // frames without changing — so every ten seconds one line says how far each side got (owner's Windows report, 28.11:
    // the deck was drawn once, then stood still, and the log said nothing).
    let mut waves = WaveCache::default();
    let mut pictures = 0_usize;
    let mut frames_sent = 0_usize;
    let mut slowest = std::time::Duration::ZERO;
    let mut last_note = std::time::Instant::now();
    loop {
        match client.recv_server() {
            Ok(dj_bridge::ServerMessage::Snapshot(snapshot)) => {
                pictures += 1;
                if last_note.elapsed() >= std::time::Duration::from_secs(10) {
                    last_note = std::time::Instant::now();
                    let shown = screen_deck(dj_controller_s4mk3::Screen::Left, &snapshot.panel);
                    let at = snapshot
                        .decks
                        .iter()
                        .find(|deck| deck.deck == shown)
                        .and_then(|deck| deck.position_ratio)
                        .unwrap_or(0.0);
                    println!(
                        "dj-controller: the screens: {pictures} snapshots, {frames_sent} frames sent, slowest \
                         {} ms, left deck {shown:?} at {:.1}%",
                        slowest.as_millis(),
                        f64::from(at) * 100.0
                    );
                }
                if last_drawn.elapsed() < interval {
                    continue;
                }
                last_drawn = std::time::Instant::now();
                let (jump, looped) = playing
                    .lock()
                    .map(|state| (state.move_beats, state.loop_beats))
                    .unwrap_or(([4.0; 2], [4; 2]));
                for (index, side) in [
                    (0usize, dj_controller_s4mk3::Screen::Left),
                    (1usize, dj_controller_s4mk3::Screen::Right),
                ] {
                    let bars = waves.bars(
                        snapshot
                            .decks
                            .iter()
                            .find(|deck| deck.deck == screen_deck(side, &snapshot.panel))
                            .and_then(|deck| deck.waveform.as_ref()),
                    );
                    let panel = panel_from(
                        &snapshot,
                        side,
                        jump[index],
                        looped[index],
                        warning_flash(),
                        bars,
                    );
                    let canvas = dj_controller_s4mk3::screen::render_deck(&panel);
                    if drawn[index].as_deref() == Some(canvas.pixels()) {
                        continue;
                    }
                    let Ok(frame) = canvas.frame(side) else {
                        continue;
                    };
                    // How long one frame takes to leave says whether the panel keeps up: a full screen is 153 620 bytes
                    // and two of them at five a second is 1,5 MB/s, more than a full-speed bus carries — a write that
                    // waits for the device is normal, a write that never returns is the freeze the owner saw.
                    let started = std::time::Instant::now();
                    if let Err(reason) = panels.send(&frame) {
                        println!("dj-controller: the screens stopped: {reason}");
                        return;
                    }
                    let took = started.elapsed();
                    if took > slowest {
                        slowest = took;
                    }
                    if frames_sent == 0 {
                        println!(
                            "dj-controller: the screens: the first frame went out in {} ms ({} bytes)",
                            took.as_millis(),
                            frame.len()
                        );
                    }
                    frames_sent += 1;
                    drawn[index] = Some(canvas.pixels().to_vec());
                }
            }
            Ok(_) => continue,
            Err(reason) => {
                println!("dj-controller: the screens lost the engine: {reason}");
                return;
            }
        }
    }
}

/// The S4's layout, read from the profile its device names: the same file format, the same commands and the same editor
/// as the F1's (owner's instruction, 29.11).
///
/// A profile that cannot be read is said out loud and leaves the compiled-in reading in place — a panel that answers
/// nothing because a file has a typo is worse than one that says which file it is.
fn s4_profile_bindings(
    profiles: Option<&dj_profiles::Library>,
    devices: &[dj_config::Device],
) -> std::collections::BTreeMap<String, String> {
    let Some(library) = profiles else {
        return std::collections::BTreeMap::new();
    };
    let Some(device) = devices
        .iter()
        .find(|device| device.family.name() == "s4mk3")
    else {
        return std::collections::BTreeMap::new();
    };
    let name = device
        .profile
        .clone()
        .unwrap_or_else(|| "default".to_string());
    match library.load("s4mk3", &name) {
        Ok(profile) => {
            println!(
                "dj-controller: the S4's profile {name:?} carries {} binding(s)",
                profile.bindings.len()
            );
            profile.bindings
        }
        Err(error) => {
            println!(
                "dj-controller: the S4's profile {name:?} cannot be read ({error}); the compiled-in reading stays"
            );
            std::collections::BTreeMap::new()
        }
    }
}

/// The map the presses are read with: the file named on the command line, else the one learned on this machine, else
/// the map the program ships with.
///
/// The learned one lives beside the settings rather than inside the binary: learning a button must not need a rebuild,
/// and a DJ who moves a control in their own file must be able to.
fn load_inputs(named: Option<&str>) -> Result<dj_controller_s4mk3::inputs::InputMap, String> {
    if let Some(path) = named {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("{path} cannot be read: {error}"))?;
        return dj_controller_s4mk3::inputs::parse_inputs(&text);
    }
    let shipped = dj_controller_s4mk3::inputs::InputMap::built_in();
    if let Some(path) = learned_inputs_path()
        && path.is_file()
    {
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
        let learned = dj_controller_s4mk3::inputs::parse_inputs(&text)?;
        let (merged, notes) = dj_controller_s4mk3::inputs::merge(&shipped, &learned);
        for note in notes {
            println!("dj-controller: {note}");
        }
        return Ok(merged);
    }
    Ok(shipped)
}

/// Where a learned map is kept: `$XDG_DATA_HOME/hauler-dj/inputs-map.txt`, beside the logs.
fn learned_inputs_path() -> Option<std::path::PathBuf> {
    dj_paths::data_dir().map(|folder| folder.join("hauler-dj").join("inputs-map.txt"))
}

/// Reads the panel and sends what a hand asked for.
///
/// Errors are said out loud once and then swallowed: a device that goes away must not take the lights with it, and a
/// program that stops answering because a USB cable moved is worse than one that says "the panel is gone".
fn inputs_loop(
    reports: std::sync::mpsc::Receiver<Vec<u8>>,
    endpoint: &str,
    map: dj_controller_s4mk3::inputs::InputMap,
    playing: Playing,
    fx: [dj_domain::FxKind; 4],
    taste: PanelTaste,
    bindings: &std::collections::BTreeMap<String, String>,
) {
    let mapping = Mapping::new();
    let mut previous = std::collections::HashMap::new();
    // Where each tempo fader stood at the last reading: the fader is relative, and a movement is a difference between two
    // readings (owner's request, 25.11).
    let mut pitch_faders: [PitchFader; 2] = [PitchFader::default(); 2];
    // The wheels come through report 3, which the map refuses to hold (it is the clock): the driver's own decoder turns
    // its two positions and timer into a speed, and this is where that speed reaches the engine.
    let mut wheels = S4Mk3::new();
    let mut last_press: std::collections::HashMap<String, u128> = std::collections::HashMap::new();
    let started = std::time::Instant::now();
    let mut link: Option<EngineLink> = None;
    // The engine is the one channel that tells the window a controller is here, and the word belongs on the connection
    // that carries the presses: the engine takes it back when that connection closes, so the window's deck buttons come
    // back with the service. Said over a throwaway connection it was undone a moment later — which is exactly why the
    // buttons did not fold at first (owner's report, 25.11). Retried while the engine is away, at most once a second.
    let mut said_present_at: Option<std::time::Instant> = None;
    // The newest position of every knob and fader, sent on a short timer rather than once per report: a fast hand
    // produces more positions than the engine needs, and what matters is where the hand stopped.
    let mut pending: Vec<(String, dj_domain::DjCommand)> = Vec::new();
    let mut last_flush = std::time::Instant::now();
    let mut queued: Option<Vec<u8>> = None;
    // The platters: whether a hand is on each top, and where it says it is. The hand is repeated on a timer, not only
    // when report 3 arrives: the engine drops a silent hand, and taking it back rewinds the record.
    let mut touched_side = [false; 2];
    let mut hand_speed = [0.0_f64; 2];
    let mut hand_sent_at: [Option<std::time::Instant>; 2] = [None, None];
    let mut last_wheel_report_at: Option<u128> = None;
    // The wheel speaks at the panel's rate; a line per report is a line per scratch. Throttled so the log cannot slow the
    // loop by blocking on a stdout nobody drains fast.
    let mut last_wheel_log: Option<std::time::Instant> = None;
    // What the panel said first, once: the owner's complaint is that the window starts with the faders open while the panel
    // has them closed, and this line says which half is telling the truth.
    // The last position of every knob and fader the panel reported: what the engine is told again whenever the link is
    // re-made, so the window can never keep the engine's defaults while the panel stands somewhere else.
    let mut last_positions: std::collections::HashMap<String, dj_domain::DjCommand> =
        std::collections::HashMap::new();
    let mut first_positions = 0_usize;
    // What the panel actually said in the first seconds: report ids seen, events decoded, positions sent. One line, and
    // "the window starts with the faders open" stops being a guess about which half is wrong.
    let mut seen_reports = 0_usize;
    let mut seen_events = 0_usize;
    let mut seen_reports_ids: Vec<u8> = Vec::new();
    let mut counted = false;
    let counting_from = std::time::Instant::now();
    let mut waiting_said = false;
    loop {
        // A word that says the panel is here, on the connection that carries its presses (see above).
        if link.is_none()
            && said_present_at.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(1))
        {
            said_present_at = Some(std::time::Instant::now());
            if let Ok(mut open) = EngineLink::connect(endpoint) {
                match open.send(&dj_domain::DjCommand::PanelPresent { present: true }) {
                    Ok(()) => {
                        println!(
                            "dj-controller: the panel is here; the window folds its deck buttons away"
                        );
                        link = Some(open);
                    }
                    Err(reason) => {
                        println!("dj-controller: the panel could not say it is here: {reason}");
                    }
                }
            }
        }
        let report_bytes = match queued.take() {
            Some(report) => report,
            None => match reports.recv_timeout(std::time::Duration::from_millis(10)) {
                Ok(report) => report,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Nothing from the panel for a moment: a hand still has to say it is on the record, and anything
                    // waiting must still go out. Sleeping on `recv` left the hand silent between sparse reports, and the
                    // engine gave the record back to the motor — the jumps the owner kept hearing (25.11).
                    keep_hands(
                        &mut pending,
                        &touched_side,
                        &hand_speed,
                        &mut hand_sent_at,
                        &playing,
                    );
                    flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                    last_flush = std::time::Instant::now();
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    println!("dj-controller: the panel stopped answering; no more presses");
                    flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                    return;
                }
            },
        };
        if report_bytes.len() < 2 {
            continue;
        }
        seen_reports += 1;
        if !seen_reports_ids.contains(&report_bytes[0]) {
            seen_reports_ids.push(report_bytes[0]);
        }
        let report = report_bytes[0];
        let payload = &report_bytes[1..];
        let _ = &pending;
        let wheel_events = wheels.feed(&report_bytes);
        for event in wheel_events
            .into_iter()
            .chain(map.decode(report, payload, &mut previous))
        {
            if first_positions < 24
                && map
                    .field_of(&event.control)
                    .is_some_and(|field| field.width > 1 && !field.relative)
            {
                if first_positions == 0 {
                    println!("dj-controller: the panel's starting positions:");
                }
                first_positions += 1;
                println!(
                    "dj-controller:   {} = {:.3} (report {report})",
                    event.control, event.value
                );
            }
            // A PLAY button asks for the opposite of what the deck is doing, so the deck's own state is part of the
            // question.
            let (standing, pad) = match playing.lock() {
                Ok(state) => match driving_deck(&event.control, &state) {
                    Some(deck) => {
                        let index = deck_index(deck);
                        let slot = match dj_controller_core::intent_for(&event.control) {
                            Some(dj_controller_core::Intent::Hotcue(slot)) => usize::from(slot),
                            _ => 0,
                        };
                        (
                            dj_controller_core::DeckStanding {
                                running: state.playing.get(index).copied().unwrap_or(false),
                                synced: state.synced.get(index).copied().unwrap_or(false),
                                master: state.master.get(index).copied().unwrap_or(false),
                                reversed: state.reversed.get(index).copied().unwrap_or(false),
                                slipped: state.slipped.get(index).copied().unwrap_or(false),
                            },
                            dj_controller_core::PadState {
                                cue: state
                                    .cues
                                    .get(index)
                                    .and_then(|slots| slots.get(slot))
                                    .copied()
                                    .unwrap_or(false),
                                looped: state
                                    .loops
                                    .get(index)
                                    .and_then(|slots| slots.get(slot))
                                    .copied()
                                    .unwrap_or(false),
                                active_loop: state.active_loop.get(index).copied().unwrap_or(false),
                            },
                        )
                    }
                    None => (
                        dj_controller_core::DeckStanding::default(),
                        dj_controller_core::PadState::default(),
                    ),
                },
                Err(_) => (
                    dj_controller_core::DeckStanding::default(),
                    dj_controller_core::PadState::default(),
                ),
            };
            // Every event is written down with its time: "the deck started by itself" is answered by reading what came
            // in and when, not by guessing (owner's report, 24.11).
            let now = started.elapsed().as_millis();
            // The profile is this panel's layout: a key it binds does what the profile says, and a key it does not name
            // keeps the compiled-in reading below — so an untouched profile behaves exactly as the panel always did, and
            // a hand that rebinds a key is followed (owner's instruction, 29.11).
            // Controls the driver reads by difference or by position (the tempo fader, the jog's moves, the browser's
            // knob, the screen's keys and Shift itself) are not the profile's: a line for them would be a promise the
            // service cannot keep, so they always take their own path.
            // Controls the driver reads as a travel (the tempo fader, the jog's moves, the loop knobs) stay out of the
            // profile: their value is how far a hand moved, and a profile line would promise what the service cannot keep.
            // The screen's keys and both browse encoders are ordinary organs — the driver already turns a relative field
            // into a direction, so they are the profile's like any button (owner's instruction, 29.11).
            let special = event.control.ends_with(".tempo")
                || event.control.ends_with(".move")
                || event.control.ends_with(".loop")
                || event.control.ends_with(".loop_press");
            let organ = format!("s4mk3.{}", event.control);
            if !special && bindings.contains_key(&organ) {
                let mut named = event.clone();
                named.control = organ;
                if named.control.ends_with("panel.encoder")
                    || named.control.ends_with("panel.encoder_right")
                {
                    // The driver says which way the knob turned (one is right, zero is left) where the command builder
                    // wants a signed step: a left turn would otherwise be a step of zero — no walk at all.
                    named.value = if event.value > 0.5 { 1.0 } else { -1.0 };
                }
                let shifted = match playing.lock() {
                    Ok(state) => {
                        state.shift.first().copied().unwrap_or(false)
                            || state.shift.get(1).copied().unwrap_or(false)
                    }
                    Err(_) => false,
                };
                let mut modifiers = F1Modifiers::new(false);
                modifiers.shift = shifted;
                let commands = match playing.lock() {
                    Ok(state) => f1_commands(&named, &mut modifiers, &state, bindings),
                    Err(_) => Vec::new(),
                };
                for command in commands {
                    println!(
                        "dj-controller: at {now} ms {} = {:.0} (report {report}) → the S4's profile asks for it",
                        event.control, event.value
                    );
                    pending.push((event.control.clone(), command));
                }
                flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                continue;
            }
            // The browser is not a deck's: one VIEW button and one encoder serve both decks and the window, so they are
            // answered before the binding table, which speaks only about decks.
            if event.control.starts_with("panel.deck_") {
                if event.value > 0.5 {
                    let command = panel_deck_command(&event.control);
                    if let Some((deck, command)) = command {
                        println!(
                            "dj-controller: at {now} ms {} = 1 (report {report}) → the panel drives {deck:?}",
                            event.control
                        );
                        pending.push((event.control.clone(), command));
                        flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                    }
                }
                continue;
            }
            // Shift is a state, not a command: it decides what the next turn of the encoder means.
            // The knobs beside the screen: a deck's own, and answered before the binding table, which speaks only about
            // buttons and pads. MOVE jumps the play head, LOOP sizes a loop and lays it (owner's request, 25.11).
            if matches!(
                event.control.as_str(),
                "deck_a.move"
                    | "deck_b.move"
                    | "deck_a.loop"
                    | "deck_b.loop"
                    | "deck_a.loop_press"
                    | "deck_b.loop_press"
            ) {
                if let Some(command) = deck_knob_command(&event, &playing) {
                    println!(
                        "dj-controller: at {now} ms {} = {:.0} (report {report}) → {command:?}",
                        event.control, event.value
                    );
                    pending.push((event.control.clone(), command));
                    flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                }
                continue;
            }
            if event.control.ends_with(".shift") {
                let index = usize::from(!event.control.starts_with("deck_a"));
                if let Ok(mut state) = playing.lock() {
                    state.shift[index] = event.value > 0.5;
                }
                // Shift and the tempo fader: the hand moves the fader and the app does not follow, which is how the fader
                // is brought back to its middle without the pitch going with it. Forgetting where the fader stood is what
                // makes the first movement after the release a movement, and not a jump of everything it travelled.
                if event.value > 0.5 {
                    pitch_faders[index].forget();
                }
                println!(
                    "dj-controller: at {now} ms {} = {:.0} (report {report})",
                    event.control, event.value
                );
                continue;
            }
            // The tempo fader: a movement, not a position. The app's pitch moves by how far the fader travelled from
            // wherever the app already is, and with Shift held the fader travels alone (owner's request, 25.11).
            if event.control.ends_with(".tempo") {
                let side = usize::from(!event.control.starts_with("deck_a"));
                let travel = pitch_faders[side].travel(f64::from(event.value));
                let mut held = false;
                let mut deck = dj_domain::DeckId::A;
                let mut current = 1.0_f64;
                if let Ok(state) = playing.lock() {
                    held = state.shift.get(side).copied().unwrap_or(false);
                    deck = if side == 0 {
                        state.panel_left
                    } else {
                        state.panel_right
                    };
                    let index = deck_index(deck);
                    let engine = state.tempo_ratio.get(index).copied().unwrap_or(1.0);
                    current = state
                        .pitch_lead
                        .get(index)
                        .copied()
                        .unwrap_or_default()
                        .reference(engine);
                }
                match pitch_after_travel(current, travel, held) {
                    Some(ratio) => {
                        let point = if zero_point_reached(current, ratio) {
                            " (the hand is on the zero point)"
                        } else {
                            ""
                        };
                        println!(
                            "dj-controller: at {now} ms {} travelled {travel:+.3} of the fader → pitch {ratio:.4} on {deck:?}{point}",
                            event.control,
                            travel = travel.unwrap_or(0.0),
                        );
                        // Queued, not sent on a connection of its own. A hand gives about a hundred events a second,
                        // and every send waited for the engine's answer — the engine applies a command at the next
                        // block — so the loop spent more time waiting than the hand spent moving, and the pitch fell
                        // behind it. The queue keeps the newest position of each control and the ten-millisecond flush
                        // sends that one; a refusal is caught by `PitchLead::yielded`, as it is for the knobs.
                        let command = dj_domain::DjCommand::SetTempoRatio { deck, ratio };
                        push_pending(&mut pending, &event.control, command.clone());
                        last_positions.insert(event.control.clone(), command);
                        // The lead and the lamp's zero point are stamped **now**, while the hand is there, not when the
                        // engine answers: the answer comes a block later, and a state stamped after it arrived visibly
                        // late against the physical fader (owner's report, 26.11).
                        if let Ok(mut state) = playing.lock() {
                            if let Some(lead) = state.pitch_lead.get_mut(deck_index(deck)) {
                                lead.take(ratio);
                            }
                            if zero_point_reached(current, ratio)
                                && let Some(slot) = state.pitch_zero_point.get_mut(side)
                            {
                                *slot = Some(std::time::Instant::now());
                            }
                        }
                    }
                    None if held => println!(
                        "dj-controller: at {now} ms {} moved with Shift: the pitch stands still",
                        event.control
                    ),
                    None => {}
                }
                continue;
            }
            // The headphone (PFL) button: hold while pressed, or a switch, whichever the settings ask for. A mixer
            // command, so it is never re-routed to the deck a side drives — the strip's CUE is the strip's own.
            if event.control.ends_with(".pfl") {
                let Some((deck, _)) =
                    dj_controller_core::BindableDeck::from_control(&event.control)
                else {
                    continue;
                };
                let deck = deck.id();
                let pressed = event.value > 0.5;
                if is_double_touch(
                    false,
                    event.value,
                    last_press.get(&event.control).copied(),
                    now,
                ) {
                    continue;
                }
                if pressed {
                    last_press.insert(event.control.clone(), now);
                }
                let on = match taste.pfl {
                    dj_config::PflMode::Hold => pressed,
                    dj_config::PflMode::Toggle => {
                        if !pressed {
                            continue;
                        }
                        let current = playing
                            .lock()
                            .ok()
                            .and_then(|state| state.monitoring.get(deck_index(deck)).copied())
                            .unwrap_or(false);
                        !current
                    }
                };
                let command = dj_domain::DjCommand::SetChannelCue { deck, on };
                println!(
                    "dj-controller: at {now} ms {} = {:.0} (report {report}) → {command:?}",
                    event.control, event.value
                );
                let asked = vec![(event.control.clone(), Some(deck), command)];
                if let Err(reason) = send_commands(endpoint, &asked) {
                    println!(
                        "dj-controller: {} did not reach the engine: {reason}",
                        event.control
                    );
                }
                continue;
            }
            // FX: the on/off button and the amount knob are per deck, the five select keys are the mixer's own. The patch
            // travels whole (kind + amount + enabled), so each control reads the deck's current patch and flips just its
            // own field (owner's request, 24.11).
            if event.control.ends_with(".fx") || event.control.ends_with(".fx_amount") {
                let Some((deck, _)) =
                    dj_controller_core::BindableDeck::from_control(&event.control)
                else {
                    continue;
                };
                let deck = deck.id();
                let index = deck_index(deck);
                let current = playing
                    .lock()
                    .ok()
                    .and_then(|state| state.fx.get(index).copied())
                    .unwrap_or_default();
                let patch = if event.control.ends_with(".fx_amount") {
                    // The knob has a centre detent that does not land on exactly half the field, and the field is read
                    // as −1 … 1 around that centre: a value a hair either side of the middle is the knob standing at its
                    // centre — no effect at all — not a hand asking for a sliver of one (owner's reports, 25.11).
                    let signed = event.value * 2.0 - 1.0;
                    let amount = if signed.abs() < 0.03 {
                        0.0
                    } else {
                        signed.clamp(-1.0, 1.0)
                    };
                    dj_domain::FxPatch { amount, ..current }
                } else {
                    if event.value <= 0.5 {
                        continue;
                    }
                    dj_domain::FxPatch {
                        enabled: !current.enabled,
                        ..current
                    }
                };
                let command = dj_domain::DjCommand::SetDeckFx { deck, patch };
                let analog = map
                    .field_of(&event.control)
                    .is_some_and(|field| field.width > 1);
                if is_double_touch(
                    analog,
                    event.value,
                    last_press.get(&event.control).copied(),
                    now,
                ) {
                    continue;
                }
                if !analog && event.value > 0.5 {
                    last_press.insert(event.control.clone(), now);
                }
                println!(
                    "dj-controller: at {now} ms {} = {:.3} (report {report}) → {command:?}",
                    event.control, event.value
                );
                if analog {
                    last_positions.insert(event.control.clone(), command.clone());
                    if let Some(slot) = pending
                        .iter_mut()
                        .find(|(control, _)| *control == event.control)
                    {
                        slot.1 = command;
                    } else {
                        pending.push((event.control.clone(), command));
                    }
                } else {
                    let asked = vec![(event.control.clone(), Some(deck), command)];
                    if let Err(reason) = send_commands(endpoint, &asked) {
                        println!(
                            "dj-controller: {} did not reach the engine: {reason}",
                            event.control
                        );
                    }
                }
                continue;
            }
            if event.control.starts_with("panel.fx_") {
                if event.value <= 0.5 {
                    continue;
                }
                let kind = match event.control.as_str() {
                    "panel.fx_filter" => dj_domain::FxKind::Filter,
                    "panel.fx_1" => fx[0],
                    "panel.fx_2" => fx[1],
                    "panel.fx_3" => fx[2],
                    "panel.fx_4" => fx[3],
                    _ => continue,
                };
                println!(
                    "dj-controller: at {now} ms {} = 1 (report {report}) → sets {kind:?} on every deck",
                    event.control
                );
                // The five keys are the mixer's own: one press sets the effect on all four decks. Bitcrusher and Noise are
                // not on the panel — they stay reachable from the window.
                for (index, deck) in [
                    dj_domain::DeckId::A,
                    dj_domain::DeckId::B,
                    dj_domain::DeckId::C,
                    dj_domain::DeckId::D,
                ]
                .into_iter()
                .enumerate()
                {
                    let current = playing
                        .lock()
                        .ok()
                        .and_then(|state| state.fx.get(index).copied())
                        .unwrap_or_default();
                    // A deck whose effect is switched in keeps it: the select keys only re-tune channels where the effect
                    // is off, so a running effect is never yanked away from under a live mix (owner's report, 25.11).
                    if current.enabled {
                        continue;
                    }
                    let patch = dj_domain::FxPatch { kind, ..current };
                    pending.push((
                        event.control.clone(),
                        dj_domain::DjCommand::SetDeckFx { deck, patch },
                    ));
                }
                flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                continue;
            }
            if event.control.starts_with("panel.") {
                match panel_command(&event, &playing) {
                    Some(command) => {
                        println!(
                            "dj-controller: at {now} ms {} = {:.0} (report {report}) → {command:?}",
                            event.control, event.value
                        );
                        if let Ok(mut state) = playing.lock()
                            && let dj_domain::DjCommand::BrowserShow { open } = &command
                        {
                            // Said here as well as in the engine: a second press must fold the browser back, not ask for
                            // the same thing twice while the snapshot is on its way.
                            state.browser_open = *open;
                        }
                        // Every turn is its own row: nothing is coalesced, or a fast turn would move one row.
                        pending.push((event.control.clone(), command));
                        flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                    }
                    None => {
                        if event.control.starts_with("panel.encoder_press") && event.value > 0.5 {
                            let held = playing
                                .lock()
                                .ok()
                                .and_then(|state| state.browser_cursor.clone());
                            println!(
                                "dj-controller: at {now} ms {} — the browser has no row selected (the engine's cursor: {})",
                                event.control,
                                held.unwrap_or_else(|| "none".to_string())
                            );
                        }
                    }
                }
                continue;
            }
            // The platters: a wheel is not in the map (report 3 is the clock), and its two gestures are the panel's own
            // split (DJP-DECK-002/006) — a hand on the top scratches, a turn of the rim bends. Answered before the
            // binding table, which speaks only about buttons.
            if event.control == "wheel_left" || event.control == "wheel_right" {
                let side = usize::from(event.control == "wheel_right");
                let deck = side_deck(side, &playing);
                let touched = touched_side[side];
                let raw = f64::from(event.value);
                if side == 0 {
                    if let Some(previous_at) = last_wheel_report_at {
                        let gap = now.saturating_sub(previous_at);
                        if gap > 150 {
                            println!(
                                "dj-controller: report 3 came {gap} ms after the last; a silent hand is dropped at 250 ms"
                            );
                        }
                    }
                    last_wheel_report_at = Some(now);
                }
                let command =
                    wheel_command(touched, raw, deck, taste.scratch_scale, taste.nudge_scale);
                if touched {
                    hand_speed[side] = raw * taste.scratch_scale;
                }
                hand_sent_at[side] = Some(std::time::Instant::now());
                // Said on **every** report, including zero. A hand that stops speaking is a hand the engine takes the
                // record back from (`HAND_SILENCE_SECONDS`), and taking it again sets the head to the heard frame — the
                // record jumps back while the hand is still on it (owner's report, 25.11). Report 3 is the clock at
                // ~15 Hz, so this is a light heartbeat, not a flood.
                if raw != 0.0 {
                    let speak = match last_wheel_log {
                        None => true,
                        Some(at) => at.elapsed() >= std::time::Duration::from_millis(200),
                    };
                    if speak {
                        last_wheel_log = Some(std::time::Instant::now());
                        println!(
                            "dj-controller: at {now} ms {} = {raw:.0} (report {report}) → {command:?}",
                            event.control
                        );
                    }
                }
                push_pending(&mut pending, &event.control, command);
                continue;
            }
            if event.control == "deck_a.wheel_touch" || event.control == "deck_b.wheel_touch" {
                let side = usize::from(event.control.starts_with("deck_b."));
                let deck = side_deck(side, &playing);
                let on = event.value > 0.5;
                touched_side[side] = on;
                hand_speed[side] = 0.0;
                hand_sent_at[side] = if on {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                let command = touch_command(on, deck);
                println!(
                    "dj-controller: at {now} ms {} = {:.0} (report {report}) → {command:?}",
                    event.control, event.value
                );
                let asked = vec![(event.control.clone(), Some(deck), command)];
                if let Err(reason) = send_commands(endpoint, &asked) {
                    println!(
                        "dj-controller: {} did not reach the engine: {reason}",
                        event.control
                    );
                }
                continue;
            }
            let Some((deck, command)) = mapping.resolve_control(&event, standing, pad) else {
                println!(
                    "dj-controller: at {now} ms {} = {:.3} (report {report}) asks for nothing; deck running {}",
                    event.control, event.value, standing.running
                );
                continue;
            };
            let analog = map
                .field_of(&event.control)
                .is_some_and(|field| field.width > 1);
            // A light touch can arrive as two presses a few milliseconds apart, and the second one would undo the first.
            // A hand cannot press the same button twice that fast — but a **fader** passes through the whole range in one
            // gesture, and this debounce swallowed its positions one after another: a fader thrown up stopped where the
            // last accepted step was, half way (owner's report, 24.11). Only buttons are debounced.
            if is_double_touch(
                analog,
                event.value,
                last_press.get(&event.control).copied(),
                now,
            ) {
                let before = last_press.get(&event.control).copied().unwrap_or(now);
                println!(
                    "dj-controller: at {now} ms {} ignored: the last press was {} ms ago",
                    event.control,
                    now.saturating_sub(before)
                );
                continue;
            }
            if !analog && event.value > 0.5 {
                last_press.insert(event.control.clone(), now);
            }
            let raw = map.raw_of(&event.control, report, payload).map(|raw| {
                let top = match map.field_of(&event.control) {
                    Some(field) => (1_u32 << field.width.min(16)) - 1,
                    None => 0,
                };
                format!(", raw {raw} of {top}")
            });
            println!(
                "dj-controller: at {now} ms {} = {:.3} (report {report}{}) → {command:?}",
                event.control,
                event.value,
                raw.unwrap_or_default()
            );
            // The buttons of a side go to the deck that side is switched to: the transport and the pads of the left half of
            // the panel are named `deck_a` in the map, and A stops meaning anything once the side is on C.
            let command = follow_side(command, &event.control, &playing);
            if let dj_domain::DjCommand::SetChannelFader { deck, position } = &command
                && let Ok(mut state) = playing.lock()
            {
                state.fader_asked[deck_index(*deck)] = Some(*position);
            }
            if analog {
                seen_events += 1;
                last_positions.insert(event.control.clone(), command.clone());
                // One entry per control, the newest wins.
                if let Some(slot) = pending
                    .iter_mut()
                    .find(|(control, _)| *control == event.control)
                {
                    slot.1 = command;
                } else {
                    pending.push((event.control.clone(), command));
                }
            } else {
                let asked = vec![(event.control.clone(), deck, command)];
                if let Err(reason) = send_commands(endpoint, &asked) {
                    println!(
                        "dj-controller: {} did not reach the engine: {reason}",
                        event.control
                    );
                }
            }
        }
        // A knob's newest position goes out as soon as the hand stops feeding reports, and never later than ten
        // milliseconds: a fader thrown to the top must end at the top, not where the queue ran out.
        match reports.try_recv() {
            Ok(next) => queued = Some(next),
            Err(_) => {
                flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
                last_flush = std::time::Instant::now();
            }
        }
        if !counted && counting_from.elapsed() > std::time::Duration::from_secs(2) {
            counted = true;
            println!(
                "dj-controller: 2 s in: {seen_reports} reports (ids {seen_reports_ids:?}), {seen_events} events, {} positions known",
                last_positions.len()
            );
        }
        if last_flush.elapsed() > std::time::Duration::from_millis(10) {
            // No link: put every known position back in the queue before trying again. The first positions of a session
            // arrive before the engine answers, and a position that is never sent stays wrong in the window until a hand
            // happens to move that very control (owner's report, 24.11).
            if link.is_none() && !last_positions.is_empty() {
                for (control, command) in &last_positions {
                    if !pending.iter().any(|(queued, _)| queued == control) {
                        pending.push((control.clone(), command.clone()));
                    }
                }
            }
            keep_hands(
                &mut pending,
                &touched_side,
                &hand_speed,
                &mut hand_sent_at,
                &playing,
            );
            flush_pending(&mut pending, &mut link, endpoint, &mut waiting_said);
            last_flush = std::time::Instant::now();
        }
    }
}

/// One owner of the panel, or none.
///
/// A second `dj-controller` on the same device does not queue behind the first: two readers **split** the report stream
/// between them, and each process sees about half of what the hand does. The owner's symptom was exactly that — the window
/// kept the engine's defaults until one fader happened to move, because its positions had gone to the other reader. Two
/// writers are no better: the panel ends up dark, flickering or both, depending on who wrote last.
fn claim_panel() -> Result<std::path::PathBuf, String> {
    // The runtime directory can be announced and missing — a container without logind, a stale `XDG_RUNTIME_DIR` — and a
    // service that refuses to start because a directory is absent is a controller that never lights. The lock goes to the
    // temporary directory then; it is a lock, not a contract about where it lives (gate report, 25.11).
    let directory = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let path = directory.join("hauler-dj-controller.pid");
    for attempt in 0..2_u8 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write as _;
                let _ = writeln!(file, "{}", std::process::id());
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let held = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| text.trim().parse::<u32>().ok());
                if let Some(pid) = held
                    && pid != std::process::id()
                    && std::path::Path::new(&format!("/proc/{pid}")).exists()
                {
                    return Err(format!(
                        "another dj-controller already drives the panel (pid {pid}): two readers split the reports \
                         and two writers fight over the lights, so this one stops"
                    ));
                }
                // A leftover from a process that is gone: taken over.
                let _ = std::fs::remove_file(&path);
                if attempt == 1 {
                    return Err(format!("{} cannot be taken", path.display()));
                }
            }
            Err(error) => return Err(format!("{} cannot be written: {error}", path.display())),
        }
    }
    Err(format!("{} cannot be taken", path.display()))
}

/// The MOVE amounts a turn of the knob walks: the sizes the strip's jump buttons offer, and no fractions — a jump of a
/// quarter of a beat is a slip, not a move.
const MOVE_BEATS: [f64; 7] = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0];
/// The loop sizes the LOOP knob walks: the ones the strip's buttons lay down.
const LOOP_BEATS: [u32; 7] = [1, 2, 4, 8, 16, 32, 64];

/// The next value of a list, round and round: a hand that keeps turning keeps getting a new value.
fn cycle<T: Copy + PartialEq>(values: &[T], current: T, step: i32) -> T {
    let at = values
        .iter()
        .position(|value| *value == current)
        .unwrap_or(0);
    let next = (at as i32 + step).rem_euclid(values.len() as i32) as usize;
    values[next]
}

/// What a knob beside the screen asks of the engine, if anything.
///
/// - **MOVE, turned** jumps the play head by the amount the knob carries: one click is one jump, on the deck's grid,
///   the way the strip's jump buttons land (DJP-DECK-005).
/// - **MOVE, turned with Shift** sets that amount and jumps nothing.
/// - **LOOP, turned with Shift** picks the loop size and lays nothing.
/// - **LOOP, pressed** lays a loop of that size under the play head, the same as a click on the size in the strip.
/// - **LOOP, pressed with Shift** is the window's own Loop button: the press is counted and the window answers it with
///   the function its button runs, so a loop made by hand and a loop made on the screen are the same loop.
///
/// A plain turn of the LOOP knob is silent: halving, doubling and walking the loop are three different things, and
/// which one the DJ wants is his choice, not this panel's to guess.
fn deck_knob_command(
    event: &dj_controller_core::ControlEvent,
    playing: &Playing,
) -> Option<dj_domain::DjCommand> {
    // The knobs sit on the halves of the panel, and a half drives whichever deck its select button names: the names in
    // the map are `deck_a`/`deck_b` because that is what the halves were when a session began, not because the left knob
    // always belongs to A. A MOVE that jumps deck A while the DJ is looking at C is worse than a knob that does nothing
    // (owner's report, 25.11). The amount each knob carries is a property of the half, so it stays with the side.
    let side = match event.control.as_str() {
        "deck_a.move" | "deck_a.loop" | "deck_a.loop_press" => 0,
        "deck_b.move" | "deck_b.loop" | "deck_b.loop_press" => 1,
        _ => return None,
    };
    let deck = side_deck(side, playing);
    let index = side;
    let shift = playing
        .lock()
        .ok()
        .is_some_and(|state| state.shift.get(index).copied().unwrap_or(false));
    // A relative field says which way it went: 1.0 is a turn to the right, 0.0 to the left.
    let right = event.value > 0.5;
    let step = if right { 1 } else { -1 };
    match event.control.as_str() {
        "deck_a.move" | "deck_b.move" => {
            if shift {
                let mut state = playing.lock().ok()?;
                state.move_beats[index] = cycle(&MOVE_BEATS, state.move_beats[index], step);
                println!(
                    "dj-controller: {deck:?} MOVE set to {} beat(s)",
                    state.move_beats[index]
                );
                return None;
            }
            let beats = playing.lock().ok()?.move_beats[index] * f64::from(step);
            Some(dj_domain::DjCommand::BeatJump {
                deck,
                beats,
                quantize: true,
            })
        }
        "deck_a.loop" | "deck_b.loop" => {
            if !shift {
                return None;
            }
            let mut state = playing.lock().ok()?;
            state.loop_beats[index] = cycle(&LOOP_BEATS, state.loop_beats[index], step);
            println!(
                "dj-controller: {deck:?} loop size set to {} beat(s)",
                state.loop_beats[index]
            );
            None
        }
        // A press: the field is a level, so only the press edge is an answer.
        _ if !right => None,
        _ if shift => Some(dj_domain::DjCommand::LoopPress { deck }),
        _ => Some(dj_domain::DjCommand::LoopBeats {
            deck,
            beats: f64::from(playing.lock().ok()?.loop_beats[index]),
        }),
    }
}

/// What the browser's own controls ask of the engine, if anything.
///
/// - **VIEW** folds the browser away or brings it back: the one thing both the panel and the window can do to it.
/// - **The encoder's turn** moves the cursor one row. A relative field says which way it went (1.0 right, 0.0 left), not
///   how far: one step is one row, the same as Mixxx's own encoder handling.
/// - **The encoder's press** loads the row the cursor stands on, into a deck that is standing still. A playing deck
///   refuses a load, and a press that cut the track the room is dancing to would be the one mistake the panel must not be
///   able to make; with both decks playing the press names deck B and the engine refuses it, which is said out loud.
fn panel_command(
    event: &dj_controller_core::ControlEvent,
    playing: &Playing,
) -> Option<dj_domain::DjCommand> {
    let pressed = event.value > 0.5;
    match event.control.as_str() {
        "panel.view" | "panel.view_right" => {
            let open = playing.lock().ok()?.browser_open;
            pressed.then_some(dj_domain::DjCommand::BrowserShow { open: !open })
        }
        "panel.encoder" | "panel.encoder_right" => {
            // Shift turns the same knob into a walk through the left block: the collection, the playlists and the files, and
            // the tree under them. The rows of a list stay where they were — a DJ scrolling tracks does not want the rail to
            // move, and the other way round.
            //
            // The panel has **one** browse encoder and two Shift keys, so either key makes the rail: which hand reached for
            // Shift says nothing about what the knob should walk (owner's report, 24.11: the left encoder with the right
            // deck's Shift did nothing).
            let index = usize::from(event.control == "panel.encoder_right");
            let shift = playing.lock().ok().is_some_and(|state| {
                state.shift.first().copied().unwrap_or(false)
                    || state.shift.get(1).copied().unwrap_or(false)
            });
            let delta = if pressed { 1 } else { -1 };
            // Said out loud: a Shift that never arrives looks exactly like a Shift the panel ignores, and this line tells the
            // two apart without another round of guessing (owner's report, 24.11).
            println!(
                "dj-controller: {} turn, shift held: {shift}",
                if index == 0 { "left" } else { "right" }
            );
            Some(if shift {
                dj_domain::DjCommand::BrowserPlaceStep { delta }
            } else {
                dj_domain::DjCommand::BrowserStep { delta }
            })
        }
        "panel.encoder_press" => {
            if !pressed {
                return None;
            }
            let state = playing.lock().ok()?;
            if state.shift.first().copied().unwrap_or(false)
                || state.shift.get(1).copied().unwrap_or(false)
            {
                // Shift + press opens or closes the level the rail's cursor stands on.
                return Some(dj_domain::DjCommand::BrowserPlaceToggle);
            }
            let path = state.browser_cursor.clone()?;
            Some(dj_domain::DjCommand::Load {
                deck: state.panel_left,
                path,
            })
        }
        "panel.encoder_press_right" => {
            if !pressed {
                return None;
            }
            let state = playing.lock().ok()?;
            if state.shift.first().copied().unwrap_or(false)
                || state.shift.get(1).copied().unwrap_or(false)
            {
                return Some(dj_domain::DjCommand::BrowserPlaceToggle);
            }
            let path = state.browser_cursor.clone()?;
            Some(dj_domain::DjCommand::Load {
                deck: state.panel_right,
                path,
            })
        }
        _ => None,
    }
}

/// The deck a control of the panel actually commands.
///
/// The map names the panel's halves `deck_a` and `deck_b`; a side switched to C or D still sends `deck_a.*`, so the state a
/// press is judged by — is the deck playing? does the pad hold a cue? — must come from the deck the side drives. Reading A
/// while the DJ watches C made PLAY start C instead of stopping it, because A was the deck that was standing still
/// (owner's report, 24.11).
fn driving_deck(control: &str, state: &DeckFactsShared) -> Option<dj_domain::DeckId> {
    if control.starts_with("deck_a.") {
        return Some(state.panel_left);
    }
    if control.starts_with("deck_b.") {
        return Some(state.panel_right);
    }
    dj_controller_core::BindableDeck::from_control(control).map(|(deck, _)| deck.id())
}

/// What a turn of a platter asks for: a hand on the record scratches it, a turn with no hand bends the rate.
///
/// The two halves of one control, exactly as the panel itself splits them (DJP-DECK-002/006). Both are continuous, and
/// both are scaled by a number a capture on the panel supplies (`controller.scratch_scale`, `controller.nudge_scale`),
/// because the report's timer unit is not written down in the public description.
fn wheel_command(
    touched: bool,
    raw: f64,
    deck: dj_domain::DeckId,
    scratch_scale: f64,
    nudge_scale: f64,
) -> dj_domain::DjCommand {
    if touched {
        dj_domain::DjCommand::Hand {
            deck,
            speed: raw * scratch_scale,
            held: true,
        }
    } else {
        dj_domain::DjCommand::Nudge {
            deck,
            amount: (raw * nudge_scale).clamp(-1.0, 1.0) as f32,
        }
    }
}

/// Repeat a held hand on a timer, so the engine never hears silence from it.
///
/// The engine gives the record back to the motor after `HAND_SILENCE_SECONDS` (0.25 s) without a `Hand` command, and a new
/// grab sets the head to the heard frame — a hand taken and given back rewinds the record. Report 3 is not fast or regular
/// enough to be the only heartbeat, so a held hand is re-sent every `HEARTBEAT` at its last said speed.
fn keep_hands(
    pending: &mut Vec<(String, dj_domain::DjCommand)>,
    touched: &[bool; 2],
    speed: &[f64; 2],
    sent_at: &mut [Option<std::time::Instant>; 2],
    playing: &Playing,
) {
    const HEARTBEAT: std::time::Duration = std::time::Duration::from_millis(50);
    for side in 0..2 {
        if !touched[side] {
            continue;
        }
        let due = match sent_at[side] {
            None => true,
            Some(at) => at.elapsed() >= HEARTBEAT,
        };
        if !due {
            continue;
        }
        let deck = side_deck(side, playing);
        let control = if side == 0 {
            "wheel_left"
        } else {
            "wheel_right"
        };
        push_pending(
            pending,
            control,
            dj_domain::DjCommand::Hand {
                deck,
                speed: speed[side],
                held: true,
            },
        );
        sent_at[side] = Some(std::time::Instant::now());
    }
}

/// What touching or letting go of a platter asks for: the record stops under the hand and resumes when it lifts.
fn touch_command(touched: bool, deck: dj_domain::DeckId) -> dj_domain::DjCommand {
    dj_domain::DjCommand::Hand {
        deck,
        speed: 0.0,
        held: touched,
    }
}

/// The deck the side of the panel drives.
///
/// The wheel is physically A on the left and B on the right, but a side can be switched to C or D, and the wheel must
/// follow the side like every other control on it — otherwise the left platter would scratch A while the DJ watches C.
fn side_deck(side: usize, playing: &Playing) -> dj_domain::DeckId {
    playing
        .lock()
        .ok()
        .map(|state| {
            if side == 0 {
                state.panel_left
            } else {
                state.panel_right
            }
        })
        .unwrap_or(if side == 0 {
            dj_domain::DeckId::A
        } else {
            dj_domain::DeckId::B
        })
}

/// Queue a continuous command, the newest of its control winning.
fn push_pending(
    pending: &mut Vec<(String, dj_domain::DjCommand)>,
    control: &str,
    command: dj_domain::DjCommand,
) {
    if let Some(slot) = pending.iter_mut().find(|(name, _)| name == control) {
        slot.1 = command;
    } else {
        pending.push((control.to_string(), command));
    }
}

/// Send a command to the deck the side of the panel is switched to.
///
/// The map names the panel's own halves `deck_a` and `deck_b`, because that is what they were when a session began. Once a
/// side is switched to C or D, every transport and pad command from that half must go to that deck — a PLAY that starts A
/// while the DJ is looking at C is worse than a dark button. Mixer controls are left alone: the four channel faders and
/// the equalisers belong to channels, not to the decks the sides drive.
fn follow_side(
    command: dj_domain::DjCommand,
    control: &str,
    playing: &Playing,
) -> dj_domain::DjCommand {
    let target = if control.starts_with("deck_a.") {
        playing.lock().ok().map(|state| state.panel_left)
    } else if control.starts_with("deck_b.") {
        playing.lock().ok().map(|state| state.panel_right)
    } else {
        None
    };
    let Some(target) = target else {
        return command;
    };
    command_for_deck(command, target)
}

/// The same command, addressed to another deck.
fn command_for_deck(
    command: dj_domain::DjCommand,
    deck: dj_domain::DeckId,
) -> dj_domain::DjCommand {
    use dj_domain::DjCommand;
    match command {
        DjCommand::Play { enabled, .. } => DjCommand::Play { deck, enabled },
        DjCommand::Cue { action, .. } => DjCommand::Cue { deck, action },
        DjCommand::Sync { mode, .. } => DjCommand::Sync { deck, mode },
        // The lead is a deck too: the MASTER button of a half takes the deck that half drives, the same way its PLAY and
        // its SYNC do (owner's report, 25.11).
        DjCommand::Master { .. } => DjCommand::Master { deck },
        // And the pitch fader sits on the half: after a side switch the fader under the hand sets the tempo of the deck
        // the DJ is looking at, not the one the control was named after (owner's decision, 25.11 — the finer rules of
        // pitch matching come later, this is only "the fader belongs to the deck under the hand").
        DjCommand::SetTempoRatio { ratio, .. } => DjCommand::SetTempoRatio { deck, ratio },
        // Reverse and slip sit on the half as well: the REV under the left hand turns the deck the left side drives.
        DjCommand::SetReverse { enabled, .. } => DjCommand::SetReverse { deck, enabled },
        DjCommand::SetSlip { enabled, .. } => DjCommand::SetSlip { deck, enabled },
        DjCommand::Metronome { enabled, .. } => DjCommand::Metronome { deck, enabled },
        DjCommand::SetCueMeta {
            slot, label, color, ..
        } => DjCommand::SetCueMeta {
            deck,
            slot,
            label,
            color,
        },
        DjCommand::SetPadLoop { slot, .. } => DjCommand::SetPadLoop { deck, slot },
        other => other,
    }
}

/// The byte of a deck's own select button, by the name the lights map gives it.
fn deck_select_byte(deck: dj_domain::DeckId) -> Option<u8> {
    let name = match deck {
        dj_domain::DeckId::A => "Deck select A",
        dj_domain::DeckId::B => "Deck select B",
        dj_domain::DeckId::C => "Deck select C",
        dj_domain::DeckId::D => "Deck select D",
    };
    dj_controller_s4mk3::lights::byte_of(name)
}

/// Light the select button of the deck each side drives, and let its neighbour sit back.
///
/// The panel has a select button per deck; the one the side is on is bright, the other is faint — the same "on" and
/// "off" brightness as the rest of the panel, so the pair reads as one choice rather than two lamps.
fn paint_deck_select(
    report: &mut dj_controller_s4mk3::lights::LightsReport,
    left: dj_domain::DeckId,
    right: dj_domain::DeckId,
    palette: &dj_controller_s4mk3::lights::Palette,
    night: bool,
) {
    let sides = [
        (left, [dj_domain::DeckId::A, dj_domain::DeckId::C]),
        (right, [dj_domain::DeckId::B, dj_domain::DeckId::D]),
    ];
    for (chosen, pair) in sides {
        for deck in pair {
            let Some(byte) = deck_select_byte(deck) else {
                continue;
            };
            let Some(slot) = report.body.get_mut(usize::from(byte)) else {
                continue;
            };
            *slot = if deck == chosen {
                dj_controller_s4mk3::lights::bright(palette.resting.code())
            } else if night {
                dj_controller_s4mk3::lights::dim(palette.resting.code())
            } else {
                0
            };
        }
    }
}

/// The deck a select button names, and the command that says the side drives it.
///
/// Four buttons, one per deck: A and C sit on the left side, B and D on the right. The engine carries the choice so the
/// window can show it and so a press of the browse encoder on that side knows where to load.
fn panel_deck_command(control: &str) -> Option<(dj_domain::DeckId, dj_domain::DjCommand)> {
    let (deck, side) = match control {
        "panel.deck_a" => (dj_domain::DeckId::A, dj_domain::PanelSide::Left),
        "panel.deck_c" => (dj_domain::DeckId::C, dj_domain::PanelSide::Left),
        "panel.deck_b" => (dj_domain::DeckId::B, dj_domain::PanelSide::Right),
        "panel.deck_d" => (dj_domain::DeckId::D, dj_domain::PanelSide::Right),
        _ => return None,
    };
    Some((deck, dj_domain::DjCommand::PanelDeck { side, deck }))
}

/// Whether a press is the second half of a light touch on the same button.
///
/// Buttons only: a fader crosses half of its travel in every gesture, and treating its positions as presses dropped them
/// one after another until only the first one of each 150 ms stood — a fader thrown to the top stopped half way, while
/// the bottom always arrived because zero is below the threshold (owner's report, 24.11).
fn is_double_touch(analog: bool, value: f32, last: Option<u128>, now: u128) -> bool {
    !analog && value > 0.5 && last.is_some_and(|last| now.saturating_sub(last) < 150)
}

/// Sends the newest position of every knob and fader that has one waiting.
fn flush_pending(
    pending: &mut Vec<(String, dj_domain::DjCommand)>,
    link: &mut Option<EngineLink>,
    endpoint: &str,
    waiting_said: &mut bool,
) {
    if pending.is_empty() {
        return;
    }
    if link.is_none() {
        *link = EngineLink::connect(endpoint).ok();
    }
    let Some(open) = link.as_mut() else {
        if !*waiting_said {
            println!(
                "dj-controller: the engine is not answering yet; {} positions are waiting",
                pending.len()
            );
            *waiting_said = true;
        }
        // Kept, not dropped: the first positions of the session arrive before the engine answers, and dropping them left
        // every fader in the window where the engine's defaults put it until a hand moved it again. Bounded, so a panel
        // turned while the engine is away cannot grow this without limit.
        if pending.len() > 64 {
            let excess = pending.len() - 64;
            pending.drain(..excess);
        }
        return;
    };
    if *waiting_said {
        println!(
            "dj-controller: the engine answered; sending {} waiting positions",
            pending.len()
        );
        *waiting_said = false;
    }
    for (control, command) in pending.drain(..) {
        if let Err(reason) = open.send(&command) {
            println!("dj-controller: {control} did not reach the engine: {reason}");
            // The next flush opens a fresh connection: a broken pipe must not silence the panel for good.
            *link = None;
            return;
        }
    }
}

/// Which deck a slot of the shared state means.
fn deck_index(deck: dj_domain::DeckId) -> usize {
    match deck {
        dj_domain::DeckId::A => 0,
        dj_domain::DeckId::B => 1,
        dj_domain::DeckId::C => 2,
        dj_domain::DeckId::D => 3,
    }
}

/// What the decks are doing, filled from the snapshots the lights loop already receives.
///
/// Two readers: the lights and the presses. A PLAY button asks for the opposite of what the deck is doing, and a hotcue
/// pad jumps to its slot when the slot holds a cue and stores one when it does not — both are questions about the decks,
/// not about the panel.
/// What the panel last asked of a deck's pitch, and when its hand was last on the fader.
///
/// The fader must move from the panel's **own** last answer, never from the snapshot it reads back. A hand sweeping the
/// fader sends about a hundred events a second and the engine publishes twenty snapshots a second, so a movement read back
/// from the snapshot is added to a number that has not moved yet — five events in six are thrown away, and a full sweep
/// moved the pitch by a sixth of its travel (owner's report, 25.11: «полный сдвиг вниз смещает его только примерно на
/// 2.6 %»). The engine still has the last word when the hand is away: sync, a new track or a refused command all show up
/// as a pitch that is not the one that was asked for, and then the lead is given up (`yielded`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct PitchLead {
    /// The pitch the panel last asked for, while it still holds it.
    asked: Option<f64>,
    /// When that hand was last on the fader.
    at: Option<std::time::Instant>,
}

impl PitchLead {
    /// How long the hand has to be away before the engine's own pitch is believed again.
    const QUIET: std::time::Duration = std::time::Duration::from_millis(700);

    /// Where the next movement starts: the panel's own answer, or the engine's when nothing is held.
    fn reference(self, engine: f64) -> f64 {
        self.asked.unwrap_or(engine)
    }

    /// Take the lead with this pitch.
    fn take(&mut self, ratio: f64) {
        self.asked = Some(ratio);
        self.at = Some(std::time::Instant::now());
    }

    /// Whether the engine has taken the pitch back: it disagrees with the panel, and the hand is no longer on the fader.
    fn yielded(self, engine: f64) -> bool {
        let Some(asked) = self.asked else {
            return false;
        };
        let quiet = self.at.is_some_and(|at| at.elapsed() >= Self::QUIET);
        quiet && (engine - asked).abs() > 1e-3
    }
}

/// Where a deck's pitch goes when the fader travels, or `None` when it should not move.
///
/// Three reasons to stay still: Shift is held (the fader is released from the app), the panel has never been read before
/// (the first reading is where the hand already is, not a movement), and the hand did not actually move. Shift is checked
/// first because while it is held the fader's travel is real but it belongs to nobody.
fn pitch_after_travel(current: f64, travel: Option<f64>, shift_held: bool) -> Option<f64> {
    if shift_held {
        return None;
    }
    let travel = travel?;
    if travel.abs() < 1e-6 {
        return None;
    }
    let ratio = dj_controller_core::pitch_after(current, travel);
    // A change smaller than a millionth of a ratio is the range's own rounding, not a movement: the far end of the fader
    // must send nothing, or a hand held against it would keep the wire busy with commands that change nothing.
    ((ratio - current).abs() > 1e-6).then_some(ratio)
}

/// How far the pitch may be from the track's own speed and still count as "at zero": one percent (owner's rule, 25.11).
const ZERO_PITCH_TOLERANCE: f64 = 0.01;

/// How long the third state is shown after the hand puts the fader on its zero point.
///
/// The deck needs about thirty milliseconds to follow the command, and a sweep crosses the point's band in about ten —
/// so the honest difference between "the fader is on zero" and "the deck is on zero" lasts one snapshot, and a state that
/// short is indistinguishable from no state at all (owner's report, 26.11: the third colour was «не видно», only the old
/// rule). Half a second is the eye's measure, not the engine's: long enough to see, short enough that the lamp is back to
/// telling the truth about the deck while the hand still stands there.
const PITCH_ZERO_POINT_HOLD: std::time::Duration = std::time::Duration::from_millis(500);

/// What the pitch-zero lamp has to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PitchLamp {
    /// The deck runs at its own pitch, within the tolerance.
    AtZero,
    /// The hand has just put the tempo fader on its zero point.
    ///
    /// The fader is relative, so its zero point is wherever the hand stands when the pitch it asked for is zero: there is
    /// no fixed mark to look at, and the deck arrives a moment later. This state is that moment, held for
    /// [`PITCH_ZERO_POINT_HOLD`] so a hand can see where the point was — and it wins over `AtZero` for as long as it
    /// lasts, because the deck's arrival is the older news (owner's request, 26.11).
    AtZeroPoint,
    /// Everything else.
    Away,
}

/// Which of the three states the lamp shows, from the deck's pitch and whether the fader has just been on its zero point.
///
/// `on_point` comes from the press loop, which sees the pitch the fader asked for at the moment it asks; the lights loop
/// only reads how long ago that was. Reading the same thing from the snapshot instead would put the state a snapshot
/// behind the hand — and the snapshot already carries the deck's arrival by then.
fn pitch_lamp(pitch: f64, on_point: bool) -> PitchLamp {
    if on_point {
        return PitchLamp::AtZeroPoint;
    }
    if (pitch - 1.0).abs() <= ZERO_PITCH_TOLERANCE {
        PitchLamp::AtZero
    } else {
        PitchLamp::Away
    }
}

/// Whether the hand has put the fader on its zero point with this movement.
///
/// Two ways to arrive: inside the band, or across it. The band is a thirty-second of the fader's travel, so a quick throw
/// passes it between two events and only the crossing is left to see — a lamp that waited for a reading inside the band
/// would stay dark for the throw that most wanted it.
fn zero_point_reached(current: f64, ratio: f64) -> bool {
    (ratio - 1.0).abs() <= ZERO_PITCH_TOLERANCE || (current - 1.0) * (ratio - 1.0) < 0.0
}

/// The panel's pitch-zero lamps, from `lights-map.txt`: `11 Left pitch zero point light`, `34 Right pitch zero light`.
const PITCH_ZERO_LAMPS: [u8; 2] = [11, 34];

/// Light or put out the two pitch-zero lamps, one beside each tempo fader.
///
/// Three states, three colours: the fader just arrived on its zero point, the deck at its own pitch, and everything
/// else. `inverted` is for the hand that reads a lit lamp as "something is already on": it swaps the deck's two states and
/// leaves the arrival alone, because that one is about where the hand is, not about which way the rule reads. A colour of
/// `off` gives no light at all even in the night mode — the faint resting glow read as a third state on this lamp
/// (owner's report, 25.11).
fn paint_pitch_zero(
    report: &mut dj_controller_s4mk3::lights::LightsReport,
    pitches: [(dj_domain::DeckId, f64, bool); 2],
    palette: &dj_controller_s4mk3::lights::Palette,
    inverted: bool,
) {
    for (side, (_, pitch, on_point)) in pitches.into_iter().enumerate() {
        let (colour, lit) = match (pitch_lamp(pitch, on_point), inverted) {
            (PitchLamp::AtZero, false) | (PitchLamp::Away, true) => (palette.pitch_zero_on, true),
            (PitchLamp::AtZero, true) | (PitchLamp::Away, false) => (palette.pitch_zero_off, false),
            (PitchLamp::AtZeroPoint, _) => (palette.pitch_zero_target, true),
        };
        let Some(slot) = report.body.get_mut(usize::from(PITCH_ZERO_LAMPS[side])) else {
            continue;
        };
        *slot = if lit {
            dj_controller_s4mk3::lights::bright(colour.code())
        } else {
            dj_controller_s4mk3::lights::dim(colour.code())
        };
    }
}

/// Whether the pitch-zero lamp is the other way round, from the settings.
///
/// Read once per show, like the rest of the panel's colours: the engine's settings file is the one the window's
/// "Controller" section edits, and a hand that changes it gets it at the next start.
fn pitch_zero_inverted() -> bool {
    dj_config::Config::load_or_default(None)
        .map(|(config, _)| {
            config
                .controller
                .s4mk3
                .as_ref()
                .map(|section| section.lights.pitch_zero_inverted)
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

#[derive(Clone, Debug)]
struct DeckFactsShared {
    playing: [bool; 4],
    /// Whether each deck follows a master, and whether it is the master: SYNC and MASTER are switches, so a press has to
    /// know the state it switches away from.
    synced: [bool; 4],
    master: [bool; 4],
    /// Whether a track is loaded on each deck: a lamp may answer `loaded_x` even while it plays.
    loaded: [bool; 4],
    /// Whether each deck plays backwards and whether it slips: the REV and FLX buttons are switches of the same kind.
    reversed: [bool; 4],
    slipped: [bool; 4],
    cues: [[bool; 8]; 4],
    /// The colour of each cue, as the file spells it (`#rrggbb`), so a pad can show the point's own colour on the
    /// controller's RGB keys (owner's report, 29.11: a track's coloured cues lit nothing).
    cue_rgb: [[[u8; 3]; 8]; 4],
    /// The colour as the engine spelled it (`#rrggbb`, or nothing at all): kept so the log can say where a pad's colour
    /// came from — the file, the slot palette, or a spelling the service does not read.
    cue_text: [[Option<String>; 8]; 4],
    /// Pads that hold a loop rather than a cue: the two are jumped to the same way and must not be taken for empty.
    loops: [[bool; 8]; 4],
    /// Whether the deck has a loop of its own that an empty pad would take.
    active_loop: [bool; 4],
    /// Whether the track is inside its last seconds: the panel's warning lamps answer it.
    end_warning: [bool; 4],
    /// Deck effect, loop mode, metronome and analysis state for lamp events.
    fx_enabled: [bool; 4],
    loop_mode: [bool; 4],
    metronome: [bool; 4],
    analyzing: [bool; 4],
    /// Continuous value lamps: track position ratio and VU level per deck.
    position: [f32; 4],
    vu: [f32; 4],
    /// Whether the channel feeds the headphones: the PFL button toggles against this, not against a guess.
    monitoring: [bool; 4],
    /// Each deck's effect, whole: the patch travels complete, so a knob or a key reads the current kind, amount and
    /// switch and flips just its own field.
    fx: [dj_domain::FxPatch; 4],
    /// What the panel last asked the engine for, per channel: a fader thrown to the top must be seen at the top by the
    /// next snapshot, and a disagreement is said out loud rather than left as "it stopped half way".
    fader_asked: [Option<f32>; 4],
    /// Each deck's pitch as the app has it. The panel's tempo fader is relative, so a movement is added to a number
    /// rather than replacing the hand's position (owner's request, 25.11).
    tempo_ratio: [f64; 4],
    /// What the panel has asked of each deck's pitch and when its hand was last on the fader: the number the fader moves
    /// from, which is not the snapshot — see `PitchLead`.
    pitch_lead: [PitchLead; 4],
    /// When the hand last put each side's tempo fader on its zero point: the third lamp state is that **event**, not a
    /// level. The deck arrives about thirty milliseconds after the command — one snapshot — so a state that waited for the
    /// deck to disagree would light for a single frame and nobody would ever see it (owner's report, 26.11: «сейчас я
    /// вижу только работу по старому»).
    pitch_zero_point: [Option<std::time::Instant>; 2],
    /// Whether the browser is on the screen: the VIEW button asks for the opposite of this.
    browser_open: bool,
    /// Whether the facts loop is connected to the engine: a lamp rule on `connected` answers this.
    connected: bool,
    /// Whether the master is being written to a file: a lamp may answer it (owner's report, 01.12 — «в наборе Lamps
    /// нет действия Recording»).
    recording: bool,
    /// The path the window's browser cursor stands on: what a press of the encoder loads.
    browser_cursor: Option<String>,
    /// Shift of each deck side: with it held, the encoder walks the left block instead of the rows, and the knobs
    /// beside the screen set what a plain turn of them applies.
    shift: [bool; 2],
    /// The amount one click of the MOVE knob jumps, per deck: Shift and the same knob set it.
    move_beats: [f64; 2],
    /// The loop size the LOOP knob lays down, per deck: Shift and the same knob set it.
    loop_beats: [u32; 2],
    /// The deck each side of the panel drives: the deck switch moves it, and a load lands there. Left is A and right is B
    /// until the switch says otherwise.
    panel_left: dj_domain::DeckId,
    panel_right: dj_domain::DeckId,
}

impl Default for DeckFactsShared {
    /// The browser is open until someone folds it away, and nothing is selected until the window says so.
    fn default() -> Self {
        Self {
            playing: [false; 4],
            synced: [false; 4],
            master: [false; 4],
            loaded: [false; 4],
            reversed: [false; 4],
            slipped: [false; 4],
            cues: [[false; 8]; 4],
            cue_rgb: [[[0; 3]; 8]; 4],
            cue_text: std::array::from_fn(|_| std::array::from_fn(|_| None)),
            loops: [[false; 8]; 4],
            active_loop: [false; 4],
            end_warning: [false; 4],
            fx_enabled: [false; 4],
            loop_mode: [false; 4],
            metronome: [false; 4],
            analyzing: [false; 4],
            position: [0.0; 4],
            vu: [0.0; 4],
            monitoring: [false; 4],
            fx: [dj_domain::FxPatch::default(); 4],
            fader_asked: [None; 4],
            tempo_ratio: [1.0; 4],
            pitch_lead: [PitchLead::default(); 4],
            pitch_zero_point: [None; 2],
            browser_open: true,
            connected: false,
            recording: false,
            browser_cursor: None,
            shift: [false; 2],
            move_beats: [4.0; 2],
            loop_beats: [4; 2],
            panel_left: dj_domain::DeckId::A,
            panel_right: dj_domain::DeckId::B,
        }
    }
}

type Playing = std::sync::Arc<std::sync::Mutex<DeckFactsShared>>;

/// Reads the panel on a thread and hands the reports over a channel.
///
/// A blocking read on a device that says nothing would hang whoever is listening: the walk would never reach its
/// deadline, and "press the button" would sit there for ever. Over a channel the listener keeps its own clock.
fn spawn_reader(device: &DeviceInfo) -> Result<std::sync::mpsc::Receiver<Vec<u8>>, String> {
    // The node is opened by the bytes the system gave for it, not by a rendering of its path: `hidapi` takes the spelling
    // it handed out, and on Windows that spelling is a device path with its own rules.
    let mut source = HidTransport::new().open(device).map_err(|error| {
        format!(
            "{} cannot be opened for reading: {error}",
            device.path.display()
        )
    })?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0_u8; 128];
        loop {
            match source.read_report(&mut buffer) {
                Ok(read) if read >= 1 => {
                    if sender.send(buffer[..read].to_vec()).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
    });
    Ok(receiver)
}

/// The first node of the panel that actually talks.
///
/// One USB device shows up as several HID nodes, and the one that carries the buttons is not necessarily the first the
/// kernel lists. Rather than trusting the order, each matching node is given a moment to say something: the one that
/// does is the panel.
fn pick_talkative(
    devices: &[DeviceInfo],
) -> Result<(Vec<std::path::PathBuf>, std::sync::mpsc::Receiver<Vec<u8>>), String> {
    // Every node of the panel, not one guess: a device shows up as several HID nodes, the buttons and the clock need not
    // live on the same one, and the node that carries the buttons may only speak when one is pressed. Reading them all
    // costs a few threads and removes the guess entirely.
    // Two different findings wear one face: a system whose HID transport offers nothing at all (a panel whose HID
    // collection was taken by another driver — on Windows that is WinUSB where the vendor's HID collection used to be)
    // and a panel that is plugged in but held by another process. Saying which is the difference between "install the
    // driver" and "this build cannot do it".
    let matching: Vec<&DeviceInfo> = devices
        .iter()
        .filter(|device| device.is(VENDOR, PRODUCT))
        .collect();
    if matching.is_empty() {
        return Err(format!(
            "no {NAME} node was offered by this system's HID transport ({} node(s) in all)",
            devices.len()
        ));
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut opened = Vec::new();
    for device in matching {
        let Ok(reports) = spawn_reader(device) else {
            println!(
                "dj-controller: {} does not open — skipping this node",
                device.path.display()
            );
            continue;
        };
        opened.push(device.path.clone());
        let sender = sender.clone();
        std::thread::spawn(move || {
            while let Ok(report) = reports.recv() {
                if sender.send(report).is_err() {
                    return;
                }
            }
        });
    }
    if opened.is_empty() {
        return Err(format!(
            "no {NAME} node could be opened: the panel is plugged in but unreadable"
        ));
    }
    Ok((opened, receiver))
}

/// How often each HID node of the panel speaks, by report id.
///
/// One device shows up as several nodes, and reading only the first (as `--capture` does) can miss a fast one: on one
/// node the wheel report ran at 4 Hz while the service reads every node. This counts them all, so "the panel is slow"
/// becomes a measurement rather than a guess.
fn node_rates(devices: &[DeviceInfo], seconds: f32) -> Result<(), String> {
    let matching: Vec<&DeviceInfo> = devices
        .iter()
        .filter(|device| device.is(VENDOR, PRODUCT))
        .collect();
    if matching.is_empty() {
        return Err(format!(
            "no {NAME} is plugged in, so there is nothing to count"
        ));
    }
    let seconds = seconds.max(1.0);
    let mut readers = Vec::new();
    for device in &matching {
        match spawn_reader(device) {
            Ok(reports) => readers.push((device.path.clone(), reports)),
            Err(reason) => println!("dj-controller: {} — {reason}", device.path.display()),
        }
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds);
    let mut counts: Vec<std::collections::BTreeMap<u8, usize>> = readers
        .iter()
        .map(|_| std::collections::BTreeMap::new())
        .collect();
    while std::time::Instant::now() < until {
        let mut any = false;
        for (index, (_, reports)) in readers.iter().enumerate() {
            while let Ok(report) = reports.try_recv() {
                any = true;
                if let Some(&id) = report.first() {
                    *counts[index].entry(id).or_insert(0) += 1;
                }
            }
        }
        if !any {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    for (index, (path, _)) in readers.iter().enumerate() {
        let ids = &counts[index];
        let total: usize = ids.values().sum();
        let wheel = ids.get(&3).copied().unwrap_or(0) as f32 / seconds;
        let detail = if ids.is_empty() {
            "none".to_string()
        } else {
            ids.iter()
                .map(|(id, count)| format!("{id}:{count}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!(
            "dj-controller: {} — {total} reports in {seconds:.0} s, by id {detail}; report 3: {wheel:.1} Hz",
            path.display()
        );
    }
    Ok(())
}

/// Send the jog-wheel light init, then count the reports.
///
/// The public mapping sends this pair at start-up with its own note that they are "required for the jog wheel LEDs to
/// work". The suspicion is that the panel streams the wheels faster only after it — a wheel report at 4 Hz makes every
/// scratch a guess. Only the light init (report 48) is sent: the motor reset (49) is forbidden until its own decision.
fn wheel_init(devices: &[DeviceInfo], seconds: f32) -> Result<(), String> {
    send_wheel_init(devices);
    println!(
        "dj-controller: sent the wheel-light init (report 48) twice; counting the reports for {seconds:.0} s"
    );
    std::thread::sleep(std::time::Duration::from_millis(200));
    node_rates(devices, seconds)
}

/// Where the warning flash stands right now: on for half of its period, off for the other half.
///
/// A clock rather than a counter: the panel is painted by two threads (the screens at five drawings a second, the ring
/// whenever a snapshot changes something), and two counters would drift apart into a stutter the eye reads as a fault.
/// Two and a half flashes a second is fast enough to catch an eye looking at the other deck and slow enough to read as a
/// warning rather than as a strobe.
fn warning_flash() -> bool {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    let phase = start.elapsed().as_millis() % u128::from(FLASH_PERIOD_MS);
    phase < u128::from(FLASH_PERIOD_MS / 2)
}

/// One full flash: half on, half off.
const FLASH_PERIOD_MS: u64 = 400;

/// The colour the warning wears on the panel: red, the one colour that is never a choice elsewhere on this panel.
fn warning_colour() -> dj_controller_s4mk3::Colour {
    dj_controller_s4mk3::Colour::Red
}

/// What the ring says at this moment: the warning blinks a red spot out, everything else is the playhead's marker.
///
/// Pure and separate from the loop so that the blinking can be asked about without a panel: a warning that turns the ring
/// off half the time is a different report from one that only changes a colour, and the difference is what the owner saw.
fn ring_state(
    playing: bool,
    end_warning: bool,
    seconds: f64,
    palette: &dj_controller_s4mk3::lights::Palette,
) -> (u8, u16, u8) {
    // One turn of the ring is one turn of a record: 33⅓ rpm ≈ 0,556 turns a second, so the marker spins the whole time
    // the deck plays — the public mapping's own model. A ratio of the whole track instead crawls and looks motionless
    // (owner's report, 25.11).
    let revolutions = seconds * (33.0 + 1.0 / 3.0) / 60.0;
    let fractional = revolutions - revolutions.floor();
    let marker = (fractional * 2879.0) as u16;
    if end_warning {
        // The whole ring in red; the panel's own flashing is the blink.
        return (
            RING_WHOLE,
            marker,
            dj_controller_s4mk3::lights::bright(warning_colour().code()),
        );
    }
    if playing {
        return (
            2,
            marker,
            dj_controller_s4mk3::lights::bright(palette.jog.code()),
        );
    }
    (0, 0, 0)
}

/// The whole ring: mode 3 with a full body, and the panel blinks it by itself.
///
/// Measured, not guessed: the owner ran `--ring-probe` and the fourth step — mode 3, body all ones — lit the ring as a red
/// rim that pulses (owner's report, 25.11: «в конце как раз было мигание красным ободком. То, что нужно»). That is exactly
/// the end warning, so the panel's own flashing is used rather than fought with a second one.
const RING_WHOLE: u8 = 3;

/// Report 50 for a ring in one of the two measured states: a spot at the marker, or the whole circle.
fn ring_report(side: u8, mode: u8, position: u16, colour: u8) -> Vec<u8> {
    let mut report = wheel_leds(side, mode, position, colour);
    if mode == RING_WHOLE {
        // The ring reads a mask out of the body — forty bytes follow the id, more than the circle has LEDs — and every
        // LED on is the whole ring.
        report[6..].fill(0xFF);
    }
    report
}

/// Report 50: which jog ring, its mode, the marker's position, and the colour.
///
/// Forty bytes after the id: `[0]` the platter (0 left, 1 right), `[1]` the mode (`0` off, `2` a spot), `[2..4]` the
/// marker's position little-endian, `[4]` the colour in the panel's own code. Taken from the public mapping's wheel-LED
/// writer, whose structure the owner's panel has just confirmed by lighting the rings.
fn wheel_leds(side: u8, mode: u8, position: u16, colour: u8) -> Vec<u8> {
    let mut report = vec![0_u8; 41];
    report[0] = 50;
    report[1] = side;
    report[2] = mode;
    report[3] = (position & 0xff) as u8;
    report[4] = (position >> 8) as u8;
    report[5] = colour;
    report
}

/// Send the jog-light init (report 48, twice), best effort.
///
/// The public mapping sends it at start-up and notes it is required for the jog wheel LEDs; the owner's measurement shows
/// it is also what makes the panel stream the wheels at ~500 Hz instead of 4 Hz. Without a writable node it is skipped and
/// the wheels stay slow, which is better than refusing to run at all.
fn send_wheel_init(devices: &[DeviceInfo]) {
    let Ok(mut sink) = open_lights(devices) else {
        return;
    };
    // 26 bytes: byte 1 = 1, byte 2 = 3, then byte 0 = 1, sent twice.
    let mut payload = vec![0_u8; 26];
    payload[1] = 1;
    payload[2] = 3;
    let mut wire = vec![48_u8];
    wire.extend_from_slice(&payload);
    let _ = sink.send(&wire);
    payload[0] = 1;
    let mut wire = vec![48_u8];
    wire.extend_from_slice(&payload);
    let _ = sink.send(&wire);
}

/// Prints what the panel says, one line a change: the tool that turns a hand into a map line.
fn inputs_watch(devices: &[DeviceInfo], seconds: f32) -> Result<(), String> {
    if !devices.iter().any(|device| device.is(VENDOR, PRODUCT)) {
        return Err(format!(
            "no {NAME} is plugged in, so there is nothing to watch"
        ));
    }
    let (nodes, reports) = pick_talkative(devices)?;
    println!(
        "dj-controller: watching {} for {seconds:.0} s — presses and turns are printed as \
         report, byte, bit and value",
        nodes
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let until = std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds.max(1.0));
    let mut last: std::collections::HashMap<u8, Vec<u8>> = std::collections::HashMap::new();
    let mut seen = 0_usize;
    while std::time::Instant::now() < until {
        let Ok(report) = reports.recv_timeout(std::time::Duration::from_millis(100)) else {
            continue;
        };
        if report.len() < 2 {
            continue;
        }
        seen += 1;
        let id = report[0];
        let payload = &report[1..];
        if let Some(previous) = last.get(&id) {
            for byte in 0..payload.len().min(previous.len()) {
                let value = payload[byte];
                let was = previous[byte];
                if value == was {
                    continue;
                }
                for bit in 0..8 {
                    let mask = 1_u8 << bit;
                    if (value ^ was) & mask == 0 {
                        continue;
                    }
                    println!(
                        "dj-controller: report {id} byte {byte} bit {bit} → {}",
                        u8::from(value & mask != 0)
                    );
                }
            }
        }
        last.insert(id, payload.to_vec());
    }
    println!("dj-controller: {seen} отчётов за {seconds:.0} с");
    Ok(())
}

/// Asks for one control at a time and writes down where the press appeared.
///
/// Nothing is guessed: the line written is the byte and bit that changed while that one button was pressed, and the next
/// control is asked for only after the button was let go. Analog controls are not in this walk — a hand cannot hold a
/// knob still enough to say which field it is — and are found with `--inputs-watch`.
fn inputs_learn(devices: &[DeviceInfo], out: Option<&str>) -> Result<(), String> {
    if !devices.iter().any(|device| device.is(VENDOR, PRODUCT)) {
        return Err(format!(
            "no {NAME} is plugged in, so there is nothing to learn"
        ));
    }
    let (nodes, reports) = pick_talkative(devices)?;
    const WALK: &[(&str, &str)] = &[
        ("deck_a.play", "PLAY на деке A"),
        ("deck_a.cue", "CUE на деке A"),
        ("deck_a.sync", "SYNC/LOCK на деке A"),
        ("deck_b.play", "PLAY на деке B"),
        ("deck_b.cue", "CUE на деке B"),
        ("deck_b.sync", "SYNC/LOCK на деке B"),
    ];
    println!(
        "dj-controller: слушаю {}",
        nodes
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );

    // The panel does not send its whole state forever. Report 3 is the clock and the platters, and it comes about four
    // times a second whether anything is touched or not — counters, wheel timestamps, nothing a hand presses. The
    // buttons travel in reports 1 and 2, and those arrive **when something changes**, so a quiet panel sends nothing
    // there at all. That is why a learned "button" was really a counter bit in report 3 (owner's reports, 24.11): the
    // only thing that was moving.
    println!(
        "dj-controller: пробы слышно — report 3 это часы и джоги (счётчики), кнопки приходят в report 1 и 2; \
         обучение слушает только 1 и 2"
    );

    let mut learned: Vec<(String, u8, usize, usize)> = Vec::new();
    for (control, label) in WALK {
        println!(
            "dj-controller: нажмите и ПОДЕРЖИТЕ {label} около секунды, затем отпустите (20 с на кнопку)"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        // Distinct states of each report, oldest first. The answer is a bit that was down, went up while the finger was
        // on the button, and came back down when it was let go.
        let mut history: std::collections::HashMap<u8, Vec<Vec<u8>>> =
            std::collections::HashMap::new();
        let mut found: Option<(u8, usize, usize, usize)> = None;
        while found.is_none() && std::time::Instant::now() < deadline {
            let Ok(report) = reports.recv_timeout(std::time::Duration::from_millis(100)) else {
                continue;
            };
            if report.len() < 2 {
                continue;
            }
            let id = report[0];
            if id == 3 {
                continue;
            }
            let payload = report[1..].to_vec();
            let states = history.entry(id).or_default();
            if states.last().is_some_and(|last| *last == payload) {
                continue;
            }
            states.push(payload);
            // Wait for enough states to see a whole press: down, up, down.
            if states.len() < 3 {
                continue;
            }
            let mut candidates: Vec<(u8, usize, usize, usize)> = Vec::new();
            let bytes = states.iter().map(Vec::len).min().unwrap_or(0);
            for byte in 0..bytes {
                for bit in 0..8 {
                    let track: Vec<bool> = states
                        .iter()
                        .map(|state| state[byte] & (1_u8 << bit) != 0)
                        .collect();
                    let first_up = track.iter().position(|up| *up);
                    let Some(first_up) = first_up else {
                        continue;
                    };
                    // It must start down, run up, and come back down: a press, not a state that happens to be on.
                    if first_up == 0 || *track.last().unwrap_or(&true) {
                        continue;
                    }
                    let run = track.iter().filter(|up| **up).count();
                    candidates.push((id, byte, bit, run));
                }
            }
            // One finger, one bit. More than one means either a chord or a field that lies, and guessing would put a
            // command on the wrong button.
            if candidates.len() == 1 {
                found = candidates.pop();
            }
        }
        let Some((report, byte, bit, run)) = found else {
            println!(
                "dj-controller: {control}: не увидел нажатия и отпускания в report 1/2 — пропускаю"
            );
            continue;
        };
        if learned.iter().any(|(_, seen_report, seen_byte, seen_bit)| {
            *seen_report == report && *seen_byte == byte && *seen_bit == bit
        }) {
            println!(
                "dj-controller: {control}: report {report} byte {byte} bit {bit} уже занят другой кнопкой — пропускаю"
            );
            continue;
        }
        println!(
            "dj-controller: {control} → report {report} byte {byte} bit {bit} (был поднят {run} отчётов)"
        );
        learned.push((control.to_string(), report, byte, bit));
        // The hand has to be off the button before the next question.
        std::thread::sleep(std::time::Duration::from_millis(500));
        while reports.try_recv().is_ok() {}
    }
    if learned.is_empty() {
        return Err("nothing was learned: no button was pressed and let go".to_string());
    }
    let path = match out {
        Some(path) => path.to_string(),
        None => {
            let path = learned_inputs_path()
                .ok_or("no data folder to write the map into; pass --out <file>")?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("{}: {error}", parent.display()))?;
            }
            path.display().to_string()
        }
    };
    let mut text = String::new();
    for (control, report, byte, bit) in &learned {
        text.push_str(&format!("{control} {report} {byte} {bit} 1\n"));
    }
    std::fs::write(&path, &text).map_err(|error| format!("{path} cannot be written: {error}"))?;
    println!(
        "dj-controller: {} строк записано в {path}; служба прочитает его при следующем запуске",
        learned.len()
    );
    Ok(())
}

/// The reports that put the panel out: the buttons dark, and the VU columns at zero.
///
/// Two reports, because the panel has two: the buttons are output 128 and the meters 129, and the device latches both.
/// Darkening only the buttons left the meters standing at whatever the last snapshot said — four columns still glowing
/// on a machine where nothing runs, which is the same lie as a lit button (owner's report, 26.11).
fn exit_reports() -> [dj_controller_s4mk3::lights::LightsReport; 2] {
    [
        dj_controller_s4mk3::lights::meter_report(&[(0.0, false); 4]),
        dj_controller_s4mk3::lights::LightsReport::dark(),
    ]
}

/// Put the panel out: every byte of both reports dark.
///
/// A panel left lit after the program closes is an instrument left on: the buttons stay glowing on a switched-off
/// machine, and the next person cannot tell whether the program is running. Said twice, because the panel has been
/// seen to miss the first report after a burst.
fn lights_off(devices: &[DeviceInfo]) -> Result<(), String> {
    // The F1 keeps the last packet it was given: only a dark one tells it the program has gone (owner's request,
    // 29.11). Its port is its own, and the deck panel's state is a separate report.
    if let Some(node) = devices
        .iter()
        .find(|device| device.is(Family::VENDOR, Family::F1.product()))
    {
        use dj_hid::write::{HidSink, ReportSink};
        match HidSink::open(node) {
            Ok(mut sink) => {
                let dark = dj_controller_f1::lights::lights_packet();
                if let Err(error) = sink.send(&dark) {
                    println!(
                        "dj-controller: {} did not take the dark report: {error}",
                        node.path.display()
                    );
                } else {
                    println!("dj-controller: {} is dark", node.path.display());
                }
            }
            Err(error) => println!(
                "dj-controller: {} cannot be darkened: {error}",
                node.path.display()
            ),
        }
    }
    if !devices
        .iter()
        .any(|device| device.is(Family::VENDOR, Family::S4Mk3.product()))
    {
        if devices.is_empty() {
            println!("dj-controller: no panel to darken");
        }
        return Ok(());
    }
    let mut sink = open_lights(devices)?;
    for pass in 0..2 {
        for report in exit_reports() {
            sink.send(&report.wire(true)).map_err(|error| {
                format!(
                    "the panel did not take the dark report ({}): {error}",
                    report.id
                )
            })?;
        }
        if pass == 0 {
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    }
    println!("dj-controller: the panel is dark, meters included");
    Ok(())
}

/// Lights both jog rings in each mode in turn, and says which mode is showing.
///
/// The ring is a *spot* at the marker in mode 2 — the mode this build uses for the playhead — and the end warning wants the
/// whole circle. Nobody has measured the other mode values on this panel, and guessing them is how a light ends up meaning
/// two things; so the panel is asked instead: three seconds of each mode, both rings, red, and whoever is looking says
/// which one lit the circle. Run it and watch the platters.
fn ring_probe(devices: &[DeviceInfo]) -> Result<(), String> {
    if devices.is_empty() {
        println!("dj-controller: no panel to light");
        return Ok(());
    }
    let mut sink = open_lights(devices)?;
    send_wheel_init(devices);
    let colour = dj_controller_s4mk3::lights::bright(warning_colour().code());
    // The marker at the top of the ring, where a hand would look first.
    let position = 2879_u16 / 2;
    // Mode 2 with one marker is known to be a spot. The other values are unknown, and one of them may light the ring from
    // a mask in the body (forty bytes follow the id, more than the ring has LEDs), so both a blank and a full body are
    // tried: a mode that reads a mask shows nothing with zeros in it.
    let steps: [(u8, u8, &str); 5] = [
        (1, 0x00, "mode 1, body empty"),
        (1, 0xFF, "mode 1, body all ones"),
        (
            2,
            0x00,
            "mode 2, a spot at the marker: what this build uses while a deck plays",
        ),
        (3, 0xFF, "mode 3, body all ones"),
        (0, 0x00, "mode 0, off"),
    ];
    for (mode, body, what) in steps {
        println!("dj-controller: ring probe: {what}");
        for side in [0_u8, 1_u8] {
            let mut report = wheel_leds(side, mode, position, colour);
            if body == 0xFF {
                report[6..].fill(0xFF);
            }
            // Twice, like every other report in this file: the panel drops one that arrives mid-frame.
            sink.send(&report)
                .map_err(|error| format!("the panel did not take the ring probe: {error}"))?;
            std::thread::sleep(std::time::Duration::from_millis(40));
            sink.send(&report)
                .map_err(|error| format!("the panel did not take the ring probe: {error}"))?;
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    println!("dj-controller: the ring probe is done; the rings are dark");
    Ok(())
}

/// What one screen says, taken from what the engine publishes.
///
/// The panels are two, and the program runs four decks: the left panel belongs to decks A and C, the right one to B and
/// D. Which of the pair is on the panel at a moment is the DJ's business: the panel's own deck buttons say it, the engine
/// publishes the choice in `Snapshot::panel`, and the screen follows it — a screen nailed to A and B went on drawing a deck
/// nobody was driving (owner's report, 25.11).
/// The deck a screen is showing: the one its side of the panel is switched to.
///
/// The four deck buttons on the panel switch a side between A and C (left) and B and D (right); the engine carries the
/// choice in every snapshot. The screen is the DJ's answer to "what is under this hand", so it reads the choice and not a
/// fixed pair.
fn screen_deck(
    side: dj_controller_s4mk3::Screen,
    panel: &dj_domain::PanelDecks,
) -> dj_domain::DeckId {
    match side {
        dj_controller_s4mk3::Screen::Left => panel.left,
        dj_controller_s4mk3::Screen::Right => panel.right,
    }
}

fn panel_from(
    snapshot: &dj_domain::Snapshot,
    side: dj_controller_s4mk3::Screen,
    jump_beats: f64,
    loop_beats: u32,
    warning_flash: bool,
    waveform_bars: Vec<f32>,
) -> dj_controller_s4mk3::screen::DeckPanel {
    let chosen = screen_deck(side, &snapshot.panel);
    let Some(deck) = snapshot.decks.iter().find(|deck| deck.deck == chosen) else {
        return dj_controller_s4mk3::screen::DeckPanel {
            deck: ['A', 'B', 'C', 'D'][chosen.index()],
            jump_beats: Some(jump_beats),
            loop_beats: Some(loop_beats),
            wave_position: 0.5,
            warning: false,
            ..dj_controller_s4mk3::screen::DeckPanel::default()
        };
    };
    let rate = f64::from(deck.source_rate.max(1));
    let elapsed = deck.source_frame.0 as f64 / rate;
    let remaining = deck
        .remaining_frames
        .map(|frames| frames as f64 / rate)
        .unwrap_or(0.0);
    let duration = deck
        .remaining_frames
        .map(|frames| (deck.source_frame.0 + frames) as f64 / rate)
        .filter(|seconds| *seconds > 0.0);
    let total_frames = deck
        .remaining_frames
        .map(|frames| deck.source_frame.0 + frames)
        .filter(|frames| *frames > 0);
    // The marker's place on the strip: the track's own progress, since the strip is the whole track. The engine's ratio
    // is preferred; the frame against the track's length is the fallback while the ratio is not published yet.
    let wave_position = deck.position_ratio.unwrap_or_else(|| {
        total_frames.map_or(0.0, |total| {
            (deck.source_frame.0 as f64 / total as f64).clamp(0.0, 1.0) as f32
        })
    });
    let loop_fraction = match (deck.loop_region, duration) {
        (Some(region), Some(total)) => Some((
            region.start.0 as f64 / rate / total,
            region.end.0 as f64 / rate / total,
        )),
        _ => None,
    };
    dj_controller_s4mk3::screen::DeckPanel {
        deck: ['A', 'B', 'C', 'D'][chosen.index()],
        title: deck
            .track
            .as_ref()
            .map(|track| track.title.clone())
            .unwrap_or_default(),
        artist: deck
            .track
            .as_ref()
            .map(|track| track.artist.clone())
            .unwrap_or_default(),
        playing: deck.playing,
        warning: warning_flash && deck.end_warning,
        loaded: deck.track.is_some(),
        elapsed_seconds: elapsed,
        remaining_seconds: remaining,
        bpm: deck
            .track
            .as_ref()
            .and_then(|track| track.bpm)
            .or(deck.local_bpm),
        pitch_percent: (deck.tempo_ratio - 1.0) * 100.0,
        position: deck.position_ratio.map(f64::from).unwrap_or_else(|| {
            duration
                .map(|total| (elapsed / total).clamp(0.0, 1.0))
                .unwrap_or(0.0)
        }),
        loop_fraction,
        loop_mode: deck.loop_mode,
        beat_phase: deck
            .bar_error_beats
            .map(|beats| f64::from(beats).rem_euclid(1.0)),
        beats_per_bar: 4,
        key: deck.track.as_ref().and_then(|track| track.key.clone()),
        // The two numbers the knobs beside the screen carry: the same ones the knobs act on, so what the screen says and
        // what a click does can never disagree.
        jump_beats: Some(jump_beats),
        loop_beats: Some(loop_beats),
        // The whole track at the bottom of the screen: the envelope the window already caches, cut to what the strip
        // can show. A track with no envelope gets no strip, which is honest — it is not a track with no sound.
        // The strip is the whole track, with the marker where the track has got to: on a screen this small the question
        // is where in the track we are, not what the next few seconds look like (owner's request, 25.11). The drawing
        // rule is still the window's own (`waveform::bars`). A track with no envelope gets no strip, which is honest:
        // it is not a track with no sound.
        // The strip is read once per track and kept by the caller: see `WaveCache`.
        waveform: waveform_bars,
        wave_position,
    }
}

/// How many columns the strip at the bottom of a screen is drawn with: the width of the picture inside its margins.
const STRIP_COLUMNS: usize = 300;

/// The waveform bars of the tracks on the screens, read once per track and kept.
///
/// The strip at the bottom of a screen comes from the envelope the engine cached for the track, and that file was being
/// read **on every drawing**: two screens five times a second is ten reads of the same file a second. On Linux the page
/// cache hides it; on Windows a virus scanner sits between the program and the disk, the screens thread fell behind the
/// engine's snapshots, drew stale ones — the log said `148 snapshots, 3 frames sent, left deck A at 0.0%` — and the
/// picture froze on the first state it had drawn, while the lights (the same snapshots, no file reads) kept up
/// (owner's report, 28.11).
#[derive(Default)]
struct WaveCache {
    /// Path and column count together: a file rewritten with a different count is a different envelope.
    entries: Vec<(String, u32, Vec<f32>)>,
}

impl WaveCache {
    /// The strip for this track, read from disk at most once per track.
    fn bars(&mut self, wave: Option<&dj_domain::Waveform>) -> Vec<f32> {
        let Some(wave) = wave else {
            return Vec::new();
        };
        let fresh = self
            .entries
            .iter()
            .find(|(path, buckets, _)| *path == wave.path && *buckets == wave.buckets);
        if let Some((_, _, bars)) = fresh {
            return bars.clone();
        }
        let started = std::time::Instant::now();
        let bars = dj_controller_s4mk3::waveform::read(&wave.path)
            .map(|envelope| {
                dj_controller_s4mk3::waveform::bars(&envelope.columns, STRIP_COLUMNS, 0.0, 1.0)
            })
            .unwrap_or_default();
        // Said out loud because it costs what it costs: a read of a megabyte takes milliseconds on Linux and can take a
        // second on a machine that scans it, and this line is the difference between "the screens are slow" and "the
        // disk is slow".
        println!(
            "dj-controller: the screens: waveform {} read in {} ms ({} columns of {} in the file)",
            wave.path,
            started.elapsed().as_millis(),
            bars.len(),
            wave.buckets
        );
        if self.entries.len() >= 8 {
            self.entries.remove(0);
        }
        self.entries
            .push((wave.path.clone(), wave.buckets, bars.clone()));
        bars
    }
}

/// The panel of one screen, taken from the engine's first snapshot.
fn live_panel(
    endpoint: &str,
    side: dj_controller_s4mk3::Screen,
) -> Result<dj_controller_s4mk3::screen::DeckPanel, String> {
    let (mut client, _welcome) = dj_bridge::connect_with_timeout(
        std::path::Path::new(endpoint),
        Some(std::time::Duration::from_secs(2)),
    )
    .map_err(|error| format!("no engine at {endpoint}: {error}"))?;
    // One frame out of a live engine: a cache of its own is enough, and it keeps the same read-once rule.
    let mut waves = WaveCache::default();
    loop {
        match client
            .recv_server()
            .map_err(|error| format!("the engine stopped answering: {error}"))?
        {
            dj_bridge::ServerMessage::Snapshot(snapshot) => {
                // The knobs' own values: this one-shot tool has no live controller, so it draws what a fresh service
                // carries. The service itself passes the numbers its hand set.
                let bars = waves.bars(
                    snapshot
                        .decks
                        .iter()
                        .find(|deck| deck.deck == screen_deck(side, &snapshot.panel))
                        .and_then(|deck| deck.waveform.as_ref()),
                );
                return Ok(panel_from(&snapshot, side, 4.0, 4, warning_flash(), bars));
            }
            _ => continue,
        }
    }
}

/// Draw one screen from a live snapshot and write it where a person can look at it.
fn screen_from(
    engine: Option<&str>,
    out: Option<&str>,
    side: dj_controller_s4mk3::Screen,
) -> Result<(), String> {
    let (Some(endpoint), Some(path)) = (engine, out) else {
        return Err(format!(
            "--screen-from wants --engine <endpoint> and --out <file>. {USAGE}"
        ));
    };
    let panel = live_panel(endpoint, side)?;
    let canvas = dj_controller_s4mk3::screen::render_deck(&panel);
    std::fs::write(path, canvas.to_ppm()).map_err(|error| format!("{path}: {error}"))?;
    println!(
        "dj-controller: {path}: {} — {} by {}, {} left, MOVE {} / LOOP {}, {} columns of waveform",
        panel.deck,
        panel.title,
        panel.artist,
        dj_controller_s4mk3::screen::clock(panel.remaining_seconds),
        panel
            .jump_beats
            .map_or_else(|| String::from("--"), |beats| format!("{beats}")),
        panel
            .loop_beats
            .map_or_else(|| String::from("--"), |beats| format!("{beats}")),
        panel.waveform.len()
    );
    Ok(())
}

/// Put the panel's screens out: both of them filled with the screen's own background.
///
/// The panel latches what it is shown, so an application that closes leaves its last picture glowing on the desk — the
/// same reason `--lights-off` exists for the buttons (owner's report, 25.11).
fn screen_off() -> Result<(), String> {
    let mut panels = dj_controller_s4mk3::panels::Panels::open()?;
    for side in [
        dj_controller_s4mk3::Screen::Left,
        dj_controller_s4mk3::Screen::Right,
    ] {
        let canvas =
            dj_controller_s4mk3::screen::Canvas::screen(dj_controller_s4mk3::screen::BACKGROUND);
        let frame = canvas
            .frame(side)
            .map_err(|error| format!("the frame cannot be built: {error}"))?;
        panels.send(&frame)?;
    }
    println!("dj-controller: the screens are dark");
    Ok(())
}

/// What the screens say when the program closes: the emblem on the left, the name on the right (owner's request,
/// 25.11).
///
/// The launcher runs this after the service it started is gone, so nothing can repaint the panel afterwards, and instead
/// of leaving the screens dark a closed application says which one it was.
fn farewell() -> Result<(), String> {
    let mut panels = dj_controller_s4mk3::panels::Panels::open()?;
    for side in [
        dj_controller_s4mk3::Screen::Left,
        dj_controller_s4mk3::Screen::Right,
    ] {
        let canvas = dj_controller_s4mk3::screen::render_farewell(side);
        let frame = canvas
            .frame(side)
            .map_err(|error| format!("the frame cannot be built: {error}"))?;
        panels.send(&frame)?;
    }
    println!("dj-controller: the screens say which program this was");
    Ok(())
}

/// The same two pictures as files, so the design can be looked at without the panel.
///
/// `<file>` is the left screen and `<file>-right.ppm` the right one: one command, one look, and no hardware in the loop —
/// the same reason `--screen-preview` exists.
fn farewell_preview(path: &str) -> Result<(), String> {
    let file = std::path::Path::new(path);
    let stem = file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("farewell");
    let folder = file.parent().unwrap_or_else(|| std::path::Path::new("."));
    let mut written = Vec::new();
    for (side, name) in [
        (dj_controller_s4mk3::Screen::Left, format!("{stem}.ppm")),
        (
            dj_controller_s4mk3::Screen::Right,
            format!("{stem}-right.ppm"),
        ),
    ] {
        let canvas = dj_controller_s4mk3::screen::render_farewell(side);
        let target = folder.join(&name);
        std::fs::write(&target, canvas.to_ppm())
            .map_err(|error| format!("{}: {error}", target.display()))?;
        written.push(target.display().to_string());
    }
    println!(
        "dj-controller: the farewell is written: {}",
        written.join(", ")
    );
    Ok(())
}

/// Put one frame on the panel: the numbers an engine has when one is named, the sample otherwise.
///
/// This is the transport's own check — a person looks at the controller and says whether the picture arrived. The
/// service sends frames built by the same function, so a frame that lands here is a frame that lands there.
fn screen_send(engine: Option<&str>, side: dj_controller_s4mk3::Screen) -> Result<(), String> {
    let panel = match engine {
        Some(endpoint) => live_panel(endpoint, side)?,
        None => dj_controller_s4mk3::screen::sample_panel(),
    };
    let canvas = dj_controller_s4mk3::screen::render_deck(&panel);
    let frame = canvas
        .frame(side)
        .map_err(|error| format!("the frame cannot be built: {error}"))?;
    let mut panels = dj_controller_s4mk3::panels::Panels::open()?;
    let sent = panels.send(&frame)?;
    println!(
        "dj-controller: {sent} bytes to the {} panel, on interface {}",
        match side {
            dj_controller_s4mk3::Screen::Left => "left",
            dj_controller_s4mk3::Screen::Right => "right",
        },
        panels.interface_number()
    );
    Ok(())
}

/// The command-line name of a mode that cannot do anything without an engine, or `None` for the ones that can.
///
/// A mode in this list refuses a call with no endpoint however the settings are switched: the endpoint is a property of
/// the call, the switch is a property of the machine.
fn mode_wanting_an_engine(mode: &crate::Mode) -> Option<&'static str> {
    match mode {
        crate::Mode::Serve => Some("--serve"),
        crate::Mode::LightsShow => Some("--lights-show"),
        crate::Mode::ScreenFrom => Some("--screen-from"),
        crate::Mode::ScreenSend => Some("--screen-send"),
        _ => None,
    }
}

/// The colour of a settings value in the driver's own vocabulary.
///
/// One match, in one place: the settings crate names the colours as the device does, and this is where the two meet.
fn colour_of(colour: dj_config::LightColour) -> dj_controller_s4mk3::Colour {
    use dj_config::LightColour as Wanted;
    match colour {
        Wanted::Off => dj_controller_s4mk3::Colour::Off,
        Wanted::Red => dj_controller_s4mk3::Colour::Red,
        Wanted::Carrot => dj_controller_s4mk3::Colour::Carrot,
        Wanted::Orange => dj_controller_s4mk3::Colour::Orange,
        Wanted::Honey => dj_controller_s4mk3::Colour::Honey,
        Wanted::Yellow => dj_controller_s4mk3::Colour::Yellow,
        Wanted::Lime => dj_controller_s4mk3::Colour::Lime,
        Wanted::Green => dj_controller_s4mk3::Colour::Green,
        Wanted::Aqua => dj_controller_s4mk3::Colour::Aqua,
        Wanted::Celeste => dj_controller_s4mk3::Colour::Celeste,
        Wanted::Sky => dj_controller_s4mk3::Colour::Sky,
        Wanted::Blue => dj_controller_s4mk3::Colour::Blue,
        Wanted::Purple => dj_controller_s4mk3::Colour::Purple,
        Wanted::Fuscia => dj_controller_s4mk3::Colour::Fuscia,
        Wanted::Magenta => dj_controller_s4mk3::Colour::Magenta,
        Wanted::Azalea => dj_controller_s4mk3::Colour::Azalea,
        Wanted::Salmon => dj_controller_s4mk3::Colour::Salmon,
        Wanted::White => dj_controller_s4mk3::Colour::White,
    }
}

/// The palette the settings file asks for.
fn palette_from(
    lights: &dj_config::ControllerLights,
    fx: &dj_config::ControllerFx,
) -> dj_controller_s4mk3::lights::Palette {
    dj_controller_s4mk3::lights::Palette {
        resting: colour_of(lights.resting),
        jog: colour_of(lights.jog),
        play: colour_of(lights.play),
        cue: colour_of(lights.cue),
        sync: colour_of(lights.sync),
        master: colour_of(lights.master),
        reverse: colour_of(lights.reverse),
        slip: colour_of(lights.slip),
        hotcue: colour_of(lights.hotcue),
        hotcue_empty: colour_of(lights.hotcue_empty),
        loop_: colour_of(lights.loop_),
        fx: colour_of(lights.fx),
        pitch_zero_on: colour_of(lights.pitch_zero_on),
        pitch_zero_off: colour_of(lights.pitch_zero_off),
        pitch_zero_target: colour_of(lights.pitch_zero_target),
        fx_keys: fx_keys_from(fx),
    }
}

/// The four FX select keys as (effect index, colour): what each key glows, and where a deck's effect gets its colour on
/// the "FX on" button.
fn fx_keys_from(fx: &dj_config::ControllerFx) -> [(u8, dj_controller_s4mk3::Colour); 4] {
    [
        (fx.key1_effect.index(), colour_of(fx.key1_colour)),
        (fx.key2_effect.index(), colour_of(fx.key2_colour)),
        (fx.key3_effect.index(), colour_of(fx.key3_colour)),
        (fx.key4_effect.index(), colour_of(fx.key4_colour)),
    ]
}

/// What one deck says about itself, as far as the panel cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DeckFacts {
    playing: bool,
    monitoring: bool,
    sync: bool,
    /// The deck is the master the others follow.
    master: bool,
    /// The deck plays backwards, and whether its sound is slipped: the REV and FLX lamps.
    reversed: bool,
    slipped: bool,
    fx: bool,
    /// The effect the deck runs, as `FxKind::index()`: the "FX on" button wears this effect's colour.
    fx_kind: u8,
    /// What each hotcue pad shows: the marker's colour, and whether the slot holds a cue.
    hotcues: [Option<dj_controller_s4mk3::lights::Pad>; 8],
}

/// The panel's state from four decks' facts.
///
/// Two halves again: hotcues, `PLAY`, `CUE` and sync belong to the decks with platters — the left and right pairs — while
/// the mixer section has an FX button for each of the four decks the program runs. Decks C and D have no platter on this
/// controller, so nothing else of theirs can be lit.
fn show_from_facts(decks: &[DeckFacts; 4], sides: [usize; 2]) -> dj_controller_s4mk3::lights::Show {
    // The panel's two sides show the two decks they are switched to, not always A and B: a side on C must light C's
    // transport, C's pads and C's loop, or the panel lies about the deck the DJ is working on (owner's report, 24.11).
    let left = decks.get(sides[0]).copied().unwrap_or_default();
    let right = decks.get(sides[1]).copied().unwrap_or_default();
    dj_controller_s4mk3::lights::Show {
        hotcues: [left.hotcues, right.hotcues],
        playing: [left.playing, right.playing],
        monitoring: [
            decks[0].monitoring,
            decks[1].monitoring,
            decks[2].monitoring,
            decks[3].monitoring,
        ],
        sync: [left.sync, right.sync],
        master: [left.master, right.master],
        reversed: [left.reversed, right.reversed],
        slipped: [left.slipped, right.slipped],
        fx: [decks[0].fx, decks[1].fx, decks[2].fx, decks[3].fx],
        fx_kind: [
            decks[0].fx_kind,
            decks[1].fx_kind,
            decks[2].fx_kind,
            decks[3].fx_kind,
        ],
    }
}

/// The same facts, taken from a published snapshot.
/// What each hotcue pad shows for one deck.
///
/// The pads speak about the record, not about the instrument: an empty deck says nothing and the pads stay dark, and a
/// loaded deck shows its eight slots — the colour the DJ painted a cue with, or the palette's colour for a slot with no
/// cue yet (owner's rule, 24.11).
fn pad_colours(
    loaded: bool,
    cues: &[Option<dj_domain::SourceFrame>],
    loops: &[Option<dj_domain::FrameRange>],
    cue_colors: &[Option<String>],
    palette: &dj_controller_s4mk3::lights::Palette,
) -> [Option<dj_controller_s4mk3::lights::Pad>; 8] {
    let mut pads = [None; 8];
    if !loaded {
        return pads;
    }
    for (slot, pad) in pads.iter_mut().enumerate() {
        let has_cue = cues.get(slot).is_some_and(Option::is_some);
        let has_loop = loops.get(slot).is_some_and(Option::is_some);
        let painted = cue_colors
            .get(slot)
            .and_then(|colour| colour.as_deref())
            .and_then(dj_controller_s4mk3::lights::nearest_colour);
        // The window's own order, line for line (`DeckPanel.qml`: `pad.loop !== null ? loopColor : …`): a **loop wins
        // over a cue** in the same slot. Both can be there at once — the domain says a pad holds a point or a loop, never
        // both, but a track can carry the two — and putting the cue first made a loop pad go dark whenever the cue colour
        // was set to `off` (owner's log, 24.11: `cues [0, 1, 2] loops [1]`, `hotcue Off`).
        // A cue the DJ has not painted yet wears **the hue of its own slot** — the same one the window gives it
        // (`DeckPanel.qml`: `cuePalette[slot]`). Not the palette's single hotcue colour: that left a stored pad differing
        // from an empty one by two brightness steps and nothing else, which reads as "my cue did not take" (owner's
        // report, 28.11: the pad appeared the moment he gave the cue a colour).
        let colour = if has_loop {
            palette.loop_
        } else if has_cue {
            painted.unwrap_or_else(|| dj_controller_s4mk3::lights::cue_slot_colour(slot))
        } else {
            // An empty slot has a colour of its own: `hotcue` says what a stored cue looks like, and the places
            // between them are usually nothing at all (owner's request, 01.12).
            palette.hotcue_empty
        };
        *pad = Some(dj_controller_s4mk3::lights::Pad {
            colour,
            occupied: has_cue || has_loop,
        });
    }
    pads
}

fn facts_from(
    snapshot: &dj_domain::Snapshot,
    palette: &dj_controller_s4mk3::lights::Palette,
) -> [DeckFacts; 4] {
    let mut facts = [DeckFacts::default(); 4];
    for deck in &snapshot.decks {
        let index = deck.deck.index();
        if index >= facts.len() {
            continue;
        }
        // The pads say what is in the deck, so they light when a record is loaded and stay dark while the deck is
        // empty (owner's rule, 24.11). An occupied slot shows the colour the DJ painted it with; an empty one shows the
        // palette's hotcue colour, because a pad that cannot be found in the dark is a pad nobody presses.
        let hotcues = pad_colours(
            deck.track.is_some(),
            &deck.hotcues,
            &deck.pad_loops,
            &deck.cue_colors,
            palette,
        );
        facts[index] = DeckFacts {
            playing: deck.playing,
            monitoring: deck.cue,
            sync: !deck.sync.is_off(),
            master: deck.master,
            reversed: deck.reverse,
            slipped: deck.slip,
            fx: deck.fx.enabled,
            fx_kind: deck.fx.kind.index(),
            hotcues,
        };
    }
    facts
}

/// A colour as a file spells it (`#rrggbb`), in the order the panel wants: red, green, blue.
fn hex_rgb(text: &str) -> Option<[u8; 3]> {
    // Both spellings: the file writes `#rrggbb`, a person typing a probe writes `rrggbb`.
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if digits.len() != 6 {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// Keeps the shared facts current while the engine publishes: which decks play, where the browser's cursor stands,
/// which deck each side of a panel drives.
///
/// The lights loop fills the same facts for the S4; on a rig whose settings claim only the F1 there is no such loop, and
/// every press then judged an empty state (a load with no row, a deck that looked stopped because nothing said it played).
/// Everything a key may ask about, taken from one snapshot.
///
/// Both paths read it — the S4's lights loop and the F1's facts loop — because a fact that is fresh on one panel and
/// stale on the other is a key that answers a question about the wrong moment. The F1's loop used to fill only the
/// playing flags, so its monitoring key toggled from «always off»: on it turned the headphones on, again it turned them
/// on again, and the switch could not be closed (owner's report, 29.11).
fn apply_engine_snapshot(state: &mut DeckFactsShared, snapshot: &dj_domain::Snapshot) {
    for (index, deck) in snapshot.decks.iter().enumerate().take(4) {
        state.playing[index] = deck.playing;
        state.synced[index] = !deck.sync.is_off();
        state.master[index] = deck.master;
        state.loaded[index] = deck.track.is_some();
        state.reversed[index] = deck.reverse;
        state.slipped[index] = deck.slip;
        state.monitoring[index] = deck.cue;
        state.end_warning[index] = deck.end_warning;
        state.fx_enabled[index] = deck.fx.enabled;
        state.loop_mode[index] = deck.loop_mode;
        state.metronome[index] = deck.metronome;
        state.analyzing[index] = deck.analyzing;
        state.position[index] = deck.position_ratio.unwrap_or(0.0).clamp(0.0, 1.0);
        state.vu[index] = deck
            .levels
            .peak_left
            .max(deck.levels.peak_right)
            .clamp(0.0, 1.0);
        state.active_loop[index] = deck.loop_region.is_some();
        for slot in 0..8 {
            state.cues[index][slot] = deck.hotcues.get(slot).is_some_and(Option::is_some);
            state.loops[index][slot] = deck.pad_loops.get(slot).is_some_and(Option::is_some);
            state.cue_text[index][slot] = deck.cue_colors.get(slot).cloned().flatten();
            state.cue_rgb[index][slot] = state.cue_text[index][slot]
                .as_deref()
                .and_then(hex_rgb)
                .unwrap_or([0, 0, 0]);
        }
    }
    state.browser_open = snapshot.browser.open;
    state.recording = snapshot.recording.is_some();
    state.browser_cursor = snapshot.browser.cursor.clone();
    state.panel_left = snapshot.panel.left;
    state.panel_right = snapshot.panel.right;
}

fn facts_show(endpoint: &str, playing: Playing) {
    loop {
        let (mut client, _welcome) = match dj_bridge::connect_with_timeout(
            std::path::Path::new(endpoint),
            Some(std::time::Duration::from_secs(2)),
        ) {
            Ok(pair) => {
                if let Ok(mut state) = playing.lock() {
                    state.connected = true;
                }
                pair
            }
            // The engine may not be listening yet: the service starts beside it.
            Err(_) => {
                if let Ok(mut state) = playing.lock() {
                    state.connected = false;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
        };
        while let Ok(message) = client.recv_server() {
            let dj_bridge::ServerMessage::Snapshot(snapshot) = message else {
                continue;
            };
            if let Ok(mut state) = playing.lock() {
                let before = state.monitoring;
                apply_engine_snapshot(&mut state, &snapshot);
                // Said once per change: a monitoring key is a toggle, and a toggle that never hears the engine
                // answers «on» twice (owner's report, 29.11). The log shows the state the key reads.
                if before != state.monitoring {
                    println!(
                        "dj-controller: f1: monitoring a={} b={} c={} d={}",
                        state.monitoring[0],
                        state.monitoring[1],
                        state.monitoring[2],
                        state.monitoring[3]
                    );
                }
            }
        }
        if let Ok(mut state) = playing.lock() {
            state.connected = false;
        }
    }
}

/// Light the panel from what the engine publishes, as long as the engine is there.
///
/// This is the live half of the lights: the same report the tests build, sent whenever the state actually changed. A
/// report every frame would be a stream of identical bytes; the panel does not need to be told twice that nothing moved.
fn lights_show(
    devices: &[DeviceInfo],
    engine: Option<&str>,
    body_only: bool,
    night: bool,
    palette: &dj_controller_s4mk3::lights::Palette,
    playing: Option<&Playing>,
    rules: &[dj_controller_core::lighting::Rule],
) -> Result<(), String> {
    let Some(endpoint) = engine else {
        return Err(format!("--lights-show wants --engine <endpoint>. {USAGE}"));
    };
    let pitch_zero_inverted = pitch_zero_inverted();
    // Without a device the show says what it would light: that is the half a person can check without the controller,
    // and the only half a machine with no panel can test at all.
    let _panel = claim_panel()?;
    let mut sink = if devices.is_empty() {
        None
    } else {
        Some(open_lights(devices)?)
    };
    let with_id = !body_only;
    let night_kept = night;
    // The panel lights up the moment the program starts: every control in the resting colour, so a dark stage shows
    // where the buttons are before any state arrives (owner's instruction, 23.11). The first snapshot then paints the
    // active controls over it.
    let glow = dj_controller_s4mk3::lights::report_at_rest(
        &dj_controller_s4mk3::lights::Show::default(),
        palette,
    );
    if let Some(sink) = sink.as_mut() {
        sink.send(&glow.wire(with_id))
            .map_err(|error| format!("the panel did not take the start-up glow: {error}"))?;
    } else {
        println!(
            "dj-controller: would light the whole panel in the resting colour ({})",
            dj_controller_s4mk3::lights::colour_name(palette.resting)
        );
    }
    let mut last: Option<Vec<u8>> = Some(glow.wire(with_id));
    // The blink's own clock: a lamp that blinks must blink whether or not anything else changed.
    let began = std::time::Instant::now();
    if night_kept {
        println!(
            "dj-controller: lighting the panel from {endpoint}; the whole panel stays lit; Ctrl-C stops"
        );
    } else {
        // Said out loud, because otherwise the panel glows for a moment and then goes dark for no visible reason.
        println!(
            "dj-controller: lighting the panel from {endpoint}; 'controller.lights.night' is off, so inactive controls go dark on the first snapshot"
        );
    }
    // The engine may not be listening yet — the service is started beside it, and a restart of the engine must not
    // leave a dead service behind a silent log. Waiting and reconnecting is what makes "the buttons are dark" a thing
    // of the past rather than a thing to explain.
    let mut waiting_said = false;
    // One line a second at most: a fader that disagrees would otherwise flood the log the moment it is touched.
    let mut last_fader_note = std::time::Instant::now() - std::time::Duration::from_secs(5);
    let mut last_pads = String::new();
    // The last ring state per platter: mode and marker position. Report 50 is sent only when one of them changes, because
    // the position moves every snapshot while a deck plays and nothing needs saying while it does not.
    let mut last_wheel_modes: [(u8, u16, u8); 2] = [(255, 0, 0); 2];
    let mut last_ring_log: [Option<std::time::Instant>; 2] = [None, None];
    loop {
        let (mut client, _welcome) = match dj_bridge::connect_with_timeout(
            std::path::Path::new(endpoint),
            Some(std::time::Duration::from_secs(2)),
        ) {
            Ok(pair) => pair,
            Err(error) => {
                if !waiting_said {
                    println!(
                        "dj-controller: no engine at {endpoint} yet ({error}); waiting for it"
                    );
                    waiting_said = true;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
        };
        if waiting_said {
            println!("dj-controller: the engine answered; lighting the panel");
            waiting_said = false;
        }
        loop {
            let message = match client.recv_server() {
                Ok(message) => message,
                Err(error) => {
                    println!("dj-controller: the engine stopped answering ({error}); reconnecting");
                    break;
                }
            };
            let dj_bridge::ServerMessage::Snapshot(snapshot) = message else {
                continue;
            };
            let facts = facts_from(&snapshot, palette);
            // What the transports are doing, for the buttons whose meaning depends on it: a PLAY that only ever starts a
            // deck is a PLAY that cannot stop one.
            if let Some(playing) = playing
                && let Ok(mut state) = playing.lock()
            {
                apply_engine_snapshot(&mut state, &snapshot);
                for (index, deck) in snapshot.decks.iter().enumerate().take(4) {
                    if let Some(asked) = state.fader_asked[index]
                        && (deck.fader - asked).abs() > 0.01
                    {
                        let now = std::time::Instant::now();
                        if now.duration_since(last_fader_note).as_millis() > 1000 {
                            last_fader_note = now;
                            println!(
                                "dj-controller: the engine has {} on the fader of {:?} where the panel asked for {asked:.3}",
                                deck.fader, deck.deck
                            );
                        }
                    }
                }
                for (index, deck) in snapshot.decks.iter().enumerate().take(4) {
                    for slot in 0..8 {
                        state.cues[index][slot] =
                            deck.hotcues.get(slot).is_some_and(Option::is_some);
                        state.loops[index][slot] =
                            deck.pad_loops.get(slot).is_some_and(Option::is_some);
                    }
                    state.end_warning[index] = deck.end_warning;
                    state.tempo_ratio[index] = deck.tempo_ratio;
                    // Sync, a new track or a refused command: the engine's pitch is not the one the panel asked for, and
                    // once the hand has been away long enough the engine's is the truth again.
                    if state.pitch_lead[index].yielded(deck.tempo_ratio) {
                        state.pitch_lead[index] = PitchLead::default();
                    }
                    state.fx[index] = deck.fx;
                }
                state.browser_open = snapshot.browser.open;
                state.recording = snapshot.recording.is_some();
                state.panel_left = snapshot.panel.left;
                state.panel_right = snapshot.panel.right;
                state.browser_cursor = snapshot.browser.cursor.clone();
            }
            let (side_left, side_right) = playing
                .and_then(|playing| {
                    playing
                        .lock()
                        .ok()
                        .map(|state| (state.panel_left.index(), state.panel_right.index()))
                })
                .unwrap_or((0, 1));
            let show = show_from_facts(&facts, [side_left, side_right]);
            // What the pads are made of, once per change: a pad that goes dark after a load is answered by looking at what the
            // snapshot actually carried, not by guessing which branch of the colouring was taken.
            let pads_now: Vec<String> = snapshot
                .decks
                .iter()
                .take(2)
                .map(|deck| {
                    let cues: Vec<usize> = (0..8)
                        .filter(|slot| deck.hotcues.get(*slot).is_some_and(Option::is_some))
                        .collect();
                    let loops: Vec<usize> = (0..8)
                        .filter(|slot| deck.pad_loops.get(*slot).is_some_and(Option::is_some))
                        .collect();
                    format!(
                        "{:?} loaded {} cues {cues:?} loops {loops:?}",
                        deck.deck,
                        deck.track.is_some()
                    )
                })
                .collect();
            let pads_line = pads_now.join("; ");
            if pads_line != last_pads {
                println!("dj-controller: pads {pads_line}");
                last_pads = pads_line;
            }
            // In a dark booth everything glows faintly and the active controls stand out; outside it the panel is dark
            // where nothing happens.
            let report = if night {
                dj_controller_s4mk3::lights::report_at_rest(&show, palette)
            } else {
                dj_controller_s4mk3::lights::report_with(&show, palette)
            };
            // The deck each side drives is marked on the panel itself: its select button is the bright one, so a hand can
            // see where a load would land without looking at the screen.
            // The side, the deck it drives, and whether the hand has just been on that side's zero point: the third lamp
            // state is an event the press loop stamps, and the lights only ask how long ago.
            let (panel_left, panel_right, point_left, point_right) = playing
                .and_then(|playing| {
                    playing.lock().ok().map(|state| {
                        let fresh = |at: Option<std::time::Instant>| {
                            at.is_some_and(|at| at.elapsed() < PITCH_ZERO_POINT_HOLD)
                        };
                        (
                            state.panel_left,
                            state.panel_right,
                            fresh(state.pitch_zero_point[0]),
                            fresh(state.pitch_zero_point[1]),
                        )
                    })
                })
                .unwrap_or((dj_domain::DeckId::A, dj_domain::DeckId::B, false, false));
            let mut report = report;
            paint_deck_select(&mut report, panel_left, panel_right, palette, night);
            let pitch_of = |deck: dj_domain::DeckId| {
                snapshot
                    .decks
                    .iter()
                    .find(|decked| decked.deck == deck)
                    .map_or(1.0, |decked| decked.tempo_ratio)
            };
            paint_pitch_zero(
                &mut report,
                [
                    (panel_left, pitch_of(panel_left), point_left),
                    (panel_right, pitch_of(panel_right), point_right),
                ],
                palette,
                pitch_zero_inverted,
            );
            // The profile's own lamp rules come last, over everything the palette says: a key whose lamp answers a
            // state shows that, and a blinking lamp is dark in the half of its cycle that is off.
            if !rules.is_empty()
                && let Some(playing) = playing
                && let Ok(state) = playing.lock()
            {
                let blink_on = (began.elapsed().as_millis() / 250).is_multiple_of(2);
                paint_lamp_rules(&mut report, rules, &state, true, blink_on);
            }
            let wire = report.wire(with_id);
            // Level meters, report 129: the panel's VU column per channel. Sent every snapshot, not only when the lights
            // change — a meter moves while the buttons do not (owner's request, 24.11).
            let mut meter_levels = [(0.0f32, false); 4];
            for (index, deck) in snapshot.decks.iter().enumerate().take(4) {
                let held = deck.levels.held_left.max(deck.levels.held_right);
                let peak = deck.levels.peak_left.max(deck.levels.peak_right);
                meter_levels[index] = (held, peak >= 0.999);
            }
            if let Some(sink) = sink.as_mut() {
                let meter = dj_controller_s4mk3::lights::meter_report(&meter_levels);
                sink.send(&meter.wire(with_id))
                    .map_err(|error| format!("the panel did not take the meter report: {error}"))?;
            }
            // The jog rings: a marker at the playhead on a playing deck, dark on a stopped one. Report 50 carries the ring's
            // mode and marker position; left alone the panel follows the hand by itself, so this is what makes the ring say
            // "this deck is playing" rather than "this platter is turning" (owner's instruction, 25.11).
            if let Some(sink) = sink.as_mut() {
                for (side, deck_id) in [(0_u8, panel_left), (1_u8, panel_right)] {
                    let deck = snapshot.decks.iter().find(|deck| deck.deck == deck_id);
                    // The end warning owns the ring while it lasts: the whole circle in red, and the panel blinks it by
                    // itself (measured with `--ring-probe`, owner's report 25.11). Before that measurement the warning
                    // could only repaint the one spot the playhead wears, which is invisible at 33⅓ rpm — the reason the
                    // first attempt read as "не мигает и не подсвечивается".
                    let seconds = deck.map_or(0.0, |deck| {
                        if deck.source_rate > 0 {
                            deck.source_frame.0 as f64 / f64::from(deck.source_rate)
                        } else {
                            0.0
                        }
                    });
                    let (mode, position, colour) = ring_state(
                        deck.is_some_and(|deck| deck.playing),
                        deck.is_some_and(|deck| deck.end_warning),
                        seconds,
                        palette,
                    );
                    if last_wheel_modes[usize::from(side)] == (mode, position, colour) {
                        continue;
                    }
                    last_wheel_modes[usize::from(side)] = (mode, position, colour);
                    let speak = match last_ring_log[usize::from(side)] {
                        None => true,
                        Some(at) => at.elapsed() >= std::time::Duration::from_millis(500),
                    };
                    if speak {
                        last_ring_log[usize::from(side)] = Some(std::time::Instant::now());
                        println!("dj-controller: jog ring {side}: mode {mode}, marker {position}");
                    }
                    sink.send(&ring_report(side, mode, position, colour))
                        .map_err(|error| format!("the panel did not take the jog ring: {error}"))?;
                }
            }
            if last.as_ref() == Some(&wire) {
                continue;
            }
            match sink.as_mut() {
                Some(sink) => sink
                    .send(&wire)
                    .map_err(|error| format!("the panel did not take the report: {error}"))?,
                None => {
                    let mut lit: Vec<String> = report
                        .body
                        .iter()
                        .enumerate()
                        .filter(|(_, colour)| **colour != 0)
                        .map(|(byte, colour)| {
                            let name = dj_controller_s4mk3::lights::name_of(byte as u8)
                                .unwrap_or("a byte the map does not name");
                            format!("{byte} {name} ({colour})")
                        })
                        .collect();
                    let total = lit.len();
                    lit.truncate(6);
                    let rest = if total > lit.len() {
                        format!(" …и ещё {}", total - lit.len())
                    } else {
                        String::new()
                    };
                    println!(
                        "dj-controller: would light {total}: {}{rest}",
                        lit.join(", ")
                    );
                }
            }
            last = Some(wire);
        }
    }
}

/// Light every control the map knows, one at a time.
///
/// This is the check of the map itself: if a control the owner named does not light during the walk, the map is wrong
/// for that byte, and a panel that lies about its own buttons is worse than a dark one. Nothing here needs the engine.
fn lights_demo(devices: &[DeviceInfo], sweep: &Sweep, send: bool) -> Result<(), String> {
    let reports = dj_controller_s4mk3::lights::walk();
    let with_id = !sweep.body_only;
    if !send || devices.is_empty() {
        println!(
            "dj-controller: would walk {} controls, {} ms apart; nothing is sent",
            reports.len(),
            sweep.interval_ms
        );
        for (byte, name) in dj_controller_s4mk3::lights::map() {
            println!("dj-controller: byte {byte} — {name}");
        }
        return Ok(());
    }
    let mut sink = open_lights(devices)?;
    println!(
        "dj-controller: walking {} controls; watch the panel",
        reports.len()
    );
    for ((byte, name), report) in dj_controller_s4mk3::lights::map()
        .iter()
        .zip(reports.iter())
    {
        sink.send(&report.wire(with_id))
            .map_err(|error| format!("byte {byte}: {error}"))?;
        println!("dj-controller: byte {byte} — {name}");
        std::thread::sleep(std::time::Duration::from_millis(sweep.interval_ms));
    }
    let _ = sink.send(&dj_controller_s4mk3::lights::LightsReport::dark().wire(with_id));
    println!("dj-controller: done; the panel is dark again");
    Ok(())
}

/// How many bytes one report takes on the wire.
fn from_to_width(sweep: &Sweep) -> usize {
    dj_controller_s4mk3::lights::LIGHTS_LENGTH + usize::from(!sweep.body_only)
}

/// The node the lights go to, with the message a person needs when the rules do not allow it.
fn open_lights(devices: &[DeviceInfo]) -> Result<dj_hid::write::HidSink, String> {
    let ours = devices
        .iter()
        .find(|device| device.is(VENDOR, PRODUCT))
        .ok_or_else(|| format!("no {NAME} on this machine"))?;
    dj_hid::write::HidSink::open(ours).map_err(|error| {
        format!(
            "the lights need a writable node {error}; on Linux that is a udev rule for this device"
        )
    })
}

/// Bind the screens' interface to WinUSB — or report what the machine offers and what is still missing.
///
/// The screens are a bulk interface of their own, and Windows gives it to the vendor's driver: `nusb` can only claim it
/// when WinUSB is bound. That binding is a driver install, so it is its own command with its own words rather than
/// something the service tries behind the DJ's back (owner's decision, 2026-11-28).
fn screens_driver(
    check: bool,
    elevated: bool,
    report: Option<&std::path::Path>,
    devices: &[DeviceInfo],
) -> Result<(), String> {
    let programs = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    // Every line is collected before it is printed, for three reasons: the elevated copy has a console of its own that
    // Windows closes with it (its answer travels back through `--report`), the same lines are appended to
    // `logs/screens-driver.log` so a failed attempt leaves a trace, and the platform question is answered last.
    let mut lines: Vec<String> = vec![
        format!(
            "screens driver: {}",
            dj_controller_s4mk3::screens_driver::find_offer(&programs).describe()
        ),
        format!(
            "{NAME} {}",
            match devices.iter().find(|device| device.is(VENDOR, PRODUCT)) {
                Some(device) => format!("is plugged in ({})", device.path.display()),
                None => "is not plugged in".to_string(),
            }
        ),
    ];
    #[cfg(windows)]
    let outcome = screens_driver_windows(check, elevated, &programs, &mut lines);
    #[cfg(not(windows))]
    let outcome: Result<(), String> = {
        let _ = (elevated, &programs);
        lines.push(String::from(
            "the screens need a udev rule on this system, not a driver: see docs/hardware/s4mk3/screens.md",
        ));
        if check {
            lines.push(String::from("nothing to install here: this is not Windows"));
            Ok(())
        } else {
            Err(String::from(
                "--screens-driver binds a Windows driver package; on this system the answer is a udev rule",
            ))
        }
    };
    if let Err(error) = &outcome {
        lines.push(format!("the install did not finish: {error}"));
    }
    for line in &lines {
        println!("dj-controller: {line}");
    }
    if let Some(path) = report {
        std::fs::write(path, format!("{}\n", lines.join("\n")))
            .map_err(|error| format!("{} cannot be written: {error}", path.display()))?;
    }
    // The answer also goes to the logs folder, because the person who needs it reads `logs/` next to the other files: a
    // command whose whole output lives in a console window nobody kept is a command whose failure is invisible (owner's
    // Windows loop, 28.11 — the driver had never been installed and the log said only "cannot be claimed").
    journal(&lines);
    outcome
}

/// Append the answer to `logs/screens-driver.log`, best effort: a log that cannot be written never fails the command.
fn journal(lines: &[String]) {
    let Some(folder) = dj_paths::data_dir().map(|base| base.join("hauler-dj").join("logs")) else {
        return;
    };
    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let entry = format!("== {stamp} screens driver\n{}\n", lines.join("\n"));
    let opened = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("screens-driver.log"));
    if let Ok(mut file) = opened {
        use std::io::Write;
        let _ = file.write_all(entry.as_bytes());
    }
}

/// The Windows half: answer, or ask Windows for the prompt and report what the elevated copy said.
#[cfg(windows)]
fn screens_driver_windows(
    check: bool,
    elevated: bool,
    programs: &std::path::Path,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    use dj_controller_s4mk3::panels::Panels;
    use dj_controller_s4mk3::screens_driver as driver;

    if check {
        return match Panels::open() {
            Ok(panels) => {
                lines.push(format!(
                    "interface {} opens: WinUSB is bound and the screens are reachable",
                    panels.interface_number()
                ));
                Ok(())
            }
            Err(error) => {
                lines.push(format!(
                    "interface {} does not open yet: {error}",
                    driver::INTERFACE
                ));
                lines.push(driver::instructions());
                Ok(())
            }
        };
    }
    // Already bound: nothing to install, and no reason to ask for a password.
    if let Ok(panels) = Panels::open() {
        lines.push(format!(
            "interface {} is already on WinUSB: nothing to install",
            panels.interface_number()
        ));
        return Ok(());
    }
    if !elevated {
        // A driver install needs administrator rights, so the command asks for the prompt itself instead of failing
        // with "access denied" and leaving the DJ to find one. Windows starts this same program with `--elevated`,
        // that copy installs and writes its answer into `report`, and this copy reads it out and checks the interface.
        let report = std::env::temp_dir()
            .join("hauler-dj-screens-driver")
            .join("report.txt");
        if let Some(folder) = report.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("{} cannot be made: {error}", folder.display()))?;
        }
        std::fs::remove_file(&report).ok();
        driver::elevate(&report)?;
        let said = std::fs::read_to_string(&report)
            .map_err(|error| format!("{} cannot be read: {error}", report.display()))?;
        lines.extend(said.lines().map(str::to_string));
        // The verdict is the interface itself, not the elevated copy's word for it: whatever the driver installer
        // answered, the screens work only if the interface opens. A command that exits 0 after a failed install would
        // be the same lie as a log line nobody reads.
        return match Panels::open() {
            Ok(panels) => {
                lines.push(format!(
                    "interface {} opens now: the screens are reachable",
                    panels.interface_number()
                ));
                Ok(())
            }
            Err(error) => {
                lines.push(format!(
                    "interface {} still does not open: {error}",
                    driver::INTERFACE
                ));
                Err(String::from(
                    "the driver was not installed: the screens' interface is still closed",
                ))
            }
        };
    }
    let said = driver::install(programs)?;
    lines.push(said);
    // The elevated copy is the whole of the install when Windows started it (the msi's step, or a copy of this program
    // launched from the prompt), so the verdict has to be checked here and not only in a parent that may not exist.
    match Panels::open() {
        Ok(panels) => lines.push(format!(
            "interface {} opens now: the screens are reachable",
            panels.interface_number()
        )),
        Err(error) => lines.push(format!(
            "interface {} does not open yet: {error}",
            driver::INTERFACE
        )),
    }
    Ok(())
}

/// Works with the profile files of a family: `--profile list|show|copy|remove --family <name>`.
///
/// Works with the registered devices: `--device add|rename|remove|set-profile|list`.
///
/// The devices list is config, and this is the window's one writer for it (the same role `--profile` plays for
/// profile files): the window sends these words, the service reads the resulting file, and no second writer touches
/// the same list.
/// One `--device` edit: what to do, to whom, and in which file.
struct DeviceEdit<'a> {
    action: &'a str,
    name: Option<&'a str>,
    new_name: Option<&'a str>,
    family: Option<&'a str>,
    physical: Option<&'a str>,
    with_profile: Option<&'a str>,
    enabled: Option<bool>,
    path: std::path::PathBuf,
}

fn run_device(edit: DeviceEdit<'_>) -> Result<(), String> {
    let DeviceEdit {
        action,
        name,
        new_name,
        family,
        physical,
        with_profile,
        enabled,
        path,
    } = edit;
    use dj_config::{Device, DeviceFamily};
    match action {
        "list" => {
            let (config, _) = dj_config::Config::load_or_default(Some(&path))
                .map_err(|error| error.to_string())?;
            if config.controller.devices().is_empty() {
                println!("dj-controller: no devices are registered");
            }
            for device in config.controller.devices() {
                let physical = device.physical.as_deref().unwrap_or("-");
                let profile = device.profile.as_deref().unwrap_or("default");
                println!(
                    "dj-controller: {} ({}) phys={physical} profile={profile}",
                    device.name,
                    device.family.name()
                );
            }
            Ok(())
        }
        "add" => {
            let name = name.ok_or("--device add wants --name")?;
            let family = family.ok_or("--device add wants --family <s4mk3|z1|f1|x1|midi>")?;
            let device_family = match family {
                "s4mk3" => DeviceFamily::S4Mk3,
                "z1" => DeviceFamily::Z1,
                "f1" => DeviceFamily::F1,
                "x1" => DeviceFamily::X1,
                "midi" => DeviceFamily::Midi,
                _ => {
                    return Err(format!(
                        "--device add: no family called {family:?}; this build knows s4mk3, z1, f1, x1 and midi"
                    ));
                }
            };
            let device = Device {
                name: name.to_string(),
                family: device_family,
                physical: physical.map(str::to_string),
                profile: with_profile.map(str::to_string),
                enabled: true,
            };
            dj_config::device_add(&path, &device).map_err(|error| error.to_string())?;
            println!("dj-controller: registered {name} ({family})");
            Ok(())
        }
        "rename" => {
            let from = name.ok_or("--device rename wants --name")?;
            let to = new_name.ok_or("--device rename wants --new-name")?;
            dj_config::device_rename(&path, from, to).map_err(|error| error.to_string())?;
            println!("dj-controller: renamed {from} to {to}");
            Ok(())
        }
        "remove" => {
            let name = name.ok_or("--device remove wants --name")?;
            dj_config::device_remove(&path, name).map_err(|error| error.to_string())?;
            println!("dj-controller: removed {name}");
            Ok(())
        }
        "set-profile" => {
            let name = name.ok_or("--device set-profile wants --name")?;
            dj_config::device_set_profile(&path, name, with_profile)
                .map_err(|error| error.to_string())?;
            println!("dj-controller: {name}'s profile is now {with_profile:?}");
            Ok(())
        }
        "set-enabled" => {
            let name = name.ok_or("--device set-enabled wants --name")?;
            let enabled = enabled.ok_or("--device set-enabled wants --enabled true|false")?;
            dj_config::device_set_enabled(&path, name, enabled)
                .map_err(|error| error.to_string())?;
            println!(
                "dj-controller: {name} is now {}",
                if enabled { "on" } else { "off" }
            );
            Ok(())
        }
        _ => Err(format!("--device: no such action {action:?}")),
    }
}

/// The window's profile manager sends the same words, so there is one writer of profile files and the window and the
/// command line cannot disagree.
fn run_profile(
    action: &str,
    family: Option<Family>,
    name: Option<&str>,
    new_name: Option<&str>,
    bindings: Option<&str>,
) -> Result<(), String> {
    let Some(family) = family else {
        return Err(format!("--profile {action} wants --family. {USAGE}"));
    };
    let root = dj_paths::profiles_dir().ok_or("no data directory for profiles")?;
    let library = dj_profiles::Library::new(root);
    match action {
        "list" => {
            // Library::list already leads with the compiled-in default; printing it here too would double it.
            for profile in library
                .list(family.name())
                .map_err(|error| error.to_string())?
            {
                println!("dj-controller: {profile}");
            }
            Ok(())
        }
        "show" => {
            let name = name.ok_or("--profile show wants --name")?;
            let profile = library
                .load(family.name(), name)
                .map_err(|error| error.to_string())?;
            println!(
                "dj-controller: {} / {} — {}",
                family.name(),
                profile.name,
                profile.title
            );
            for (organ, action) in &profile.bindings {
                println!("  {organ} = {action}");
            }
            Ok(())
        }
        "copy" => {
            let from = name.ok_or("--profile copy wants --name")?;
            let to = new_name.ok_or("--profile copy wants --new-name")?;
            let file = library
                .copy(family.name(), from, to)
                .map_err(|error| error.to_string())?;
            println!("dj-controller: copied {from} to {to} at {}", file.display());
            Ok(())
        }
        "remove" => {
            let name = name.ok_or("--profile remove wants --name")?;
            library
                .remove(family.name(), name)
                .map_err(|error| error.to_string())?;
            println!("dj-controller: removed {name}");
            Ok(())
        }
        "new" => {
            let name = name.ok_or("--profile new wants --name")?;
            let profile = dj_profiles::Profile {
                name: name.to_string(),
                title: String::new(),
                bindings: std::collections::BTreeMap::new(),
            };
            let file = library
                .save(family.name(), &profile)
                .map_err(|error| error.to_string())?;
            println!(
                "dj-controller: created {name} ({}) at {}",
                family.name(),
                file.display()
            );
            Ok(())
        }
        "save" => {
            let name = name.ok_or("--profile save wants --name")?;
            let bindings = bindings.ok_or("--profile save wants --bindings organ=action|...")?;
            let mut map = std::collections::BTreeMap::new();
            for pair in bindings.split('|') {
                let Some((organ, action)) = pair.split_once('=') else {
                    return Err(format!("--profile save: {pair:?} is not organ=action"));
                };
                map.insert(organ.trim().to_string(), action.trim().to_string());
            }
            let profile = dj_profiles::Profile {
                name: name.to_string(),
                title: String::new(),
                bindings: map,
            };
            let file = library
                .save(family.name(), &profile)
                .map_err(|error| error.to_string())?;
            println!(
                "dj-controller: saved {name} ({}) at {}",
                family.name(),
                file.display()
            );
            Ok(())
        }
        _ => Err(format!("--profile: no such action {action:?}")),
    }
}

/// Lists MIDI ports in input/output pairs: one controller is one line, an unmatched output is `in=-`.
fn midi_ports() -> Result<(), String> {
    let inputs = dj_midi::input_ports()?;
    let outputs = dj_midi::output_ports()?;
    let mut used: Vec<String> = Vec::new();
    for input in &inputs {
        let output = dj_midi::paired_output(input, &outputs);
        if let Some(output) = &output {
            used.push(output.clone());
        }
        println!(
            "dj-controller: in={input} out={}",
            output.as_deref().unwrap_or("-")
        );
    }
    for output in outputs {
        if !used.contains(&output) {
            println!("dj-controller: in=- out={output}");
        }
    }
    Ok(())
}

/// Turns `--midi-send`'s organ and value into a short message, refusing anything an LED cannot use.
fn midi_send_message(organ: &str, value: u8) -> Result<dj_midi::OutMessage, String> {
    use dj_controller_core::midi::{MidiKind, MidiOrgan};
    let parsed = MidiOrgan::parse(organ).ok_or_else(|| {
        format!(
            "--midi-send wants a MIDI organ like midi.ch1.note.60 or midi.ch1.cc.7, not {organ:?}"
        )
    })?;
    let channel = parsed.channel.ok_or_else(|| {
        format!("--midi-send needs a concrete channel (ch1..ch16), not any: {organ:?}")
    })?;
    match parsed.kind {
        MidiKind::Note(note) => Ok(dj_midi::OutMessage::NoteOn {
            channel,
            note,
            value,
        }),
        MidiKind::ControlChange(controller) => Ok(dj_midi::OutMessage::ControlChange {
            channel,
            controller,
            value,
        }),
        MidiKind::PitchBend | MidiKind::ProgramChange(_) => Err(format!(
            "--midi-send sends a note or CC; {organ:?} is neither"
        )),
    }
}

/// Sends one short MIDI message to an output port, for checking a controller's lights by hand.
fn midi_send(port: Option<&str>, organ: &str, value: u8) -> Result<(), String> {
    let message = midi_send_message(organ, value)?;
    let mut output = match port {
        Some(name) => dj_midi::open_output_for_input(name).or_else(|first| {
            dj_midi::open_output(Some(name)).map_err(|second| format!("{first}; {second}"))
        })?,
        None => dj_midi::open_output(None)?,
    };
    let bytes = message.encode();
    output.send(message)?;
    println!(
        "dj-controller: sent {bytes:02x?} to MIDI output {:?}",
        output.name()
    );
    Ok(())
}

/// Prints every MIDI message a port receives as `midi.<organ> = <value>`, the way a profile spells it.
fn midi_listen(port: Option<&str>, seconds: f32) -> Result<(), String> {
    use dj_midi::MidiMessage;
    let input = dj_midi::open_input(port)?;
    println!(
        "dj-controller: listening to MIDI input {:?} for up to {seconds:.0} s",
        input.name()
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds.max(1.0));
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        let raw = match input.recv_timeout(remaining) {
            Ok(raw) => raw,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Ok(()),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("the MIDI input stopped answering".to_string());
            }
        };
        let Some(message) = dj_midi::parse(&raw) else {
            continue;
        };
        let (organ, value) = match message {
            MidiMessage::NoteOn {
                channel,
                note,
                velocity,
            } => (
                dj_controller_core::midi::MidiOrgan {
                    channel: Some(channel),
                    kind: dj_controller_core::midi::MidiKind::Note(note),
                }
                .name(),
                f32::from(velocity) / 127.0,
            ),
            MidiMessage::NoteOff { channel, note } => (
                dj_controller_core::midi::MidiOrgan {
                    channel: Some(channel),
                    kind: dj_controller_core::midi::MidiKind::Note(note),
                }
                .name(),
                0.0,
            ),
            MidiMessage::ControlChange {
                channel,
                controller,
                value,
            } => (
                dj_controller_core::midi::MidiOrgan {
                    channel: Some(channel),
                    kind: dj_controller_core::midi::MidiKind::ControlChange(controller),
                }
                .name(),
                f32::from(value) / 127.0,
            ),
            MidiMessage::PitchBend { channel, value } => (
                dj_controller_core::midi::MidiOrgan {
                    channel: Some(channel),
                    kind: dj_controller_core::midi::MidiKind::PitchBend,
                }
                .name(),
                (f32::from(value) + 8192.0) / 16383.0,
            ),
            MidiMessage::ProgramChange { channel, program } => (
                dj_controller_core::midi::MidiOrgan {
                    channel: Some(channel),
                    kind: dj_controller_core::midi::MidiKind::ProgramChange(program),
                }
                .name(),
                1.0,
            ),
            MidiMessage::Clock
            | MidiMessage::Start
            | MidiMessage::Continue
            | MidiMessage::Stop
            | MidiMessage::SongPosition { .. } => continue,
        };
        println!("dj-controller: {organ} = {value:.3}");
    }
}

/// Listens to one MIDI input and prints the first organ touched as `detected=midi.<organ>`.
fn midi_detect(port: Option<&str>, seconds: f64) -> Result<(), String> {
    use dj_controller_core::midi::{MidiKind, MidiOrgan};
    use dj_midi::MidiMessage;
    let input = dj_midi::open_input(port)?;
    println!(
        "dj-controller: listening to MIDI input {:?} for up to {seconds:.0} s — touch an organ",
        input.name()
    );
    // The window only prints its log when the listener found nothing; naming the opened port on stderr is what
    // tells "listening on the wrong port" from "the hand pressed nothing" (owner's report, 15.12).
    let opened_at = std::time::Instant::now();
    eprintln!("dj-controller: midi detect opened {:?}", input.name());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(seconds.max(1.0));
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            println!("no press within {seconds:.0} s");
            return Ok(());
        }
        let raw = match input.recv_timeout(remaining) {
            Ok(raw) => raw,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                println!("no press within {seconds:.0} s");
                return Ok(());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("the MIDI input stopped answering".to_string());
            }
        };
        eprintln!(
            "dj-controller: midi detect raw after {} ms {raw:02x?}",
            opened_at.elapsed().as_millis()
        );
        let Some((organ, kind)) = dj_midi::parse(&raw).and_then(|message| match message {
            MidiMessage::NoteOn {
                channel,
                note,
                velocity,
            } if velocity > 0 => Some((channel, MidiKind::Note(note))),
            MidiMessage::ControlChange {
                channel,
                controller,
                value,
            } if value > 0 => Some((channel, MidiKind::ControlChange(controller))),
            MidiMessage::PitchBend { channel, .. } => Some((channel, MidiKind::PitchBend)),
            MidiMessage::ProgramChange { channel, program } => {
                Some((channel, MidiKind::ProgramChange(program)))
            }
            _ => None,
        }) else {
            continue;
        };
        let name = MidiOrgan {
            channel: Some(organ),
            kind,
        }
        .name();
        println!("detected={name}");
        return Ok(());
    }
}

/// Listens for the first control a hand touches and prints its name.
///
/// The binding editor's "Detect" needs to know which organ a press came from, and the window must not peek at HID
/// What the press is called in a profile: a plain organ, or the same organ under a modifier.
///
/// Detect is the DJ's own hand: he holds Shift and touches a key, and the editor has to offer exactly that key —
/// `f1.shift+grid3`, the line the service looks up while Shift is down (owner's report, 29.11: Detect reported the
/// plain press, so a shifted binding could not be made by hand at all).
fn detected_spelling(control: &str, shift_down: bool) -> Option<String> {
    if control.is_empty() || control.ends_with(".shift") || control == "shift" {
        return None;
    }
    let (family, rest) = control.split_once('.').unwrap_or(("", control));
    if shift_down && !family.is_empty() {
        return Some(format!("{family}.shift+{rest}"));
    }
    Some(control.to_string())
}

/// reports itself: this command listens for up to `seconds` and prints `detected=<organ>` (or admits no press).
fn organ_detect(
    devices: &[DeviceInfo],
    seconds: f64,
    wanted: Option<Family>,
    instance: Option<&dj_config::Device>,
    port: Option<&str>,
) -> Result<(), String> {
    use dj_hid::Transport as _;
    if wanted == Some(Family::Midi) {
        let named = instance
            .filter(|device| device.family.name() == "midi")
            .and_then(|device| device.physical.as_deref())
            .or(port);
        return midi_detect(named, seconds);
    }
    // The panel of the family the window is working on — not the F1's panel: with only an S4 on the desk, Detect said
    // «no F1 is plugged in» and the button did nothing (owner's report, 02.12). A caller that names no family gets the
    // panel that is actually plugged, so the command works from a terminal as well.
    let family = match wanted {
        Some(family) => family,
        None => Family::ALL
            .into_iter()
            .find(|family| {
                devices
                    .iter()
                    .any(|device| device.is(Family::VENDOR, family.product()))
            })
            .ok_or_else(|| {
                "no controller this build reads is plugged in, so there is nothing to detect"
                    .to_string()
            })?,
    };
    let Some(node) = devices
        .iter()
        .find(|device| device.is(Family::VENDOR, family.product()))
    else {
        return Err(format!(
            "no {} is plugged in, so there is nothing to detect",
            family.name()
        ));
    };
    let transport = dj_hid::HidTransport::new();
    let mut source = transport.open(node).map_err(|error| {
        format!(
            "{}: {error} — while the program runs, its service holds the panel",
            node.path.display()
        )
    })?;
    let (sender, receiver) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        // The S4's buttons are read with its input map (the driver itself knows only the platters); the F1 has a
        // driver of its own.
        let map = dj_controller_s4mk3::inputs::InputMap::built_in();
        let mut previous = std::collections::HashMap::new();
        let mut driver = dj_controller_f1::F1::new();
        let mut buffer = [0_u8; 128];
        loop {
            match source.read_report(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(read) => {
                    let report = &buffer[..read];
                    let events = match family {
                        Family::S4Mk3 => match report.split_first() {
                            Some((&id, payload)) => map.decode(id, payload, &mut previous),
                            None => Vec::new(),
                        },
                        Family::F1 => driver.feed(report),
                        Family::Z1 | Family::Midi => Vec::new(),
                    };
                    for event in events {
                        if event.control.ends_with(".shift") || event.control == "shift" {
                            continue;
                        }
                        // Only a press names an organ — a release names nothing.
                        if event.value <= 0.5 {
                            continue;
                        }
                        if family == Family::S4Mk3 {
                            // The S4's organs already carry their deck (`deck_a.play_pause`): the window writes a
                            // profile line with the family in front and strips it when it shows the label.
                            let _ = sender.send(event.control);
                            return;
                        }
                        // The level is read from the driver, not tracked from events: the DJ holds Shift before the
                        // listener opens the panel, and that hold is never announced as a change (owner's report, 29.11).
                        let shift_down = driver.is_down("f1.shift").unwrap_or(false);
                        if let Some(spelling) = detected_spelling(&event.control, shift_down) {
                            let _ = sender.send(spelling);
                            return;
                        }
                    }
                }
            }
        }
    });
    println!("dj-controller: listening for a press for up to {seconds:.0} s — touch an organ");
    match receiver.recv_timeout(std::time::Duration::from_secs_f64(seconds.max(1.0))) {
        Ok(control) => {
            println!("detected={control}");
            Ok(())
        }
        Err(_) => {
            println!("no press within {seconds:.0} s");
            Ok(())
        }
    }
}

#[cfg(test)]
mod detect_tests {
    use super::detected_spelling;
    use dj_hid::DeviceInfo;

    #[test]
    fn detect_says_which_panel_it_wanted_and_admits_an_empty_desk() {
        // The family the window is on decides which panel is listened to: with only an S4 plugged, a listener looking
        // for an F1 finds nothing and the button looks broken (owner's report, 02.12).
        let empty: [DeviceInfo; 0] = [];
        let refused = super::organ_detect(&empty, 0.1, Some(super::Family::S4Mk3), None, None)
            .err()
            .unwrap_or_default();
        assert!(refused.contains("no s4mk3"), "{refused}");
        let refused = super::organ_detect(&empty, 0.1, Some(super::Family::F1), None, None)
            .err()
            .unwrap_or_default();
        assert!(refused.contains("no f1"), "{refused}");
        // No family named: the panel that is plugged is the one that answers, and with nothing plugged the message
        // says so instead of naming a family nobody asked about.
        let refused = super::organ_detect(&empty, 0.1, None, None, None)
            .err()
            .unwrap_or_default();
        assert!(refused.contains("nothing to detect"), "{refused}");
    }

    #[test]
    fn a_plain_press_keeps_its_own_name() {
        assert_eq!(
            detected_spelling("f1.grid3", false).as_deref(),
            Some("f1.grid3")
        );
    }

    #[test]
    fn a_press_under_shift_is_named_with_it() {
        assert_eq!(
            detected_spelling("f1.grid3", true).as_deref(),
            Some("f1.shift+grid3")
        );
    }

    #[test]
    fn the_shift_key_itself_is_no_organ() {
        assert_eq!(detected_spelling("f1.shift", true), None);
        assert_eq!(detected_spelling("", true), None);
    }
}

/// Lights everything the F1 can light, one control at a time, and asks the owner what answers.
///
/// The input side was proven on a read-only probe, and the output side has to be proven the same honest way: a
/// numbered control on the panel must answer to the numbered control in the notes (owner's decision: "проверка на
/// реальных данных ДО интеграции"). Four families go by: the pads (red, 2 s each), the eight command buttons
/// (browse, size, type, reverse, shift, capture, quant, sync), the four play keys under the pads, and the two
/// 7-segment indicators (the right one then the left one — the digits “88.”: all segments and the point). Between
/// every step the whole panel goes dark, so something that never lights is seen as dark, not as a colour the eye
/// skipped.
/// Fill every pad with one colour, or walk the pure channels one after another.
///
/// Two questions this answers by eye and by nothing else: does every pad light on every channel (a dead channel in one
/// pad shows as that pad missing one of the three fills), and does the panel's blue-red-green order match the notes
/// (red fill must look red — if it looks blue, the report's channels are not the ones the notes name).
fn pads_colour(
    devices: &[DeviceInfo],
    colour: Option<[u8; 3]>,
    walk: bool,
    seconds: f32,
) -> Result<(), String> {
    use dj_controller_f1::lights::{LIGHTS_LEN, Rgb, lights_packet, paint_pad};
    use dj_hid::write::{HidSink, ReportSink};

    let Some(node) = devices
        .iter()
        .find(|device| device.is(Family::VENDOR, Family::F1.product()))
    else {
        return Err("no F1 is plugged in, so there is nothing to light".to_string());
    };
    let mut sink = HidSink::open(node)
        .map_err(|error| format!("{}: the F1 cannot be written: {error}", node.path.display()))?;

    // The same scaling the service uses, so a probe and the real light agree about what "full red" means.
    let fill = |packet: &mut [u8; LIGHTS_LEN], colour: [u8; 3]| {
        let [red, green, blue] = colour;
        for pad in 1..=16 {
            paint_pad(
                packet,
                pad,
                Rgb::new(panel_level(red), panel_level(green), panel_level(blue)),
            );
        }
    };
    let hold = std::time::Duration::from_secs_f32(seconds.clamp(0.5, 600.0));
    let say = |name: &str, colour: [u8; 3]| {
        let [red, green, blue] = colour;
        println!(
            "dj-controller: pads — all 16 as {name}: #{red:02x}{green:02x}{blue:02x} \
             sent as blue {:02x}, red {:02x}, green {:02x}",
            panel_level(blue),
            panel_level(red),
            panel_level(green)
        );
    };

    if walk {
        let steps = [
            ("red", [0xff, 0x00, 0x00]),
            ("green", [0x00, 0xff, 0x00]),
            ("blue", [0x00, 0x00, 0xff]),
            ("white", [0xff, 0xff, 0xff]),
        ];
        for (name, colour) in steps {
            let mut packet = lights_packet();
            fill(&mut packet, colour);
            say(name, colour);
            sink.send(&packet)
                .map_err(|error| format!("the panel did not take the {name} fill: {error}"))?;
            std::thread::sleep(hold);
        }
        let dark = lights_packet();
        let _ = sink.send(&dark);
        println!("dj-controller: pads — dark again");
        return Ok(());
    }

    let Some(colour) = colour else {
        return Err("the pad probe wants a colour or --pads-walk".to_string());
    };
    let mut packet = lights_packet();
    fill(&mut packet, colour);
    say("one colour", colour);
    sink.send(&packet)
        .map_err(|error| format!("the panel did not take the fill: {error}"))?;
    std::thread::sleep(hold);
    let dark = lights_packet();
    let _ = sink.send(&dark);
    Ok(())
}

/// Parses `--pad-set`'s argument: the pad's number, a colon, the colour (`3:ff0000`).
/// The actions `--device` takes.
///
/// `set-enabled` belongs here: while it was missing, `--device set-enabled --name s4mk3 --enabled true` was
/// read as the name of a controller called "set-enabled", the run went on to the engine path, exited 0, and
/// the window believed the Use switch had been saved (owner's report, 01.12: the row read "off" after a
/// restart).
fn is_device_action(word: &str) -> bool {
    matches!(
        word,
        "add" | "rename" | "remove" | "set-profile" | "set-enabled" | "list"
    )
}

/// Whether the words after `--device <word>` are flags only a subcommand takes.
///
/// A word nobody recognises, followed by `--name`/`--enabled`/`--new-name`, is a typo and not a device's
/// name: saying so beats a silent no-op.
fn device_action_flags_follow(arguments: &[String], index: usize) -> bool {
    arguments[index + 2..]
        .iter()
        .any(|word| word == "--name" || word == "--enabled" || word == "--new-name")
}

fn parse_pad_set(text: &str) -> Result<(u8, [u8; 3]), String> {
    let (pad, colour) = text
        .split_once(':')
        .ok_or_else(|| format!("--pad-set wants <pad>:<rrggbb>, not {text:?}"))?;
    let pad: u8 = pad
        .trim()
        .parse()
        .map_err(|_| format!("--pad-set wants a pad number 1…16, not {pad:?}"))?;
    if !(1..=16).contains(&pad) {
        return Err(format!("--pad-set wants a pad 1…16, not {pad}"));
    }
    let colour = hex_rgb(colour)
        .ok_or_else(|| format!("--pad-set wants six hex digits after the colon, not {colour:?}"))?;
    Ok((pad, colour))
}

/// Letters and digits only, lower-case: `Akai LPD8` and `Akai_LPD8` compare the same.
fn normalized_midi_name(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect()
}

/// The built-in MIDI profile whose title/name best matches one of the device names.
///
/// The longest matching title or slug wins; if two different profiles tie at the longest
/// match, the answer is `None` (do not guess between two controllers).
fn match_midi_profile(names: &[&str]) -> Option<String> {
    let devices: Vec<String> = names
        .iter()
        .map(|name| normalized_midi_name(name))
        .filter(|name| !name.is_empty())
        .collect();
    if devices.is_empty() {
        return None;
    }
    let mut best_len = 0usize;
    let mut best_names: Vec<String> = Vec::new();
    for name in dj_profiles::Library::builtin_names("midi")
        .into_iter()
        .skip(1)
    {
        let Some(profile) = dj_profiles::Library::builtin_profile("midi", &name) else {
            continue;
        };
        let mut keys = vec![
            normalized_midi_name(&profile.title),
            normalized_midi_name(&profile.name),
        ];
        if let Some((_, rest)) = profile.title.trim().split_once(char::is_whitespace) {
            keys.push(normalized_midi_name(rest));
        }
        keys.sort();
        keys.dedup();
        for key in keys {
            if key.len() < 4 {
                continue;
            }
            if !devices.iter().any(|device| device.contains(&key)) {
                continue;
            }
            if key.len() > best_len {
                best_len = key.len();
                best_names.clear();
                best_names.push(name.clone());
            } else if key.len() == best_len && !best_names.contains(&name) {
                best_names.push(name.clone());
            }
        }
    }
    if best_names.len() == 1 {
        best_names.pop()
    } else {
        None
    }
}

/// The profile a MIDI device should run with: an explicitly named one wins; when the profile is
/// absent (or still the placeholder `default`), match the model in the device/port name against
/// the built-in layouts, and fall back to `default` when nothing matches.
fn resolved_midi_profile(device: &dj_config::Device, port_name: Option<&str>) -> String {
    if let Some(profile) = device.profile.as_deref()
        && !profile.is_empty()
        && profile != "default"
    {
        return profile.to_string();
    }
    let mut names = vec![device.name.as_str()];
    if let Some(physical) = device.physical.as_deref() {
        names.push(physical);
    }
    if let Some(port) = port_name {
        names.push(port);
    }
    match_midi_profile(&names).unwrap_or_else(|| "default".to_string())
}

/// One offer row for a MIDI input the settings have not claimed yet.
///
/// Eight fields, `name|model|family|phys|status|enabled|profile|out`: the empty name and the port name as both
/// model and physical address, and the paired output port last (blank when there is none). The window reads
/// `parts[2]` as the family, `parts[3]` as the port to register and `parts[7]` as the output; older seven-field rows
/// still mean "no output".
fn unclaimed_midi_row(port: &str, output: Option<&str>) -> String {
    format!("|{port}|midi|{port}|Present|off||{}", output.unwrap_or(""))
}

/// The lamp rules a profile carries: what each lamp does while the program is in one state or another.
fn lamp_rules(
    bindings: &std::collections::BTreeMap<String, String>,
) -> Vec<dj_controller_core::lighting::Rule> {
    use dj_controller_core::lighting::Setting;
    let mut rules = Vec::new();
    for (key, value) in bindings {
        if let Some(Ok(Setting::Lamp(rule))) = Setting::parse(key, value) {
            rules.push(rule);
        }
    }
    rules
}

/// Whether the program is in the state this rule answers.
fn rule_holds(
    event: dj_controller_core::lighting::Event,
    state: &DeckFactsShared,
    connected: bool,
) -> bool {
    use dj_controller_core::lighting::Event;
    let index = |deck: u8| usize::from(deck).min(3);
    match event {
        Event::Playing(deck) => state.playing[index(deck)],
        // A deck is paused when a track stands on it and it is not running.
        Event::Paused(deck) => {
            let deck = index(deck);
            !state.playing[deck]
                && (state.loaded[deck] || state.cue_text[deck].iter().any(Option::is_some))
        }
        Event::EndWarning(deck) => state.end_warning[index(deck)],
        // Monitoring is the app's own state: the channel is in the headphones, whether or not the panel is present.
        Event::Monitoring(deck) => state.monitoring[index(deck)],
        Event::Master(deck) => state.master[index(deck)],
        Event::Synced(deck) => state.synced[index(deck)],
        Event::Reversed(deck) => state.reversed[index(deck)],
        Event::Slipped(deck) => state.slipped[index(deck)],
        Event::LoopActive(deck) => state.active_loop[index(deck)],
        Event::Loaded(deck) => state.loaded[index(deck)],
        Event::FxEnabled(deck) => state.fx_enabled[index(deck)],
        Event::LoopMode(deck) => state.loop_mode[index(deck)],
        Event::Metronome(deck) => state.metronome[index(deck)],
        Event::Analyzing(deck) => state.analyzing[index(deck)],
        Event::Hotcue(deck, slot) => state.cues[index(deck)][usize::from(slot).min(7)],
        Event::Recording => state.recording,
        Event::BrowserOpen => state.browser_open,
        Event::Connected => connected,
    }
}

/// What a lamp shows now: the rule that holds and weighs most, or nothing.
///
/// One lamp answers one thing: «the track is nearly over» has to win over «the deck is playing», or the warning is
/// never seen (owner's design, 29.11).
fn lamp_for(
    rules: &[dj_controller_core::lighting::Rule],
    organ: &str,
    state: &DeckFactsShared,
    connected: bool,
) -> Option<(
    dj_controller_core::lighting::Colour,
    dj_controller_core::lighting::Blink,
)> {
    rules
        .iter()
        .filter(|rule| rule.organ == organ && rule_holds(rule.event, state, connected))
        .max_by_key(|rule| rule.event.weight())
        .map(|rule| (rule.colour, rule.mode))
}

/// The profile's lamp rules, painted over the palette of the state.
///
/// One lamp answers one thing, so the rules are applied lightest first and the heaviest event lands on top — the same
/// order `lamp_for` gives the F1's pads. A rule for a control with no lamp behind it lights nothing: `paint_rule` says
/// so, and the editor no longer offers such a control.
fn paint_lamp_rules(
    report: &mut dj_controller_s4mk3::lights::LightsReport,
    rules: &[dj_controller_core::lighting::Rule],
    state: &DeckFactsShared,
    connected: bool,
    blink_on: bool,
) {
    let mut ordered = rules.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|rule| rule.event.weight());
    let mut reported: Vec<&str> = Vec::new();
    for rule in ordered {
        if !rule_holds(rule.event, state, connected) {
            continue;
        }
        let painted = dj_controller_s4mk3::lights::paint_rule(
            report,
            &rule.organ,
            rule.colour.into(),
            rule.mode,
            blink_on,
        );
        // A rule naming a lamp the panel does not have lights nothing, and a silent nothing is exactly how a renamed
        // organ took the owner's light away: the profile still held the line, the panel just stayed dark (02.12). Said
        // once per organ, because this runs on every state change.
        if !painted && !reported.contains(&rule.organ.as_str()) {
            reported.push(&rule.organ);
            println!(
                "dj-controller: the profile lights {:?}, and no lamp on this panel answers that name",
                rule.organ
            );
        }
    }
}

/// A component from the file's 0…255 into the 0…0x7f this panel answers.
///
/// Above 0x7f the panel does not dim a key, it puts the key out — the owner's own probe: words about 0…255 belong to
/// some other firmware. Colours are scaled, never clamped, so a white cue stays as bright as the panel goes.
fn panel_level(value: u8) -> u8 {
    (u16::from(value) * 0x7f / 0xff) as u8
}

/// The named pads, each in its own colour; nothing else is lit.
fn pads_set(devices: &[DeviceInfo], colours: &[(u8, [u8; 3])], seconds: f32) -> Result<(), String> {
    use dj_controller_f1::lights::{Rgb, lights_packet, paint_pad};
    use dj_hid::write::{HidSink, ReportSink};

    let Some(node) = devices
        .iter()
        .find(|device| device.is(Family::VENDOR, Family::F1.product()))
    else {
        return Err("no F1 is plugged in, so there is nothing to light".to_string());
    };
    let mut sink = HidSink::open(node)
        .map_err(|error| format!("{}: the F1 cannot be written: {error}", node.path.display()))?;

    let mut packet = lights_packet();
    for (pad, colour) in colours {
        let [red, green, blue] = *colour;
        paint_pad(
            &mut packet,
            usize::from(*pad),
            Rgb::new(panel_level(red), panel_level(green), panel_level(blue)),
        );
        println!(
            "dj-controller: pad {pad} as #{red:02x}{green:02x}{blue:02x} \
             sent as blue {:02x}, red {:02x}, green {:02x}",
            panel_level(blue),
            panel_level(red),
            panel_level(green)
        );
    }
    sink.send(&packet)
        .map_err(|error| format!("the panel did not take the pads: {error}"))?;
    std::thread::sleep(std::time::Duration::from_secs_f32(
        seconds.clamp(0.5, 600.0),
    ));
    let dark = lights_packet();
    let _ = sink.send(&dark);
    println!("dj-controller: pads — dark again");
    Ok(())
}

/// One step of the ramp: pad 1 is dark, pad 16 is `full`, fifteen steps between them.
fn ramp_step(pad: usize, full: u8) -> u8 {
    let share = (pad.saturating_sub(1)) as u32 * 0x7f / 15;
    (u32::from(full) * share / 0x7f) as u8
}

/// Sixteen brightness steps of one colour, one per pad.
///
/// The panel's own gradation, seen on the keys: where a channel saturates, whether red, green and blue reach their
/// ceiling at the same step, and whether equal components of all three really read as white or drift towards yellow
/// (owner's observation, 29.11: a pad sent `7f,7f,7f` looked nearer yellow than white).
fn pads_ramp(
    devices: &[DeviceInfo],
    colour: Option<[u8; 3]>,
    walk: bool,
    seconds: f32,
) -> Result<(), String> {
    use dj_controller_f1::lights::{LIGHTS_LEN, Rgb, lights_packet, paint_pad};
    use dj_hid::write::{HidSink, ReportSink};

    let Some(node) = devices
        .iter()
        .find(|device| device.is(Family::VENDOR, Family::F1.product()))
    else {
        return Err("no F1 is plugged in, so there is nothing to light".to_string());
    };
    let mut sink = HidSink::open(node)
        .map_err(|error| format!("{}: the F1 cannot be written: {error}", node.path.display()))?;

    let hold = std::time::Duration::from_secs_f32(seconds.clamp(0.5, 600.0));
    let step = ramp_step;
    // Pad 16 is the colour asked for, at the brightest the panel answers: the ramp shows the panel's whole gradation,
    // not a stretch of it that is dark anyway (owner's probe, 29.11: above 0x7f half the pads simply go out).
    let ramp = |packet: &mut [u8; LIGHTS_LEN], colour: [u8; 3], level: &mut Vec<String>| {
        let [red, green, blue] = colour;
        for pad in 1..=16 {
            let [r, g, b] = [step(pad, red), step(pad, green), step(pad, blue)];
            let [r, g, b] = [panel_level(r), panel_level(g), panel_level(b)];
            paint_pad(packet, pad, Rgb::new(r, g, b));
            level.push(format!("{pad}:{r:02x}{g:02x}{b:02x}"));
        }
    };

    let steps: Vec<(&str, [u8; 3])> = if walk {
        vec![
            ("red", [0xff, 0x00, 0x00]),
            ("green", [0x00, 0xff, 0x00]),
            ("blue", [0x00, 0x00, 0xff]),
            ("white", [0xff, 0xff, 0xff]),
        ]
    } else {
        let Some(colour) = colour else {
            return Err("the ramp wants a colour or --pads-ramp-walk".to_string());
        };
        vec![("one colour", colour)]
    };

    for (name, colour) in steps {
        let mut packet = lights_packet();
        let mut level = Vec::new();
        ramp(&mut packet, colour, &mut level);
        println!(
            "dj-controller: pads — {name} ramp, pad 1 dark to pad 16 at #{}: {}",
            colour
                .iter()
                .map(|part| format!("{part:02x}"))
                .collect::<String>(),
            level.join(" ")
        );
        sink.send(&packet)
            .map_err(|error| format!("the panel did not take the {name} ramp: {error}"))?;
        std::thread::sleep(hold);
    }
    let dark = lights_packet();
    let _ = sink.send(&dark);
    println!("dj-controller: pads — dark again");
    Ok(())
}

fn pads_probe(devices: &[DeviceInfo]) -> Result<(), String> {
    use dj_hid::write::{HidSink, ReportSink};
    let Some(node) = devices
        .iter()
        .find(|device| device.is(Family::VENDOR, Family::F1.product()))
    else {
        return Err("no F1 is plugged in, so there is nothing to light".to_string());
    };
    let mut sink = HidSink::open(node)
        .map_err(|error| format!("{}: the F1 cannot be written: {error}", node.path.display()))?;
    let pause = std::time::Duration::from_secs(2);
    let breather = std::time::Duration::from_millis(400);
    // The whole panel is dark first: the device keeps its own snapshot, and a probe that starts from somebody
    // else's light would be a probe that cannot tell who is answering.
    let dark = dj_controller_f1::lights::lights_packet();
    sink.send(&dark)
        .map_err(|error| format!("the panel did not take the dark packet: {error}"))?;
    std::thread::sleep(breather);

    // The pads, numbered as the input report names them (grid_1 … grid_16).
    for pad in 1..=16 {
        let mut packet = dj_controller_f1::lights::lights_packet();
        dj_controller_f1::lights::paint_pad(
            &mut packet,
            pad,
            dj_controller_f1::lights::Rgb::new(0x7f, 0x00, 0x00),
        );
        println!("dj-controller: pads — #{pad} lit red");
        sink.send(&packet)
            .map_err(|error| format!("the panel did not take the pad packet: {error}"))?;
        std::thread::sleep(pause);
        sink.send(&dark)
            .map_err(|error| format!("the panel did not take the dark packet: {error}"))?;
        std::thread::sleep(breather);
    }

    // The eight command buttons, in the right-to-left run of the top row (browse, size, type, reverse, shift,
    // capture, quant, sync as the notes list them).
    let button_names = [
        "browse", "size", "type", "reverse", "shift", "capture", "quant", "sync",
    ];
    for (index, name) in button_names.iter().enumerate() {
        let mut packet = dj_controller_f1::lights::lights_packet();
        dj_controller_f1::lights::paint_button(&mut packet, index, 0x7f);
        println!("dj-controller: command buttons — {name} lit");
        sink.send(&packet)
            .map_err(|error| format!("the panel did not take the button packet: {error}"))?;
        std::thread::sleep(pause);
        sink.send(&dark)
            .map_err(|error| format!("the panel did not take the dark packet: {error}"))?;
        std::thread::sleep(breather);
    }

    // The four play keys under the pads. A key answers to two bytes (the sweep showed pairs 73/74, 75/76, 77/78,
    // 79/80 for keys 1..4), so a key is shown with its full pair.
    for key in 0..4 {
        let mut packet = dj_controller_f1::lights::lights_packet();
        dj_controller_f1::lights::paint_play(&mut packet, key, 0x7f);
        println!(
            "dj-controller: play keys — key #{} lit (full pair)",
            key + 1
        );
        sink.send(&packet)
            .map_err(|error| format!("the panel did not take the play packet: {error}"))?;
        std::thread::sleep(pause);
        sink.send(&dark)
            .map_err(|error| format!("the panel did not take the dark packet: {error}"))?;
        std::thread::sleep(breather);
    }

    // The 7-segment indicator(s) near the encoder: the panel answers "8."-shaped digits. A sweep of only the
    // offset-1 digit, only the offset-9 digit, and both at once tells whether there is one physical digit (both
    // offsets write to it) or two digits of one display (each offset is one digit). The point and all seven
    // segments are lit, so a digit answers as "8.".
    for (which, label) in [
        (
            dj_controller_f1::lights::Segment::Right,
            "the offset-1 digit",
        ),
        (
            dj_controller_f1::lights::Segment::Left,
            "the offset-9 digit",
        ),
    ] {
        let mut packet = dj_controller_f1::lights::lights_packet();
        dj_controller_f1::lights::paint_segment(&mut packet, which, true, [true; 7]);
        println!("dj-controller: segments — {label} lit as 8. — what do you see now?");
        sink.send(&packet)
            .map_err(|error| format!("the panel did not take the segment packet: {error}"))?;
        std::thread::sleep(pause);
        sink.send(&dark)
            .map_err(|error| format!("the panel did not take the dark packet: {error}"))?;
        std::thread::sleep(breather);
    }
    {
        let mut packet = dj_controller_f1::lights::lights_packet();
        dj_controller_f1::lights::paint_segment(
            &mut packet,
            dj_controller_f1::lights::Segment::Right,
            true,
            [true; 7],
        );
        dj_controller_f1::lights::paint_segment(
            &mut packet,
            dj_controller_f1::lights::Segment::Left,
            true,
            [true; 7],
        );
        println!("dj-controller: segments — both offsets lit as 88. — and now?");
        sink.send(&packet)
            .map_err(|error| format!("the panel did not take the segment packet: {error}"))?;
        std::thread::sleep(pause);
        sink.send(&dark)
            .map_err(|error| format!("the panel did not take the dark packet: {error}"))?;
        std::thread::sleep(breather);
    }

    println!(
        "dj-controller: done. Please answer by the numbers: 1) did the pads march 1..16 left-to-right, top-to-bottom \
         without gaps; 2) which command buttons lit, in which order (browse, size, type, reverse, shift, capture, \
         quant, sync); 3) the four play keys (#1..#4) — answer where each lit up on the panel (leftmost .. rightmost) \
         and whether all four are visible; 4) for each of the three segment steps (offset-1 digit, offset-9 digit, \
         both) — how many digits lit and on which side of the encoder; 5) anything that stayed dark or lit a \
         different control."
    );
    Ok(())
}

fn status(
    devices: &[DeviceInfo],
    family: Family,
    device: Option<&dj_config::Device>,
) -> Result<(), String> {
    if family == Family::Midi {
        let ports = dj_midi::input_ports()?;
        println!(
            "dj-controller: controller support is on; {} MIDI input port(s)",
            ports.len()
        );
        for port in &ports {
            println!("  {port}");
        }
        if ports.is_empty() {
            println!("  no MIDI input port is available; the driver stays idle");
        }
        return Ok(());
    }
    let ours: Vec<&DeviceInfo> = match device {
        Some(instance) => match pick_instance_nodes(devices, instance) {
            Ok(picked) => picked,
            Err(reason) => {
                println!("dj-controller: {reason}");
                Vec::new()
            }
        },
        None => devices
            .iter()
            .filter(|device| device.is(Family::VENDOR, family.product()))
            .collect(),
    };
    println!(
        "dj-controller: controller support is on; {} HID nodes, {} of them {}",
        devices.len(),
        ours.len(),
        family.name()
    );
    for device in &ours {
        match device.physical.as_deref() {
            Some(physical) => println!(
                "  {} ({}) phys={physical}",
                device.path.display(),
                device.name
            ),
            None => println!("  {} ({})", device.path.display(), device.name),
        }
    }
    if ours.is_empty() {
        println!(
            "  nothing that looks like a {} is plugged in; the driver stays idle",
            family.name()
        );
    }
    Ok(())
}

/// Scans for the settings' window: every configured controller with its status, and every node without one.
///
/// One row per configured device: `name|model|family|phys|status|enabled|profile|out`; then one row per
/// node that no configured device claims: `|model|family|phys|Present|off||`. The model is the name the system
/// reports ("Traktor Kontrol F1"), so the list says what the hardware is beside what the DJ called the row.
/// The window never peeks at HID itself — this command is its eyes (owner's instruction, 28.11).
/// The controls of a family, one per line as `organ<TAB>kind`, where `kind` is `push` for a key and `slide` for
/// anything with a range (a fader, a knob, a jog).
///
/// The names come from the driver's own tables — the input map of the S4 and the report layout of the F1 — so the
/// window's editor and the service can never disagree about what a device has. A family without a map says so once
/// and prints nothing: an editor that invents controls writes profiles nobody can honour.
fn organs(family: Family) {
    match family {
        Family::S4Mk3 => {
            // The map's own order is the panel's order: decks, then the mixer, then the browser's keys. A control that
            // has a light is also offered as `lamp`: a profile may bind it to an action and give its lamp a rule.
            for field in dj_controller_s4mk3::inputs::InputMap::built_in().fields() {
                let kind = if field.relative || field.width > 1 {
                    "slide"
                } else {
                    "push"
                };
                println!("dj-controller: {}\t{kind}", field.control);
            }
            for organ in dj_controller_s4mk3::lights::lamp_organs() {
                println!("dj-controller: {organ}\tlamp");
            }
        }
        Family::F1 => {
            // The panel's own order, not the report's: the pads in their rows, then the play keys, then the command
            // keys — a list in bit order put grid8 before grid1 and read as a bug in the editor.
            for pad in 1..=16 {
                println!("dj-controller: grid{pad}\tpush");
            }
            for key in 1..=4 {
                println!("dj-controller: play{key}\tpush");
            }
            for key in [
                "select_push",
                "browse",
                "size",
                "type",
                "reverse",
                "shift",
                "capture",
                "quant",
                "sync",
            ] {
                println!("dj-controller: {key}\tpush");
            }
            for fader in 1..=4 {
                println!("dj-controller: fader{fader}\tslide");
            }
            for knob in 1..=4 {
                println!("dj-controller: knob{knob}\tslide");
            }
            // The encoder turns like a knob and presses like a key: the press is `select_push` above, the turn here.
            println!("dj-controller: encoder\tslide");
            // Every key of the panel has a lamp — the pads carry RGB, the rest are lit or dark — so the F1's lamp list is
            // its key list (owner's table, 29.11).
            for pad in 1..=16 {
                println!("dj-controller: grid{pad}\tlamp");
            }
            for key in 1..=4 {
                println!("dj-controller: play{key}\tlamp");
            }
            for key in [
                "select_push",
                "browse",
                "size",
                "type",
                "reverse",
                "shift",
                "capture",
                "quant",
                "sync",
            ] {
                println!("dj-controller: {key}\tlamp");
            }
        }
        Family::Z1 => println!("dj-controller: z1 has no input map in this build yet"),
        Family::Midi => println!(
            "dj-controller: MIDI organs are learned from the device (--organ-detect --family midi)"
        ),
    }
}

fn devices_scan(nodes: &[DeviceInfo], configured: &[dj_config::Device]) {
    let mut busy: Vec<&DeviceInfo> = Vec::new();
    for device in configured {
        if device.family.name() == "midi" {
            continue;
        }
        let node = match device.physical.as_deref() {
            Some(wanted) => nodes
                .iter()
                .find(|node| node.physical.as_deref() == Some(wanted)),
            None => nodes.iter().find(|node| {
                node.is(
                    Family::VENDOR,
                    Family::by_name(device.family.name())
                        .map(|f| f.product())
                        .unwrap_or(0),
                ) && !busy.iter().any(|taken| std::ptr::eq(*taken, *node))
            }),
        };
        if let Some(node) = node {
            busy.push(node);
        }
        let physical = device.physical.as_deref().unwrap_or(
            node.map(|node| node.physical.as_deref().unwrap_or("-"))
                .unwrap_or("-"),
        );
        let status = if node.is_some() {
            if device.enabled { "In use" } else { "Present" }
        } else {
            "Absent"
        };
        let enabled = if device.enabled { "on" } else { "off" };
        let profile = device.profile.as_deref().unwrap_or("default");
        let model = node.map(|node| node.name.as_str()).unwrap_or("");
        println!(
            "dj-controller: {}|{model}|{}|{physical}|{status}|{enabled}|{profile}|",
            device.name,
            device.family.name()
        );
    }
    // MIDI inputs: a configured midi instance names its port, and every unclaimed port is offered as a fresh row.
    let midi_ports = dj_midi::input_ports().unwrap_or_default();
    let midi_outputs = dj_midi::output_ports().unwrap_or_default();
    let mut busy_midi: Vec<&String> = Vec::new();
    for device in configured {
        if device.family.name() != "midi" {
            continue;
        }
        let port = match device.physical.as_deref() {
            Some(wanted) => midi_ports.iter().find(|port| port.as_str() == wanted),
            None => midi_ports.iter().find(|port| !busy_midi.contains(port)),
        };
        if let Some(port) = port {
            busy_midi.push(port);
        }
        let physical = device
            .physical
            .as_deref()
            .or_else(|| port.map(String::as_str))
            .unwrap_or("-");
        let status = if port.is_some() {
            if device.enabled { "In use" } else { "Present" }
        } else {
            "Absent"
        };
        let enabled = if device.enabled { "on" } else { "off" };
        let profile = resolved_midi_profile(device, port.map(String::as_str));
        let profile = profile.as_str();
        let model = port.map(String::as_str).unwrap_or("");
        let output = dj_midi::paired_output(physical, &midi_outputs).unwrap_or_default();
        println!(
            "dj-controller: {}|{model}|midi|{physical}|{status}|{enabled}|{profile}|{output}",
            device.name
        );
    }
    for port in &midi_ports {
        if busy_midi.contains(&port) {
            continue;
        }
        let output = dj_midi::paired_output(port, &midi_outputs);
        println!(
            "dj-controller: {}",
            unclaimed_midi_row(port, output.as_deref())
        );
    }
    // Nodes nobody claimed: they appear so the DJ can switch them on under a fresh name.
    for node in nodes {
        let Some(family) = Family::ALL
            .iter()
            .copied()
            .find(|family| node.is(Family::VENDOR, family.product()))
        else {
            continue;
        };
        if busy.iter().any(|taken| std::ptr::eq(*taken, node)) {
            continue;
        }
        let physical = node.physical.as_deref().unwrap_or("-");
        println!(
            "dj-controller: ||{}|{physical}|Present|off||",
            family.name()
        );
    }
}

fn list(devices: &[DeviceInfo]) {
    for device in devices {
        let mark = if Family::ALL
            .iter()
            .any(|family| device.is(Family::VENDOR, family.product()))
        {
            "*"
        } else {
            " "
        };
        println!(
            "{mark} {} {:04x}:{:04x} {}",
            device.path.display(),
            device.vendor,
            device.product,
            device.name
        );
    }
}

fn capture(
    transport: &HidTransport,
    devices: &[DeviceInfo],
    path: &str,
    reports: usize,
    family: Family,
    device: Option<&dj_config::Device>,
) -> Result<(), String> {
    let picked = match device {
        Some(instance) => pick_instance_nodes(devices, instance)?,
        None => devices
            .iter()
            .filter(|device| device.is(Family::VENDOR, family.product()))
            .collect(),
    };
    let Some(device) = picked.first().copied() else {
        return Err(format!(
            "no {} is plugged in, so there is nothing to capture",
            family.name()
        ));
    };
    let mut source = transport.open(device).map_err(|error| {
        format!(
            "{} cannot be opened for reading: {error}",
            device.path.display()
        )
    })?;
    let file = File::create(path).map_err(|error| format!("{path} cannot be written: {error}"))?;
    let mut out = BufWriter::new(file);
    // The events column annotates the raw bytes: the S4 MK3's driver knows the wheel report, and a family whose
    // driver has not landed yet writes bytes alone — an honest capture is better than a guessed one.
    let mut driver: Box<dyn Driver> = match family {
        Family::S4Mk3 => Box::new(S4Mk3::new()),
        Family::F1 => Box::new(dj_controller_f1::F1::new()),
        Family::Z1 | Family::Midi => Box::new(dj_controller_core::NullDriver),
    };
    let mut buffer = [0_u8; 128];
    let mut taken = 0_usize;
    // Every line carries the moment it was read: the wheel's rate is best judged against real time, and a capture without
    // a clock cannot say how far apart two reports were or how fast the hand really turned.
    let started = std::time::Instant::now();
    writeln!(
        out,
        "# reports from {} ({}), read only",
        device.path.display(),
        device.name
    )
    .map_err(|error| format!("{path} cannot be written: {error}"))?;
    while taken < reports {
        let read = match source.read_report(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(format!("reading {} failed: {error}", device.path.display())),
        };
        let report = &buffer[..read];
        let events = driver.feed(report);
        let bytes: Vec<String> = report.iter().map(|byte| format!("{byte:02x}")).collect();
        write!(
            out,
            "{:>8} {}",
            started.elapsed().as_millis(),
            bytes.join(" ")
        )
        .map_err(|error| format!("{path} cannot be written: {error}"))?;
        if !events.is_empty() {
            let described: Vec<String> = events
                .iter()
                .map(|event| format!("{}={:.3}", event.control, event.value))
                .collect();
            write!(out, "   {}", described.join(" "))
                .map_err(|error| format!("{path} cannot be written: {error}"))?;
        }
        writeln!(out).map_err(|error| format!("{path} cannot be written: {error}"))?;
        taken += 1;
    }
    out.flush()
        .map_err(|error| format!("{path} cannot be written: {error}"))?;
    println!("dj-controller: {taken} reports written to {path}; nothing was sent to the device");
    Ok(())
}

/// Turns a file of control events into engine commands.
///
/// The file is what a capture records, annotated: `deck_a.play=1` on a line, `#` for a comment. Going through the same
/// binding table the driver feeds is the point — a test of this path proves the path, and the only thing a device adds
/// later is the bytes that produce the same events.
fn replay(path: &str, endpoint: Option<&str>) -> Result<(), String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{path} cannot be read: {error}"))?;
    let mapping = Mapping::new();
    let mut commands = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((control, value)) = line.split_once('=') else {
            return Err(format!(
                "{}:{}: wanted control=value, got {line}",
                number + 1,
                path
            ));
        };
        let value: f32 = value
            .trim()
            .parse()
            .map_err(|_| format!("{}:{}: {value} is not a number", number + 1, path))?;
        let event = ControlEvent::level(control.trim(), value);
        match mapping.resolve(&event, false) {
            Some((deck, command)) => {
                commands.push((control.trim().to_string(), Some(deck), command));
            }
            None => println!(
                "dj-controller: {} asks for nothing the engine knows ({control})",
                line
            ),
        }
    }
    let Some(endpoint) = endpoint else {
        for (control, _, command) in &commands {
            println!("dj-controller: {control} would send {command:?} (no --engine, nothing sent)");
        }
        return Ok(());
    };
    send_commands(endpoint, &commands)
}

/// One connection to the engine, kept open for as long as the service lives.
///
/// Opening a socket and shaking hands for every knob step was the bug behind "a fast fader stops before the top": each
/// command travelled on its own connection, the engine saw them in whatever order they arrived, and an older value could
/// land after a newer one. A knob is absolute, so the last value has to be the one that stays.
struct EngineLink {
    // The bridge's own stream type, not a Unix one: on Windows it is a named pipe, and naming the Unix type here kept the
    // service from building there at all (owner's report from the Windows release build, 25.11).
    stream: dj_bridge::transport::Stream,
    next_id: u64,
}

impl EngineLink {
    fn connect(endpoint: &str) -> Result<Self, String> {
        let mut stream = dj_bridge::transport::connect(std::path::Path::new(endpoint))
            .map_err(|error| format!("{endpoint} cannot be reached: {error}"))?;
        dj_bridge::write_frame(
            &mut stream,
            &ClientMessage::Hello {
                protocol: dj_domain::COMMAND_PROTOCOL.to_string(),
            },
        )
        .map_err(|error| format!("the engine refused the handshake: {error}"))?;
        Ok(Self { stream, next_id: 1 })
    }

    /// Sends one command and waits for its answer, so a failure is seen by the caller and not by silence.
    fn send(&mut self, command: &dj_domain::DjCommand) -> Result<(), String> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let scheduled = dj_domain::ScheduledCommand {
            id,
            // No clock of our own: the engine applies it at the next block, which is where a hand's command lands too.
            effective_sample: 0,
            command: command.clone(),
        };
        dj_bridge::write_frame(&mut self.stream, &ClientMessage::Command(scheduled))
            .map_err(|error| format!("the command could not be sent: {error}"))?;
        loop {
            let message: ServerMessage = dj_bridge::read_frame(&mut self.stream)
                .map_err(|error| format!("the engine stopped answering: {error}"))?;
            if let ServerMessage::Ack(ack) = message
                && ack.command_id == id
            {
                // A refusal is not a send. The engine says why — a deck that is playing refuses a load, because cutting
                // the track the room is dancing to is the one mistake a DJ never forgives — and swallowing that here
                // would leave the DJ pressing a button that does nothing at all.
                if let dj_domain::AckStatus::Rejected(reason) = ack.status {
                    return Err(format!("the engine refused it: {reason:?}"));
                }
                return Ok(());
            }
        }
    }
}

/// Sends the commands to the engine and waits for their answers.
fn send_commands(
    endpoint: &str,
    commands: &[(String, Option<dj_domain::DeckId>, dj_domain::DjCommand)],
) -> Result<(), String> {
    let mut stream = dj_bridge::transport::connect(std::path::Path::new(endpoint))
        .map_err(|error| format!("{endpoint} cannot be reached: {error}"))?;
    dj_bridge::write_frame(
        &mut stream,
        &ClientMessage::Hello {
            protocol: dj_domain::COMMAND_PROTOCOL.to_string(),
        },
    )
    .map_err(|error| format!("the engine refused the handshake: {error}"))?;
    let mut ids = Vec::new();
    for (index, (_, _, command)) in commands.iter().enumerate() {
        let id = u64::try_from(index + 1).unwrap_or(1);
        ids.push(id);
        let scheduled = dj_domain::ScheduledCommand {
            id,
            // No clock of our own: the engine applies it at the next block, which is where a hand's command lands too.
            effective_sample: 0,
            command: command.clone(),
        };
        dj_bridge::write_frame(&mut stream, &ClientMessage::Command(scheduled))
            .map_err(|error| format!("the command could not be sent: {error}"))?;
    }
    let mut answered = Vec::new();
    while answered.len() < ids.len() {
        let message: ServerMessage = dj_bridge::read_frame(&mut stream).map_err(|error| {
            format!(
                "the engine stopped answering after {} answers: {error}",
                answered.len()
            )
        })?;
        if let ServerMessage::Ack(ack) = message {
            if !ids.contains(&ack.command_id) {
                continue;
            }
            let (control, _, _) = commands
                .iter()
                .zip(ids.iter())
                .find(|(_, id)| **id == ack.command_id)
                .map(|(entry, _)| entry.clone())
                .ok_or("an answer with no question")?;
            println!("dj-controller: {control} → {:?}", ack.status);
            answered.push(ack.command_id);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_device_switch_edits_the_file_it_is_given() {
        // The window passes its own settings file: writing the default one meant a session started with
        // `--settings` kept a switch that read "off" after the restart (owner's report, 01.12).
        let folder = std::env::temp_dir().join(format!("dj-ctl-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap_or_else(|error| panic!("{error}"));
        let file = folder.join("config.toml");
        let seed = "[controller]\nenabled = true\n\n[[controller.devices]]\nname = \"s4mk3\"\n"
            .to_string()
            + "family = \"s4_mk3\"\nphysical = \"\"\nprofile = \"default\"\nenabled = false\n";
        std::fs::write(&file, seed).unwrap_or_else(|error| panic!("{error}"));
        run_device(DeviceEdit {
            action: "set-enabled",
            name: Some("s4mk3"),
            new_name: None,
            family: None,
            physical: None,
            with_profile: None,
            enabled: Some(true),
            path: file.clone(),
        })
        .unwrap_or_else(|error| panic!("{error}"));
        let text = std::fs::read_to_string(&file).unwrap_or_else(|error| panic!("{error}"));
        assert!(
            text.contains("enabled = true"),
            "the switch was not written: {text}"
        );
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn the_device_switch_has_an_action_of_its_own() {
        assert!(is_device_action("set-enabled"));
        for action in ["add", "rename", "remove", "set-profile", "list"] {
            assert!(is_device_action(action), "{action} is not an action");
        }
        assert!(!is_device_action("s4mk3"));
    }

    #[test]
    fn a_device_word_with_action_flags_is_a_typo_not_a_name() {
        let typo = ["--device", "set-enabeld", "--name", "s4mk3"]
            .iter()
            .map(|word| (*word).to_string())
            .collect::<Vec<_>>();
        assert!(device_action_flags_follow(&typo, 0));
        let name = ["--device", "s4mk3"]
            .iter()
            .map(|word| (*word).to_string())
            .collect::<Vec<_>>();
        assert!(!device_action_flags_follow(&name, 0));
    }
    fn cue_at(frame: u64) -> Option<dj_domain::SourceFrame> {
        Some(dj_domain::SourceFrame(frame))
    }

    fn pad(
        colour: dj_controller_s4mk3::Colour,
        occupied: bool,
    ) -> dj_controller_s4mk3::lights::Pad {
        dj_controller_s4mk3::lights::Pad { colour, occupied }
    }

    #[test]
    fn an_empty_deck_leaves_its_pads_dark() {
        // The pads are about the record, not about the instrument: nothing loaded, nothing to say.
        let palette = dj_controller_s4mk3::lights::Palette::default();
        assert_eq!(
            super::pad_colours(false, &[], &[], &[], &palette),
            [None; 8]
        );
    }

    /// The strip is read once per track, not once per drawing: ten reads of the same file a second put the screens
    /// thread behind the engine's snapshots on Windows, and the picture froze (owner's report, 28.11).
    #[test]
    fn the_waveform_of_a_track_is_read_once_and_kept() {
        let folder = std::env::temp_dir().join(format!("dj-wave-cache-{}", std::process::id()));
        if std::fs::create_dir_all(&folder).is_err() {
            panic!("a temporary folder cannot be made");
        }
        let path = folder.join("track.wave");
        let buckets = 64_u32;
        let mut file = Vec::new();
        file.extend_from_slice(b"DJWAVE11");
        file.extend_from_slice(&1234_u64.to_le_bytes());
        file.extend_from_slice(&[0_u8; 16]);
        file.extend_from_slice(&48_000_u64.to_le_bytes());
        file.extend_from_slice(&512_u64.to_le_bytes());
        file.extend_from_slice(&u64::from(buckets).to_le_bytes());
        for column in 0..buckets {
            let level = if column % 2 == 0 { 20_000_i16 } else { -20_000 };
            file.extend_from_slice(&level.to_le_bytes());
            file.extend_from_slice(&level.to_le_bytes());
            file.extend_from_slice(&[0_u8; 3]);
        }
        if std::fs::write(&path, &file).is_err() {
            panic!("the envelope file cannot be written");
        }

        let wave = dj_domain::Waveform {
            path: path.display().to_string(),
            frames_per_bucket: 512,
            buckets,
            sample_rate: 48_000,
        };
        let mut cache = super::WaveCache::default();
        let first = cache.bars(Some(&wave));
        assert!(!first.is_empty(), "an envelope of peaks becomes bars");
        assert_eq!(cache.entries.len(), 1, "one track, one entry");

        let again = cache.bars(Some(&wave));
        assert_eq!(again, first, "the same track gives the same strip");
        assert_eq!(cache.entries.len(), 1, "and is not read again");

        // A file rewritten with another column count is another envelope, not the cached one.
        let rewritten = dj_domain::Waveform {
            buckets: buckets + 1,
            ..wave.clone()
        };
        let _ = cache.bars(Some(&rewritten));
        assert_eq!(
            cache.entries.len(),
            2,
            "a different envelope is a new entry"
        );
        assert!(
            cache.bars(None).is_empty(),
            "a track without one has no strip"
        );
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn the_empty_slot_colour_comes_from_the_settings() {
        // A settings file says what an empty slot wears; the palette the panel is lit from must carry it.
        let lights = dj_config::ControllerLights {
            hotcue_empty: dj_config::LightColour::Lime,
            ..Default::default()
        };
        let palette = super::palette_from(&lights, &dj_config::ControllerFx::default());
        assert_eq!(palette.hotcue_empty, dj_controller_s4mk3::Colour::Lime);
    }

    #[test]
    fn an_empty_slot_and_a_stored_cue_are_two_settings() {
        // "Hotcue" says what a stored cue looks like; the places between them have their own colour, and `off`
        // means those places are dark (owner's request, 01.12).
        let palette = dj_controller_s4mk3::lights::Palette {
            hotcue: dj_controller_s4mk3::Colour::Green,
            hotcue_empty: dj_controller_s4mk3::Colour::Off,
            ..Default::default()
        };
        let cues = vec![None, None];
        let pads = super::pad_colours(true, &cues, &[], &[], &palette);
        assert_eq!(pads[0], Some(pad(dj_controller_s4mk3::Colour::Off, false)));

        // A stored cue keeps the colour the DJ painted it with, whatever the empty slots say.
        let cues = vec![cue_at(4800), None];
        let pads = super::pad_colours(true, &cues, &[], &[], &palette);
        assert_eq!(
            pads[0],
            Some(pad(dj_controller_s4mk3::lights::cue_slot_colour(0), true))
        );
        assert_eq!(pads[1], Some(pad(dj_controller_s4mk3::Colour::Off, false)));
    }

    #[test]
    fn a_loaded_deck_lights_every_pad_and_the_stored_ones_brightly() {
        // A pad that cannot be found in the dark is a pad nobody presses, and a pad that shines like a stored cue
        // promises one it does not have (owner's rule, 24.11).
        let palette = dj_controller_s4mk3::lights::Palette::default();
        let cues = vec![cue_at(4800), None];
        let pads = super::pad_colours(true, &cues, &[], &[], &palette);
        assert_eq!(
            pads[0],
            Some(pad(dj_controller_s4mk3::lights::cue_slot_colour(0), true)),
            "a stored cue wears its slot's own hue"
        );
        assert_eq!(
            pads[1],
            Some(pad(palette.hotcue_empty, false)),
            "an empty slot wears its own colour, not the stored cue's"
        );
        assert_eq!(
            pads[7],
            Some(pad(palette.hotcue_empty, false)),
            "past the cue list"
        );
    }

    #[test]
    fn the_end_warning_lights_the_whole_ring_and_the_panel_does_the_flashing() {
        // Measured with `--ring-probe` on the owner's panel: mode 3 with a full body lights the whole circle red and the
        // panel pulses it by itself (owner, 25.11). Repainting the one spot the playhead wears was invisible at 33⅓ rpm.
        let palette = dj_controller_s4mk3::lights::Palette::default();
        let seconds = 2.0;

        let (mode, position, colour) = super::ring_state(true, true, seconds, &palette);
        assert_eq!(mode, super::RING_WHOLE, "the whole ring, not one spot");
        assert_eq!(
            colour,
            dj_controller_s4mk3::lights::bright(super::warning_colour().code()),
            "and it is the one colour nothing else on the panel uses"
        );
        assert!(position <= 2879, "the marker stays on the ring: {position}");

        // Without the warning the ring is the playhead's own marker.
        let lit = super::ring_state(true, false, seconds, &palette);
        assert_eq!(lit.0, 2, "a spot at the marker");
        assert_eq!(
            lit.2,
            dj_controller_s4mk3::lights::bright(palette.jog.code())
        );

        // A stopped deck has no marker and no warning.
        assert_eq!(
            super::ring_state(false, false, seconds, &palette),
            (0, 0, 0)
        );
    }

    #[test]
    fn the_whole_ring_is_sent_with_a_full_body_and_the_spot_with_an_empty_one() {
        // The ring reads its LEDs out of the body: a whole ring with zeros in it is a dark ring.
        let whole = super::ring_report(0, super::RING_WHOLE, 1439, 40);
        assert_eq!(whole.len(), 41);
        assert_eq!(whole[2], super::RING_WHOLE);
        assert!(
            whole[6..].iter().all(|byte| *byte == 0xFF),
            "the body lights every LED"
        );
        assert_eq!(&whole[3..5], &[0x9f, 0x05], "the position little-endian");
        assert_eq!(whole[5], 40, "the colour");

        let spot = super::ring_report(0, 2, 1439, 40);
        assert_eq!(spot[2], 2);
        assert!(
            spot[6..].iter().all(|byte| *byte == 0),
            "a spot does not light the body"
        );
    }

    #[test]
    fn a_loop_shows_the_colour_the_screen_draws_it_with() {
        // The screen draws a loop amber; the panel's nearest colour is yellow, and the pad says "loop" rather than
        // "cue" (owner's report, 24.11: saved loops did not light at all).
        let palette = dj_controller_s4mk3::lights::Palette::default();
        let loops = vec![Some(dj_domain::FrameRange {
            start: dj_domain::SourceFrame(0),
            end: dj_domain::SourceFrame(4800),
        })];
        let pads = super::pad_colours(true, &[], &loops, &[], &palette);
        assert_eq!(
            pads[0],
            Some(pad(dj_controller_s4mk3::Colour::Yellow, true)),
            "a stored loop is yellow and bright"
        );
        assert_eq!(
            pads[1],
            Some(pad(palette.hotcue_empty, false)),
            "the next slot is still empty"
        );
    }

    #[test]
    fn a_loop_wins_over_a_cue_in_the_same_slot_as_on_the_screen() {
        // The window colours a pad `pad.loop !== null ? loopColor : …`, so a slot holding both shows the loop. With the cue
        // colour set to `off` the panel used to go dark exactly where the screen showed an amber loop.
        let palette = dj_controller_s4mk3::lights::Palette {
            hotcue: dj_controller_s4mk3::Colour::Off,
            ..dj_controller_s4mk3::lights::Palette::default()
        };
        let cues = vec![cue_at(1)];
        let loops = vec![Some(dj_domain::FrameRange {
            start: dj_domain::SourceFrame(0),
            end: dj_domain::SourceFrame(4800),
        })];
        let pads = super::pad_colours(true, &cues, &loops, &[], &palette);
        assert_eq!(
            pads[0],
            Some(pad(dj_controller_s4mk3::Colour::Yellow, true)),
            "the loop is what the pad is about"
        );
    }

    #[test]
    fn a_painted_cue_keeps_its_own_colour_and_the_others_do_not() {
        let palette = dj_controller_s4mk3::lights::Palette::default();
        let cues = vec![cue_at(1), cue_at(2), cue_at(3)];
        let colours = vec![
            Some("#cc0000".to_string()),
            None,
            Some("not a colour".to_string()),
        ];
        let pads = super::pad_colours(true, &cues, &[], &colours, &palette);
        assert_eq!(pads[0], Some(pad(dj_controller_s4mk3::Colour::Red, true)));
        assert_eq!(
            pads[1],
            Some(pad(dj_controller_s4mk3::lights::cue_slot_colour(1), true)),
            "an unpainted cue wears its slot's hue"
        );
        assert_eq!(
            pads[2],
            Some(pad(dj_controller_s4mk3::lights::cue_slot_colour(2), true)),
            "a broken colour is no colour, so the slot's hue stands"
        );
    }

    use super::*;

    #[test]
    fn the_left_and_right_decks_carry_the_platter_lights() {
        // Hotcues, play, monitoring and sync belong to the two decks with platters: the mixer section has no room for
        // them, and lighting a button that is not under that hand would be a lie about which deck it belongs to.
        let decks = [
            DeckFacts {
                playing: true,
                monitoring: true,
                sync: false,
                master: false,
                reversed: false,
                slipped: false,
                fx: false,
                fx_kind: 0,
                hotcues: [Some(dj_controller_s4mk3::lights::Pad {
                    colour: dj_controller_s4mk3::Colour::Green,
                    occupied: true,
                }); 8],
            },
            DeckFacts::default(),
            DeckFacts::default(),
            DeckFacts::default(),
        ];
        let show = show_from_facts(&decks, [0, 1]);
        assert!(show.playing[0] && !show.playing[1]);
        assert!(show.monitoring[0] && !show.monitoring[1]);
        assert!(!show.sync[0] && !show.sync[1]);
        assert!(show.hotcues[0].iter().all(|slot| slot.is_some()));
        assert!(show.hotcues[1].iter().all(|slot| slot.is_none()));
    }

    #[test]
    fn the_fx_buttons_follow_all_four_decks() {
        // The program runs four decks and the controller has four FX buttons, so C and D can light even though they have
        // no platter: that is the one part of the panel that can show them.
        let decks = [
            DeckFacts::default(),
            DeckFacts::default(),
            DeckFacts {
                fx: true,
                ..DeckFacts::default()
            },
            DeckFacts {
                fx: true,
                ..DeckFacts::default()
            },
        ];
        let show = show_from_facts(&decks, [0, 1]);
        assert_eq!(show.fx, [false, false, true, true]);
    }

    #[test]
    fn the_pitch_moves_by_the_fader_and_stands_still_while_shift_is_held() {
        // The first reading of a panel is where the hand already is, not a movement: plugging the panel in must not send
        // the pitch anywhere (owner's request, 25.11).
        assert_eq!(super::pitch_after_travel(1.0, None, false), None);
        // A quarter of the fader down is +8 % — the same scale the absolute fader had, from wherever the app is.
        let quarter = match super::pitch_after_travel(1.0, Some(-0.25), false) {
            Some(ratio) => ratio,
            None => panic!("a quarter of the fader is a movement"),
        };
        assert!((quarter - 1.08).abs() < 1e-6, "{quarter}");
        let from_pitch = match super::pitch_after_travel(1.02, Some(0.125), false) {
            Some(ratio) => ratio,
            None => panic!("a movement up is a movement"),
        };
        assert!((from_pitch - 0.98).abs() < 1e-6, "{from_pitch}");
        // Shift: the hand moves the fader and the app stays where it is, whatever the travel says.
        assert_eq!(super::pitch_after_travel(1.0, Some(-0.5), true), None);
        // A hand that did not move asks for nothing, and neither does one already against the end of the range.
        assert_eq!(super::pitch_after_travel(1.0, Some(0.0), false), None);
        assert_eq!(super::pitch_after_travel(1.16, Some(-0.4), false), None);
    }

    #[test]
    fn the_screens_follow_the_deck_each_side_is_switched_to() {
        // At the start of a set the left screen shows A and the right one B; after the panel's deck buttons they follow,
        // and a screen that stayed on A and B drew a deck nobody was driving (owner's report, 25.11).
        let start = dj_domain::PanelDecks::default();
        assert_eq!(
            super::screen_deck(dj_controller_s4mk3::Screen::Left, &start),
            dj_domain::DeckId::A
        );
        assert_eq!(
            super::screen_deck(dj_controller_s4mk3::Screen::Right, &start),
            dj_domain::DeckId::B
        );
        let switched = dj_domain::PanelDecks {
            left: dj_domain::DeckId::C,
            right: dj_domain::DeckId::D,
            ..dj_domain::PanelDecks::default()
        };
        assert_eq!(
            super::screen_deck(dj_controller_s4mk3::Screen::Left, &switched),
            dj_domain::DeckId::C,
            "the left screen shows the deck the left side drives"
        );
        assert_eq!(
            super::screen_deck(dj_controller_s4mk3::Screen::Right, &switched),
            dj_domain::DeckId::D,
            "and the right screen its own"
        );
    }

    #[test]
    fn the_exit_puts_out_the_meters_as_well_as_the_buttons() {
        // The panel latches both outputs: darkening 128 alone left the VU columns standing at the last snapshot when the
        // program closed (owner's report, 26.11).
        let reports = super::exit_reports();
        assert_eq!(
            reports[0].id,
            dj_controller_s4mk3::lights::REPORT_METERS,
            "the meters are a report of their own, 129"
        );
        assert!(
            reports[0].body.iter().all(|byte| *byte == 0),
            "every VU segment comes down"
        );
        assert_eq!(
            reports[1].id,
            dj_controller_s4mk3::lights::REPORT_LIGHTS,
            "and the buttons keep theirs, 128"
        );
        assert!(
            reports[1].body.iter().all(|byte| *byte == 0),
            "with every lamp dark"
        );
        assert_ne!(
            reports[0].id, reports[1].id,
            "two reports, not one sent twice"
        );
    }

    #[test]
    fn a_throw_across_the_zero_point_counts_as_arriving_on_it() {
        use super::{ZERO_PITCH_TOLERANCE, zero_point_reached};
        assert!(
            zero_point_reached(1.05, 1.0 + ZERO_PITCH_TOLERANCE * 0.5),
            "inside the band is an arrival"
        );
        assert!(
            zero_point_reached(1.04, 0.997),
            "and so is a throw that crosses zero between two events — the band is a thirty-second of the fader's travel, \
             and a quick hand never lands inside it"
        );
        assert!(
            zero_point_reached(0.96, 1.002),
            "crossing upwards counts the same"
        );
        assert!(
            !zero_point_reached(1.04, 1.02),
            "moving towards zero without reaching it is not an arrival"
        );
        assert!(
            !zero_point_reached(1.02, 1.04),
            "nor is moving away from it"
        );
        assert!(
            !zero_point_reached(1.02, 1.02),
            "and a pitch that is away from zero and stays away is not an arrival either"
        );
    }

    #[test]
    fn the_third_colour_is_the_hand_arriving_on_the_zero_point() {
        use super::{PitchLamp, pitch_lamp};
        // The truth, without colours: what the lamp has to say.
        assert_eq!(
            pitch_lamp(1.004, false),
            PitchLamp::AtZero,
            "the deck at its own pitch is the first state"
        );
        assert_eq!(
            pitch_lamp(1.03, true),
            PitchLamp::AtZeroPoint,
            "the hand has just arrived on its zero point and the deck has not followed yet"
        );
        assert_eq!(
            pitch_lamp(1.001, true),
            PitchLamp::AtZeroPoint,
            "and it still wins while the hold lasts: thirty milliseconds later the arrival is the newer news, and a \
             state that lasted a single snapshot was never seen (owner's report, 26.11)"
        );
        assert_eq!(
            pitch_lamp(1.03, false),
            PitchLamp::Away,
            "neither: the ordinary state"
        );

        // The hold is the eye's measure, not the engine's.
        let hold = super::PITCH_ZERO_POINT_HOLD;
        assert!(
            hold >= std::time::Duration::from_millis(300)
                && hold <= std::time::Duration::from_millis(2000),
            "the hold has to be visible and short (got {hold:?})"
        );

        // The bytes: the arrival wears its own colour, and the inversion leaves it alone — it is about the hand, not
        // about which way the rule reads.
        let palette = dj_controller_s4mk3::lights::Palette::default();
        for inverted in [false, true] {
            let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
            super::paint_pitch_zero(
                &mut report,
                [
                    (dj_domain::DeckId::A, 1.03, true),
                    (dj_domain::DeckId::B, 1.03, false),
                ],
                &palette,
                inverted,
            );
            assert_eq!(
                report.body[11],
                dj_controller_s4mk3::lights::bright(palette.pitch_zero_target.code()),
                "the arrival wears the third colour (inverted: {inverted})"
            );
            // Away from zero with no arrival is the state the inversion swaps.
            let away = if inverted {
                dj_controller_s4mk3::lights::bright(palette.pitch_zero_on.code())
            } else {
                dj_controller_s4mk3::lights::dim(palette.pitch_zero_off.code())
            };
            assert_eq!(
                report.body[34], away,
                "and a deck away from zero with no arrival wears what the rule gives that state \
                 (inverted: {inverted})"
            );
        }
    }

    #[test]
    fn a_profile_rule_reaches_the_byte_of_its_lamp() {
        use dj_controller_core::lighting::{Blink, Colour, Event, Rule};

        let rule = |organ: &str, event: Event, colour: Colour, mode: Blink| Rule {
            organ: organ.to_string(),
            event,
            colour,
            mode,
        };
        let rules = vec![
            rule(
                "deck_a.play_pause",
                Event::Playing(0),
                Colour::Azalea,
                Blink::Steady,
            ),
            rule(
                "panel.fx_2",
                Event::EndWarning(0),
                Colour::Red,
                Blink::Blink,
            ),
        ];
        let mut state = super::DeckFactsShared::default();
        state.playing[0] = true;

        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_lamp_rules(&mut report, &rules, &state, true, false);
        let play = dj_controller_s4mk3::lights::lamp_byte("deck_a.play_pause").unwrap_or_default();
        // Steady: the same byte whether or not the blink is on.
        assert_eq!(
            report.body[usize::from(play)],
            dj_controller_s4mk3::lights::bright(dj_controller_s4mk3::Colour::Azalea.code())
        );
        // Blinking and the warning not yet held: nothing lights, because the event does not hold.
        let fx = dj_controller_s4mk3::lights::lamp_byte("panel.fx_2").unwrap_or_default();
        assert_eq!(report.body[usize::from(fx)], 0);

        // The end warning holds now, and the second half of the blink is off.
        state.end_warning[0] = true;
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_lamp_rules(&mut report, &rules, &state, true, false);
        assert_eq!(report.body[usize::from(fx)], 0);
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_lamp_rules(&mut report, &rules, &state, true, true);
        assert_eq!(
            report.body[usize::from(fx)],
            dj_controller_s4mk3::lights::bright(dj_controller_s4mk3::Colour::Red.code())
        );

        // A rule for a control with no lamp lights nothing and does not stop the others.
        let mut rules = rules;
        rules.push(rule(
            "deck_a.tempo",
            Event::Playing(0),
            Colour::White,
            Blink::Steady,
        ));
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_lamp_rules(&mut report, &rules, &state, true, true);
        assert_eq!(
            report.body[usize::from(play)],
            dj_controller_s4mk3::lights::bright(dj_controller_s4mk3::Colour::Azalea.code())
        );
    }

    #[test]
    fn a_key_the_profile_binds_to_record_toggles_the_recording() {
        use dj_controller_core::ControlEvent;
        // What the S4 sends when the red RECORD key is pressed under a profile line `s4mk3.deck_a.record = record`: the
        // organ arrives with its family in front, and the command builder turns it into the engine's toggle. Without
        // this, a binding is a line nobody acts on (owner's report, 02.12: saved, and the key did nothing).
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("s4mk3.deck_a.record".to_string(), "record".to_string());
        let state = super::DeckFactsShared::default();
        let mut modifiers = super::F1Modifiers::new(false);
        let press = ControlEvent::button("s4mk3.deck_a.record", true);
        let commands = super::f1_commands(&press, &mut modifiers, &state, &bindings);
        assert!(
            matches!(commands.as_slice(), [dj_domain::DjCommand::RecordToggle]),
            "{commands:?}"
        );
        // The release asks for nothing: one press, one toggle.
        let release = ControlEvent::button("s4mk3.deck_a.record", false);
        assert!(
            super::f1_commands(&release, &mut modifiers, &state, &bindings).is_empty(),
            "a release is not a second press"
        );
    }

    #[test]
    fn a_saved_rule_for_the_record_key_lights_it_and_keeps_working_after_the_rename() {
        use dj_controller_core::lighting::{Blink, Colour};
        // Exactly what a profile file holds after the DJ presses Add on the RECORD lamp and saves: the family, `lights.`,
        // the organ and the event. Written here the way the window writes it, not as a Rule built by hand — a Rule built
        // by hand proves the painter and not the file (owner's instruction, 02.12: «допиши тексты»).
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert(
            "s4mk3.lights.deck_a.record.recording".to_string(),
            "red".to_string(),
        );
        let rules = super::lamp_rules(&bindings);
        assert_eq!(rules.len(), 1, "the file's one line is one rule: {rules:?}");
        // The panel's own colour codes: the profile names a colour, the panel has a number for it.
        let red = dj_controller_s4mk3::lights::bright(
            dj_controller_s4mk3::Colour::from(Colour::Red).code(),
        );
        assert_eq!(rules[0].organ, "deck_a.record");
        assert_eq!(rules[0].colour, Colour::Red);
        assert_eq!(rules[0].mode, Blink::Steady);

        let record_lamp = match dj_controller_s4mk3::lights::lamp_byte("deck_a.record") {
            Some(byte) => byte,
            None => panic!("the RECORD key has no lamp in the map"),
        };
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();

        // Nothing is being written, so the rule does not hold and the lamp stays dark.
        let quiet = super::DeckFactsShared::default();
        super::paint_lamp_rules(&mut report, &rules, &quiet, true, true);
        assert_eq!(
            report.body[usize::from(record_lamp)],
            0,
            "no recording, no light"
        );

        // The master is being written: the lamp the DJ configured is the lamp that lights.
        let state = super::DeckFactsShared {
            recording: true,
            ..Default::default()
        };
        super::paint_lamp_rules(&mut report, &rules, &state, true, true);
        assert_eq!(
            report.body[usize::from(record_lamp)],
            red,
            "a rule saved under the current name lights its lamp"
        );

        // And the same rule spelled the way it was before the organ was renamed: the profile the DJ already has must
        // keep working, because a rename in a table is not the DJ's business (owner's report, 02.12).
        let mut older = std::collections::BTreeMap::new();
        older.insert(
            "s4mk3.lights.deck_a.mode_record.recording".to_string(),
            "red".to_string(),
        );
        let older_rules = super::lamp_rules(&older);
        assert_eq!(older_rules.len(), 1);
        let mut older_report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_lamp_rules(&mut older_report, &older_rules, &state, true, true);
        assert_eq!(
            older_report.body[usize::from(record_lamp)],
            red,
            "a rule saved before the rename still lights the same lamp"
        );
    }

    #[test]
    fn a_rule_for_a_lamp_the_panel_lacks_lights_nothing_and_is_named() {
        // The old failure mode in one test: an organ nobody has must not paint somebody else's lamp, and the log line is
        // the only way the DJ learns why his rule went dark.
        use dj_controller_core::lighting::{Blink, Colour, Event, Rule};
        let rules = vec![Rule {
            organ: "deck_a.no_such_key".to_string(),
            event: Event::Recording,
            colour: Colour::Red,
            mode: Blink::Steady,
        }];
        let state = super::DeckFactsShared {
            recording: true,
            ..Default::default()
        };
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_lamp_rules(&mut report, &rules, &state, true, true);
        assert!(
            report.body.iter().all(|byte| *byte == 0),
            "an unknown organ painted something"
        );
    }

    #[test]
    fn a_pad_bound_to_recording_lights_while_the_master_is_written() {
        use dj_controller_core::lighting::{Blink, Colour, Event, Rule};
        let rules = vec![
            Rule {
                organ: "grid1".to_string(),
                event: Event::Recording,
                colour: Colour::Red,
                mode: Blink::Blink,
            },
            Rule {
                organ: "grid1".to_string(),
                event: Event::Playing(0),
                colour: Colour::Green,
                mode: Blink::Steady,
            },
        ];
        let mut state = super::DeckFactsShared::default();
        state.playing[0] = true;
        // What the engine says while it writes the master: the pad answers the recording, not the deck.
        assert_eq!(
            super::lamp_for(&rules, "grid1", &state, true),
            Some((Colour::Green, Blink::Steady)),
            "before the recording starts the pad answers the deck"
        );
        state.recording = true;
        assert_eq!(
            super::lamp_for(&rules, "grid1", &state, true),
            Some((Colour::Red, Blink::Blink)),
            "a recording wins over the deck's own news"
        );
    }

    #[test]
    fn the_pitch_zero_lamps_are_the_two_bytes_the_map_names() {
        // From `lights-map.txt`: byte 11 is `Left pitch zero point light`, byte 34 `Right pitch zero light`. A painter that
        // took the wrong byte would light a button that means something else, and nothing in the log would say so.
        assert_eq!(super::PITCH_ZERO_LAMPS, [11, 34]);
        let palette = dj_controller_s4mk3::lights::Palette::default();
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_pitch_zero(
            &mut report,
            [
                (dj_domain::DeckId::A, 1.005, false),
                (dj_domain::DeckId::B, 1.03, false),
            ],
            &palette,
            false,
        );
        assert_eq!(
            report.body[11],
            dj_controller_s4mk3::lights::bright(palette.pitch_zero_on.code()),
            "the deck at its own pitch wears the colour the settings give that state"
        );
        assert_eq!(
            report.body[34],
            dj_controller_s4mk3::lights::dim(palette.pitch_zero_off.code()),
            "three percent away wears the other state's colour — off by default"
        );

        // Inverted: the same two decks the other way round.
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_pitch_zero(
            &mut report,
            [
                (dj_domain::DeckId::A, 1.005, false),
                (dj_domain::DeckId::B, 1.03, false),
            ],
            &palette,
            true,
        );
        assert_eq!(
            report.body[11],
            dj_controller_s4mk3::lights::dim(palette.pitch_zero_off.code()),
            "inverted, zero wears the away colour — dark by default"
        );
        assert_eq!(
            report.body[34],
            dj_controller_s4mk3::lights::bright(palette.pitch_zero_on.code()),
            "and a pitch away from zero wears the lit colour"
        );

        // Out is out: the night glow of other lamps reads as a third state on this one, so a colour of `off` gives the dim
        // code of no colour — zero — rather than the faint resting glow (owner's report, 25.11).
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_pitch_zero(
            &mut report,
            [
                (dj_domain::DeckId::A, 1.03, false),
                (dj_domain::DeckId::B, 1.03, false),
            ],
            &palette,
            false,
        );
        assert_eq!(
            report.body[11], 0,
            "a pitch away from zero gives no light at all"
        );
        assert_eq!(report.body[34], 0);

        // And a colour asked for actually arrives: a DJ who wants red away from zero gets red, not the resting colour.
        let mut wanted = palette;
        wanted.pitch_zero_off = dj_controller_s4mk3::Colour::Red;
        wanted.pitch_zero_on = dj_controller_s4mk3::Colour::Green;
        let mut report = dj_controller_s4mk3::lights::LightsReport::dark();
        super::paint_pitch_zero(
            &mut report,
            [
                (dj_domain::DeckId::A, 1.0, false),
                (dj_domain::DeckId::B, 1.03, false),
            ],
            &wanted,
            false,
        );
        assert_eq!(
            report.body[11],
            dj_controller_s4mk3::lights::bright(dj_controller_s4mk3::Colour::Green.code()),
            "at zero it wears the colour the settings name for that state"
        );
        assert_eq!(
            report.body[34],
            dj_controller_s4mk3::lights::dim(dj_controller_s4mk3::Colour::Red.code()),
            "away from zero it wears the other one"
        );
    }

    #[test]
    fn a_sweep_of_the_fader_moves_the_pitch_by_the_whole_range() {
        // A hand takes the fader from the top to the bottom in a third of a second: about sixty events, while the engine
        // publishes its pitch twenty times a second. Moving from the snapshot instead of the panel's own answer throws
        // five events in six away and turned a full sweep into 2,6 % (owner's report, 25.11) — this test reproduces
        // that arithmetic, snapshot delay and all, so the loss cannot come back unseen.
        let mut fader = dj_controller_core::PitchFader::default();
        let mut lead = super::PitchLead::default();
        let mut engine = 1.0_f64;
        assert_eq!(
            fader.travel(1.0),
            None,
            "the first reading is where the hand is"
        );
        for step in 1..=60 {
            let position = 1.0 - f64::from(step) / 60.0;
            let travel = fader.travel(position).unwrap_or(0.0);
            let current = lead.reference(engine);
            if let Some(ratio) = super::pitch_after_travel(current, Some(travel), false) {
                lead.take(ratio);
            }
            // The engine's published pitch follows the panel, but only every fifth event.
            if step % 5 == 0 {
                engine = lead.asked.unwrap_or(engine);
            }
        }
        let pitch = lead.asked.unwrap_or(engine);
        assert!(
            (pitch - 1.16).abs() < 1e-6,
            "a full sweep must be the whole 16 %, not {}",
            (pitch - 1.0) * 100.0
        );
    }

    #[test]
    fn the_lead_is_given_up_when_the_engine_takes_the_pitch_back() {
        // A fresh lead holds nothing: the fader moves from whatever the engine has.
        assert_eq!(super::PitchLead::default().reference(1.04), 1.04);
        // A lead that was just taken is believed, even though the engine still reads the old pitch.
        let mut lead = super::PitchLead::default();
        lead.take(1.08);
        assert!((lead.reference(1.0) - 1.08).abs() < 1e-9);
        assert!(
            !lead.yielded(1.0),
            "the hand has just moved: the engine is still catching up"
        );
        // Once the hand is away and the engine still disagrees, the engine is right — sync and a new track land here.
        let mut stale = super::PitchLead {
            asked: Some(1.08),
            at: Some(std::time::Instant::now() - super::PitchLead::QUIET * 2),
        };
        assert!(stale.yielded(1.0));
        assert!(
            !stale.yielded(1.080_1),
            "a pitch that agrees is not a disagreement"
        );
        stale = super::PitchLead::default();
        assert!(
            !stale.yielded(1.0),
            "nothing was asked for, so nothing was taken"
        );
    }

    #[test]
    fn the_pitch_zero_lamp_lights_at_zero_and_can_be_the_other_way_round() {
        use super::{PitchLamp, pitch_lamp};
        // One percent is the tolerance the owner named: closer than that is the track's own speed. No hand on the fader,
        // so there is no zero point to stand on and the lamp speaks only about the deck.
        assert_eq!(pitch_lamp(1.0, false), PitchLamp::AtZero);
        assert_eq!(pitch_lamp(1.009, false), PitchLamp::AtZero);
        assert_eq!(pitch_lamp(0.991, false), PitchLamp::AtZero);
        assert_eq!(
            pitch_lamp(1.02, false),
            PitchLamp::Away,
            "2 % away is not zero"
        );
        assert_eq!(pitch_lamp(0.95, false), PitchLamp::Away);
        // The other way round is a rule about the colours, not about the truth: `paint_pitch_zero` swaps the first and
        // last states and leaves the zero point alone. The witnesses above check those bytes.
    }

    #[test]
    fn the_live_lights_want_an_endpoint() {
        // A show without an engine would light nothing and say nothing; the message has to name the missing half.
        match lights_show(
            &[],
            None,
            false,
            false,
            &dj_controller_s4mk3::lights::Palette::default(),
            None,
            &[],
        ) {
            Ok(()) => panic!("a show without an endpoint lit something"),
            Err(refused) => assert!(refused.contains("--engine"), "{refused}"),
        }
    }

    #[test]
    fn usage_is_not_an_error() {
        assert!(run(&["--help".to_string()]).is_ok());
    }

    #[test]
    fn an_unknown_argument_is_refused_by_name() {
        let refused = run(&["--nonsense".to_string()]);
        assert!(refused.is_err());
        if let Err(text) = refused {
            assert!(text.contains("--nonsense"), "{text}");
        }
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn shift_sends_the_encoder_to_the_left_block() {
        // Shift held on a deck turns the browse encoder into a walk through the collection, the playlists and the files, and
        // its press into opening or closing the level the rail stands on (owner's report, 24.11: with Shift the cursor still
        // moved through the track list).
        let playing: Playing =
            std::sync::Arc::new(std::sync::Mutex::new(super::DeckFactsShared::default()));
        let right = dj_controller_core::ControlEvent::level("panel.encoder", 1.0);
        let press = dj_controller_core::ControlEvent::button("panel.encoder_press", true);
        {
            let mut state = playing.lock().expect("the state");
            state.browser_cursor = Some("/music/one.flac".to_string());
        }
        assert_eq!(
            super::panel_command(&right, &playing),
            Some(dj_domain::DjCommand::BrowserStep { delta: 1 }),
            "no Shift: the rows of the list"
        );
        {
            let mut state = playing.lock().expect("the state");
            state.shift[0] = true;
        }
        assert_eq!(
            super::panel_command(&right, &playing),
            Some(dj_domain::DjCommand::BrowserPlaceStep { delta: 1 }),
            "Shift: the left block"
        );
        assert_eq!(
            super::panel_command(&press, &playing),
            Some(dj_domain::DjCommand::BrowserPlaceToggle),
            "Shift + press: open or close the level"
        );
        // One browse encoder, two Shift keys: with either held, a press opens or closes the level instead of loading a track
        // under the DJ's hands.
        let right_press =
            dj_controller_core::ControlEvent::button("panel.encoder_press_right", true);
        assert_eq!(
            super::panel_command(&right_press, &playing),
            Some(dj_domain::DjCommand::BrowserPlaceToggle)
        );
        {
            let mut state = playing.lock().expect("the state");
            state.shift[0] = false;
        }
        assert_eq!(
            super::panel_command(&right_press, &playing),
            Some(dj_domain::DjCommand::Load {
                deck: dj_domain::DeckId::B,
                path: "/music/one.flac".to_string()
            }),
            "no Shift: the press loads the row"
        );
    }

    #[test]
    fn a_press_is_judged_by_the_deck_the_side_drives() {
        let state = super::DeckFactsShared {
            panel_left: dj_domain::DeckId::C,
            ..super::DeckFactsShared::default()
        };
        // The left half of the panel still says `deck_a` in the map, but it commands C.
        assert_eq!(
            super::driving_deck("deck_a.play_pause", &state),
            Some(dj_domain::DeckId::C)
        );
        assert_eq!(
            super::driving_deck("deck_b.play_pause", &state),
            Some(dj_domain::DeckId::B)
        );
        // A mixer control keeps its own deck: the channel fader is a channel, not a side.
        assert_eq!(
            super::driving_deck("deck_c.fader", &state),
            Some(dj_domain::DeckId::C)
        );
    }

    #[test]
    fn the_deck_each_side_drives_is_the_bright_one() {
        let palette = dj_controller_s4mk3::lights::Palette::default();
        let mut report = dj_controller_s4mk3::lights::report_at_rest(
            &dj_controller_s4mk3::lights::Show::default(),
            &palette,
        );
        super::paint_deck_select(
            &mut report,
            dj_domain::DeckId::A,
            dj_domain::DeckId::B,
            &palette,
            true,
        );
        let byte = |deck| usize::from(super::deck_select_byte(deck).unwrap_or(0));
        let bright = dj_controller_s4mk3::lights::bright(palette.resting.code());
        let faint = dj_controller_s4mk3::lights::dim(palette.resting.code());
        assert_eq!(
            report.body[byte(dj_domain::DeckId::A)],
            bright,
            "the deck the left side drives is bright"
        );
        assert_eq!(
            report.body[byte(dj_domain::DeckId::C)],
            faint,
            "the other deck of that side sits back"
        );
        // The switch moves the light with it.
        super::paint_deck_select(
            &mut report,
            dj_domain::DeckId::C,
            dj_domain::DeckId::D,
            &palette,
            true,
        );
        assert_eq!(report.body[byte(dj_domain::DeckId::C)], bright);
        assert_eq!(report.body[byte(dj_domain::DeckId::A)], faint);
        assert_eq!(report.body[byte(dj_domain::DeckId::D)], bright);
        assert_eq!(report.body[byte(dj_domain::DeckId::B)], faint);
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn the_browser_controls_say_what_the_panel_asks() {
        let playing: Playing =
            std::sync::Arc::new(std::sync::Mutex::new(super::DeckFactsShared::default()));
        // VIEW asks for the opposite of what is on screen, so one button does both.
        let view = dj_controller_core::ControlEvent::button("panel.view", true);
        assert_eq!(
            super::panel_command(&view, &playing),
            Some(dj_domain::DjCommand::BrowserShow { open: false })
        );
        let release = dj_controller_core::ControlEvent::button("panel.view", false);
        assert_eq!(
            super::panel_command(&release, &playing),
            None,
            "letting go asks for nothing"
        );
        // A turn is one row: right is 1.0, left is 0.0.
        let right = dj_controller_core::ControlEvent::level("panel.encoder", 1.0);
        assert_eq!(
            super::panel_command(&right, &playing),
            Some(dj_domain::DjCommand::BrowserStep { delta: 1 })
        );
        let left = dj_controller_core::ControlEvent::level("panel.encoder", 0.0);
        assert_eq!(
            super::panel_command(&left, &playing),
            Some(dj_domain::DjCommand::BrowserStep { delta: -1 })
        );
        // A press with nothing selected loads nothing, and says so instead of guessing a row.
        let press = dj_controller_core::ControlEvent::button("panel.encoder_press", true);
        assert_eq!(super::panel_command(&press, &playing), None);
        // With a row selected the standing deck takes it.
        {
            let mut state = playing.lock().expect("the state");
            state.browser_cursor = Some("/music/one.flac".to_string());
        }
        assert_eq!(
            super::panel_command(&press, &playing),
            Some(dj_domain::DjCommand::Load {
                deck: dj_domain::DeckId::A,
                path: "/music/one.flac".to_string()
            })
        );
        // The right encoder loads into the right side's deck, whatever the left one is doing.
        let press_right =
            dj_controller_core::ControlEvent::button("panel.encoder_press_right", true);
        assert_eq!(
            super::panel_command(&press_right, &playing),
            Some(dj_domain::DjCommand::Load {
                deck: dj_domain::DeckId::B,
                path: "/music/one.flac".to_string()
            })
        );
        // The deck switch moves a side to its second deck, and a press follows it there.
        let switch = dj_controller_core::ControlEvent::button("panel.deck_c", true);
        assert_eq!(
            super::panel_deck_command("panel.deck_c").map(|(deck, _)| deck),
            Some(dj_domain::DeckId::C),
            "the C button names deck C, it does not toggle"
        );
        assert_eq!(
            super::panel_deck_command("panel.deck_d").map(|(deck, _)| deck),
            Some(dj_domain::DeckId::D)
        );
        {
            let mut state = playing.lock().expect("the state");
            state.panel_left = dj_domain::DeckId::C;
        }
        assert_eq!(
            super::panel_command(&press, &playing),
            Some(dj_domain::DjCommand::Load {
                deck: dj_domain::DeckId::C,
                path: "/music/one.flac".to_string()
            })
        );
        let _ = switch;
    }

    #[test]
    fn a_fader_is_never_mistaken_for_a_second_touch() {
        // The whole travel of a fader is one gesture: every position must be taken, however fast they come.
        for step in 0..=100 {
            let value = step as f32 / 100.0;
            assert!(
                !super::is_double_touch(true, value, Some(0), 10),
                "step {step} was swallowed"
            );
        }
        // A button pressed twice within 150 ms is a light touch, not two gestures.
        assert!(super::is_double_touch(false, 1.0, Some(0), 100));
        assert!(!super::is_double_touch(false, 1.0, Some(0), 400));
        assert!(
            !super::is_double_touch(false, 0.0, Some(0), 100),
            "a release is not a press"
        );
    }

    #[test]
    fn serve_without_an_engine_is_refused() {
        // A service that lights nothing and hears nothing is worse than a refusal with a reason.
        let Err(error) = run(&["--serve".to_string()]) else {
            panic!("a service without an engine must be refused");
        };
        assert!(error.contains("--engine"), "{error}");
    }

    #[test]
    fn capture_without_a_file_is_refused() {
        assert!(run(&["--capture".to_string()]).is_err());
    }

    #[test]
    fn a_report_count_must_be_a_number() {
        assert!(run(&["--reports".to_string(), "many".to_string()]).is_err());
    }

    #[test]
    fn a_replay_line_that_is_not_a_pair_is_refused() {
        let dir = std::env::temp_dir().join("dj-controller-replay-test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("bad.txt");
        let _ = std::fs::write(&file, "deck_a.play\n");
        let refused = replay(&file.to_string_lossy(), None);
        assert!(refused.is_err());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_replay_without_an_engine_sends_nothing() {
        let dir = std::env::temp_dir().join("dj-controller-replay-test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("quiet.txt");
        let _ = std::fs::write(&file, "# a comment\ndeck_a.play=1\nwheel_left=1.5\n");
        // No endpoint: the commands are printed, not sent, and an event the table does not know is said out loud.
        assert!(replay(&file.to_string_lossy(), None).is_ok());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_ring_report_names_the_platter_mode_and_position() {
        let report = wheel_leds(1, 2, 0x0123, 40);
        assert_eq!(report.len(), 41);
        assert_eq!(report[0], 50, "report id");
        assert_eq!(report[1], 1, "the right platter");
        assert_eq!(report[2], 2, "a spot");
        assert_eq!(&report[3..5], &[0x23, 0x01], "the position little-endian");
        assert_eq!(report[5], 40, "the colour");
    }

    #[test]
    fn a_jog_tick_scratches_and_centre_lets_go() {
        let state = super::DeckFactsShared::default();
        let mut bindings = std::collections::BTreeMap::new();
        bindings.insert("midi.ch1.cc.34".to_string(), "deck_a.jog".to_string());
        let forward = dj_controller_core::ControlEvent::level("midi.ch1.cc.34", 2.0);
        assert_eq!(
            super::f1_commands(
                &forward,
                &mut super::F1Modifiers::new(false),
                &state,
                &bindings
            ),
            vec![dj_domain::DjCommand::Hand {
                deck: dj_domain::DeckId::A,
                speed: 2.0 * super::JOG_FRAMES_PER_TICK,
                held: true,
            }]
        );
        let release = dj_controller_core::ControlEvent::level("midi.ch1.cc.34", 0.0);
        assert_eq!(
            super::f1_commands(
                &release,
                &mut super::F1Modifiers::new(false),
                &state,
                &bindings
            ),
            vec![dj_domain::DjCommand::Hand {
                deck: dj_domain::DeckId::A,
                speed: 0.0,
                held: false,
            }]
        );
    }

    #[test]
    fn a_hand_on_the_platter_scratches_a_turn_without_it_bends() {
        let deck = dj_domain::DeckId::A;
        match wheel_command(true, 2.0, deck, 100.0, 0.5) {
            dj_domain::DjCommand::Hand { speed, held, .. } => {
                assert!(held);
                assert_eq!(speed, 200.0);
            }
            other => panic!("a touched wheel must scratch, got {other:?}"),
        }
        match wheel_command(false, 2.0, deck, 100.0, 0.5) {
            dj_domain::DjCommand::Nudge { amount, .. } => assert_eq!(amount, 1.0),
            other => panic!("an untouched wheel must bend, got {other:?}"),
        }
    }

    #[test]
    fn a_faster_turn_bends_harder() {
        // The bend follows the speed of the turn, not just its direction: a slow turn of the rim nudges, a fast one
        // bends hard, and only the fastest reaches the full range (owner's request, 25.11).
        let deck = dj_domain::DeckId::A;
        let amount = |raw: f64| match wheel_command(false, raw, deck, 8.0, 4e-4) {
            dj_domain::DjCommand::Nudge { amount, .. } => amount,
            other => panic!("a turn without a hand must bend, got {other:?}"),
        };
        let slow = amount(400.0);
        let fast = amount(1600.0);
        let fastest = amount(4000.0);
        assert!(slow > 0.0 && fast > slow * 3.0, "slow {slow}, fast {fast}");
        assert!(
            (fastest - 1.0).abs() < 1e-6,
            "the fastest turn is the full range"
        );
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn the_move_knob_jumps_by_the_amount_it_carries() {
        let playing: Playing =
            std::sync::Arc::new(std::sync::Mutex::new(DeckFactsShared::default()));
        // A plain turn jumps the amount the knob carries, on the deck's grid.
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_a.move", 1.0),
                &playing
            ),
            Some(dj_domain::DjCommand::BeatJump {
                deck: dj_domain::DeckId::A,
                beats: 4.0,
                quantize: true,
            })
        );
        // Shift turns the same knob into its setter: the amount grows and nothing jumps.
        playing.lock().expect("the state").shift[0] = true;
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_a.move", 1.0),
                &playing
            ),
            None
        );
        assert_eq!(playing.lock().expect("the state").move_beats[0], 8.0);
        // And a turn back steps the amount back.
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_a.move", 0.0),
                &playing
            ),
            None
        );
        assert_eq!(playing.lock().expect("the state").move_beats[0], 4.0);
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn the_knobs_and_the_master_button_belong_to_the_deck_their_half_drives() {
        // A side switched to C drives C with everything on it: the transport, the pads, the MASTER button and the two
        // knobs beside the screen. The map's names (`deck_a.*`) are the halves, not the decks, and reading them as decks
        // left a hand jumping A while looking at C (owner's report, 25.11).
        let playing: Playing =
            std::sync::Arc::new(std::sync::Mutex::new(DeckFactsShared::default()));
        playing.lock().expect("the state").panel_left = dj_domain::DeckId::C;
        playing.lock().expect("the state").panel_right = dj_domain::DeckId::D;

        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_a.move", 1.0),
                &playing
            ),
            Some(dj_domain::DjCommand::BeatJump {
                deck: dj_domain::DeckId::C,
                beats: 4.0,
                quantize: true,
            }),
            "the left MOVE jumps the deck the left half drives"
        );
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_a.loop_press", 1.0),
                &playing
            ),
            Some(dj_domain::DjCommand::LoopBeats {
                deck: dj_domain::DeckId::C,
                beats: 4.0,
            }),
            "the left LOOP press lays its loop on that deck"
        );
        // Shift and LOOP is the window's own Loop button — on the same deck.
        playing.lock().expect("the state").shift[0] = true;
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_a.loop_press", 1.0),
                &playing
            ),
            Some(dj_domain::DjCommand::LoopPress {
                deck: dj_domain::DeckId::C
            })
        );
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_b.move", 1.0),
                &playing
            ),
            Some(dj_domain::DjCommand::BeatJump {
                deck: dj_domain::DeckId::D,
                beats: 4.0,
                quantize: true,
            }),
            "and the right half drives its own deck"
        );
        // The amount a knob carries stays with the half: Shift on the left changed the left's step, not the right's.
        playing.lock().expect("the state").shift[0] = false;
        assert_eq!(playing.lock().expect("the state").move_beats[0], 4.0);
        assert_eq!(playing.lock().expect("the state").move_beats[1], 4.0);

        // The MASTER button goes through the same re-addressing every other transport command does.
        assert_eq!(
            follow_side(
                dj_domain::DjCommand::Master {
                    deck: dj_domain::DeckId::A
                },
                "deck_a.master",
                &playing
            ),
            dj_domain::DjCommand::Master {
                deck: dj_domain::DeckId::C
            },
            "MASTER takes the lead on the deck the half drives"
        );
        assert_eq!(
            follow_side(
                dj_domain::DjCommand::Sync {
                    deck: dj_domain::DeckId::B,
                    mode: dj_domain::SyncMode::Beat
                },
                "deck_b.sync",
                &playing
            ),
            dj_domain::DjCommand::Sync {
                deck: dj_domain::DeckId::D,
                mode: dj_domain::SyncMode::Beat
            }
        );
        assert_eq!(
            follow_side(
                dj_domain::DjCommand::SetTempoRatio {
                    deck: dj_domain::DeckId::A,
                    ratio: 1.03
                },
                "deck_a.tempo",
                &playing
            ),
            dj_domain::DjCommand::SetTempoRatio {
                deck: dj_domain::DeckId::C,
                ratio: 1.03
            },
            "the pitch fader belongs to the half too"
        );
        // REV and FLX sit on the half as well: the left REV turns the deck the left side drives, backwards.
        assert_eq!(
            follow_side(
                dj_domain::DjCommand::SetReverse {
                    deck: dj_domain::DeckId::A,
                    enabled: true
                },
                "deck_a.reverse",
                &playing
            ),
            dj_domain::DjCommand::SetReverse {
                deck: dj_domain::DeckId::C,
                enabled: true
            }
        );
        assert_eq!(
            follow_side(
                dj_domain::DjCommand::SetSlip {
                    deck: dj_domain::DeckId::B,
                    enabled: true
                },
                "deck_b.slip",
                &playing
            ),
            dj_domain::DjCommand::SetSlip {
                deck: dj_domain::DeckId::D,
                enabled: true
            }
        );
        // A mixer command is not re-addressed: the channel's own strip answers for the channel.
        assert_eq!(
            follow_side(
                dj_domain::DjCommand::SetChannelFader {
                    deck: dj_domain::DeckId::A,
                    position: 0.5
                },
                "deck_a.fader",
                &playing
            ),
            dj_domain::DjCommand::SetChannelFader {
                deck: dj_domain::DeckId::A,
                position: 0.5
            }
        );
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn the_loop_knob_lays_its_size_and_shifted_press_is_the_window_button() {
        let playing: Playing =
            std::sync::Arc::new(std::sync::Mutex::new(DeckFactsShared::default()));
        // A press lays a loop of the size the knob holds, the same as a click on that size in the strip.
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_b.loop_press", 1.0),
                &playing
            ),
            Some(dj_domain::DjCommand::LoopBeats {
                deck: dj_domain::DeckId::B,
                beats: 4.0,
            })
        );
        // The release is not a press.
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_b.loop_press", 0.0),
                &playing
            ),
            None
        );
        // Shift and a turn pick the size; the turn lays nothing.
        playing.lock().expect("the state").shift[1] = true;
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_b.loop", 1.0),
                &playing
            ),
            None
        );
        assert_eq!(playing.lock().expect("the state").loop_beats[1], 8);
        // Shift and a press is the window's Loop button: the count travels and the window answers it.
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_b.loop_press", 1.0),
                &playing
            ),
            Some(dj_domain::DjCommand::LoopPress {
                deck: dj_domain::DeckId::B,
            })
        );
        // Without Shift a turn of the LOOP knob is silent: halving and doubling are not guessed here.
        playing.lock().expect("the state").shift[1] = false;
        assert_eq!(
            deck_knob_command(
                &dj_controller_core::ControlEvent::level("deck_b.loop", 1.0),
                &playing
            ),
            None
        );
    }

    #[test]
    fn touching_a_platter_holds_it_and_letting_go_releases_it() {
        let deck = dj_domain::DeckId::B;
        match touch_command(true, deck) {
            dj_domain::DjCommand::Hand { speed, held, .. } => {
                assert!(held);
                assert_eq!(speed, 0.0);
            }
            other => panic!("a touch must hold at zero, got {other:?}"),
        }
        match touch_command(false, deck) {
            dj_domain::DjCommand::Hand { held, .. } => assert!(!held),
            other => panic!("letting go must release, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod midi_row_tests {
    use super::{match_midi_profile, midi_send_message, resolved_midi_profile, unclaimed_midi_row};

    #[test]
    fn a_midi_port_name_picks_the_matching_builtin_profile_and_falls_back() {
        assert_eq!(
            match_midi_profile(&["Akai LPD8:Akai LPD8 MIDI 1"]),
            Some("Akai_LPD8".to_string())
        );
        assert_eq!(match_midi_profile(&["Some Unknown Controller 9000"]), None);
        let mut device = dj_config::Device {
            name: "akai-lpd8".to_string(),
            family: dj_config::DeviceFamily::Midi,
            physical: Some("Akai LPD8:Akai LPD8 MIDI 1".to_string()),
            profile: None,
            enabled: true,
        };
        assert_eq!(resolved_midi_profile(&device, None), "Akai_LPD8");
        device.profile = Some("my-custom".to_string());
        assert_eq!(resolved_midi_profile(&device, None), "my-custom");
        device.profile = None;
        device.name = "my-midi".to_string();
        device.physical = Some("Unknown Controller".to_string());
        assert_eq!(resolved_midi_profile(&device, None), "default");
    }

    #[test]
    fn an_unclaimed_midi_port_has_the_eight_fields_the_window_reads() {
        let row = unclaimed_midi_row(
            "Launchpad Mini:Launchpad Mini MIDI 1",
            Some("Launchpad Mini:Launchpad Mini MIDI 1 Output"),
        );
        let parts: Vec<&str> = row.split('|').collect();
        assert_eq!(parts.len(), 8, "{row}");
        assert_eq!(parts[0], "");
        assert_eq!(parts[1], "Launchpad Mini:Launchpad Mini MIDI 1");
        assert_eq!(parts[2], "midi");
        assert_eq!(parts[3], "Launchpad Mini:Launchpad Mini MIDI 1");
        assert_eq!(parts[4], "Present");
        assert_eq!(parts[5], "off");
        assert_eq!(parts[6], "");
        assert_eq!(parts[7], "Launchpad Mini:Launchpad Mini MIDI 1 Output");
        let without = unclaimed_midi_row("Launchpad Mini:Launchpad Mini MIDI 1", None);
        assert_eq!(without.split('|').count(), 8);
        assert_eq!(without.split('|').nth(7), Some(""));
    }

    #[test]
    fn midi_send_builds_short_messages_and_refuses_non_output_organs() {
        use dj_midi::OutMessage;
        assert_eq!(
            midi_send_message("midi.ch2.note.60", 127),
            Ok(OutMessage::NoteOn {
                channel: 1,
                note: 60,
                value: 127
            })
        );
        assert_eq!(
            midi_send_message("midi.ch1.cc.20", 64),
            Ok(OutMessage::ControlChange {
                channel: 0,
                controller: 20,
                value: 64
            })
        );
        assert!(midi_send_message("midi.any.note.60", 127).is_err());
        assert!(midi_send_message("midi.ch1.pb", 64).is_err());
        assert!(midi_send_message("deck_a.play", 127).is_err());
    }
}
