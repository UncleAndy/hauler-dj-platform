//! Native Instruments Traktor Kontrol F1.
//!
//! Written from `docs/hardware/f1/protocol-notes.md` and nothing else. The input report `0x01` is a 22-byte full
//! snapshot of every organ, sent whenever anything changed; the output report `0x80` is an 81-byte snapshot of the
//! whole lighting (RGB pads, 7-segment indicators, button brightness).
//!
//! The driver says what it saw with neutral names (`f1.grid1`, `f1.knob1`, …): which deck a pad means is a decision
//! for the service, not a fact about the device. Buttons are edges — a press and a release are two events; the
//! analog organs report a level on change.
//!
//! - Requirements: DJP-CTRL-001, DJP-CTRL-002 (mapping lives in the service)
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod lights;

use dj_controller_core::{ControlEvent, Driver};

/// USB vendor id.
pub const VENDOR: u16 = 0x17cc;
/// USB product id.
pub const PRODUCT: u16 = 0x1120;
/// The name the kernel reports.
pub const NAME: &str = "Traktor Kontrol F1";

/// The input report: full snapshot of every organ.
pub const REPORT_INPUT: u8 = 0x01;
/// The output report: full snapshot of every light.
pub const REPORT_LIGHTS: u8 = 0x80;

/// The input report's length in bytes.
const INPUT_LEN: usize = 22;

/// One button of the device: where its bit lives and what the driver calls it.
///
/// The bit numbers and the names are the protocol notes' (`grid_1`… `grid_16` are the pads in the order the panel
/// prints them; the rest are the button group). All of them are confirmed on the living unit (28.11).
pub const BUTTONS: &[(u8, u8, &str)] = &[
    (1, 0x01, "f1.grid8"),
    (1, 0x02, "f1.grid7"),
    (1, 0x04, "f1.grid6"),
    (1, 0x08, "f1.grid5"),
    (1, 0x10, "f1.grid4"),
    (1, 0x20, "f1.grid3"),
    (1, 0x40, "f1.grid2"),
    (1, 0x80, "f1.grid1"),
    (2, 0x01, "f1.grid16"),
    (2, 0x02, "f1.grid15"),
    (2, 0x04, "f1.grid14"),
    (2, 0x08, "f1.grid13"),
    (2, 0x10, "f1.grid12"),
    (2, 0x20, "f1.grid11"),
    (2, 0x40, "f1.grid10"),
    (2, 0x80, "f1.grid9"),
    (3, 0x04, "f1.select_push"),
    (3, 0x08, "f1.browse"),
    (3, 0x10, "f1.size"),
    (3, 0x20, "f1.type"),
    (3, 0x40, "f1.reverse"),
    (3, 0x80, "f1.shift"),
    (4, 0x02, "f1.capture"),
    (4, 0x04, "f1.quant"),
    (4, 0x08, "f1.sync"),
    (4, 0x10, "f1.play4"),
    (4, 0x20, "f1.play3"),
    (4, 0x40, "f1.play2"),
    (4, 0x80, "f1.play1"),
];

/// Where each pair of analog bytes starts, in the report: knobs at 6/8/10/12, faders at 14/16/18/20.
pub const ANALOG: &[(usize, &str)] = &[
    (6, "f1.knob1"),
    (8, "f1.knob2"),
    (10, "f1.knob3"),
    (12, "f1.knob4"),
    (14, "f1.fader1"),
    (16, "f1.fader2"),
    (18, "f1.fader3"),
    (20, "f1.fader4"),
];

/// The relative encoder's place in the report.
pub const ENCODER_AT: usize = 5;

/// The device, as a driver sees it.
///
/// The driver remembers what it last said so the door stays shut on repeats: buttons go out as presses and releases,
/// and an analog organ whose value did not move does not fill the log with the same level.
#[derive(Debug, Clone, Default)]
pub struct F1 {
    /// Whether the first snapshot was taken. The first report teaches the rest: the panel was just plugged in, every
    /// position is "new" to a driver with an empty memory, and answering with a wall of events would turn a warm
    /// panel into a burst of commands on startup (the same rule the tempo fader's first reading follows).
    learned: bool,
    last_word: u32,
    last_analog: [u16; 8],
    /// The encoder's last reported position. The byte is a **position**, not a step: a live turn walked
    /// `-22, -21, …, -12` and then back `-13, …, -41`. Read as a step it meant "turn down" for as long as the counter
    /// stayed negative, and the direction flipped only when it crossed zero (owner's report, 29.11). The step is the
    /// difference between two reports, in wrapping arithmetic — the field is one signed byte wide.
    encoder_position: i8,
}

impl F1 {
    /// A driver that has seen nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets what it saw, for a device that was unplugged and plugged back in.
    /// Whether a key is down **now**, not whether it just changed.
    ///
    /// `feed` answers changes; the first report only teaches, so a key already held when the program opens the panel is
    /// invisible as an event. Detect needs the level itself: the DJ presses Shift first and touches the key after
    /// (owner's report, 29.11: a shifted press was still detected as a plain one).
    pub fn is_down(&self, control: &str) -> Option<bool> {
        if !self.learned {
            return None;
        }
        for &(byte, mask, name) in BUTTONS {
            if name == control {
                let bit = u32::from(mask) << (8 * u32::from(byte - 1));
                return Some(self.last_word & bit != 0);
            }
        }
        None
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

impl Driver for F1 {
    fn name(&self) -> &'static str {
        "f1"
    }

    fn feed(&mut self, report: &[u8]) -> Vec<ControlEvent> {
        if report.len() < INPUT_LEN || report[0] != REPORT_INPUT {
            // A report of another shape is understood by nobody: answering with guesses would put a command on the
            // wrong control, and a DJ would find out on stage.
            return Vec::new();
        }
        // The button word is the four bytes after the report id, little-endian: every button is a bit in it.
        let word = u32::from(report[1])
            | (u32::from(report[2]) << 8)
            | (u32::from(report[3]) << 16)
            | (u32::from(report[4]) << 24);
        // The first snapshot only teaches: it cannot call the panel's current state a change, because a driver fresh
        // from `new()` has nothing to compare it with.
        if !self.learned {
            self.learned = true;
            self.last_word = word;
            for (index, &(at, _)) in ANALOG.iter().enumerate() {
                self.last_analog[index] = u16::from(report[at]) | (u16::from(report[at + 1]) << 8);
            }
            self.encoder_position = report[ENCODER_AT] as i8;
            return Vec::new();
        }
        let mut events = Vec::with_capacity(16);
        let changed = word ^ self.last_word;
        for &(byte, mask, name) in BUTTONS {
            let bit = u32::from(mask) << (8 * u32::from(byte - 1));
            if changed & bit != 0 {
                events.push(ControlEvent::button(name, word & bit != 0));
            }
        }
        self.last_word = word;

        // A turn is the change of the encoder's position since the previous report. Nothing changes while the hand is
        // still, so a resting encoder sends nothing at all.
        let encoder = report[ENCODER_AT] as i8;
        let step = encoder.wrapping_sub(self.encoder_position);
        self.encoder_position = encoder;
        if step != 0 {
            events.push(ControlEvent::level("f1.encoder", f32::from(step)));
        }

        // The knobs and faders are twelve bits in a sixteen-bit field, little-endian; the level is the share of the
        // full scale, so a knob at rest (about 2048) reads near 0.5.
        for (index, &(at, name)) in ANALOG.iter().enumerate() {
            let raw = u16::from(report[at]) | (u16::from(report[at + 1]) << 8);
            if raw != self.last_analog[index] {
                self.last_analog[index] = raw;
                events.push(ControlEvent::level(name, f32::from(raw) / 4095.0));
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(body: &[u8]) -> Vec<u8> {
        let mut report = vec![0_u8; INPUT_LEN];
        report[0] = REPORT_INPUT;
        report[1..1 + body.len()].copy_from_slice(body);
        report
    }

    /// The panel's rest snapshot, as the unit really sent it (28.11): knobs near their centre, faders near zero.
    const REST: [u8; 22] = [
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8f, 0x08, 0xc2, 0x07, 0xdc, 0x07, 0xa7, 0x07, 0x3e,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    /// The same snapshot with one pad (grid_6, byte 1 mask 0x04) pressed.
    const PAD6: [u8; 22] = [
        0x01, 0x04, 0x00, 0x00, 0x00, 0x00, 0x8f, 0x08, 0xc2, 0x07, 0xdc, 0x07, 0xa7, 0x07, 0x3e,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    #[test]
    fn a_short_report_or_a_foreign_one_is_not_guessed() {
        let mut driver = F1::new();
        assert!(driver.feed(&[]).is_empty());
        assert!(driver.feed(&[REPORT_INPUT, 0]).is_empty());
        assert!(
            driver
                .feed(&[
                    0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
                ])
                .is_empty()
        );
    }

    #[test]
    fn a_pressed_pad_is_a_press_and_the_rest_is_silent() {
        let mut driver = F1::new();
        // The first snapshot teaches the rest: nothing pressed, the knobs near their centre.
        assert!(driver.feed(&REST).is_empty());
        // grid_6 (byte 1, mask 0x04).
        let events = driver.feed(&PAD6);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].control, "f1.grid6");
        assert!((events[0].value - 1.0).abs() < f32::EPSILON);
        // The same pad again: no repeat.
        assert!(driver.feed(&PAD6).is_empty());
        // The release is a separate event carrying zero.
        let events = driver.feed(&REST);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].control, "f1.grid6");
        assert!(events[0].value.abs() < f32::EPSILON);
    }

    #[test]
    fn the_button_group_reads_from_the_notes_bit_masks() {
        let mut driver = F1::new();
        let _ = driver.feed(&input(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff,
        ]));
        // One report with every button's bit set: the driver must name them all.
        let all_down = input(&[
            0xff, 0xff, 0xff, 0xff, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff,
        ]);
        let events = driver.feed(&all_down);
        let names: Vec<&str> = events.iter().map(|event| event.control.as_str()).collect();
        for &(_, _, name) in BUTTONS {
            assert!(names.contains(&name), "{name} missing from {names:?}");
        }
        assert_eq!(
            events.len(),
            BUTTONS.len(),
            "the unset bits (bytes 3/4 bit 0, byte 3 bits 0-1) name nothing"
        );
    }

    #[test]
    fn a_knob_moves_and_reports_its_level() {
        let mut driver = F1::new();
        // The first snapshot teaches the knob's rest position (2048 = 0x0800).
        assert!(
            driver
                .feed(&input(&[
                    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                    0x00, 0x00, 0x00, 0x00
                ]))
                .is_empty()
        );
        // knob1 goes from 2048 (0x0800) to 4092 (0x0ffc): the level is ~0.999.
        let events = driver.feed(&input(&[
            0x00, 0x00, 0x00, 0x00, 0x00, 0xfc, 0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00,
        ]));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].control, "f1.knob1");
        assert!((events[0].value - 4092.0 / 4095.0).abs() < 1e-6);
    }

    #[test]
    fn the_encoder_carries_its_step_and_direction() {
        fn report(encoder: u8) -> Vec<u8> {
            let mut bytes = [0_u8; 19];
            bytes[ENCODER_AT - 1] = encoder;
            input(&bytes).to_vec()
        }
        let mut driver = F1::new();
        // The first report teaches the position and says nothing.
        assert!(driver.feed(&report(0)).is_empty());
        // Three detents one way: the step is three rows that way.
        let events = driver.feed(&report(3));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].control, "f1.encoder");
        assert!((events[0].value - 3.0).abs() < f32::EPSILON);
        // The byte stays put while the hand does: nothing to send.
        assert!(driver.feed(&report(3)).is_empty());
        // Back two detents: the step is the difference, and it is negative.
        let events = driver.feed(&report(1));
        assert_eq!(events.len(), 1);
        assert!(
            (events[0].value + 2.0).abs() < f32::EPSILON,
            "minus two rows: {}",
            events[0].value
        );
        // A position is one signed byte: it wraps, and the step across the wrap is still one detent.
        let _ = driver.feed(&report(127));
        let events = driver.feed(&report(-128_i8 as u8));
        assert_eq!(events.len(), 1);
        assert!(
            (events[0].value - 1.0).abs() < f32::EPSILON,
            "one row across the wrap: {}",
            events[0].value
        );
    }

    #[test]
    fn a_reconnect_starts_the_driver_over() {
        let mut driver = F1::new();
        assert!(driver.feed(&REST).is_empty());
        assert_eq!(
            driver.feed(&PAD6).len(),
            1,
            "the press before the reset is a real event"
        );
        driver.reset();
        // After the reset the first snapshot only teaches again…
        assert!(driver.feed(&PAD6).is_empty());
        // …and the release of the held pad is a real event.
        let events = driver.feed(&REST);
        assert_eq!(events.len(), 1);
        assert!(events[0].value.abs() < f32::EPSILON);
    }

    #[test]
    fn a_held_key_can_be_asked_about_without_a_change() {
        // The DJ holds Shift before the listener opens the panel: no event will ever announce it, so the level itself
        // has to be readable.
        let mut driver = F1::new();
        // Shift is the third button byte's top bit, grid_1 the first one's (the notes' bit masks).
        let held = input(&[0x00, 0x00, 0x80]);
        assert!(driver.feed(&held).is_empty(), "the first snapshot teaches");
        assert_eq!(
            driver.is_down("f1.shift"),
            Some(true),
            "the held Shift is invisible"
        );
        assert_eq!(
            driver.is_down("f1.grid1"),
            Some(false),
            "an untouched key is down"
        );
        let touched = input(&[0x80, 0x00, 0x80]);
        let events = driver.feed(&touched);
        assert!(
            events.iter().any(|event| event.control == "f1.grid1"),
            "the touched key announced nothing: {events:?}"
        );
        let released = input(&[0x80, 0x00, 0x00]);
        let _ = driver.feed(&released);
        assert_eq!(
            driver.is_down("f1.shift"),
            Some(false),
            "the released Shift is still down"
        );
    }

    #[test]
    fn the_real_snapshots_of_the_unit_decode_to_the_notes_controls() {
        // One snapshot per button of the group, from the owner's capture (28.11, `hidraw8-192339.bin`): the knobs
        // stayed where they were, the button byte changed alone.
        let sync = [
            0x01, 0x00, 0x00, 0x00, 0x08, 0x00, 0xf3, 0x07, 0xc8, 0x07, 0xdb, 0x07, 0xd6, 0x07,
            0x03, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
        ];
        let capture = [
            0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0xf3, 0x07, 0xc8, 0x07, 0xdb, 0x07, 0xd6, 0x07,
            0x03, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
        ];
        let shift = [
            0x01, 0x00, 0x00, 0x80, 0x00, 0x00, 0xf3, 0x07, 0xc8, 0x07, 0xdb, 0x07, 0xd6, 0x07,
            0x03, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00,
        ];
        let mut driver = F1::new();
        assert!(driver.feed(&shift).is_empty(), "the first snapshot teaches");
        let events = driver.feed(&sync);
        let names: Vec<&str> = events.iter().map(|event| event.control.as_str()).collect();
        assert!(names.contains(&"f1.sync"), "{names:?}");
        assert!(
            names.contains(&"f1.shift"),
            "the shift bit is held across the snapshots: {names:?}"
        );
        let events = driver.feed(&capture);
        let names: Vec<&str> = events.iter().map(|event| event.control.as_str()).collect();
        assert!(names.contains(&"f1.capture"), "{names:?}");
        assert!(
            names.contains(&"f1.sync"),
            "the release of the sync button rides the same report: {names:?}"
        );
    }

    #[test]
    fn the_real_rest_snapshot_from_the_unit_says_nothing() {
        // The first report of the owner's capture (28.11): the panel at rest, knobs near their centre, faders near 0.
        let mut driver = F1::new();
        assert!(
            driver.feed(&REST).is_empty(),
            "the rest of a warm panel is quiet"
        );
    }
}
