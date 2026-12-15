//! Generic MIDI input: the transport every MIDI controller shares.
//!
//! Nothing here knows about the engine, actions or profiles. The crate enumerates input ports, opens one (by exact
//! name, or the only port whose name contains what the caller asked for) and turns the bytes the driver delivers into
//! [`MidiMessage`] values. The service (`apps/dj-controller`) turns those into `ControlEvent`s through the profile.
//!
//! - Requirements: DJP-CTRL-002, DJP-CTRL-004 (ADR-0006 п. 7, generic MIDI)
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use std::sync::mpsc::{self, Receiver};

use midir::{Ignore, MidiInput, MidiInputConnection};

/// One MIDI channel message, stripped of its status byte's channel nibble and nothing else.
///
/// The channel is 0-based here (`0..=15`), as it is in the wire byte; the organ spelling in a profile says `ch1` for
/// channel 0 (`dj_controller_core::midi::MidiOrgan`), which is what a person reads in a MIDI manual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiMessage {
    /// A note went down (`velocity` 1..=127).
    NoteOn { channel: u8, note: u8, velocity: u8 },
    /// A note went up; note-on with velocity 0 is reported as this too.
    NoteOff { channel: u8, note: u8 },
    /// A continuous controller changed.
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// The pitch wheel moved: signed 14-bit value, `-8192..=8191`, centre 0.
    PitchBend { channel: u8, value: i16 },
    /// A program change (a button on many controllers).
    ProgramChange { channel: u8, program: u8 },
}

/// Parses one MIDI message from the bytes a port delivered.
///
/// SysEx, system common/real-time and running-status-less junk answer `None`: a generic profile cannot bind them and
/// guessing what a byte meant is how the wrong button fires. A note-on with velocity 0 is a note-off, as the spec
/// says and as most keyboards send it.
pub fn parse(bytes: &[u8]) -> Option<MidiMessage> {
    let &status = bytes.first()?;
    let channel = status & 0x0f;
    match status & 0xf0 {
        0x80 => {
            let note = *bytes.get(1)? & 0x7f;
            Some(MidiMessage::NoteOff { channel, note })
        }
        0x90 => {
            let note = *bytes.get(1)? & 0x7f;
            let velocity = *bytes.get(2)? & 0x7f;
            if velocity == 0 {
                Some(MidiMessage::NoteOff { channel, note })
            } else {
                Some(MidiMessage::NoteOn {
                    channel,
                    note,
                    velocity,
                })
            }
        }
        0xb0 => {
            let controller = *bytes.get(1)? & 0x7f;
            let value = *bytes.get(2)? & 0x7f;
            Some(MidiMessage::ControlChange {
                channel,
                controller,
                value,
            })
        }
        0xe0 => {
            let low = *bytes.get(1)? & 0x7f;
            let high = *bytes.get(2)? & 0x7f;
            let raw = i16::from(low) | (i16::from(high) << 7);
            Some(MidiMessage::PitchBend {
                channel,
                value: raw - 8192,
            })
        }
        0xc0 => {
            let program = *bytes.get(1)? & 0x7f;
            Some(MidiMessage::ProgramChange { channel, program })
        }
        _ => None,
    }
}

/// Whether a port is ALSA's virtual "Midi Through" loopback rather than a controller.
///
/// It is always listed first, carries nothing a hand plays, and offering it meant the first row and the default
/// pick were a silent port: "Detect starts, but nothing reacts" (owner's report, 15.12).
#[must_use]
pub fn is_placeholder_port(name: &str) -> bool {
    name.to_lowercase().contains("midi through")
}

/// The port names this system exposes for MIDI input, in the order the system lists them.
///
/// The virtual "Midi Through" port is left out: a controller list with a silent first entry is how the default
/// choice landed on a port that never speaks.
pub fn input_ports() -> Result<Vec<String>, String> {
    let input =
        MidiInput::new("hauler-dj").map_err(|error| format!("MIDI is not available: {error}"))?;
    let ports = input.ports();
    Ok(ports
        .iter()
        .filter_map(|port| input.port_name(port).ok())
        .filter(|name| !is_placeholder_port(name))
        .collect())
}

/// The name of the port `wanted` picks among `ports`, or an error that says what is available.
///
/// Exact name first; then a unique substring match; ambiguity is an error rather than a coin toss.
pub fn pick_port(ports: &[String], wanted: Option<&str>) -> Result<String, String> {
    if ports.is_empty() {
        return Err("no MIDI input port is available".to_string());
    }
    let Some(wanted) = wanted.filter(|name| !name.trim().is_empty()) else {
        return Ok(ports[0].clone());
    };
    if let Some(exact) = ports.iter().find(|port| port.as_str() == wanted) {
        return Ok(exact.clone());
    }
    let matching: Vec<&String> = ports
        .iter()
        .filter(|port| port.to_lowercase().contains(&wanted.to_lowercase()))
        .collect();
    match matching.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!(
            "no MIDI input port matches {wanted:?}; available: {}",
            ports.join(", ")
        )),
        _ => Err(format!(
            "{wanted:?} matches several MIDI input ports ({}); name one exactly",
            matching
                .iter()
                .map(|port| port.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// One open MIDI input: the port's name and a channel of raw messages.
///
/// The connection must stay alive: dropping this value closes the port. Each message is delivered as the raw bytes
/// the driver gave; [`parse`] turns them into a [`MidiMessage`].
pub struct Input {
    name: String,
    receiver: Receiver<Vec<u8>>,
    _connection: MidiInputConnection<()>,
}

impl Input {
    /// The port this input was opened on.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Waits up to `timeout` for the next raw message.
    pub fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<Vec<u8>, mpsc::RecvTimeoutError> {
        self.receiver.recv_timeout(timeout)
    }
}

/// Opens the MIDI input `wanted` names (see [`pick_port`]); `None` opens the first available input.
pub fn open_input(wanted: Option<&str>) -> Result<Input, String> {
    let ports = input_ports()?;
    let name = pick_port(&ports, wanted)?;
    let mut input =
        MidiInput::new("hauler-dj").map_err(|error| format!("MIDI is not available: {error}"))?;
    input.ignore(Ignore::None);
    let ports_now = input.ports();
    let port = ports_now
        .iter()
        .find(|port| input.port_name(port).ok().as_deref() == Some(name.as_str()))
        .ok_or_else(|| {
            format!("the MIDI input port {name:?} disappeared before it could be opened")
        })?
        .clone();
    let (sender, receiver) = mpsc::channel::<Vec<u8>>();
    let connection = input
        .connect(
            &port,
            "hauler-dj-control",
            move |_stamp, message, _| {
                let _ = sender.send(message.to_vec());
            },
            (),
        )
        .map_err(|error| format!("the MIDI input port {name:?} could not be opened: {error}"))?;
    // Drop whatever the subscription delivered at once from before this hand took over: a key pressed while the
    // previous listener/service held the port was being reported by the next Detect as if it had just been touched
    // (owner's report, 15.12). The quiet window is short enough that a live press after the click is never lost.
    let hard_stop = std::time::Instant::now() + std::time::Duration::from_millis(600);
    loop {
        let now = std::time::Instant::now();
        if now >= hard_stop {
            break;
        }
        let wait = std::time::Duration::from_millis(150).min(hard_stop - now);
        if receiver.recv_timeout(wait).is_err() {
            break;
        }
    }
    Ok(Input {
        name,
        receiver,
        _connection: connection,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_on_and_note_off_carry_their_channel_and_note() {
        assert_eq!(
            parse(&[0x90, 60, 100]),
            Some(MidiMessage::NoteOn {
                channel: 0,
                note: 60,
                velocity: 100
            })
        );
        assert_eq!(
            parse(&[0x8f, 61, 0]),
            Some(MidiMessage::NoteOff {
                channel: 15,
                note: 61
            })
        );
    }

    #[test]
    fn note_on_with_velocity_zero_is_a_release() {
        assert_eq!(
            parse(&[0x92, 36, 0]),
            Some(MidiMessage::NoteOff {
                channel: 2,
                note: 36
            })
        );
    }

    #[test]
    fn control_change_reads_controller_and_value() {
        assert_eq!(
            parse(&[0xb1, 7, 127]),
            Some(MidiMessage::ControlChange {
                channel: 1,
                controller: 7,
                value: 127
            })
        );
    }

    #[test]
    fn pitch_bend_is_signed_14_bit_around_zero() {
        assert_eq!(
            parse(&[0xe0, 0, 64]),
            Some(MidiMessage::PitchBend {
                channel: 0,
                value: 0
            })
        );
        assert_eq!(
            parse(&[0xe0, 0x7f, 0x7f]),
            Some(MidiMessage::PitchBend {
                channel: 0,
                value: 8191
            })
        );
        assert_eq!(
            parse(&[0xe0, 0, 0]),
            Some(MidiMessage::PitchBend {
                channel: 0,
                value: -8192
            })
        );
    }

    #[test]
    fn program_change_is_a_button() {
        assert_eq!(
            parse(&[0xc3, 5]),
            Some(MidiMessage::ProgramChange {
                channel: 3,
                program: 5
            })
        );
    }

    #[test]
    fn sysex_system_and_short_messages_are_refused() {
        assert_eq!(parse(&[0xf0, 0x7e, 0x7f, 0xf7]), None);
        assert_eq!(parse(&[0xf8]), None);
        assert_eq!(parse(&[0x90]), None);
        assert_eq!(parse(&[0xb0, 7]), None);
        assert_eq!(parse(&[]), None);
    }

    #[test]
    fn the_virtual_midi_through_port_is_recognised_as_placeholder() {
        assert!(is_placeholder_port("Midi Through:Midi Through Port-0 14:0"));
        assert!(!is_placeholder_port(
            "Launchpad Mini:Launchpad Mini MIDI 1 24:0"
        ));
    }

    #[test]
    fn a_port_is_picked_by_exact_name_then_by_unique_substring() {
        let ports = vec![
            "Midi Through:Midi Through Port-0".to_string(),
            "Novation Launch Control XL MIDI 1".to_string(),
        ];
        assert_eq!(
            pick_port(&ports, None),
            Ok("Midi Through:Midi Through Port-0".to_string())
        );
        assert_eq!(
            pick_port(&ports, Some("Novation Launch Control XL MIDI 1")),
            Ok("Novation Launch Control XL MIDI 1".to_string())
        );
        assert_eq!(
            pick_port(&ports, Some("launch control")),
            Ok("Novation Launch Control XL MIDI 1".to_string())
        );
        assert!(pick_port(&ports, Some("nothing like it")).is_err());
        assert!(pick_port(&[], None).is_err());
    }

    #[test]
    fn an_ambiguous_substring_is_refused_not_guessed() {
        let ports = vec![
            "Controller A MIDI 1".to_string(),
            "Controller B MIDI 1".to_string(),
        ];
        let error = pick_port(&ports, Some("Controller")).unwrap_or_else(|why| why);
        assert!(error.contains("several"), "{error}");
    }
}
