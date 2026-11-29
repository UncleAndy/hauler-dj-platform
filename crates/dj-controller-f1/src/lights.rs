//! The output report `0x80`: one 81-byte snapshot of the whole lighting.
//!
//! Facts from `docs/hardware/f1/protocol-notes.md` (public-source, not yet sent to a unit): 16 pads with three bytes
//! each in the order blue, red, green (0…0x7f), two 7-segment indicators (a segment is `0x40` on, `0x00` off), and
//! brightness bytes for the button group and the play keys.

use super::REPORT_LIGHTS;

/// The output report's length in bytes.
pub const LIGHTS_LEN: usize = 81;

/// Where the first pad's three colour bytes start.
const PADS_AT: usize = 25;

/// Where the first 7-segment indicator's bytes start (right, then left).
const SEGMENTS_AT: usize = 1;
const SEGMENTS_LEFT_AT: usize = 9;

/// Where the button group's brightness bytes start: browse, size, type, reverse, shift, capture, quant, sync.
const BUTTONS_AT: usize = 17;

/// Where the play keys' brightness bytes start: play_4_1, play_4_2, play_3_1, play_3_2, play_2_1, play_2_2, play_1_1,
/// play_1_2.
const PLAYS_AT: usize = 73;

/// The value a lit 7-segment element wears; `0x00` is the dark one.
pub const SEGMENT_ON: u8 = 0x40;

/// An RGB colour for one pad: every component is 0…0x7f (the device's range).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb {
    /// Red component, 0…0x7f.
    pub red: u8,
    /// Green component, 0…0x7f.
    pub green: u8,
    /// Blue component, 0…0x7f.
    pub blue: u8,
}

/// A colour, clamped into the 7-bit range this panel answers.
///
/// Some documentation says HID takes 0…255 and the panel scales down, but on this unit a component above 0x7f does not
/// dim the key — it puts the pad out (owner's probe, 29.11: the two pads at full white went dark while the rest lit).
/// Mixxx's own script clamps to 0x7f for the same reason, so the ceiling stays here.
impl Rgb {
    /// A colour with every component in range.
    #[must_use]
    pub fn new(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red: red.min(0x7f),
            green: green.min(0x7f),
            blue: blue.min(0x7f),
        }
    }

    /// The three bytes go out in the device's order: **blue, red, green**.
    #[must_use]
    pub fn bytes_bgr(self) -> [u8; 3] {
        [self.blue, self.red, self.green]
    }
}

/// A fresh, all-dark output report.
///
/// The panel takes a full snapshot, so a change is made by setting a few bytes and sending the whole packet.
#[must_use]
pub fn lights_packet() -> [u8; LIGHTS_LEN] {
    let mut packet = [0_u8; LIGHTS_LEN];
    packet[0] = REPORT_LIGHTS;
    packet
}

/// The colour of one pad (numbered 1..=16 as the panel prints them).
///
/// The pad index comes from the input report's `grid_N` — the same numbering the notes give. Clamping is the
/// caller's job and `Rgb::new` already did it.
pub fn paint_pad(packet: &mut [u8; LIGHTS_LEN], pad: usize, colour: Rgb) {
    if !(1..=16).contains(&pad) {
        return;
    }
    let start = PADS_AT + 3 * (pad - 1);
    if start + 3 > LIGHTS_LEN {
        return;
    }
    let bytes = colour.bytes_bgr();
    packet[start] = bytes[0];
    packet[start + 1] = bytes[1];
    packet[start + 2] = bytes[2];
}

/// One of the two 7-segment indicators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment {
    /// The right indicator (the units).
    Right,
    /// The left indicator (the tens).
    Left,
}

/// Paints one 7-segment indicator: the decimal point and the seven segments, each lit or dark.
pub fn paint_segment(packet: &mut [u8; LIGHTS_LEN], which: Segment, dp: bool, segments: [bool; 7]) {
    let at = match which {
        Segment::Right => SEGMENTS_AT,
        Segment::Left => SEGMENTS_LEFT_AT,
    };
    packet[at] = if dp { SEGMENT_ON } else { 0 };
    for (index, lit) in segments.iter().enumerate() {
        packet[at + 1 + index] = if *lit { SEGMENT_ON } else { 0 };
    }
}

/// The brightness of one button of the group (browse, size, type, reverse, shift, capture, quant, sync), 0…0x7f.
pub fn paint_button(packet: &mut [u8; LIGHTS_LEN], index: usize, brightness: u8) {
    packet[BUTTONS_AT.saturating_add(index.min(7))] = brightness.min(0x7f);
}

/// Every key of the panel at once: the pads in `colour`, the eight command keys and the four play keys at `level`.
///
/// This is how the panel greets the DJ when the program attaches to it: a controller that is wired but dark looks the
/// same as one that is not wired at all, and the greeting is the difference the eye can see without touching anything.
pub fn greeting(packet: &mut [u8; LIGHTS_LEN], colour: Rgb, level: u8) {
    for pad in 1..=16 {
        paint_pad(packet, pad, colour);
    }
    for index in 0..8 {
        paint_button(packet, index, level);
    }
    for key in 0..4 {
        paint_play(packet, key, level);
    }
}

/// The brightness of one play key, 0…0x7f.
///
/// The live light sweep (28.11) showed that a key answers to **two** bytes, not one: keys 1..=4 sit on the byte pairs
/// `73/74`, `75/76`, `77/78`, `79/80` (the probes of `74` and `76` alone lit the same keys as `73` and `75` — the pair
/// is one key, the second byte being a second thing about it, a colour or a level). A key is painted by setting both
/// bytes of its pair, so a swept key is a fully lit key.
/// Lights one of the four play keys, counted **left to right as the panel is read**.
///
/// The report's bytes run the other way: 73–74 are the rightmost key and 79–80 the leftmost (the protocol names them
/// `play_4_1 … play_1_1`). Index 0 is the left key, so the pair it writes is the last one (owner's report, 29.11: the
/// lamps were numbered backwards against the printed keys).
pub fn paint_play(packet: &mut [u8; LIGHTS_LEN], index: usize, brightness: u8) {
    let key = index.min(3);
    let at = PLAYS_AT + 2 * (3 - key);
    let level = brightness.min(0x7f);
    packet[at] = level;
    packet[at + 1] = level;
}

#[cfg(test)]
mod greeting_tests {
    use super::*;

    #[test]
    fn the_first_play_key_is_the_leftmost_one() {
        // The report's bytes run right to left (`play_4_1` at 73 … `play_1_1` at 79): the first key of the panel is the
        // last pair of the report, or the lamps are numbered backwards against the printed keys.
        let mut packet = lights_packet();
        paint_play(&mut packet, 0, 0x40);
        assert_eq!(
            &packet[79..81],
            &[0x40, 0x40],
            "the first key is not the leftmost one"
        );
        assert_eq!(
            &packet[73..75],
            &[0, 0],
            "the first key lit the rightmost one"
        );
        let mut packet = lights_packet();
        paint_play(&mut packet, 3, 0x20);
        assert_eq!(
            &packet[73..75],
            &[0x20, 0x20],
            "the fourth key is not the rightmost one"
        );
    }

    #[test]
    fn the_greeting_lights_every_key_of_the_panel() {
        let mut packet = lights_packet();
        greeting(&mut packet, Rgb::new(0x30, 0x30, 0x30), 0x40);
        assert_eq!(packet[0], REPORT_LIGHTS);
        for pad in 1..=16 {
            let at = PADS_AT + 3 * (pad - 1);
            assert!(
                packet[at..at + 3].iter().all(|byte| *byte != 0),
                "pad {pad} is dark"
            );
        }
        for index in 0..8 {
            assert_eq!(packet[BUTTONS_AT + index], 0x40, "button {index}");
        }
        for key in 0..4 {
            let at = PLAYS_AT + 2 * key;
            assert_eq!(packet[at], 0x40, "play key {key}, first byte");
            assert_eq!(packet[at + 1], 0x40, "play key {key}, second byte");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_packet_has_the_report_id_and_holds_eighty_bytes_of_dark() {
        let packet = lights_packet();
        assert_eq!(packet[0], REPORT_LIGHTS);
        assert!(packet[1..].iter().all(|byte| *byte == 0));
        assert_eq!(packet.len(), LIGHTS_LEN);
    }

    #[test]
    fn a_pad_wears_its_colour_in_blue_red_green_order() {
        let mut packet = lights_packet();
        paint_pad(&mut packet, 1, Rgb::new(0x7f, 0x00, 0x00));
        // Blue, red, green in that order at the pad's three bytes.
        assert_eq!(packet[PADS_AT], 0x00);
        assert_eq!(packet[PADS_AT + 1], 0x7f);
        assert_eq!(packet[PADS_AT + 2], 0x00);

        let mut packet = lights_packet();
        paint_pad(&mut packet, 16, Rgb::new(0x00, 0x00, 0x7f));
        assert_eq!(packet[PADS_AT + 45], 0x7f, "pad 16 starts at 25 + 45");
        assert_eq!(packet[PADS_AT + 46], 0x00);
        assert_eq!(packet[PADS_AT + 47], 0x00);
    }

    #[test]
    fn a_colour_stays_inside_the_seven_bit_range_the_panel_answers() {
        // Above 0x7f this unit does not dim a pad, it puts the pad out (owner's probe, 29.11), so the ceiling holds.
        assert_eq!(Rgb::new(0xff, 0x7f, 0x80).bytes_bgr(), [0x7f, 0x7f, 0x7f]);
        assert_eq!(Rgb::new(0, 0, 0).bytes_bgr(), [0, 0, 0]);
        assert_eq!(Rgb::new(0xcc, 0x11, 0x22).bytes_bgr(), [0x22, 0x7f, 0x11]);
    }

    #[test]
    fn every_pad_has_three_bytes_and_a_seventeenth_has_none() {
        // The panel's grid is sixteen pads; an index outside it must not write into the neighbouring organ's bytes.
        for pad in 1..=16usize {
            let mut packet = lights_packet();
            paint_pad(&mut packet, pad, Rgb::new(0x7f, 0x00, 0x00));
            let at = PADS_AT + (pad - 1) * 3;
            assert_eq!(&packet[at..at + 3], &[0x00, 0x7f, 0x00], "pad {pad}");
        }
        let mut packet = lights_packet();
        let before = packet;
        paint_pad(&mut packet, 0, Rgb::new(0x7f, 0x7f, 0x7f));
        paint_pad(&mut packet, 17, Rgb::new(0x7f, 0x7f, 0x7f));
        assert_eq!(packet, before, "a pad outside 1…16 wrote into the report");
    }

    #[test]
    fn the_report_is_one_snapshot_of_eighty_one_bytes() {
        assert_eq!(LIGHTS_LEN, 81);
        let packet = lights_packet();
        assert_eq!(packet[0], REPORT_LIGHTS);
        assert_eq!(
            packet[1..].iter().filter(|byte| **byte != 0).count(),
            0,
            "a fresh report is dark"
        );
    }

    #[test]
    fn the_greeting_lights_every_key_of_the_panel() {
        // The greeting is the sign that the program took the panel: every pad, every command key and every play key.
        let mut packet = lights_packet();
        greeting(&mut packet, Rgb::new(0x7f, 0x7f, 0x7f), 0x40);
        for pad in 1..=16usize {
            let at = PADS_AT + (pad - 1) * 3;
            assert_eq!(
                &packet[at..at + 3],
                &[0x7f, 0x7f, 0x7f],
                "pad {pad} stayed dark"
            );
        }
        for index in 0..8usize {
            assert_eq!(
                packet[BUTTONS_AT + index],
                0x40,
                "command key {index} stayed dark"
            );
        }
        for index in 0..8usize {
            assert_eq!(
                packet[PLAYS_AT + index],
                0x40,
                "play byte {index} stayed dark"
            );
        }
    }

    #[test]
    fn a_segment_element_is_forty_or_zero() {
        let mut packet = lights_packet();
        paint_segment(&mut packet, Segment::Right, true, [true; 7]);
        assert_eq!(packet[SEGMENTS_AT], SEGMENT_ON);
        assert_eq!(packet[SEGMENTS_AT + 3], SEGMENT_ON);
        paint_segment(&mut packet, Segment::Left, false, [false; 7]);
        assert_eq!(packet[SEGMENTS_LEFT_AT], 0);
        assert_eq!(packet[SEGMENTS_LEFT_AT + 5], 0);
    }

    #[test]
    fn the_brightness_bytes_are_clamped_to_bright() {
        let mut packet = lights_packet();
        paint_button(&mut packet, 0, 0xff);
        paint_button(&mut packet, 7, 0x7f);
        assert_eq!(packet[BUTTONS_AT], 0x7f);
        assert_eq!(packet[BUTTONS_AT + 7], 0x7f);
        let mut packet = lights_packet();
        paint_play(&mut packet, 3, 200);
        assert_eq!(packet[PLAYS_AT], 0x7f);
        assert_eq!(packet[PLAYS_AT + 1], 0x7f);
    }

    #[test]
    fn an_out_of_range_pad_changes_nothing() {
        let mut packet = lights_packet();
        paint_pad(&mut packet, 0, Rgb::new(0x7f, 0, 0));
        paint_pad(&mut packet, 17, Rgb::new(0x7f, 0, 0));
        assert!(packet[1..].iter().all(|byte| *byte == 0));
    }
}
