#![allow(clippy::expect_used, clippy::unwrap_used)]

use dj_domain::{DjCommand, ScheduledCommand};
use dj_engine::auto_cues;
use dj_engine::meta::{AutoCueOutcome, write_auto_cues};
use dj_library::{Anchor, BeatGrid, Cue, DetailedFeatures, Fingerprint, TrackMeta};
use std::path::PathBuf;

fn record(deep: bool) -> TrackMeta {
    let mut meta = TrackMeta::new(
        Fingerprint {
            size: 1,
            head: "a".to_owned(),
            tail: "b".to_owned(),
            duration_frames: Some(24_000),
            sample_rate: Some(1_000),
        },
        0,
    );
    meta.beatgrid = Some(BeatGrid {
        bpm: 120.0,
        first_beat_frame: 0,
        anchors: vec![Anchor {
            frame: 0,
            beat: 0,
            bpm: Some(120.0),
        }],
        beats_per_bar: 4,
    });
    let mut detailed = DetailedFeatures {
        energy_curve: vec![0.1; 32],
        intro_end_ms: Some(5_200),
        ..DetailedFeatures::default()
    };
    if deep {
        detailed.stem_balance = Some([0.2, 0.2, 0.2, 0.2, 0.1, 0.1]);
    }
    meta.detailed = Some(detailed);
    meta
}

#[test]
fn auto_cues_requires_full_deep_analysis() {
    assert!(auto_cues::generate(&record(false)).is_empty());
    assert!(!auto_cues::generate(&record(true)).is_empty());
}

#[test]
fn auto_cues_only_uses_free_slots_and_names_intro_boundary() {
    let mut meta = record(true);
    meta.cues = vec![
        Cue {
            slot: 0,
            frame: 1_000,
            label: Some("Manual".to_owned()),
            color: None,
        },
        Cue {
            slot: 2,
            frame: 3_000,
            label: None,
            color: None,
        },
    ];
    let existing = meta.cues.clone();
    let additions = auto_cues::generate(&meta);
    assert!(!additions.is_empty());
    assert!(additions.iter().all(|cue| cue.slot != 0 && cue.slot != 2));
    assert_eq!(additions[0].label.as_deref(), Some("Intro end"));
    assert_eq!(
        meta.cues, existing,
        "generation must not mutate existing cues"
    );
}

#[test]
fn auto_cues_snap_candidates_to_the_nearest_bar() {
    let mut meta = record(true);
    meta.detailed.as_mut().unwrap().outro_start_ms = None;
    let cues = auto_cues::generate(&meta);
    assert_eq!(cues.len(), 1);
    assert_eq!(cues[0].frame, 6_000);
    assert_eq!(cues[0].label.as_deref(), Some("Intro end"));
}

#[test]
fn energy_transitions_are_named_by_direction() {
    let mut meta = record(true);
    let detailed = meta.detailed.as_mut().expect("deep features");
    detailed.intro_end_ms = None;
    detailed.energy_curve = vec![0.1; 32];
    for value in &mut detailed.energy_curve[6..] {
        *value = 0.8;
    }
    for value in &mut detailed.energy_curve[21..] {
        *value = 0.2;
    }

    let cues = auto_cues::generate(&meta);
    assert_eq!(cues.len(), 2);
    assert_eq!(cues[0].label.as_deref(), Some("Energy rise"));
    assert_eq!(cues[1].label.as_deref(), Some("Energy drop"));
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dj-auto-cues-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn outro_boundary_is_named_explicitly() {
    let mut meta = record(true);
    let detailed = meta.detailed.as_mut().expect("deep features");
    detailed.intro_end_ms = None;
    detailed.outro_start_ms = Some(15_200);

    let cues = auto_cues::generate(&meta);
    assert_eq!(cues.len(), 1);
    assert_eq!(cues[0].label.as_deref(), Some("Outro start"));
}

#[test]
fn vocal_and_lead_changes_are_named_by_source_and_direction() {
    let mut curve = vec![0.0; 32];
    curve[8..].fill(0.8);
    curve[22..].fill(0.2);

    let mut vocal_meta = record(true);
    let vocal_features = vocal_meta.detailed.as_mut().expect("deep features");
    vocal_features.intro_end_ms = None;
    vocal_features.vocal_activity = Some(curve.clone());
    let vocal_cues = auto_cues::generate(&vocal_meta);
    assert_eq!(
        vocal_cues
            .iter()
            .map(|cue| cue.label.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("Vocal entry"), Some("Vocal exit")]
    );

    let mut lead_meta = record(true);
    let lead_features = lead_meta.detailed.as_mut().expect("deep features");
    lead_features.intro_end_ms = None;
    lead_features.lead_activity = Some(curve);
    let lead_cues = auto_cues::generate(&lead_meta);
    assert_eq!(
        lead_cues
            .iter()
            .map(|cue| cue.label.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("Lead entry"), Some("Lead exit")]
    );
}

#[test]
fn auto_cues_persist_without_replacing_manual_cues() {
    let dir = scratch("persist");
    let track = dir.join("song.wav");
    std::fs::write(&track, b"audio").expect("track");
    let store = dj_library::Store::new(dir.join("mirror"));
    let mut meta = record(true);
    meta.cues = vec![Cue {
        slot: 0,
        frame: 1_000,
        label: Some("Manual".to_owned()),
        color: Some("#123456".to_owned()),
    }];
    store
        .save("volume", &dir, &track, &meta)
        .expect("initial metadata");

    assert_eq!(
        write_auto_cues(&store, "volume", &dir, &track).expect("write cues"),
        AutoCueOutcome::Added(vec![dj_library::Cue {
            slot: 1,
            frame: 6_000,
            label: Some("Intro end".to_owned()),
            color: None,
        }])
    );
    let updated = store
        .load("volume", &dir, &track)
        .expect("updated metadata")
        .meta;
    assert_eq!(updated.cues.len(), 2);
    assert_eq!(updated.cues[0], meta.cues[0]);
    assert_eq!(updated.cues[1].slot, 1);
    assert_eq!(updated.cues[1].frame, 6_000);
    assert_eq!(updated.cues[1].label.as_deref(), Some("Intro end"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_cues_do_not_write_a_non_deep_record() {
    let dir = scratch("non-deep");
    let track = dir.join("song.wav");
    std::fs::write(&track, b"audio").expect("track");
    let store = dj_library::Store::new(dir.join("mirror"));
    let mut meta = record(false);
    meta.cues.push(Cue {
        slot: 0,
        frame: 1_000,
        label: None,
        color: None,
    });
    store
        .save("volume", &dir, &track, &meta)
        .expect("initial metadata");

    assert_eq!(
        write_auto_cues(&store, "volume", &dir, &track).expect("skip non-deep"),
        AutoCueOutcome::SkippedNotDeep
    );
    let unchanged = store
        .load("volume", &dir, &track)
        .expect("metadata remains")
        .meta;
    assert_eq!(unchanged.revision, meta.revision);
    assert_eq!(unchanged.cues, meta.cues);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_cues_command_routes_to_the_off_audio_worker() {
    let command = ScheduledCommand {
        id: 17,
        effective_sample: 0,
        command: DjCommand::AutoCues {
            paths: vec!["/music/song.wav".to_owned()],
        },
    };
    assert!(command.command.is_critical());
    assert_eq!(
        serde_json::to_value(&command.command).expect("wire command"),
        serde_json::json!({"AutoCues": {"paths": ["/music/song.wav"]}})
    );
    match dj_engine::route(&command) {
        dj_engine::Routed::AutoCues { command_id, paths } => {
            assert_eq!(command_id, 17);
            assert_eq!(paths, vec!["/music/song.wav"]);
        }
        _ => panic!("AutoCues must not reach the renderer"),
    }
}
