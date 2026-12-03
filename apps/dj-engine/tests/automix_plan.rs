#![allow(clippy::expect_used)]

//! The queue of a playthrough: what plays, what follows, and when the next load must start.
//!
//! The arithmetic is small and the numbers are the whole point: a load that starts at the joint starts the joint
//! late, and a queue that is read twice in one row decodes the same file twice.

use dj_engine::automix::{PRELOAD_LEAD_SECONDS, Plan};

const RATE: u32 = 48_000;

fn plan() -> Plan {
    Plan::new(
        7,
        vec![
            "/music/one.wav".to_string(),
            "/music/two.wav".to_string(),
            String::new(),
            "/music/four.wav".to_string(),
        ],
        0,
        2.0,
        RATE,
    )
    .expect("a queue")
}

#[test]
fn the_queue_is_what_it_was_when_the_playthrough_started() {
    let mut plan = plan();
    assert_eq!(plan.current(), Some("/music/one.wav"));
    assert_eq!(plan.next(), Some("/music/two.wav"));
    // An empty path is not a row: a playlist may name a file that is not there any more.
    assert_eq!(
        plan.of(),
        3,
        "the empty row is dropped, and the order is kept"
    );
    assert_eq!(plan.fade_frames, 2 * u64::from(RATE));
    assert_eq!(
        plan.lead_frames,
        (2.0 + f64::from(PRELOAD_LEAD_SECONDS)) as u64 * u64::from(RATE)
    );

    assert!(plan.advance());
    assert_eq!(plan.current(), Some("/music/two.wav"));
    assert_eq!(
        plan.next(),
        Some("/music/four.wav"),
        "the empty row is gone, not skipped over"
    );
    assert!(plan.advance());
    assert!(!plan.advance(), "the queue ends after its last row");
}

#[test]
fn the_next_track_is_asked_for_once() {
    let mut plan = plan();
    assert!(
        plan.wants_preload(),
        "a fresh row has not asked for its next yet"
    );
    assert!(
        !plan.wants_preload(),
        "asking twice would decode the same file twice"
    );
    plan.advance();
    assert!(plan.wants_preload(), "the next row asks for its own");
}

#[test]
fn a_playlist_that_holds_nothing_has_no_plan() {
    assert!(Plan::new(1, Vec::new(), 0, 4.0, RATE).is_none());
    assert!(Plan::new(1, vec![String::new(), "  ".to_string()], 0, 4.0, RATE).is_none());
}

#[test]
fn a_row_past_the_end_starts_at_the_last_one() {
    let plan =
        Plan::new(1, vec!["/a".to_string(), "/b".to_string()], 9, 4.0, RATE).expect("a queue");
    assert_eq!(
        plan.at, 1,
        "a start that names a row the list no longer has begins at its end"
    );
    assert_eq!(plan.current(), Some("/b"));
}

/// The tempo of a joint: the incoming track runs at the outgoing one's speed, and leaves at its own.
#[test]
fn a_joint_matches_a_tempo_it_can_reach() {
    use dj_engine::automix::{DEFAULT_BEAT_MATCH_PERCENT, match_ratio};

    // One hundred and twenty onto one hundred and twenty-eight: the incoming file runs nine percent slow,
    // which is inside the ten the owner allowed.
    let ratio =
        match_ratio(120.0, 128.0, DEFAULT_BEAT_MATCH_PERCENT).expect("a nine percent match");
    assert!((ratio - 0.9375).abs() < 1e-9, "the ratio was {ratio}");
    assert!(((ratio - 1.0).abs() - 0.0625).abs() < 1e-9);

    // The same two tracks the other way round: a faster file runs slow enough to meet.
    let up = match_ratio(128.0, 120.0, DEFAULT_BEAT_MATCH_PERCENT).expect("a seven percent match");
    assert!(
        (up - 1.066_666_666_666_666_7).abs() < 1e-9,
        "the ratio was {up}"
    );

    // Exactly at the limit is still a match; past it the tracks are different records.
    assert!(
        match_ratio(110.0, 100.0, 10.0).is_some(),
        "ten percent is the edge of the match"
    );
    assert!(
        match_ratio(110.5, 100.0, 10.0).is_none(),
        "a half percent past the edge is not a joint any more"
    );
    // The limit is the DJ's number, not the engine's: one pair, two limits, two answers.
    assert!(
        match_ratio(112.0, 100.0, 10.0).is_none(),
        "twelve percent is past a ten percent limit"
    );
    assert!(
        match_ratio(112.0, 100.0, 15.0).is_some(),
        "and inside a fifteen percent one"
    );
    assert!(
        match_ratio(112.0, 100.0, 0.0).is_none(),
        "a limit of zero matches nothing but a tempo that is already the same"
    );
    assert!(
        match_ratio(100.0, 100.0, 0.0).is_some(),
        "the same tempo is still the same tempo"
    );
    // A limit nobody could have meant: the default for a broken number, the top of the scale for a wild one.
    assert!(
        match_ratio(112.0, 100.0, f64::NAN).is_none(),
        "a limit that is not a number falls back to the default's ten"
    );
    assert!(
        match_ratio(140.0, 100.0, 900.0).is_some(),
        "a limit past half is half"
    );
    // A tempo nobody measured is not a tempo to match.
    assert!(match_ratio(0.0, 120.0, 10.0).is_none());
    assert!(match_ratio(120.0, f64::NAN, 10.0).is_none());
}

/// The walk back: the joint begins at the matched ratio and ends at the file's own.
#[test]
fn the_match_walks_back_to_the_files_own_speed() {
    use dj_engine::automix::ratio_at;

    let matched = 0.9375;
    assert!(
        (ratio_at(matched, 0.0) - matched).abs() < 1e-12,
        "the joint begins matched"
    );
    assert!(
        (ratio_at(matched, 1.0) - 1.0).abs() < 1e-12,
        "and ends at the file's own speed"
    );
    let middle = ratio_at(matched, 0.5);
    assert!(
        (middle - (matched + 1.0) / 2.0).abs() < 1e-12,
        "the walk is straight: {middle}"
    );
    // Nothing outside the joint changes anything.
    assert!((ratio_at(matched, -3.0) - matched).abs() < 1e-12);
    assert!((ratio_at(matched, 7.0) - 1.0).abs() < 1e-12);
}

/// The joint itself: the incoming track is put on the outgoing one's beat, and starts where that beat is.
///
/// This is the half of the request a fade cannot show on its own — the tempo and the phase — so it is checked
/// against the beat grid rather than through a sound card: the follower's beat at the frame the joint starts on
/// must stand where the master's beat stands.
#[test]
fn a_joint_starts_on_the_beat_of_the_track_that_plays() {
    use dj_domain::BeatGrid;
    use dj_engine::automix::beat_joint;
    use dj_sync::{DeckClock, Phase, Reading};

    const RATE: f64 = 48_000.0;
    let master_at = |bpm: f64, phase: f64| Reading {
        name: "the track that plays",
        tempo_bpm: bpm,
        phase: Phase::of(phase),
        age_ms: 0.0,
        running: true,
    };

    // A hundred and twenty-eight onto a hundred and twenty: inside the ten percent, so a joint is made.
    let grid = BeatGrid::single(128.0, 2_000).expect("a grid of one tempo");
    let follower = DeckClock {
        grid: &grid,
        source_rate: RATE,
        frame: 0,
        ratio: 1.0,
    };
    let joint = beat_joint(&master_at(120.0, 0.25), 1.0, &follower, true, 10.0)
        .expect("a match of eight percent");
    assert!(
        (joint.ratio - 0.9375).abs() < 1e-9,
        "the ratio was {}",
        joint.ratio
    );

    // The invariant the ear hears: the follower's beat at the joint's first frame stands on the master's.
    let beat = grid.beat_at(joint.start_frame, RATE);
    let phase = Phase::of(beat);
    assert!(
        (phase.value() - 0.25).abs() < 0.02,
        "the joint starts at phase {}, not on the master's 0.25",
        phase.value()
    );
    // And it never runs away: a jump of a whole beat or more would be a different bar, not a joint.
    let beat_frames = (60.0 / 128.0) * RATE;
    assert!(
        (joint.start_frame as f64) < beat_frames,
        "the joint starts {} frames in, a beat is {beat_frames}",
        joint.start_frame
    );

    // A fifth apart is no joint at ten percent, and a joint at twenty-five: the number decides.
    let far = BeatGrid::single(100.0, 0).expect("a grid");
    let far_follower = DeckClock {
        grid: &far,
        source_rate: RATE,
        frame: 0,
        ratio: 1.0,
    };
    assert!(
        beat_joint(&master_at(120.0, 0.0), 1.0, &far_follower, true, 10.0).is_none(),
        "a fifth apart at ten percent"
    );
    assert!(
        beat_joint(&master_at(120.0, 0.0), 1.0, &far_follower, true, 25.0).is_some(),
        "and a joint when the DJ allows a quarter"
    );
    assert!(
        beat_joint(&master_at(120.0, 0.25), 1.0, &follower, false, 10.0).is_none(),
        "the switch is off, so nothing is moved"
    );
}

/// Both decks walk one tempo: the owner's own example, a hundred and five against a hundred and twenty.
///
/// The incoming track is put on the outgoing one's speed, the outgoing one is walked towards the incoming
/// track's own, and at every frame of the fade the two hear the same tempo — that is what "no desync" means in
/// numbers, and it is the half the first version missed (owner's report, 03.12).
#[test]
fn both_decks_hold_one_tempo_through_the_joint() {
    use dj_domain::BeatGrid;
    use dj_engine::automix::{beat_joint, slide};
    use dj_sync::{DeckClock, Phase, Reading};

    const RATE: f64 = 48_000.0;
    let master = Reading {
        name: "the track that plays",
        tempo_bpm: 120.0,
        phase: Phase::of(0.0),
        age_ms: 0.0,
        running: true,
    };
    let grid = BeatGrid::single(105.0, 0).expect("a grid of one tempo");
    let follower = DeckClock {
        grid: &grid,
        source_rate: RATE,
        frame: 0,
        ratio: 1.0,
    };
    // Fifteen percent apart: past the default ten, inside the limit the DJ can set.
    let joint =
        beat_joint(&master, 1.0, &follower, true, 15.0).expect("a match of fourteen percent");

    // The incoming file runs fast enough to sound at a hundred and twenty; the outgoing one has to come down to
    // a hundred and five by the end of the fade.
    assert!(
        (joint.ratio - 120.0 / 105.0).abs() < 1e-9,
        "the incoming ratio was {}",
        joint.ratio
    );
    assert!(
        (joint.master_target_ratio - 105.0 / 120.0).abs() < 1e-9,
        "the outgoing ratio was {}",
        joint.master_target_ratio
    );

    // The invariant: at every frame of the fade the two decks hear one tempo.
    for frame in 0..=20 {
        let t = f64::from(frame) / 20.0;
        let incoming_heard = 105.0 * slide(joint.ratio, 1.0, t);
        let outgoing_heard = 120.0 * slide(1.0, joint.master_target_ratio, t);
        assert!(
            (incoming_heard - outgoing_heard).abs() < 1e-9,
            "at {t} the decks heard {incoming_heard} and {outgoing_heard}"
        );
    }
    // And they begin where they were and end on the incoming track's own tempo, both of them.
    assert!(
        (105.0 * slide(joint.ratio, 1.0, 0.0) - 120.0).abs() < 1e-9,
        "the joint begins at the old tempo"
    );
    assert!(
        (105.0 * slide(joint.ratio, 1.0, 1.0) - 105.0).abs() < 1e-9,
        "and ends at the new one"
    );
    assert!(
        (120.0 * slide(1.0, joint.master_target_ratio, 1.0) - 105.0).abs() < 1e-9,
        "the outgoing track ends there too"
    );
}
