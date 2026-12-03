//! A playlist whose rows the index lost is filled from its file, not emptied into it.
//!
//! A rebuild of the collection (the genres pass, a rescan) writes the index from `.djmeta` and the playlists
//! table loses its rows: the playlists stay, known by name, and hold nothing. The file in the mirror still
//! names the tracks, and the startup pass used to leave that case alone — then rewrote the mirror from the
//! empty index, which is the DJ's set gone for good (owner's report, 02.12: a playlist that had three tracks
//! counted one after a track was added).

#![allow(clippy::expect_used)]

use dj_library::index::Index;

fn playlist_row(index: &Index, name: &str) -> Option<i64> {
    index
        .playlists()
        .ok()?
        .into_iter()
        .find(|row| row.name == name)
        .map(|row| row.id)
}

#[test]
fn an_empty_playlist_is_filled_from_its_file() {
    let folder = std::env::temp_dir().join(format!("dj-playlist-refill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder");
    let mirror = folder.join("mirror");
    std::fs::create_dir_all(&mirror).expect("a mirror");

    let mut index = Index::open(&folder.join("library.db")).expect("an index");
    let id = index.playlist_create("Set", "", 7).expect("a playlist");
    let tracks: Vec<dj_library::PlaylistTrackRow> = (0..3)
        .map(|at| dj_library::PlaylistTrackRow {
            fingerprint: format!("fp{at}"),
            path: format!("/music/Track {at}.wav"),
        })
        .collect();
    index
        .playlist_set_tracks(id, &tracks, 7)
        .expect("three rows");
    dj_engine::playlists::sync(&index, &mirror).expect("the file");

    // What a rebuild of the collection does to the index: the playlist stays, its rows go.
    index.playlist_set_tracks(id, &[], 8).expect("emptied");
    assert!(index.playlist_tracks(id).expect("rows").is_empty());

    let tree = dj_engine::playlists::startup_pass(&mut index, &mirror).expect("the pass");
    let counted = tree
        .playlists
        .iter()
        .find(|row| row.id == id)
        .map(|row| row.tracks)
        .unwrap_or(0);
    assert_eq!(counted, 3, "the pass must bring the three rows back");
    assert_eq!(index.playlist_tracks(id).expect("rows").len(), 3);
    assert_eq!(playlist_row(&index, "Set"), Some(id));
}
