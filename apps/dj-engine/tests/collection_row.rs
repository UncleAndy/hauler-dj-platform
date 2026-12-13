//! The genre column's text: the styles a track belongs to, joined the way the list draws them.

use dj_library::TrackRow;

fn row_with_genre(genre: &str) -> TrackRow {
    TrackRow {
        fingerprint: "fp".to_string(),
        path: "/music/track.wav".to_string(),
        artist: "Artist".to_string(),
        title: "Title".to_string(),
        album: "Album".to_string(),
        genre: genre.to_string(),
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
        gain: 0.0,
        play_count: 0,
    }
}

#[test]
fn a_row_carries_its_styles_as_a_comma_separated_list() {
    let wire = dj_engine::collection_row(&row_with_genre("House, Deep House"));
    assert_eq!(wire.genre, "House, Deep House");
}

#[test]
fn a_track_with_no_style_says_nothing() {
    let wire = dj_engine::collection_row(&row_with_genre(""));
    assert_eq!(wire.genre, "");
}
