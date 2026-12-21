//! Generic MIDI input and output: the transport every MIDI controller shares.
//!
//! Nothing here knows about the engine, actions or profiles. The crate enumerates input and output ports, opens one
//! (by exact name, or the only port whose name contains what the caller asked for), turns the bytes the driver
//! delivers into [`MidiMessage`] values and encodes [`OutMessage`] values for the device. The service
//! (`apps/dj-controller`) turns inputs into `ControlEvent`s through the profile and sends lights to the paired output.
//!
//! System messages are here too (DJP-SYNC-006): a MIDI clock, transport start/continue/stop and a song position
//! pointer. Profiles ignore them; the engine's clock bridge is what reads and writes them.
//!
//! Input and output of one controller are two ports with the same name on most MIDI backends; [`paired_output`]
//! joins them into one controller row, never guessing across two candidates.
//!
//! - Requirements: DJP-CTRL-002, DJP-CTRL-004 (ADR-0006 п. 7, generic MIDI)
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use std::sync::mpsc::{self, Receiver};

pub mod clock;

pub use clock::{ClockBridge, ClockReport, ClockState};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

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
    /// A MIDI clock tick (24 per quarter note).
    Clock,
    /// Transport start: the song position is 0.
    Start,
    /// Transport continue from the held or positioned place.
    Continue,
    /// Transport stop.
    Stop,
    /// Song position in sixteenth notes since the song start (`0..=16383`).
    SongPosition { position: u16 },
}

/// One MIDI message sent back to a controller, usually lighting an LED or moving a motor.
///
/// The channel is 0-based here (`0..=15`), as it is in the wire byte; a profile spells it `ch1`…`ch16`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutMessage {
    /// A note went down; `value` is velocity (`1..=127`; 0 is the common dark value).
    NoteOn { channel: u8, note: u8, value: u8 },
    /// A note went up.
    NoteOff { channel: u8, note: u8 },
    /// A continuous controller changed (the usual way to set an LED level).
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// The pitch wheel moved: signed 14-bit value, `-8192..=8191`, centre 0.
    PitchBend { channel: u8, value: i16 },
    /// A complete SysEx message (F0 ... F7), for RGB pads and other long LED messages.
    SysEx(Vec<u8>),
    /// A MIDI clock tick (24 per quarter note).
    Clock,
    /// Transport start: the song position is 0.
    Start,
    /// Transport continue from the held or positioned place.
    Continue,
    /// Transport stop.
    Stop,
    /// Song position in sixteenth notes since the song start (`0..=16383`).
    SongPosition { position: u16 },
}

impl OutMessage {
    /// The bytes this message puts on the wire: three for short channel messages, the whole
    /// sequence for SysEx.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::NoteOn {
                channel,
                note,
                value,
            } => vec![0x90 | (channel & 0x0f), note & 0x7f, value & 0x7f],
            Self::NoteOff { channel, note } => vec![0x80 | (channel & 0x0f), note & 0x7f, 0],
            Self::ControlChange {
                channel,
                controller,
                value,
            } => vec![0xb0 | (channel & 0x0f), controller & 0x7f, value & 0x7f],
            Self::PitchBend { channel, value } => {
                let raw = i32::from((*value).clamp(-8192, 8191)) + 8192;
                vec![
                    0xe0 | (channel & 0x0f),
                    (raw & 0x7f) as u8,
                    ((raw >> 7) & 0x7f) as u8,
                ]
            }
            Self::SysEx(bytes) => bytes.clone(),
            Self::Clock => vec![0xf8],
            Self::Start => vec![0xfa],
            Self::Continue => vec![0xfb],
            Self::Stop => vec![0xfc],
            Self::SongPosition { position } => {
                let value = (*position).min(0x3fff);
                vec![0xf2, (value & 0x7f) as u8, ((value >> 7) & 0x7f) as u8]
            }
        }
    }
}

/// Parses one MIDI message from the bytes a port delivered.
///
/// SysEx and the other system messages answer `None` here (clock, transport and song position have their own
/// variants; system exclusive and song select are not ours), and running-status-less junk answers `None`: a
/// generic profile cannot bind them and guessing what a byte meant is how the wrong button fires. A note-on with
/// velocity 0 is a note-off, as the spec says and as most keyboards send it.
pub fn parse(bytes: &[u8]) -> Option<MidiMessage> {
    let &status = bytes.first()?;
    let channel = status & 0x0f;
    match status {
        0xf2 => {
            // Song Position Pointer: 14 bits, least significant seven first.
            let low = *bytes.get(1)? & 0x7f;
            let high = *bytes.get(2)? & 0x7f;
            return Some(MidiMessage::SongPosition {
                position: u16::from(low) | (u16::from(high) << 7),
            });
        }
        0xf8 => return Some(MidiMessage::Clock),
        0xfa => return Some(MidiMessage::Start),
        0xfb => return Some(MidiMessage::Continue),
        0xfc => return Some(MidiMessage::Stop),
        _ => {}
    }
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

/// The port names this system exposes for MIDI output, in the order the system lists them.
///
/// The virtual "Midi Through" port is left out for the same reason as on input: it is not a controller.
pub fn output_ports() -> Result<Vec<String>, String> {
    let output =
        MidiOutput::new("hauler-dj").map_err(|error| format!("MIDI is not available: {error}"))?;
    let ports = output.ports();
    Ok(ports
        .iter()
        .filter_map(|port| output.port_name(port).ok())
        .filter(|name| !is_placeholder_port(name))
        .collect())
}

/// The spelling of a port name with direction words removed, for pairing input and output of one controller.
fn port_key(name: &str) -> String {
    name.split_whitespace()
        .filter(|word| {
            !matches!(
                word.to_lowercase().as_str(),
                "in" | "out" | "input" | "output"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The output port that belongs to an input port, if the system exposes one for the same controller.
///
/// Exact name first (the usual case on ALSA: one port carries both directions), then a unique match after removing
/// direction words. Two candidates are not a coin toss: the controller then runs without lights and the caller says
/// why.
#[must_use]
pub fn paired_output(input_name: &str, outputs: &[String]) -> Option<String> {
    if let Some(exact) = outputs.iter().find(|output| output.as_str() == input_name) {
        return Some(exact.clone());
    }
    let wanted = port_key(input_name);
    if wanted.is_empty() {
        return None;
    }
    let matching: Vec<&String> = outputs
        .iter()
        .filter(|output| port_key(output) == wanted)
        .collect();
    match matching.as_slice() {
        [one] => Some((*one).clone()),
        _ => None,
    }
}

/// The name of the port `wanted` picks among `ports`, or an error that says what is available.
///
/// Exact name first; then a unique substring match; ambiguity is an error rather than a coin toss.
pub fn pick_port(ports: &[String], wanted: Option<&str>) -> Result<String, String> {
    pick_named_port(ports, wanted, "input")
}

/// The output-side twin of [`pick_port`], with errors that say "output" rather than "input".
pub fn pick_output_port(ports: &[String], wanted: Option<&str>) -> Result<String, String> {
    pick_named_port(ports, wanted, "output")
}

fn pick_named_port(
    ports: &[String],
    wanted: Option<&str>,
    direction: &str,
) -> Result<String, String> {
    if ports.is_empty() {
        return Err(format!("no MIDI {direction} port is available"));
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
            "no MIDI {direction} port matches {wanted:?}; available: {}",
            ports.join(", ")
        )),
        _ => Err(format!(
            "{wanted:?} matches several MIDI {direction} ports ({}); name one exactly",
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

/// One open MIDI output: the port's name and the connection that must stay alive.
pub struct Output {
    name: String,
    connection: MidiOutputConnection,
}

impl Output {
    /// The port this output was opened on.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Sends one short MIDI message to the device.
    pub fn send(&mut self, message: OutMessage) -> Result<(), String> {
        self.connection.send(&message.encode()).map_err(|error| {
            format!(
                "the MIDI output port {:?} did not take the message: {error}",
                self.name
            )
        })
    }
}

/// Opens the MIDI output `wanted` names (see [`pick_port`]); `None` opens the first available output.
pub fn open_output(wanted: Option<&str>) -> Result<Output, String> {
    let ports = output_ports()?;
    let name = pick_output_port(&ports, wanted)?;
    open_output_named(&name)
}

/// Opens the output port that belongs to this input port (see [`paired_output`]).
///
/// Falls back to the ordinary "exact name, then unique substring" pick only when there is no pair, so `--port
/// <input>` works on backends where the output is named differently; an ambiguous or missing port is still an error.
pub fn open_output_for_input(input_name: &str) -> Result<Output, String> {
    let outputs = output_ports()?;
    if let Some(paired) = paired_output(input_name, &outputs) {
        return open_output_named(&paired);
    }
    let name = pick_output_port(&outputs, Some(input_name))?;
    open_output_named(&name)
}

fn open_output_named(name: &str) -> Result<Output, String> {
    let output =
        MidiOutput::new("hauler-dj").map_err(|error| format!("MIDI is not available: {error}"))?;
    let port = output
        .ports()
        .into_iter()
        .find(|port| output.port_name(port).ok().as_deref() == Some(name))
        .ok_or_else(|| {
            format!("the MIDI output port {name:?} disappeared before it could be opened")
        })?;
    let connection = output
        .connect(&port, "hauler-dj-control")
        .map_err(|error| format!("the MIDI output port {name:?} could not be opened: {error}"))?;
    Ok(Output {
        name: name.to_string(),
        connection,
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
    fn sysex_unknown_system_and_short_messages_are_refused() {
        assert_eq!(parse(&[0xf0, 0x7e, 0x7f, 0xf7]), None);
        assert_eq!(parse(&[0xf3]), None);
        assert_eq!(parse(&[0x90]), None);
        assert_eq!(parse(&[0xb0, 7]), None);
        assert_eq!(parse(&[]), None);
    }

    #[test]
    fn real_time_transport_messages_parse_and_encode() {
        assert_eq!(parse(&[0xf8]), Some(MidiMessage::Clock));
        assert_eq!(parse(&[0xfa]), Some(MidiMessage::Start));
        assert_eq!(parse(&[0xfb]), Some(MidiMessage::Continue));
        assert_eq!(parse(&[0xfc]), Some(MidiMessage::Stop));
        assert_eq!(OutMessage::Clock.encode(), vec![0xf8]);
        assert_eq!(OutMessage::Start.encode(), vec![0xfa]);
        assert_eq!(OutMessage::Continue.encode(), vec![0xfb]);
        assert_eq!(OutMessage::Stop.encode(), vec![0xfc]);
    }

    #[test]
    fn song_position_is_a_fourteen_bit_sixteenth_count() {
        assert_eq!(
            parse(&[0xf2, 0x00, 0x00]),
            Some(MidiMessage::SongPosition { position: 0 })
        );
        assert_eq!(
            parse(&[0xf2, 0x7f, 0x00]),
            Some(MidiMessage::SongPosition { position: 127 })
        );
        assert_eq!(
            parse(&[0xf2, 0x00, 0x01]),
            Some(MidiMessage::SongPosition { position: 128 })
        );
        assert_eq!(
            parse(&[0xf2, 0x7f, 0x7f]),
            Some(MidiMessage::SongPosition { position: 16383 })
        );
        assert_eq!(parse(&[0xf2, 0x7f]), None);
        assert_eq!(
            OutMessage::SongPosition { position: 0x3fff }.encode(),
            vec![0xf2, 0x7f, 0x7f]
        );
        assert_eq!(
            OutMessage::SongPosition { position: 128 }.encode(),
            vec![0xf2, 0x00, 0x01]
        );
        // Out of range is clamped, never spilling into the status byte.
        assert_eq!(
            OutMessage::SongPosition { position: 0xffff }.encode(),
            vec![0xf2, 0x7f, 0x7f]
        );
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
    fn outgoing_messages_encode_to_the_three_wire_bytes() {
        assert_eq!(
            OutMessage::NoteOn {
                channel: 2,
                note: 60,
                value: 127
            }
            .encode(),
            vec![0x92, 60, 127]
        );
        assert_eq!(
            OutMessage::NoteOff {
                channel: 15,
                note: 60
            }
            .encode(),
            vec![0x8f, 60, 0]
        );
        assert_eq!(
            OutMessage::ControlChange {
                channel: 1,
                controller: 7,
                value: 64
            }
            .encode(),
            vec![0xb1, 7, 64]
        );
        assert_eq!(
            OutMessage::PitchBend {
                channel: 0,
                value: 0
            }
            .encode(),
            vec![0xe0, 0, 64]
        );
        assert_eq!(
            OutMessage::PitchBend {
                channel: 0,
                value: 8191
            }
            .encode(),
            vec![0xe0, 0x7f, 0x7f]
        );
        assert_eq!(
            OutMessage::PitchBend {
                channel: 0,
                value: -8192
            }
            .encode(),
            vec![0xe0, 0, 0]
        );
        assert_eq!(
            OutMessage::SysEx(vec![0xf0, 0x00, 0x20, 0x29, 0xf7]).encode(),
            vec![0xf0, 0x00, 0x20, 0x29, 0xf7]
        );
    }

    #[test]
    fn an_input_is_paired_with_the_output_of_the_same_controller() {
        let outputs = vec![
            "Controller A MIDI 1".to_string(),
            "Novation Launch Control XL MIDI 1 Output".to_string(),
            "Midi Through:Midi Through Port-0".to_string(),
        ];
        assert_eq!(
            paired_output("Novation Launch Control XL MIDI 1 Input", &outputs),
            Some("Novation Launch Control XL MIDI 1 Output".to_string())
        );
        assert_eq!(
            paired_output("Controller A MIDI 1", &outputs),
            Some("Controller A MIDI 1".to_string())
        );
        assert_eq!(paired_output("Unknown Controller MIDI 1", &outputs), None);
        // Two candidates that normalize to the same key are not guessed.
        let ambiguous = vec![
            "Controller A Input".to_string(),
            "Controller A Output".to_string(),
        ];
        assert_eq!(paired_output("Controller A MIDI 1", &ambiguous), None);
    }

    #[test]
    fn output_ports_are_picked_with_an_output_word_in_the_error() {
        let ports = vec!["Controller A MIDI 1 Output".to_string()];
        assert_eq!(
            pick_output_port(&ports, Some("Controller A")),
            Ok("Controller A MIDI 1 Output".to_string())
        );
        let error = pick_output_port(&ports, Some("nothing")).unwrap_or_else(|why| why);
        assert!(error.contains("output"), "{error}");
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
