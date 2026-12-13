//! A search in Russian finds the row, whatever the case of the tags or of the typed needle.
//!
//! SQLite's own `lower()` folds ASCII and nothing else: `lower('Дорога')` is `'Дорога'`, so a needle
//! lowered in Rust never matched a Cyrillic tag. The list looked broken in Russian while working in
//! English (owner's report, 03.12).

#![allow(clippy::expect_used)]

use dj_library::index::{Index, PageQuery, TrackRow};

fn track(artist: &str, album: &str, title: &str) -> TrackRow {
    TrackRow {
        fingerprint: format!("fp-{artist}-{title}"),
        path: format!("/music/{artist} - {title}.wav"),
        artist: artist.to_string(),
        title: title.to_string(),
        album: album.to_string(),
        genre: "House".to_string(),
        year: Some(2024),
        bpm: Some(128.0),
        musical_key: Some("8A".to_string()),
        rating: 0,
        duration_frames: Some(384_000),
        sample_rate: Some(48_000),
        gain: 0.0,
        play_count: 0,
        last_played_ms: None,
        analysis_lock: false,
        bpm_trend: String::new(),
        analysis_level: "none".to_owned(),
    }
}

fn folder() -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!(
        "dj-search-case-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder");
    folder
}

fn rows_for(index: &Index, needle: &str) -> usize {
    let query = PageQuery {
        search: Some(needle.to_string()),
        limit: 100,
        ..PageQuery::default()
    };
    index.page(&query).expect("a page").rows.len()
}

#[test]
fn a_cyrillic_needle_matches_whatever_the_case() {
    let folder = folder();
    let mut index = Index::open(&folder.join("library.db")).expect("an index");
    index
        .rebuild(&[
            track("Мельница", "Дорога сна", "Дорога сна"),
            track("Кино", "Группа крови", "Группа крови"),
        ])
        .expect("two rows");

    for needle in ["дорога", "Дорога", "ДОРОГА", "дор", "ДОР"] {
        assert_eq!(
            rows_for(&index, needle),
            1,
            "the needle {needle:?} must find the row"
        );
    }
    assert_eq!(rows_for(&index, "группа"), 1);
    assert_eq!(
        rows_for(&index, "ГРУППА КРОВИ"),
        1,
        "the whole phrase is in neither cell... but the title holds both words"
    );
    assert_eq!(rows_for(&index, "мельница"), 1);
    assert_eq!(
        rows_for(&index, "ночной"),
        0,
        "a word nobody carries finds nothing"
    );
    // The genre is not one of the searched columns, and that is the collection's rule.
    assert_eq!(rows_for(&index, "house"), 0);
}

/// A wildcard the DJ typed is a character, not a pattern.
#[test]
fn a_wildcard_in_the_needle_is_a_character() {
    let folder = folder();
    let mut index = Index::open(&folder.join("library.db")).expect("an index");
    index
        .rebuild(&[
            track("100% Hits", "Сборник", "Один"),
            track("Кино", "Кровь", "Два"),
        ])
        .expect("two rows");

    assert_eq!(rows_for(&index, "100%"), 1, "the percent stands for itself");
    assert_eq!(
        rows_for(&index, "%"),
        1,
        "only the row that carries the sign"
    );
    assert_eq!(
        rows_for(&index, "_"),
        0,
        "an underscore is not a wildcard either"
    );
}
