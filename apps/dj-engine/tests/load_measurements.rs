//! What a load does not have to decode again: a grid and a loudness correction the record already holds.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use dj_library::{Store, TrackMeta};

/// The counters of measurements are per process, so two tests measuring at once would each see the other's
/// decodes. One test at a time keeps every number where its test put it.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// A copy of the repository's own drum loop: a real recording with a beat in it, so a measurement has
/// something to find and a record has something to store.
fn track(folder: &Path) -> std::io::Result<PathBuf> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav");
    let path = folder.join("Measured.wav");
    std::fs::copy(fixture, &path)?;
    Ok(path)
}

fn prepare(
    path: &Path,
    known: &dj_engine::KnownMeta,
) -> std::result::Result<dj_engine::PreparedTrack, String> {
    dj_engine::prepare_track_with_key(path, 48_000, 2.0, 0.7, None, known, true)
}

#[test]
fn a_stored_grid_saves_the_tempo_decode() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let _alone = alone();
    let temp = std::env::temp_dir().join(format!("dj-grid-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    let mirror = temp.join("mirror");
    std::fs::create_dir_all(&music)?;
    std::fs::create_dir_all(&mirror)?;
    let path = track(&music)?;
    let store = Store::new(&mirror);
    let (volume, root) = ("vol", music.clone());

    // The first load measures the beat and leaves the grid in the record, the way the loader does.
    let first = prepare(&path, &dj_engine::KnownMeta::default())?;
    let Some(grid) = first.grid else {
        return Err("the first load must measure a grid".into());
    };
    assert!(
        dj_engine::meta::write_beatgrid(&store, volume, &root, &path, &grid, false)?,
        "the grid must land in the record"
    );

    // The second load has the record's word for it: no decode, and the grid still arrives.
    let before = dj_engine::beatmodel::measurements();
    let second = prepare(
        &path,
        &dj_engine::KnownMeta {
            grid: true,
            ..dj_engine::KnownMeta::default()
        },
    )?;
    let after = dj_engine::beatmodel::measurements();
    assert_eq!(
        before, after,
        "the loader decoded the file for a tempo the record already holds"
    );

    let mut restored = second;
    dj_engine::meta::restore(&mut restored, &store, volume, &root);
    assert!(
        restored.grid.is_some(),
        "the deck lost the grid the record holds"
    );

    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}

#[test]
fn a_stored_gain_saves_the_loudness_decode() -> std::result::Result<(), Box<dyn std::error::Error>>
{
    let _alone = alone();
    let temp = std::env::temp_dir().join(format!("dj-gain-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    let mirror = temp.join("mirror");
    std::fs::create_dir_all(&music)?;
    std::fs::create_dir_all(&mirror)?;
    let path = track(&music)?;
    let store = Store::new(&mirror);
    let (volume, root) = ("vol", music.clone());

    // A record that already carries a correction — the value does not matter here, only that the file is
    // not decoded again to find it.
    let mut record = TrackMeta::new(dj_library::fingerprint::of_path(&path)?, 1);
    record.auto_gain_db = Some(-3.0);
    store.save(volume, &root, &path, &record)?;

    let before = dj_analysis::loudness::measurements();
    let prepared = prepare(
        &path,
        &dj_engine::KnownMeta {
            auto_gain_db: Some(-3.0),
            ..dj_engine::KnownMeta::default()
        },
    )?;
    let after = dj_analysis::loudness::measurements();
    assert_eq!(
        before, after,
        "the loader decoded the file for a loudness the record already holds"
    );
    let expected = dj_analysis::loudness::gain_for(-3.0, 0.7);
    assert!(
        (prepared.static_info.auto_gain - expected).abs() < 1e-5,
        "the stored correction was not applied: {} instead of {expected}",
        prepared.static_info.auto_gain
    );

    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}

#[test]
fn a_fresh_track_is_measured_and_the_answer_is_kept()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let _alone = alone();
    let temp = std::env::temp_dir().join(format!("dj-gain-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    let mirror = temp.join("mirror");
    std::fs::create_dir_all(&music)?;
    std::fs::create_dir_all(&mirror)?;
    let path = track(&music)?;
    let store = Store::new(&mirror);
    let (volume, root) = ("vol", music.clone());

    let before = dj_analysis::loudness::measurements();
    let prepared = prepare(&path, &dj_engine::KnownMeta::default())?;
    let after = dj_analysis::loudness::measurements();
    assert_eq!(after, before + 1, "a fresh track must be measured once");
    let Some(correction) = prepared.auto_gain_correction_db else {
        return Err("the measurement must report the correction it applied".into());
    };
    assert!(
        dj_engine::meta::write_auto_gain(&store, volume, &root, &path, correction, false)?,
        "the correction must land in the record beside the track"
    );
    let stored = store.load(volume, &root, &path)?;
    assert!(
        stored.meta.auto_gain_db.is_some(),
        "the record beside the track says nothing about the loudness"
    );

    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}

/// A load is not an analysis.
///
/// The deck is the one place where a decode is a wait: the file is opened, the header read, the waveform built, and
/// the deck plays. Tempo, key and loudness are three full decodes the record can carry instead, and a track that has
/// none of them must still reach the deck — with no grid, no key, and unity gain, which is exactly what the deck
/// says it has. The measurement counters are the proof: they do not move.
#[test]
fn a_load_that_is_told_not_to_measure_measures_nothing()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let _alone = alone();
    let temp = std::env::temp_dir().join(format!("dj-load-no-measure-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    std::fs::create_dir_all(&music)?;
    // No record beside the copy: the deck knows nothing about this file.
    let path = track(&music)?;

    let tempos = dj_engine::beatmodel::measurements();
    let loudnesses = dj_analysis::loudness::measurements();
    let prepared = dj_engine::prepare_track_with_key(
        &path,
        48_000,
        2.0,
        0.7,
        None,
        &dj_engine::KnownMeta::default(),
        false,
    )?;
    let _ = std::fs::remove_dir_all(&temp);

    assert_eq!(
        dj_engine::beatmodel::measurements(),
        tempos,
        "a load must not decode the file for a tempo"
    );
    assert_eq!(
        dj_analysis::loudness::measurements(),
        loudnesses,
        "a load must not decode the file for a loudness"
    );
    assert!(prepared.grid.is_none(), "a load must not invent a grid");
    let track = prepared.track.ok_or("the deck must still hold the track")?;
    assert!(
        track.bpm.is_none(),
        "no tempo was measured, so none is claimed"
    );
    assert!(
        track.key.is_none(),
        "no key was measured, so none is claimed"
    );
    assert_eq!(
        prepared.auto_gain, 1.0,
        "an unmeasured track plays at unity"
    );
    assert!(
        prepared.static_info.auto_gain_db.is_none() && prepared.auto_gain_correction_db.is_none(),
        "an unmeasured track must publish no correction instead of zero decibels"
    );
    assert!(
        prepared.static_info.total_frames.unwrap_or(0) > 0,
        "the file is open and its length known: a load that measures nothing still loads"
    );
    Ok(())
}

/// What the rule is worth, in seconds.
///
/// The same file, twice: once the way a load asks for it now, once the way it was asked for before. The difference is
/// three full decodes — the tempo, the key and the loudness — and it is printed rather than asserted, because a test
/// that fails on a slow machine teaches nobody anything. Run it with `--nocapture` to read the two numbers.
#[test]
fn a_load_that_measures_costs_what_the_rule_saves()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let _alone = alone();
    let temp = std::env::temp_dir().join(format!("dj-load-cost-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    std::fs::create_dir_all(&music)?;
    let path = track(&music)?;

    let quiet = std::time::Instant::now();
    let without = dj_engine::prepare_track_with_key(
        &path,
        48_000,
        2.0,
        0.7,
        None,
        &dj_engine::KnownMeta::default(),
        false,
    )?;
    let measure_off = quiet.elapsed();

    let loud = std::time::Instant::now();
    let with = dj_engine::prepare_track_with_key(
        &path,
        48_000,
        2.0,
        0.7,
        None,
        &dj_engine::KnownMeta::default(),
        true,
    )?;
    let measure_on = loud.elapsed();
    let _ = std::fs::remove_dir_all(&temp);

    println!(
        "load without measurement: {:?} (grid {}, key {}); load with measurement: {:?} (grid {}, key {})",
        measure_off,
        without.grid.is_some(),
        without
            .track
            .as_ref()
            .and_then(|track| track.key.clone())
            .is_some(),
        measure_on,
        with.grid.is_some(),
        with.track
            .as_ref()
            .and_then(|track| track.key.clone())
            .is_some()
    );
    assert!(without.grid.is_none() && with.grid.is_some());
    Ok(())
}

#[test]
fn a_normal_analysis_measures_and_stores_the_level_correction()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let _alone = alone();
    let temp = std::env::temp_dir().join(format!("dj-analyze-gain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    let mirror = temp.join("mirror");
    std::fs::create_dir_all(&music)?;
    std::fs::create_dir_all(&mirror)?;
    let path = track(&music)?;
    let store = Store::new(&mirror);
    let (volume, root) = ("vol", music.clone());

    let before = dj_analysis::loudness::measurements();
    assert!(
        dj_engine::meta::analyze_file(&store, volume, &root, &path, false),
        "a normal analysis must measure the fresh track"
    );
    let after = dj_analysis::loudness::measurements();
    assert_eq!(
        after,
        before + 1,
        "a normal analysis must decode the loudness once"
    );
    let stored = store.load(volume, &root, &path)?;
    let correction = stored
        .meta
        .auto_gain_db
        .ok_or("the normal analysis left the record without an auto-gain correction")?;
    assert!(correction.is_finite(), "the correction must be a number");
    assert!(
        (correction - 7.67).abs() < 0.1,
        "the drum fixture asks for about +7.7 dB, got {correction}"
    );

    let loaded = prepare(
        &path,
        &dj_engine::KnownMeta {
            key: stored.meta.key.clone(),
            auto_gain_db: Some(correction as f32),
            grid: stored.meta.beatgrid.is_some(),
        },
    )?;
    let published = loaded
        .static_info
        .auto_gain_correction_db
        .ok_or("the next load did not take the stored correction")?;
    assert!(
        (published - correction as f32).abs() < 1e-3,
        "the next load shows {published} dB for a stored {correction} dB"
    );

    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}
