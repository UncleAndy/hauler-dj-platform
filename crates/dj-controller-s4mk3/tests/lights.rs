//! The lights: the report, the sweep, and the two readings of its length.
//!
//! Nothing here needs a device. What needs one is the answer the sweep is asking for — which byte lights which control —
//! and that answer is written down by a person watching the controller.

// A failing expectation in a test is a failure message; the workspace forbids them in library code.
#![allow(clippy::expect_used)]

use dj_controller_core::lighting::Blink;
use dj_controller_s4mk3::Colour;
use dj_controller_s4mk3::lights::{
    LIGHTS_LENGTH, LightsReport, Pad, Palette, RENAMED, REPORT_LIGHTS, Show, bright,
    brightness_probe, byte_of, bytes_for, canonical_organ, colour_by_name, colour_name,
    colour_walk, colours, cue_slot_colour, dim, fill_only, fx_colour, hotcue_bytes, known_bytes,
    lamp_byte, lamp_organs, map, map_line, meter_report, name_of, nearest_colour, paint_rule,
    parse_map, pick_line, report_at_rest, report_for, report_with, sweep, walk,
};

#[test]
fn a_dark_report_is_the_length_the_notes_say() {
    let report = LightsReport::dark();
    assert_eq!(report.id, REPORT_LIGHTS);
    assert_eq!(report.body.len(), LIGHTS_LENGTH);
    assert!(report.body.iter().all(|byte| *byte == 0));
}

#[test]
fn one_byte_on_and_the_rest_dark() {
    let report = LightsReport::one(12, 68).expect("byte 12 is inside the report");
    assert_eq!(report.body[12], 68);
    let lit = report.body.iter().filter(|byte| **byte != 0).count();
    assert_eq!(lit, 1, "a sweep lights one control at a time");
}

#[test]
fn a_byte_outside_the_report_is_refused() {
    assert!(LightsReport::one(LIGHTS_LENGTH, 4).is_none());
    assert!(LightsReport::one(LIGHTS_LENGTH - 1, 4).is_some());
}

#[test]
fn the_identifier_is_optional_on_the_wire() {
    let report = LightsReport::one(3, 4).expect("inside");
    let with = report.wire(true);
    let without = report.wire(false);
    assert_eq!(with.len(), LIGHTS_LENGTH + 1);
    assert_eq!(with[0], REPORT_LIGHTS);
    assert_eq!(without.len(), LIGHTS_LENGTH);
    assert_eq!(&with[1..], &without[..], "the body is the same either way");
}

#[test]
fn a_sweep_walks_one_byte_at_a_time_in_order() {
    let reports = sweep(10, 14, 4);
    assert_eq!(reports.len(), 5);
    for (offset, report) in reports.iter().enumerate() {
        let byte = 10 + offset;
        assert_eq!(report.body[byte], 4, "byte {byte} is the one lit");
        assert_eq!(
            report.body.iter().filter(|value| **value != 0).count(),
            1,
            "and it is the only one"
        );
    }
}

#[test]
fn a_sweep_stops_at_the_end_of_the_report() {
    let reports = sweep(LIGHTS_LENGTH - 2, LIGHTS_LENGTH + 10, 4);
    assert_eq!(reports.len(), 2, "the last two bytes of the report");
}

#[test]
fn a_sweep_that_starts_after_it_ends_is_empty() {
    assert!(sweep(5, 4, 4).is_empty());
}

#[test]
fn the_map_is_written_one_record_per_line_and_read_back() {
    let mut text = String::from("# byte\twhat\n");
    for (byte, name) in [(1usize, "play deck A"), (2, "cue deck A")] {
        text.push_str(&map_line(byte, name).expect("a name was given"));
    }
    let map = parse_map(&text);
    assert_eq!(
        map,
        vec![
            (1, "play deck A".to_string()),
            (2, "cue deck A".to_string())
        ]
    );
}

#[test]
fn a_byte_that_lit_nothing_is_not_written() {
    // An absence is how a missing light is recorded: a line with no name would read as "this byte lights nothing, and
    // we checked" — which is a different claim.
    assert!(map_line(7, "   ").is_none());
    assert!(parse_map("7\t\n").is_empty());
}

#[test]
fn names_with_punctuation_survive_the_round_trip() {
    let line = map_line(9, "CUE, deck A (upper)").expect("a name");
    let map = parse_map(&line);
    assert_eq!(map, vec![(9, "CUE, deck A (upper)".to_string())]);
}

#[test]
fn a_list_of_colours_is_read_in_order() {
    assert_eq!(colours("4,8,12").expect("three codes"), vec![4, 8, 12]);
    assert_eq!(colours("4 8").expect("two codes"), vec![4, 8]);
    assert!(colours("4,x").is_err(), "a colour is one byte");
    assert!(colours("").is_err(), "an empty list is not a probe");
}

#[test]
fn the_map_the_controller_taught_us_is_readable() {
    // The file is the record: it was taken byte by byte on the device, and a map that silently loses half its lines
    // would look complete while the panel went dark in the middle of a set.
    let map = map();
    assert!(
        map.len() >= 40,
        "the map has {} records; the sweep covered bytes 0..46",
        map.len()
    );
    let mut seen = std::collections::HashSet::new();
    for (byte, name) in map {
        assert!(
            *byte < LIGHTS_LENGTH as u8,
            "byte {byte} is inside the report"
        );
        assert!(!name.trim().is_empty(), "byte {byte} has no name");
        assert!(
            seen.insert(*byte),
            "byte {byte} is recorded twice, so one of the names is a correction that did not replace the first"
        );
    }
}

#[test]
fn a_known_byte_says_what_it_lights() {
    assert_eq!(name_of(0), Some("Left CUE1"));
    assert!(name_of(8).is_some_and(|name| name.contains("CUE")));
    assert!(name_of(46).is_some_and(|name| name.contains("FX")));
    assert_eq!(
        name_of(LIGHTS_LENGTH as u8),
        None,
        "the report ends before 94"
    );
}

#[test]
fn a_control_is_found_by_part_of_its_name() {
    assert_eq!(byte_of("left cue3"), Some(2));
    assert_eq!(byte_of("Left CUE3"), Some(2));
    assert!(byte_of("nothing lights under this name").is_none());
    assert!(byte_of("  ").is_none());
}

#[test]
fn every_recorded_byte_is_in_the_report() {
    let bytes = known_bytes();
    assert!(!bytes.is_empty());
    assert!(bytes.iter().all(|byte| *byte < LIGHTS_LENGTH as u8));
}

#[test]
fn an_empty_show_lights_nothing() {
    let report = report_for(&Show::default());
    assert!(
        report.body.iter().all(|byte| *byte == 0),
        "a deck that is doing nothing must not light the panel"
    );
}

#[test]
fn a_lit_hotcue_lights_the_slot_the_map_names() {
    let mut hotcues = [[None; 8]; 2];
    hotcues[0][1] = Some(Pad {
        colour: Colour::Green,
        occupied: true,
    });
    let show = Show {
        hotcues,
        ..Show::default()
    };
    let report = report_for(&show);
    assert_eq!(
        report.body[1],
        bright(Colour::Green.code()),
        "Left CUE2, bright"
    );
    let lit = report.body.iter().filter(|byte| **byte != 0).count();
    assert_eq!(lit, 1, "one slot, one light");
}

#[test]
fn playing_monitoring_and_sync_use_their_own_bytes() {
    let show = Show {
        playing: [false, true],
        monitoring: [true, false, false, false],
        sync: [true, false],
        ..Show::default()
    };
    let report = report_for(&show);

    let playing = byte_of("Right PLAY").expect("the map has the right play button");
    let monitoring = byte_of("Deck A CUE").expect("the map has the deck a cue");
    let sync = byte_of("Sync/Lock").expect("the map has sync");
    assert_eq!(
        report.body[usize::from(playing)],
        bright(Colour::Green.code())
    );
    assert_eq!(
        report.body[usize::from(monitoring)],
        bright(Colour::Blue.code())
    );
    assert_eq!(
        report.body[usize::from(sync)],
        bright(Colour::Yellow.code())
    );
}

#[test]
fn the_fx_buttons_of_four_decks_have_their_own_bytes() {
    let show = Show {
        fx: [false, false, true, false],
        fx_kind: [0, 1, 2, 3],
        ..Show::default()
    };
    let report = report_for(&show);
    let deck_c = byte_of("Deck C FX").expect("the map has deck C's fx button");
    assert_eq!(
        report.body[usize::from(deck_c)],
        bright(fx_colour(2).code()),
        "deck C's button wears the colour of its effect, not one colour for all"
    );
}

#[test]
fn the_fx_select_keys_show_their_own_effects_colours() {
    // The five select keys glow in the colour of the effect they load, so a hand tells them apart at a glance. They are
    // labels, so they sit at the faint step of the resting layer, one colour each.
    let report = report_at_rest(&Show::default(), &Palette::default());
    let key1 = byte_of("FX select 1").expect("the map has it");
    let filter = byte_of("FX select filter").expect("the map has it");
    assert_eq!(report.body[usize::from(key1)], dim(fx_colour(1).code()));
    assert_eq!(report.body[usize::from(filter)], dim(fx_colour(0).code()));
    assert_ne!(
        fx_colour(1).code(),
        fx_colour(0).code(),
        "different effects"
    );
}

#[test]
fn a_configured_key_wears_its_own_colour_and_drives_the_deck_button() {
    // The four keys are settings: each loads its own effect and glows its own colour, and a deck running that effect
    // shows the key's colour on its "FX on" button too (owner's request, 25.11).
    let palette = Palette {
        fx_keys: [
            (5, Colour::Red),
            (2, Colour::Celeste),
            (3, Colour::Honey),
            (4, Colour::Green),
        ],
        ..Palette::default()
    };
    let show = Show {
        fx: [false, false, false, true],
        fx_kind: [5, 5, 5, 5],
        ..Show::default()
    };
    let report = report_with(&show, &palette);
    let deck_d = byte_of("Deck D FX").expect("the map has it");
    // Key 1 loads bitcrusher in red, so deck D's button (which runs bitcrusher) is red, not the built-in salmon.
    assert_eq!(report.body[usize::from(deck_d)], bright(Colour::Red.code()));
    let rest = report_at_rest(&show, &palette);
    let key1 = byte_of("FX select 1").expect("the map has it");
    assert_eq!(rest.body[usize::from(key1)], dim(Colour::Red.code()));
}

#[test]
fn a_walk_visits_every_control_the_map_knows() {
    let walk = walk();
    assert_eq!(walk.len(), map().len());
    for report in &walk {
        assert_eq!(
            report.body.iter().filter(|byte| **byte != 0).count(),
            1,
            "a walk lights one control at a time"
        );
    }
}

#[test]
fn brightness_is_an_offset_to_the_colour() {
    // The colour table steps by four and the two low bits carry the level: the same colour at base is the faint state,
    // at base + 2 the bright one. Taken from the device's public controller script, checked on the panel.
    assert_eq!(dim(Colour::Green.code()), Colour::Green.code());
    assert_eq!(bright(Colour::Green.code()), Colour::Green.code() + 2);
    assert_eq!(dim(68), 68, "white at rest");
    assert_eq!(bright(68), 70, "white bright");
}

#[test]
fn a_dark_booth_lights_every_control_faintly_except_the_pads() {
    // The owner's request: in the dark the whole panel glows, and the active controls stand out. The hotcue pads are
    // the exception — they say what is in the deck, and an empty deck has nothing to say (owner's rule, 24.11).
    let report = report_at_rest(&Show::default(), &Palette::default());
    let pads = hotcue_bytes();
    assert_eq!(pads.len(), 16, "eight pads a side: {pads:?}");
    let select: [(u8, u8); 5] = [(50, 1), (51, 2), (52, 3), (53, 4), (54, 0)];
    for (byte, name) in map() {
        if pads.contains(byte) {
            assert_eq!(
                report.body[usize::from(*byte)],
                0,
                "the pad {name} (byte {byte}) is dark until a record is loaded"
            );
        } else if let Some((_, kind)) = select.iter().find(|(b, _)| b == byte) {
            assert_eq!(
                report.body[usize::from(*byte)],
                dim(fx_colour(*kind).code()),
                "the select key {name} (byte {byte}) wears its effect's colour, faint"
            );
        } else {
            assert_eq!(
                report.body[usize::from(*byte)],
                dim(Palette::default().resting.code()),
                "byte {byte} ({name}) is faint, not dark"
            );
        }
    }

    let mut hotcues = [[None; 8]; 2];
    hotcues[0][0] = Some(Pad {
        colour: Colour::Green,
        occupied: true,
    });
    let show = Show {
        hotcues,
        playing: [true, false],
        ..Show::default()
    };
    let report = report_at_rest(&show, &Palette::default());
    assert_eq!(report.body[0], bright(Colour::Green.code()), "the lit slot");
    let play = byte_of("Left PLAY").expect("the map has it");
    assert_eq!(
        report.body[usize::from(play)],
        bright(Colour::Green.code()),
        "the playing deck"
    );
    let neighbour = byte_of("Left CUE3").expect("the map has it");
    assert_eq!(
        report.body[usize::from(neighbour)],
        0,
        "a pad without a cue stays dark"
    );
}

#[test]
fn the_pads_are_the_sixteen_hotcue_buttons() {
    // Read from the map, so a renamed control moves the rule with it: eight pad names a side, and nothing else.
    let pads = hotcue_bytes();
    assert_eq!(pads.len(), 16, "{pads:?}");
    assert_eq!(byte_of("Left CUE1"), Some(pads[0]));
    assert_eq!(byte_of("Left CUE8"), Some(pads[7]));
    // `Left CUE` (the monitoring button, byte 8) and `Right CUE` (byte 31) are not pads: `byte_of` matches by substring,
    // so they are named by their own bytes rather than by a lookup that would find `Left CUE1` first.
    for not_a_pad in [8u8, 31] {
        assert!(
            !pads.contains(&not_a_pad),
            "{} is not a pad",
            name_of(not_a_pad).unwrap_or("?")
        );
    }
    for pad in &pads {
        let name = name_of(*pad).expect("a named control");
        assert!(name.contains("CUE"), "{name} is in the pad list");
    }
}

#[test]
fn the_brightness_probe_alternates_the_same_colour() {
    let probe = brightness_probe(55, 28, 3);
    assert_eq!(probe.len(), 6, "three rounds of two");
    for (index, report) in probe.iter().enumerate() {
        let want = if index % 2 == 0 { 28 } else { 30 };
        assert_eq!(report.body[55], want, "step {index}");
        assert_eq!(
            report.body.iter().filter(|byte| **byte != 0).count(),
            1,
            "one control at a time"
        );
    }
}

#[test]
fn the_colour_walk_visits_every_base_colour_in_both_states() {
    let steps = colour_walk(false);
    assert_eq!(steps.len(), 36, "eighteen colours, faint and bright");
    // Each colour appears twice, faint first: its base code and the same code plus two.
    for pair in steps.chunks(2) {
        let (faint, bright_step) = (&pair[0], &pair[1]);
        assert_eq!(faint.colour, bright_step.colour);
        assert_eq!(faint.state, "faint");
        assert_eq!(bright_step.state, "bright");
        assert_eq!(bright_step.code, faint.code + 2);
        assert_eq!(faint.code % 4, 0, "a base colour is a multiple of four");
    }
    assert!(
        steps
            .iter()
            .any(|step| step.colour == "green" && step.code == 28),
        "the green the owner checked is in the walk"
    );
}

#[test]
fn the_shifted_walk_adds_the_two_shades_between() {
    let steps = colour_walk(true);
    assert_eq!(steps.len(), 72, "eighteen colours, four shades each");
    let states: Vec<&str> = steps.iter().take(4).map(|step| step.state).collect();
    assert_eq!(
        states,
        vec!["faint", "bright", "faint shifted", "bright shifted"]
    );
}

#[test]
fn every_colour_has_a_name_a_person_can_read() {
    for step in colour_walk(false) {
        assert!(!step.colour.is_empty());
        assert_ne!(step.colour, "?");
    }
    assert_eq!(colour_name(Colour::Green), "green");
    assert_eq!(colour_name(Colour::White), "white");
}

#[test]
fn a_side_is_every_byte_the_owner_named_that_side() {
    // "Надо пробовать на всей деке": a side is a group of bytes, and the map is the dictionary that says which.
    let left = bytes_for("left").expect("the map knows the left side");
    assert!(left.len() > 20, "a deck has many lights: {}", left.len());
    for byte in &left {
        let name = name_of(*byte).expect("every byte in the map has a name");
        assert!(
            name.to_ascii_lowercase().contains("left"),
            "byte {byte} is {name}, which is not on the left"
        );
    }
    let right = bytes_for("right").expect("the map knows the right side");
    assert!(right.iter().all(|byte| !left.contains(byte)));
}

#[test]
fn all_means_the_whole_map_and_a_number_means_one_byte() {
    assert_eq!(bytes_for("all").expect("all").len(), map().len());
    assert_eq!(bytes_for("55").expect("a byte"), vec![55]);
    assert!(bytes_for("leftе").is_err(), "a typo is a typo");
    assert!(bytes_for("94").is_err(), "the report ends before 94");
}

#[test]
fn filling_only_these_bytes_leaves_the_others_dark() {
    let report = fill_only(30, &[1, 2]);
    assert_eq!(report.body[1], 30);
    assert_eq!(report.body[2], 30);
    assert_eq!(report.body[0], 0);
    assert_eq!(report.body[3], 0);
}

#[test]
fn a_picked_colour_is_recorded_in_the_same_shape_as_the_map() {
    let line = pick_line(68, "white").expect("a name");
    assert_eq!(line, "68\twhite\n");
    assert!(
        pick_line(68, "   ").is_none(),
        "a colour without a name is not a choice"
    );
}

#[test]
fn the_settings_choose_the_colours() {
    // "Давай сделаем цвета настраиваемыми": every state takes its colour from the palette, so the window can offer the
    // eighteen names and the panel follows.
    let palette = Palette {
        play: Colour::Red,
        hotcue: Colour::Purple,
        // An empty slot has a colour of its own now; here it is white so the test can tell the two apart.
        hotcue_empty: Colour::White,
        fx: Colour::Sky,
        cue: Colour::Salmon,
        sync: Colour::Lime,
        master: Colour::White,
        reverse: Colour::Red,
        slip: Colour::Sky,
        resting: Colour::Off,
        jog: Colour::White,
        loop_: Colour::Aqua,
        pitch_zero_on: Colour::Green,
        pitch_zero_off: Colour::Red,
        pitch_zero_target: Colour::Yellow,
        fx_keys: [
            (1, Colour::Blue),
            (2, Colour::Green),
            (3, Colour::Purple),
            (4, Colour::Aqua),
        ],
    };
    let mut hotcues = [[None; 8]; 2];
    hotcues[0][0] = Some(Pad {
        colour: Colour::Purple,
        occupied: true,
    });
    let show = Show {
        hotcues,
        playing: [true, false],
        monitoring: [false, true, false, false],
        sync: [true, false],
        master: [false, true],
        reversed: [true, false],
        slipped: [false, true],
        fx: [false, false, true, false],
        fx_kind: [0, 1, 4, 3],
    };
    let report = report_with(&show, &palette);
    assert_eq!(report.body[0], bright(Colour::Purple.code()), "the hotcue");
    let play = byte_of("Left PLAY").expect("the map has it");
    assert_eq!(report.body[usize::from(play)], bright(Colour::Red.code()));
    let cue = byte_of("Deck B CUE").expect("the map has it");
    assert_eq!(report.body[usize::from(cue)], bright(Colour::Salmon.code()));
    let fx = byte_of("Deck C FX").expect("the map has it");
    assert_eq!(report.body[usize::from(fx)], bright(fx_colour(4).code()));
    // The leader is lit for the deck that leads and dark for the one that follows, and it wears its own lamp: with sync
    // yellow and the master white, a glance tells the follower from the leader (owner's request, 25.11). The two lamps
    // are two bytes — a lookup that names only the word found the left lamp for both sides and lit the wrong deck.
    let left_master = byte_of("Left Master/Reset").expect("the map has it");
    let right_master = byte_of("Right MASTER/RESET").expect("the map has it");
    assert_ne!(
        left_master, right_master,
        "the two sides have their own lamps"
    );
    assert_eq!(
        report.body[usize::from(left_master)],
        0,
        "the left deck follows"
    );
    assert_eq!(
        report.body[usize::from(right_master)],
        bright(Colour::White.code()),
        "the right deck leads"
    );
    // Reverse and slip are lamps of their own, one on each half: a deck playing backwards and a deck slipping both say so
    // where the DJ presses (owner's request, 25.11).
    let left_rev = byte_of("Left REV button").expect("the map has it");
    let right_flx = byte_of("Right FLX button").expect("the map has it");
    assert_eq!(
        report.body[usize::from(left_rev)],
        bright(Colour::Red.code()),
        "the left deck plays backwards"
    );
    assert_eq!(
        report.body[usize::from(right_flx)],
        bright(Colour::Sky.code()),
        "the right deck slips"
    );
}

#[test]
fn a_colour_is_found_by_the_name_the_settings_use() {
    assert_eq!(colour_by_name("green"), Some(Colour::Green));
    assert_eq!(colour_by_name(" White "), Some(Colour::White));
    assert_eq!(colour_by_name("chartreuse"), None);
}

#[test]
fn a_cue_marker_colour_becomes_the_nearest_light() {
    // The application paints a cue with `#rrggbb`; the panel has eighteen colours. The pad shows the nearest one, so a
    // hand finds the pad it painted rather than a colour the program preferred.
    assert_eq!(nearest_colour("#cc0000"), Some(Colour::Red));
    assert_eq!(nearest_colour("00CC00"), Some(Colour::Green));
    assert_eq!(nearest_colour("#cccccc"), Some(Colour::White));
    // A colour the panel does not have lands on the closest it does: a light blue is not mistaken for violet.
    let sky = nearest_colour("#33aaff").expect("a colour");
    assert!(
        matches!(sky, Colour::Sky | Colour::Celeste | Colour::Aqua),
        "#33aaff became {sky:?}"
    );
    assert_eq!(nearest_colour("nonsense"), None);
    assert_eq!(nearest_colour(""), None);
}

#[test]
fn a_pad_shows_the_colour_of_its_marker() {
    let mut hotcues = [[None; 8]; 2];
    // The slot's own colour wins over the palette.
    let palette = Palette {
        hotcue: Colour::White,
        ..Palette::default()
    };
    hotcues[0][0] = Some(Pad {
        colour: Colour::Salmon,
        occupied: true,
    });
    let show = Show {
        hotcues,
        ..Show::default()
    };
    let report = report_with(&show, &palette);
    assert_eq!(
        report.body[0],
        bright(Colour::Salmon.code()),
        "a stored cue is bright"
    );
}

#[test]
fn an_empty_slot_glows_faintly_and_a_stored_one_brightly() {
    // The owner's rule (24.11): both are visible in the dark, but only a stored cue is at full brightness — an empty pad
    // that shines like a full one promises a cue it does not have.
    let palette = Palette::default();
    let mut hotcues = [[None; 8]; 2];
    hotcues[0][0] = Some(Pad {
        colour: Colour::Green,
        occupied: true,
    });
    hotcues[0][1] = Some(Pad {
        colour: Colour::Green,
        occupied: false,
    });
    let report = report_with(
        &Show {
            hotcues,
            ..Show::default()
        },
        &palette,
    );
    assert_eq!(report.body[0], bright(Colour::Green.code()), "a stored cue");
    assert_eq!(report.body[1], dim(Colour::Green.code()), "an empty slot");
    assert!(
        report.body[1] < report.body[0],
        "the empty pad is the fainter of the two"
    );
}

#[test]
fn a_meter_lights_segments_for_a_level_and_a_clip_for_the_peak() {
    // Four columns of fifteen bytes each: a held level lights the segments, the instantaneous peak lights the clip byte.
    let report = meter_report(&[(0.5, false), (1.0, true), (0.0, false), (0.0, false)]);
    assert_eq!(report.id, 129);
    assert_eq!(report.body.len(), 78);
    assert_eq!(
        report.body[0], 127,
        "a half level lights the bottom segments"
    );
    assert_eq!(
        report.body[6], 127,
        "a half level reaches the seventh segment"
    );
    assert_eq!(report.body[7], 0, "a half level does not reach the eighth");
    assert_eq!(report.body[14], 0, "no clip below the top");
    assert_eq!(
        report.body[15 + 14],
        127,
        "the second deck's clip light is its own byte"
    );
    assert_eq!(report.body[30], 0, "a silent deck's column stays dark");
}

/// Eight pads, eight hues, and none of them the colour an empty pad wears.
///
/// A stored cue used to share the empty pad's colour and differ only by two brightness steps, and in a booth that read
/// as "my cue did not take" (owner's report, 28.11 — the pad appeared as soon as the cue got a colour of its own). The
/// window has always painted these eight hues (`DeckPanel.qml`: `cuePalette`), so the panel follows the window.
#[test]
fn a_cue_without_a_colour_wears_the_hue_of_its_slot() {
    let slots: Vec<Colour> = (0..8).map(cue_slot_colour).collect();
    assert_eq!(
        slots,
        vec![
            Colour::Salmon,
            Colour::Honey,
            Colour::Lime,
            Colour::Celeste,
            Colour::Sky,
            Colour::Fuscia,
            Colour::Azalea,
            Colour::White,
        ],
        "the window's eight pad colours, in its order"
    );
    assert!(!slots.contains(&Colour::Off), "a pad is never painted off");
    let empty = Palette::default().hotcue;
    assert!(
        slots.iter().all(|colour| *colour != empty),
        "an unpainted cue must not wear the colour of an empty pad"
    );
    assert_eq!(cue_slot_colour(9), Colour::White, "past the eighth pad");
}

#[test]
fn a_lamp_rule_lands_on_the_byte_the_owner_probed() {
    // Both sides are the map's own names: the organ the driver reads, the light the sweep found for it.
    assert_eq!(lamp_byte("deck_a.play_pause"), byte_of("Left PLAY button"));
    assert_eq!(lamp_byte("deck_b.play_pause"), byte_of("Right PLAY button"));
    assert_eq!(lamp_byte("deck_a.hotcue3"), byte_of("Left CUE3"));
    assert_eq!(lamp_byte("deck_b.hotcue8"), byte_of("Right CUE8"));
    assert_eq!(lamp_byte("deck_a.pfl"), byte_of("Deck A CUE (headphones)"));
    assert_eq!(lamp_byte("deck_d.pfl"), byte_of("Deck D CUE"));
    assert_eq!(lamp_byte("deck_a.fx"), byte_of("Deck A FX on"));
    assert_eq!(lamp_byte("deck_c.fx"), byte_of("Deck C FX on button"));
    assert_eq!(lamp_byte("panel.deck_c"), byte_of("Deck select C"));
    assert_eq!(
        lamp_byte("panel.fx_filter"),
        byte_of("FX select filter button")
    );
    // A control with no lamp says so: the editor must not offer it, and a rule for it lights nothing.
    assert_eq!(lamp_byte("deck_a.tempo"), None);
    assert_eq!(lamp_byte("deck_a.loop"), None);
    assert_eq!(lamp_byte("panel.encoder"), None);
    assert_eq!(lamp_byte("f1.grid1"), None);
    assert_eq!(lamp_byte("nothing-at-all"), None);
}

#[test]
fn every_lamp_organ_has_a_light_and_every_light_has_an_organ() {
    let organs = lamp_organs();
    assert_eq!(organs.len(), 94, "the panel has 94 lights");
    // The panel has 94 lights (the map's own count). Every one of them must be reachable by a rule, or a DJ is told
    // half the panel does not exist — the owner's complaint of 02.12, and the reason the C and D columns were missing.
    let bytes: Vec<u8> = organs.iter().filter_map(|organ| lamp_byte(organ)).collect();
    assert_eq!(bytes.len(), 94, "the panel has 94 lights");
    let mut sorted = bytes.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 94, "two organs write the same light");
    assert_eq!(sorted.first().copied(), Some(0));
    assert_eq!(sorted.last().copied(), Some(93));
    for byte in 0..=93u8 {
        assert!(sorted.contains(&byte), "no organ lights byte {byte}");
    }
    // The decks the owner missed: C and D have their own column on the panel.
    for organ in [
        "deck_c.pfl",
        "deck_c.fx_unit1",
        "deck_c.fx_unit2",
        "deck_c.gain_push",
    ] {
        assert!(organs.contains(&organ), "{organ} is missing");
    }
}

#[test]
fn a_rule_paints_its_own_colour_and_goes_dark_between_blinks() {
    use dj_controller_core::lighting::Blink;
    let mut report = LightsReport::dark();
    assert!(paint_rule(
        &mut report,
        "deck_a.sync",
        Colour::Azalea,
        Blink::Steady,
        false
    ));
    let byte = lamp_byte("deck_a.sync").unwrap_or_default();
    assert_eq!(
        report.body[usize::from(byte)],
        bright(Colour::Azalea.code())
    );

    // A blinking lamp is dark in the half of its cycle that is off, and lit in the other.
    assert!(paint_rule(
        &mut report,
        "panel.fx_2",
        Colour::Red,
        Blink::Blink,
        false
    ));
    let byte = lamp_byte("panel.fx_2").unwrap_or_default();
    assert_eq!(report.body[usize::from(byte)], 0);
    assert!(paint_rule(
        &mut report,
        "panel.fx_2",
        Colour::Red,
        Blink::Blink,
        true
    ));
    assert_eq!(report.body[usize::from(byte)], bright(Colour::Red.code()));

    // `off` means dark, whatever the blink is doing.
    assert!(paint_rule(
        &mut report,
        "panel.fx_2",
        Colour::Off,
        Blink::Steady,
        true
    ));
    assert_eq!(report.body[usize::from(byte)], 0);

    // And a control with no lamp is refused out loud, not quietly lit somewhere else.
    assert!(!paint_rule(
        &mut report,
        "deck_a.tempo",
        Colour::Red,
        Blink::Steady,
        true
    ));
}

#[test]
fn the_old_names_still_light_the_same_lamps() {
    // Every lamp the table has ever offered under another name. A profile written then is still on the DJ's disk, and a
    // rename that quietly stops resolving it is the bug this test exists for: the line stays, the panel goes dark, and
    // nothing anywhere says why (owner's report, 02.12: the recording light stopped answering).
    for (old, now) in RENAMED {
        let old_byte = lamp_byte(old);
        assert!(
            old_byte.is_some(),
            "{old} is listed as renamed, and resolves to no lamp at all"
        );
        assert_eq!(
            old_byte,
            lamp_byte(now),
            "{old} and its new name {now} must light the same lamp"
        );
        assert_eq!(canonical_organ(old), *now, "{old} means {now} now");
    }
}

#[test]
fn the_window_offers_the_new_names_and_not_the_old_ones() {
    // The picker is built from `lamp_organs`. If a renamed name leaked back into it, the DJ would configure a lamp under
    // a name the next rename could orphan again.
    let organs = lamp_organs();
    for (old, now) in RENAMED {
        assert!(
            !organs.contains(old),
            "the picker offers the retired name {old}"
        );
        assert!(organs.contains(now), "the picker lost {now}");
    }
}

#[test]
fn every_lamp_the_window_offers_can_actually_be_painted() {
    // One rule per offered organ, painted into a dark report: each must land on a byte of its own, bright. A name in the
    // picker that paints nothing is the silent failure the DJ cannot debug, and this is the cheapest possible guard.
    let organs = lamp_organs();
    let mut painted: Vec<u8> = Vec::new();
    for organ in &organs {
        let mut report = LightsReport::dark();
        assert!(
            paint_rule(&mut report, organ, Colour::Red, Blink::Steady, true),
            "{organ} is offered and paints nothing"
        );
        let lit: Vec<u8> = report
            .body
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte != 0)
            .map(|(at, _)| at as u8)
            .collect();
        assert_eq!(lit.len(), 1, "{organ} painted {} lamps", lit.len());
        assert_eq!(
            report.body[usize::from(lit[0])],
            bright(Colour::Red.code()),
            "{organ} did not paint bright red"
        );
        assert!(
            !painted.contains(&lit[0]),
            "{organ} shares byte {} with an earlier organ",
            lit[0]
        );
        painted.push(lit[0]);
    }
}

/// Every lamp organ this panel has ever offered, frozen.
///
/// This list is a contract, not a snapshot of the table: a name in it must keep resolving to a lamp for as long as the
/// program ships. Adding a lamp means adding a line here; renaming one means adding the old spelling to `RENAMED` — the
/// test refuses anything else. Without it, moving a name in `LAMPS` silently takes the light away from a profile the DJ
/// already saved, and the panel just stays dark where he configured a colour (owner's report, 02.12: «Lamp Rules
/// перестали работать… подсветка не меняется при включении записи»).
const EVER_OFFERED: &[&str] = &[
    "deck_a.hotcue1",
    "deck_a.hotcue2",
    "deck_a.hotcue3",
    "deck_a.hotcue4",
    "deck_a.hotcue5",
    "deck_a.hotcue6",
    "deck_a.hotcue7",
    "deck_a.hotcue8",
    "deck_a.cue",
    "deck_a.hotcues",
    "deck_a.stems",
    "deck_a.pitch_zero",
    "deck_a.sync",
    "deck_a.master",
    "deck_a.jog",
    "deck_a.turntable",
    "deck_a.grid",
    "panel.view",
    "panel.list",
    "panel.rating",
    "panel.prelisten",
    "deck_a.play_pause",
    "deck_a.record",
    "deck_a.samples",
    "deck_a.mute",
    "deck_a.shift",
    "deck_a.reverse",
    "deck_a.slip",
    "deck_a.fx1",
    "deck_a.fx2",
    "deck_a.fx3",
    "deck_a.fx4",
    "deck_b.hotcue1",
    "deck_b.hotcue2",
    "deck_b.hotcue3",
    "deck_b.hotcue4",
    "deck_b.hotcue5",
    "deck_b.hotcue6",
    "deck_b.hotcue7",
    "deck_b.hotcue8",
    "deck_b.cue",
    "deck_b.hotcues",
    "deck_b.stems",
    "deck_b.pitch_zero",
    "deck_b.sync",
    "deck_b.master",
    "deck_b.jog",
    "deck_b.turntable",
    "deck_b.grid",
    "panel.view_right",
    "panel.list_right",
    "panel.rating_right",
    "panel.prelisten_right",
    "deck_b.play_pause",
    "deck_b.record",
    "deck_b.samples",
    "deck_b.mute",
    "deck_b.shift",
    "deck_b.reverse",
    "deck_b.slip",
    "deck_b.fx1",
    "deck_b.fx2",
    "deck_b.fx3",
    "deck_b.fx4",
    "panel.deck_a",
    "panel.deck_c",
    "panel.deck_b",
    "panel.deck_d",
    "deck_a.fx",
    "deck_b.fx",
    "deck_c.fx",
    "deck_d.fx",
    "panel.fx_1",
    "panel.fx_2",
    "panel.fx_3",
    "panel.fx_4",
    "panel.fx_filter",
    "deck_a.pfl",
    "deck_a.fx_unit1",
    "deck_a.fx_unit2",
    "deck_a.gain_push",
    "deck_b.pfl",
    "deck_b.fx_unit1",
    "deck_b.fx_unit2",
    "deck_b.gain_push",
    "deck_c.pfl",
    "deck_c.fx_unit1",
    "deck_c.fx_unit2",
    "deck_c.gain_push",
    "deck_d.pfl",
    "deck_d.fx_unit1",
    "deck_d.fx_unit2",
    "deck_d.gain_push",
    "panel.quant",
];

#[test]
fn a_name_the_window_offered_once_still_finds_its_lamp() {
    for organ in EVER_OFFERED {
        assert!(
            lamp_byte(organ).is_some(),
            "{organ} was offered to the DJ once and now names no lamp: restore it, or add it to RENAMED"
        );
    }
    // The retired spellings are the other half of the same promise.
    for (old, _) in RENAMED {
        assert!(
            lamp_byte(old).is_some(),
            "{old} is retired and unresolvable"
        );
    }
}
