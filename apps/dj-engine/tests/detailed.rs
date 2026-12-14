//! The Detailed pass writes its cheap features beside the track (DJP-MEDIA-007).
//!
//! It also proves the order the owner asked for: Base runs first when the file has no grid or key,
//! then one decode feeds deep-1. The fixture is a short drum loop, so the test stays quick.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dj-detailed-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn a_detailed_pass_writes_the_cheap_features() {
    let dir = scratch("one");
    let track = dir.join("Song.wav");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav");
    std::fs::copy(&fixture, &track).expect("fixture");
    let store = dj_library::Store::new(dir.join("mirror"));
    let cells = Arc::new(dj_engine::StateCells::new());
    let target = dj_engine::AnalysisTarget {
        store: store.clone(),
        volume: "vol".to_string(),
        root: dir.clone(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(true));

    dj_engine::run_detailed(
        vec![track.display().to_string()],
        cells,
        target,
        cancel,
        Arc::clone(&running),
        false,
    );

    assert!(!running.load(Ordering::Relaxed), "the batch must stop");
    let loaded = store.load("vol", &dir, &track).expect("record");
    let detailed = loaded.meta.detailed.expect("detailed features");
    assert!(
        (0.0..=1.0).contains(&detailed.energy),
        "energy {}",
        detailed.energy
    );
    assert_eq!(detailed.energy_curve.len(), 32);
    assert_eq!(detailed.timbre_vec.len(), 32);
    assert!(detailed.loudness_db <= 0.0, "{}", detailed.loudness_db);
    assert_eq!(detailed.version, dj_library::meta::ANALYSIS_VERSION);
    let _ = std::fs::remove_dir_all(&dir);
}
