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
