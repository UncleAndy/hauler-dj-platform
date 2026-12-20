//! A forced Base collection pass may re-measure tempo, key and loudness, but it must not erase the
//! Detailed features already stored beside the track.

use std::path::PathBuf;

use dj_library::{DetailedFeatures, Store};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav")
}

#[test]
fn a_forced_base_analysis_keeps_the_detailed_features()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let temp = std::env::temp_dir().join(format!("dj-base-collection-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    let mirror = temp.join("mirror");
    std::fs::create_dir_all(&music)?;
    std::fs::create_dir_all(&mirror)?;
    let track = music.join("Detailed.wav");
    std::fs::copy(fixture(), &track)?;

    let store = Store::new(&mirror);
    let (volume, root) = ("vol", music.clone());
    let features = DetailedFeatures {
        energy: 0.63,
        mood_clap2_label: Some("calm".to_string()),
        stem_balance: Some([0.1, 0.2, 0.3, 0.4, 0.0, 0.0]),
        ..DetailedFeatures::default()
    };
    assert!(
        dj_engine::meta::write_detailed(&store, volume, &root, &track, &features)?,
        "the detailed record must be written first"
    );
    let before = store.load(volume, &root, &track)?.meta;
    assert_eq!(before.detailed.as_ref(), Some(&features));

    assert!(
        dj_engine::meta::analyze_file(&store, volume, &root, &track, true),
        "the forced Base pass must write its measurements"
    );
    let after = store.load(volume, &root, &track)?.meta;
    assert_eq!(
        after.detailed, before.detailed,
        "the forced Base analysis changed the Detailed record"
    );
    assert!(
        after.beatgrid.is_some() || after.key.is_some() || after.auto_gain_db.is_some(),
        "the forced Base pass wrote none of the Base fields"
    );
    assert!(
        after.revision > before.revision,
        "the forced Base pass must update the record"
    );

    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}

#[test]
fn a_zero_or_absent_loudness_correction_is_measured_again()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let temp = std::env::temp_dir().join(format!("dj-base-loudness-zero-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let music = temp.join("music");
    let mirror = temp.join("mirror");
    std::fs::create_dir_all(&music)?;
    std::fs::create_dir_all(&mirror)?;
    let track = music.join("Quiet.wav");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav");
    std::fs::copy(&fixture, &track)?;
    let store = Store::new(&mirror);
    let (volume, root) = ("vol", music.clone());

    assert!(
        dj_engine::meta::write_auto_gain(&store, volume, &root, &track, 0.0, true)?,
        "the zero correction is written first"
    );
    let before = store.load(volume, &root, &track)?.meta;
    assert_eq!(before.auto_gain_db, Some(0.0));
    assert!(
        dj_engine::meta::measure_auto_gain(&store, volume, &root, &track, false),
        "a zero correction must be measured again without force"
    );
    let after = store.load(volume, &root, &track)?.meta;
    assert_ne!(
        after.auto_gain_db,
        Some(0.0),
        "the measured correction replaced the zero"
    );
    assert!(after.revision > before.revision, "the record was rewritten");

    assert!(
        dj_engine::meta::write_auto_gain(&store, volume, &root, &track, -3.0, true)?,
        "a real correction is installed"
    );
    let saved = store.load(volume, &root, &track)?.meta;
    assert!(
        !dj_engine::meta::measure_auto_gain(&store, volume, &root, &track, false),
        "a real correction is not measured again without force"
    );
    let kept = store.load(volume, &root, &track)?.meta;
    assert_eq!(kept.auto_gain_db, Some(-3.0));
    assert_eq!(kept.revision, saved.revision);

    let absent = music.join("Absent.wav");
    std::fs::copy(fixture, &absent)?;
    assert!(
        dj_engine::meta::measure_auto_gain(&store, volume, &root, &absent, false),
        "a track without a correction gets one without force"
    );
    let measured = store.load(volume, &root, &absent)?.meta;
    assert!(
        dj_engine::meta::has_loudness_correction(measured.auto_gain_db),
        "the absent correction was filled"
    );

    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}
