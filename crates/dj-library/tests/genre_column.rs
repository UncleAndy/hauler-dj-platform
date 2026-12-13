//! The genre a row shows is the one the links say.
//!
//! A track whose styles were split after the import has them in `track_genres` and not in `tracks.genre`,
//! and a list that read the column instead of the links showed nothing for exactly those tracks (owner's
//! report, 02.12).

#![allow(clippy::expect_used)]

use dj_library::TrackRow;

use dj_library::genres;
use dj_library::index::{Index, PageQuery};

fn row(fingerprint: &str) -> TrackRow {
    TrackRow {
        fingerprint: fingerprint.to_string(),
        path: format!("/music/{fingerprint}.wav"),
        artist: "Artist".to_string(),
        title: "Title".to_string(),
        album: "Album".to_string(),
        // What the import wrote: nothing, because the file carried no genre tag.
        genre: String::new(),
        year: None,
        bpm: None,
        musical_key: None,
        rating: 0,
        duration_frames: None,
        sample_rate: None,
        gain: 0.0,
        play_count: 0,
        last_played_ms: None,
        analysis_lock: false,
        bpm_trend: String::new(),
        analysis_level: "none".to_owned(),
    }
}

#[test]
fn the_page_shows_the_styles_the_links_hold() {
    let folder = std::env::temp_dir().join(format!("dj-genre-column-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let mut index = Index::open(&folder.join("library.db")).expect("an index");
    index
        .upsert_with_genres(&row("one"), &genres::split("Techno, House"))
        .expect("the row and its links");
    let page = index
        .page(&PageQuery {
            limit: 10,
            ..PageQuery::default()
        })
        .expect("a page");
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].genre, "House, Techno");
}

#[test]
fn a_track_without_links_keeps_the_string_it_was_imported_with() {
    let folder = std::env::temp_dir().join(format!("dj-genre-column-b-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let mut index = Index::open(&folder.join("library.db")).expect("an index");
    let mut imported = row("two");
    imported.genre = "Disco".to_string();
    index.upsert(&imported).expect("the row");
    let page = index
        .page(&PageQuery {
            limit: 10,
            ..PageQuery::default()
        })
        .expect("a page");
    assert_eq!(page.rows[0].genre, "Disco");
}
