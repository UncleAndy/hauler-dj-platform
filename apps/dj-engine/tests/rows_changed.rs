//! A row whose numbers moved is carried by a snapshot, once, and the screen patches it where it stands.
//!
//! A track loaded from the collection is analysed on the way into a deck: the deck shows the tempo and the key,
//! and the page the list was built from knows neither. The list is not asked again for that — a page replaces
//! every row and moves the DJ's window — so the row travels with the snapshot instead (owner's request, 02.12).

#![allow(clippy::expect_used)]

use dj_library::TrackRow;

fn row(fingerprint: &str, bpm: Option<f64>, key: Option<&str>) -> TrackRow {
    TrackRow {
        fingerprint: fingerprint.to_owned(),
        path: format!("/music/{fingerprint}.flac"),
        artist: "Artist".to_owned(),
        title: format!("Title {fingerprint}"),
        album: "Album".to_owned(),
        genre: String::new(),
        year: None,
        bpm,
        musical_key: key.map(str::to_owned),
        rating: 0,
        duration_frames: Some(48_000 * 180),
        sample_rate: Some(48_000),
        gain: 1.0,
        play_count: 0,
        last_played_ms: None,
        analysis_lock: false,
        bpm_trend: String::new(),
        analysis_level: "none".to_owned(),
    }
}

fn take(cells: &dj_engine::StateCells) -> Vec<dj_domain::CollectionRow> {
    cells.read(&[], 48_000, 1, 1).rows_changed
}

#[test]
fn a_changed_row_is_carried_once_and_then_the_snapshot_is_quiet() {
    let cells = dj_engine::StateCells::new();
    cells.publish_row(row("1:9:abc", Some(128.0), Some("8d")));

    let carried = take(&cells);
    assert_eq!(carried.len(), 1, "the row is in the snapshot");
    assert_eq!(carried[0].fingerprint, "1:9:abc");
    assert_eq!(carried[0].bpm, Some(128.0));
    assert_eq!(carried[0].musical_key.as_deref(), Some("8d"));
    assert!(
        take(&cells).is_empty(),
        "and it leaves the queue exactly once: a row repeated twenty times a second is a redraw nobody asked for"
    );
}

#[test]
fn the_same_row_twice_is_one_row_and_the_later_one_wins() {
    // A load writes the grid and then the key: two writes, one row, and the client wants the last of them.
    let cells = dj_engine::StateCells::new();
    cells.publish_row(row("1:9:abc", Some(128.0), None));
    cells.publish_row(row("1:9:abc", Some(128.0), Some("8d")));

    let carried = take(&cells);
    assert_eq!(carried.len(), 1, "one row, not two");
    assert_eq!(
        carried[0].musical_key.as_deref(),
        Some("8d"),
        "the newer numbers are the ones carried"
    );
}

#[test]
fn a_burst_of_rows_keeps_the_newest_and_does_not_grow_without_end() {
    let cells = dj_engine::StateCells::new();
    for at in 0..100 {
        cells.publish_row(row(&format!("1:{at}:abc"), Some(120.0), None));
    }
    let carried = take(&cells);
    assert_eq!(carried.len(), 64, "the queue is bounded");
    assert_eq!(
        carried.last().map(|row| row.fingerprint.as_str()),
        Some("1:99:abc"),
        "the newest row is kept"
    );
}

#[test]
fn a_refreshed_row_reaches_the_sink_the_engine_installs() {
    // The writers are the loader, the measurement batch and the edits; they all end in `refresh_row`, which
    // hands the row to whatever the engine installed at start.
    let (sender, receiver) = std::sync::mpsc::channel();
    dj_engine::meta::set_row_sink(Box::new(move |row| {
        let _ = sender.send(row);
    }));
    dj_engine::meta::announce_row(row("1:42:abc", Some(174.0), Some("5m")));

    let arrived = receiver
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("the row reaches the sink");
    assert_eq!(arrived.fingerprint, "1:42:abc");
    assert_eq!(arrived.bpm, Some(174.0));
    assert_eq!(arrived.musical_key.as_deref(), Some("5m"));
}
