//! Integration tests for trigger resolution: the real grid, the real labels, the real limits.
//!
//! The pure unit tests in the crate prove the rules; these tests pin the promises the scheduler and the
//! MCP surface make to a client — a beat or bar anywhere on the track, a cue/loop/range point as saved,
//! and every rejected document, with the exact error the engine prints.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_automation::{MAX_JSON_BYTES, Skipped, TriggerContext, parse, resolve};
use dj_domain::{BeatGrid, BeatSegment, Trigger};

const RATE: u32 = 48_000;

/// A track that changes tempo mid-track: 120 BPM for the first eight beats, then 128 — the shape every
/// edited track has. 48 000 frames per second; 120 BPM is 24 000 frames per beat, 128 is 22 500.
fn two_tempo_grid() -> BeatGrid {
    let first = BeatSegment {
        frame: 0,
        beat: 0,
        bpm: 120.0,
    };
    let second = BeatSegment {
        frame: 192_000, // eight beats of 120
        beat: 8,
        bpm: 128.0,
    };
    BeatGrid::from_segments(vec![first, second]).expect("a two-tempo grid")
}

fn base_ctx(grid: Option<BeatGrid>) -> TriggerContext {
    TriggerContext {
        frame: 0,
        source_rate: RATE,
        output_rate: RATE,
        clock: 10_000,
        playing: true,
        grid,
        hotcues: [None; dj_domain::HOTCUE_SLOTS],
        loop_region: None,
        range_start: None,
        range_stop: None,
        step: 1.0,
    }
}

#[test]
fn a_beat_anywhere_resolves_through_the_grid() {
    let ctx = base_ctx(Some(two_tempo_grid()));

    // Beat 4 sits inside the first segment: four beats of 120 are 96 000 frames.
    let target = resolve(&Trigger::Beat { beat: 4.0 }, &ctx).expect("the beat resolves");
    assert_eq!(target.frame, 96_000);

    // Beat 9 sits inside the second segment: 192 000 + one beat of 128 (22 500 frames).
    let target = resolve(&Trigger::Beat { beat: 9.0 }, &ctx).expect("the beat resolves");
    assert_eq!(target.frame, 214_500);

    // The effective sample is the current clock plus the distance in frames at step 1.
    assert_eq!(target.effective_sample, 10_000 + 214_500);
}

#[test]
fn a_bar_resolves_through_the_grid_and_the_bar_length() {
    let ctx = base_ctx(Some(two_tempo_grid()));

    // One bar is four beats: bar 2 starts on beat 5, and beat 5 sits inside the first segment
    // at 5 * 24 000 = 120 000.
    let target = resolve(&Trigger::Bar { bar: 2.0 }, &ctx).expect("the bar resolves");
    assert_eq!(target.frame, 120_000);
}

#[test]
fn labels_are_taken_from_where_the_deck_holds_them() {
    let mut hotcues = [None; dj_domain::HOTCUE_SLOTS];
    hotcues[1] = Some(60_000);
    let ctx = TriggerContext {
        hotcues,
        loop_region: Some((96_000, 144_000)),
        range_start: Some(48_000),
        range_stop: Some(192_000),
        ..base_ctx(None)
    };

    let target = resolve(&Trigger::Cue { slot: 2 }, &ctx).expect("the cue resolves");
    assert_eq!(target.frame, 60_000);

    let target = resolve(&Trigger::LoopStart, &ctx).expect("the loop start resolves");
    assert_eq!(target.frame, 96_000);

    let target = resolve(&Trigger::LoopEnd, &ctx).expect("the loop end resolves");
    assert_eq!(target.frame, 144_000);

    let target = resolve(&Trigger::RangeStart, &ctx).expect("the range start resolves");
    assert_eq!(target.frame, 48_000);

    let target = resolve(&Trigger::RangeStop, &ctx).expect("the range stop resolves");
    assert_eq!(target.frame, 192_000);
}

#[test]
fn a_missing_label_refuses_honestly() {
    let ctx = base_ctx(None);

    assert_eq!(
        resolve(&Trigger::Cue { slot: 1 }, &ctx),
        Err(Skipped::NoCue)
    );
    assert_eq!(resolve(&Trigger::LoopStart, &ctx), Err(Skipped::NoLoop));
    assert_eq!(resolve(&Trigger::LoopEnd, &ctx), Err(Skipped::NoLoop));
    assert_eq!(resolve(&Trigger::RangeStart, &ctx), Err(Skipped::NoRange));
    assert_eq!(resolve(&Trigger::RangeStop, &ctx), Err(Skipped::NoRange));
}

#[test]
fn a_script_that_is_too_big_is_refused() {
    let mut script = String::from(
        r#"{"id":"x","name":"X","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#,
    );
    script.push_str(&" ".repeat(MAX_JSON_BYTES));
    assert!(
        script.len() > MAX_JSON_BYTES,
        "the fixture must actually overflow the limit"
    );
    assert!(matches!(
        parse(&script),
        Err(dj_automation::ScriptError::JsonTooLarge { .. })
    ));
}

#[test]
fn a_script_with_too_many_events_is_refused() {
    let events = (0..dj_automation::MAX_EVENTS + 1)
        .map(|index| {
            format!(
                r#"{{"at":{{"type":"at_frame","frame":{}}},"do":["deck_a.play"]}}"#,
                index + 1
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let script = format!(r#"{{"id":"big","name":"Big","deck":"A","events":[{events}]}}"#);
    assert!(matches!(
        parse(&script),
        Err(dj_automation::ScriptError::TooManyEvents { .. })
    ));
}

#[test]
fn a_quit_action_is_refused_by_the_vocabulary() {
    // The engine never lets a script stop the application: the shared vocabulary has no quit action.
    assert!(dj_controller_core::Action::parse("quit").is_none());
    let script =
        r#"{"id":"x","name":"x","deck":"A","events":[{"at":{"type":"now"},"do":["quit"]}]}"#;
    assert!(matches!(
        parse(script),
        Err(dj_automation::ScriptError::UnknownAction { .. })
    ));
}

#[test]
fn a_script_at_the_registry_cap_still_parses() {
    // The cap is a count the engine keeps, not a property of the parse: a single script at the limit
    // parses fine, and each script the engine loads still has to pass the full validation.
    for index in 0..dj_automation::MAX_SCRIPTS {
        let script = format!(
            r#"{{"id":"s{index}","name":"S{index}","deck":"A","events":[{{"at":{{"type":"now"}},"do":["deck_a.play"]}}]}}"#
        );
        parse(&script).expect("a valid script");
    }
}

#[test]
fn a_script_with_a_bar_trigger_decodes_from_the_wire_format() {
    let script = r#"{"id":"x","name":"X","deck":"A","events":[{"at":{"type":"bar","bar":2.0},"do":["deck_a.play"]}]}"#;
    let parsed = parse(script).expect("the bar trigger decodes");
    assert_eq!(parsed.events[0].at, Trigger::Bar { bar: 2.0 });
}

#[test]
fn a_script_with_a_cue_trigger_decodes_from_the_wire_format() {
    let script = r#"{"id":"x","name":"X","deck":"A","events":[{"at":{"type":"cue","slot":3},"do":["deck_a.play"]}]}"#;
    let parsed = parse(script).expect("the cue trigger decodes");
    assert_eq!(parsed.events[0].at, Trigger::Cue { slot: 3 });
}

#[test]
fn a_trigger_outside_its_range_is_refused_at_load_time() {
    // A fractional beat below 1 is not a beat; a frame below 1 is not a frame; a slot past the last
    // hotcue is not a slot. These are the load-time refusals the plan promises.
    for (trigger, expectation) in [
        (r#"{"type":"beat","beat":0.5}"#, "beat"),
        (r#"{"type":"bar","bar":0.5}"#, "bar"),
        (r#"{"type":"at_frame","frame":0}"#, "frame"),
        (r#"{"type":"cue","slot":9}"#, "slot"),
    ] {
        let script = format!(
            r#"{{"id":"x","name":"X","deck":"A","events":[{{"at":{trigger},"do":["deck_a.play"]}}]}}"#
        );
        assert!(
            matches!(
                parse(&script),
                Err(dj_automation::ScriptError::InvalidTrigger { .. })
            ),
            "{expectation} must be refused: {script}"
        );
    }
}

#[test]
fn a_script_with_no_deck_is_refused() {
    let script = r#"{"id":"x","name":"X","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#;
    assert!(matches!(
        parse(script),
        Err(dj_automation::ScriptError::MissingDeck)
    ));
}

#[test]
fn scripts_accept_direct_engine_commands() {
    let script = r#"{"id":"mixer","name":"Mixer","deck":"A","events":[{"at":{"type":"now"},"commands":[{"SetChannelFader":{"deck":"A","position":0.25}},{"SetCrossfader":{"position":0.75}}]}]}"#;
    let parsed = parse(script).expect("MCP-backed command events parse");
    assert_eq!(parsed.events[0].actions, Vec::<String>::new());
    assert_eq!(
        parsed.events[0].commands,
        vec![
            dj_domain::DjCommand::SetChannelFader {
                deck: dj_domain::DeckId::A,
                position: 0.25,
            },
            dj_domain::DjCommand::SetCrossfader { position: 0.75 },
        ]
    );
}

#[test]
fn scripts_refuse_read_only_and_recursive_commands() {
    for command in [
        r#"{"QueryCollection":{"query":{"id":1}}}"#,
        r#"{"Script":{"op":{"Get":{"id":"nested"}}}}"#,
    ] {
        let script = format!(
            r#"{{"id":"invalid","name":"Invalid","deck":"A","events":[{{"at":{{"type":"now"}},"commands":[{command}]}}]}}"#
        );
        assert!(parse(&script).is_err(), "{command} must not be scheduled");
    }
}

#[test]
fn script_event_requires_an_action_or_command() {
    let script = r#"{"id":"empty","name":"Empty","deck":"A","events":[{"at":{"type":"now"},"commands":[]}]}"#;
    assert!(parse(script).is_err(), "empty events must be refused");
}
