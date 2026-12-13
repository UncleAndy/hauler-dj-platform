//! Two questions in flight must not eat each other's answers.
//!
//! The engine holds one queue of collection answers, and every snapshot carries the oldest one waiting. Before the
//! queue there was a single slot: the answer to the list's question and the answer to a check's question overwrote each
//! other, and the loser was gone before any snapshot carried it — a waiting client then sat in front of an engine that
//! had answered it correctly (found while measuring the thirty-thousand-track page, 02.12).

#![allow(clippy::expect_used)]

use dj_domain::{CollectionPage, CollectionRow};

fn row(at: usize) -> CollectionRow {
    CollectionRow {
        fingerprint: format!("1:{at}:abc"),
        path: format!("/music/Artist {at} - Title {at}.flac"),
        artist: format!("Artist {at}"),
        album: "Album".to_owned(),
        title: format!("Title {at}"),
        genre: "House".to_owned(),
        year: None,
        bpm: None,
        musical_key: None,
        rating: 0,
        duration_frames: None,
        sample_rate: None,
        analysis_lock: false,
        bpm_trend: String::new(),
        analysis_level: "none".to_owned(),
        last_played_ms: None,
    }
}

fn page(id: u64, rows: usize) -> CollectionPage {
    CollectionPage {
        id,
        total: rows,
        rows: (0..rows).map(row).collect(),
    }
}

fn take(cells: &dj_engine::StateCells) -> Option<CollectionPage> {
    cells.read(&[], 48_000, 1, 1).collection
}

#[test]
fn two_answers_wait_in_a_queue_and_leave_one_per_snapshot() {
    let cells = dj_engine::StateCells::new();
    // What the engine does when a check and the browser ask at the same time, in that order.
    cells.set_collection(page(2, 3));
    cells.set_collection(page(1111, 0));

    let first = take(&cells).expect("the first answer is carried");
    assert_eq!(first.id, 2, "the oldest answer goes out first");
    assert_eq!(first.rows.len(), 3);
    let second = take(&cells).expect("the second answer is carried too");
    assert_eq!(
        second.id, 1111,
        "the answer that used to be overwritten arrives"
    );
    assert!(
        take(&cells).is_none(),
        "each answer leaves the queue exactly once"
    );
}

#[test]
fn an_answer_asked_again_replaces_its_twin() {
    let cells = dj_engine::StateCells::new();
    cells.set_collection(page(7, 1));
    // The same question asked again before its answer was carried: one answer, and it is the newer one.
    cells.set_collection(page(7, 5));

    let carried = take(&cells).expect("one answer");
    assert_eq!(carried.id, 7);
    assert_eq!(carried.rows.len(), 5, "the newer answer is the one kept");
    assert!(take(&cells).is_none(), "and it is not queued twice");
}

#[test]
fn a_queue_nobody_reads_gives_up_its_oldest_answer_and_keeps_going() {
    // A client that stopped reading must not grow the engine's memory without end: the queue holds eight answers and
    // the oldest is given up on, which is a log line rather than a silent loss.
    let cells = dj_engine::StateCells::new();
    for id in 1..=12 {
        cells.set_collection(page(id, 1));
    }
    let mut carried = Vec::new();
    while let Some(answer) = take(&cells) {
        carried.push(answer.id);
    }
    assert_eq!(
        carried,
        vec![5, 6, 7, 8, 9, 10, 11, 12],
        "the eight newest answers are waiting; the four oldest were given up on"
    );
}

#[test]
fn the_playlist_answers_have_their_own_queue() {
    let cells = dj_engine::StateCells::new();
    cells.set_collection(page(1, 1));
    cells.set_playlist_page(page(2, 1));

    let snapshot = cells.read(&[], 48_000, 1, 1);
    assert_eq!(
        snapshot.collection.map(|carried| carried.id),
        Some(1),
        "the collection's answer"
    );
    assert_eq!(
        snapshot.playlist_page.map(|carried| carried.id),
        Some(2),
        "and the playlist's, in its own queue"
    );
}
