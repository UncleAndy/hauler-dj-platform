//! A rescan identifies a track and measures nothing else.
//!
//! The owner's rule (02.12): rescanning a collection must not do the detailed analysis — only the analysis that creates
//! the chromakey the collection identifies a recording by. A record that is already beside the file is used as it
//! stands. These cases hold both halves: a new file gets its identity and no tempo or key, and a file with a record
//! keeps the grid and the key that record carries, even when its names are read again.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

fn scratch(tag: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("dj-rescan-identity-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch");
    root
}

/// A track long enough to have an identity: a chromaprint of half a second of a sine is no print at all, so this is the
/// same shape the duplicate tests measure — half a minute, the pitch moving every beat, which is what a print is made of.
fn track(root: &Path, title: &str) -> PathBuf {
    const PITCHES: [f64; 12] = [
        1.0, 1.122, 1.26, 1.335, 1.498, 1.682, 1.782, 2.0, 2.245, 2.52, 2.67, 2.997,
    ];
    let rate = 44_100_u32;
    let seconds = 30_u32;
    // The name carries the title: two tracks in one folder are two files, not one written twice.
    let path = root.join(format!("Artist - {title}.wav"));
    let samples = rate * seconds;
    let mut data = Vec::with_capacity(samples as usize * 2);
    let mut phase = 0.0_f64;
    let mut noise = 0x2545_F491_4F6C_DD1D_u64;
    let mut step_frequency = 220.0_f64;
    for index in 0..samples {
        if index.is_multiple_of(rate / 4) {
            noise = noise
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            step_frequency = 220.0 * PITCHES[(noise >> 33) as usize % PITCHES.len()];
        }
        phase += std::f64::consts::TAU * step_frequency / f64::from(rate);
        let value = (phase.sin() * 12_000.0) as i16;
        data.extend_from_slice(&value.to_le_bytes());
    }
    let mut wav = Vec::with_capacity(data.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((data.len() + 36) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    std::fs::write(&path, wav).expect("a track");
    let mut tags = dj_library::tags::read(&path).unwrap_or_default();
    tags.artist = "Artist".to_owned();
    tags.title = title.to_owned();
    tags.album = "Album".to_owned();
    tags.genre = "House".to_owned();
    dj_library::tags::write(&path, &tags).expect("write tags");
    path
}

#[test]
fn a_rescan_gives_a_new_file_its_identity_and_no_measurement() {
    let dir = scratch("new");
    let path = track(&dir, "Track");
    let store = dj_library::Store::new(dir.join("mirror"));

    assert!(
        dj_engine::meta::rescan_file(&store, "vol", &dir, &path, None),
        "the first look at a file writes its record"
    );

    let loaded = store.load("vol", &dir, &path).expect("the record is there");
    let meta = loaded.meta;
    assert!(
        meta.chromaprint.is_some(),
        "a rescan's one measurement is the identity the collection identifies the recording by"
    );
    assert_eq!(
        meta.tags.as_ref().map(|tags| tags.title.clone()),
        Some("Track".to_owned()),
        "the names are read from the tag"
    );
    assert!(
        meta.beatgrid.is_none(),
        "a rescan must not measure the tempo: that is detailed analysis, and the owner ruled it out"
    );
    assert!(
        meta.key.is_none(),
        "a rescan must not measure the key either"
    );
    assert!(
        meta.auto_gain_db.is_none(),
        "and it must not measure loudness: nothing but the identity is measured here"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_rescan_uses_the_record_that_is_already_beside_the_file() {
    let dir = scratch("kept");
    let path = track(&dir, "Track");
    let store = dj_library::Store::new(dir.join("mirror"));

    // What an import or an earlier measurement left there: a grid, a key, a rating. A rescan has no business replacing
    // any of it — a grid measured once is a decision, and measuring it again could answer differently.
    let print = dj_library::fingerprint::of_path(&path).expect("a fingerprint");
    let mut meta = dj_library::TrackMeta::new(print, 1_000);
    meta.beatgrid = Some(dj_library::BeatGrid {
        bpm: 120.0,
        first_beat_frame: 0,
        anchors: Vec::new(),
        beats_per_bar: 4,
    });
    meta.key = Some("8A".to_owned());
    meta.rating = 4;
    store.save("vol", &dir, &path, &meta).expect("a record");

    // The record carries no identity yet, so the rescan measures exactly that and leaves the rest alone.
    assert!(
        dj_engine::meta::rescan_file(&store, "vol", &dir, &path, None),
        "an identity that is missing is measured"
    );
    let measured = store.load("vol", &dir, &path).expect("the record").meta;
    assert!(
        measured.chromaprint.is_some(),
        "the identity is what a rescan measures"
    );
    assert_eq!(
        measured.beatgrid.as_ref().map(|grid| grid.bpm),
        Some(120.0),
        "the grid comes from the record, not from a measurement"
    );
    assert_eq!(measured.key.as_deref(), Some("8A"), "and so does the key");
    assert_eq!(measured.rating, 4, "and the rating");
    let print_before = measured.chromaprint.clone();

    // Nothing changed since: the second look writes nothing at all — no decode, no revision bump.
    assert!(
        !dj_engine::meta::rescan_file(&store, "vol", &dir, &path, None),
        "a record that is complete and unchanged is used as it stands"
    );

    // The name changed in another program: the rescan reads the tag again — a tag read, not a decode — and the
    // measurements stay exactly as they were.
    let mut tags = dj_library::tags::read(&path).expect("read tags");
    tags.title = "Renamed".to_owned();
    dj_library::tags::write(&path, &tags).expect("write tags");
    assert!(
        dj_engine::meta::rescan_file(&store, "vol", &dir, &path, None),
        "a name that changed is written"
    );
    let after = store.load("vol", &dir, &path).expect("the record").meta;
    assert_eq!(
        after.tags.as_ref().map(|tags| tags.title.clone()),
        Some("Renamed".to_owned()),
        "the new name reached the record"
    );
    assert_eq!(
        after.beatgrid.as_ref().map(|grid| grid.bpm),
        Some(120.0),
        "and the grid the record carried is still the one it carries"
    );
    assert_eq!(after.key.as_deref(), Some("8A"));
    assert_eq!(
        after.chromaprint, print_before,
        "the identity is not measured a second time: it is the one the record already had"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_whole_walk_identifies_and_measures_nothing_else() {
    // The pair the engine wires together: the walk, and the step that is `rescan_file` and nothing more. Two tracks on
    // two workers, and afterwards every record has an identity and no tempo, no key and no loudness.
    use std::sync::atomic::AtomicBool;

    let dir = scratch("walk");
    let first = track(&dir, "One");
    let second = track(&dir, "Two");
    let store = dj_library::Store::new(dir.join("mirror"));
    let cells = dj_engine::StateCells::new();
    let cancel = AtomicBool::new(false);
    let running = AtomicBool::new(true);
    let step = |file: &Path, index: Option<&mut dj_library::Index>| {
        dj_engine::meta::rescan_file(&store, "vol", &dir, file, index)
    };
    dj_engine::run_rescan(
        &[dir.display().to_string()],
        &cells,
        &cancel,
        &running,
        dj_engine::rescan_workers(),
        &step,
        None,
    );

    let state = cells.import().expect("the walk published its state");
    assert_eq!(state.total, 2, "two tracks were walked");
    assert_eq!(state.done, 2);
    assert!(!state.running);

    for path in [&first, &second] {
        let meta = store
            .load("vol", &dir, path)
            .expect("every walked file has a record")
            .meta;
        assert!(
            meta.chromaprint.is_some(),
            "{} has no identity",
            path.display()
        );
        assert!(
            meta.beatgrid.is_none(),
            "{} was measured for tempo",
            path.display()
        );
        assert!(
            meta.key.is_none(),
            "{} was measured for key",
            path.display()
        );
        assert!(
            meta.auto_gain_db.is_none(),
            "{} was measured for loudness",
            path.display()
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_file_nobody_touched_is_not_even_opened() {
    // What a resumed rescan costs on the part of the collection that is already done: one `stat`, not a tag read. The
    // proof is a record whose names disagree with the file that is still on disk — if the rescan opened the file, it
    // would read the tag and correct the record. It does not open it, so the record keeps what it had (owner's request,
    // 02.12).
    let dir = scratch("untouched");
    let path = track(&dir, "Track");
    let store = dj_library::Store::new(dir.join("mirror"));
    assert!(dj_engine::meta::rescan_file(
        &store, "vol", &dir, &path, None
    ));

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock")
        .as_millis() as u64;

    // A record written now, holding a name the file never had. The file itself is untouched: same length, older
    // timestamp.
    let mut meta = store.load("vol", &dir, &path).expect("the record").meta;
    meta.tags = Some(dj_library::meta::FileTags {
        artist: "Nobody".to_owned(),
        album: "Nowhere".to_owned(),
        title: "A name the file never had".to_owned(),
        genres: Vec::new(),
        genre_raw: None,
    });
    meta.updated_at_ms = now + 60_000;
    store
        .save("vol", &dir, &path, &meta)
        .expect("a record from the future");

    assert!(
        !dj_engine::meta::rescan_file(&store, "vol", &dir, &path, None),
        "an untouched file is not walked over again"
    );
    let kept = store.load("vol", &dir, &path).expect("the record").meta;
    assert_eq!(
        kept.tags.as_ref().map(|tags| tags.title.clone()),
        Some("A name the file never had".to_owned()),
        "the record was left as it stood, which is only possible if the file was never opened"
    );

    // The other side of the rule: a record older than the file is not trusted. This is what a tag edited in another
    // program looks like, and the rescan has to read it.
    let mut meta = store.load("vol", &dir, &path).expect("the record").meta;
    meta.updated_at_ms = 1_000;
    store
        .save("vol", &dir, &path, &meta)
        .expect("an older record");
    assert!(
        dj_engine::meta::rescan_file(&store, "vol", &dir, &path, None),
        "a file newer than its record is read again"
    );
    let refreshed = store.load("vol", &dir, &path).expect("the record").meta;
    assert_eq!(
        refreshed.tags.as_ref().map(|tags| tags.title.clone()),
        Some("Track".to_owned()),
        "the name in the file reached the record"
    );

    // And a file of another length is not the file the record describes, even with an older timestamp: it is read too.
    let mut longer = std::fs::read(&path).expect("the bytes");
    longer.extend_from_slice(&[0_u8; 64]);
    std::fs::write(&path, &longer).expect("a longer file");
    let mut meta = store.load("vol", &dir, &path).expect("the record").meta;
    meta.tags = Some(dj_library::meta::FileTags {
        artist: "Nobody".to_owned(),
        album: "Nowhere".to_owned(),
        title: "A name the file never had".to_owned(),
        genres: Vec::new(),
        genre_raw: None,
    });
    meta.updated_at_ms = now + 120_000;
    store
        .save("vol", &dir, &path, &meta)
        .expect("a later record");
    assert!(
        dj_engine::meta::rescan_file(&store, "vol", &dir, &path, None),
        "a file whose length changed is read even though its timestamp is older"
    );
    let again = store.load("vol", &dir, &path).expect("the record").meta;
    assert_eq!(
        again.tags.as_ref().map(|tags| tags.title.clone()),
        Some("Track".to_owned()),
        "the length is what told the rescan the file is not the one the record describes"
    );
    std::fs::remove_dir_all(&dir).ok();
}
