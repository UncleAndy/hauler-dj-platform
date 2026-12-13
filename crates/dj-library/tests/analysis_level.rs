//! The analysis level is a fact about the record, read twice: once out of the side tables the page
//! reads, once off the record a row is built from.
//!
//! Both paths answer the same question — how deep the analysis of this track has gone — and the
//! whole point of the field is that the two never disagree. A row that says `detailed` while the
//! page says `base` would draw two colours for one track, and the window would sit between two
//! lies.

#![allow(clippy::expect_used)]

use std::path::PathBuf;

use dj_library::index::{row_of, Index, PageQuery, OrderBy};
use dj_library::meta::{BeatGrid, DetailedFeatures, Fingerprint, TrackMeta};
use dj_library::TrackRow;

/// A scratch folder for one run of this test; the same shape as the other index tests.
fn scratch(tag: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("dj-analysis-level-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder");
    folder
}

fn row(fingerprint: &str) -> TrackRow {
    TrackRow {
        fingerprint: fingerprint.to_string(),
        path: format!("/music/{fingerprint}.wav"),
        artist: "Artist".to_string(),
        title: "Title".to_string(),
        album: "Album".to_string(),
        genre: String::new(),
        year: None,
        bpm: None,
        musical_key: None,
        rating: 0,
        duration_frames: None,
        sample_rate: None,
        gain: 1.0,
        play_count: 0,
        last_played_ms: None,
        analysis_lock: false,
        bpm_trend: String::new(),
        analysis_level: "none".to_owned(),
    }
}

fn meta_of(key: &str) -> TrackMeta {
    // A record that only names the track; the level is what is added to it from here on.
    let mut parts = key.split(':');
    let size: u64 = parts.next().expect("size").parse().expect("size number");
    let head = parts.next().expect("head").to_string();
    let tail = parts.next().expect("tail").to_string();
    TrackMeta::new(
        Fingerprint {
            size,
            head,
            tail,
            duration_frames: None,
            sample_rate: None,
        },
        1_000_000,
    )
}

fn page_level(index: &Index, fingerprint: &str) -> String {
    let page = index
        .page(&PageQuery {
            order: vec![(OrderBy::Artist, true)],
            limit: 10,
            ..PageQuery::default()
        })
        .expect("page");
    page.rows
        .iter()
        .find(|row| row.fingerprint == fingerprint)
        .unwrap_or_else(|| panic!("{fingerprint} on the page"))
        .analysis_level
        .clone()
}

fn set_analysis(index: &mut Index, fingerprint: &str) {
    index
        .set_analysis(
            fingerprint,
            &dj_library::index::TrackAnalysis {
                key_confidence: Some(0.81),
                key_model: "test".to_string(),
                tempo_confidence: Some(0.93),
                tempo_model: "test".to_string(),
                analysis_version: 1,
            },
        )
        .expect("analysis");
}

/// The cheap Detailed pass: no leans, no layers.
fn cheap_detailed() -> DetailedFeatures {
    DetailedFeatures {
        version: 1,
        ..DetailedFeatures::default()
    }
}

#[test]
fn the_level_is_none_until_anything_is_measured() {
    let folder = scratch("none");
    let mut index = Index::open(&folder.join("library.db")).expect("index");
    index.upsert(&row("1:a:b")).expect("track");
    assert_eq!(
        page_level(&index, "1:a:b"),
        "none",
        "a track nobody measured is at none, not at some level invented elsewhere"
    );
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn a_base_measurement_puts_the_track_at_base() {
    let folder = scratch("base");
    let mut index = Index::open(&folder.join("library.db")).expect("index");
    index.upsert(&row("1:a:b")).expect("track");
    set_analysis(&mut index, "1:a:b");
    assert_eq!(page_level(&index, "1:a:b"), "base");

    // The same record built in memory answers the same way, off the same fields the writer uses.
    let mut meta = meta_of("1:a:b");
    meta.tempo_confidence = Some(0.93);
    meta.beatgrid = Some(BeatGrid {
        bpm: 128.0,
        first_beat_frame: 0,
        anchors: Vec::new(),
        beats_per_bar: 4,
    });
    let row_of = row_of(&meta, std::path::Path::new("/music/1:a:b.wav"));
    assert_eq!(
        row_of.analysis_level,
        page_level(&index, "1:a:b"),
        "the record and the side tables answer the same question the same way"
    );
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_cheap_pass_puts_the_track_at_detailed() {
    let folder = scratch("detailed");
    let mut index = Index::open(&folder.join("library.db")).expect("index");
    index.upsert(&row("1:a:b")).expect("track");
    set_analysis(&mut index, "1:a:b");
    index
        .set_detailed("1:a:b", &cheap_detailed())
        .expect("detailed");
    assert_eq!(page_level(&index, "1:a:b"), "detailed");

    let mut meta = meta_of("1:a:b");
    meta.beatgrid = Some(BeatGrid {
        bpm: 128.0,
        first_beat_frame: 0,
        anchors: Vec::new(),
        beats_per_bar: 4,
    });
    meta.detailed = Some(cheap_detailed());
    assert_eq!(
        row_of(&meta, std::path::Path::new("/music/1:a:b.wav")).analysis_level,
        page_level(&index, "1:a:b")
    );
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn any_deep_marker_puts_the_track_at_deep() {
    let folder = scratch("deep");
    let mut index = Index::open(&folder.join("library.db")).expect("index");
    let mut cases: Vec<(DetailedFeatures, &'static str)> = Vec::new();

    let mut stems = cheap_detailed();
    stems.stem_balance = Some([0.2, 0.2, 0.2, 0.2, 0.1, 0.1]);
    cases.push((stems, "stem_balance"));

    let mut vocals = cheap_detailed();
    vocals.vocal_score = Some(0.8);
    cases.push((vocals, "vocal_score"));

    let mut mood = cheap_detailed();
    mood.mood_clap2_label = Some("euphoric".to_string());
    cases.push((mood, "mood_clap2_label"));

    let mut leads = cheap_detailed();
    leads.lead_score = Some(0.7);
    cases.push((leads, "lead_score"));

    for (i, (detailed, marker)) in cases.iter_mut().enumerate() {
        let fingerprint = format!("1:{i}:b");
        index
            .upsert(&row(&fingerprint))
            .expect("track");
        set_analysis(&mut index, &fingerprint);
        index
            .set_detailed(&fingerprint, detailed)
            .expect("detailed");
        assert_eq!(
            page_level(&index, &fingerprint),
            "deep",
            "{marker} is a deep marker; the page must say deep"
        );

        let mut meta = meta_of(&fingerprint);
        meta.beatgrid = Some(BeatGrid {
            bpm: 128.0,
            first_beat_frame: 0,
            anchors: Vec::new(),
            beats_per_bar: 4,
        });
        meta.detailed = Some(detailed.clone());
        assert_eq!(
            row_of(
                &meta,
                std::path::Path::new(&format!("/music/{fingerprint}.wav"))
            )
            .analysis_level,
            page_level(&index, &fingerprint),
            "{marker}: record and table must agree"
        );
    }
    let _ = std::fs::remove_dir_all(&folder);
}
