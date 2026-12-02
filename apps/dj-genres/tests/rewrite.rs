//! The reprocessing tool, end to end: records in, records and index out.
//!
//! The tool is a binary, so these tests run it the way a DJ would: a temporary collection, the real
//! process, the real database, and the files read back afterwards.
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

use dj_library::genres::UNKNOWN_STYLE;
use dj_library::{Index, TrackMeta, fingerprint};

fn scratch(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("dj-genres-tool-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("collection")).expect("scratch");
    root
}

/// A record beside a track. The tool reads metadata, not audio, so the bytes only have to differ per track.
fn record(collection: &Path, name: &str, genres: &[&str], raw: Option<&str>) -> PathBuf {
    let track = collection.join("A").join("T").join(name);
    std::fs::create_dir_all(track.parent().expect("parent")).expect("dirs");
    std::fs::write(&track, format!("not audio: {name}")).expect("track");
    let mut meta = TrackMeta::new(fingerprint::of_path(&track).expect("fingerprint"), 1_000);
    meta.tags = Some(dj_library::meta::FileTags {
        artist: "A".to_owned(),
        title: name.trim_end_matches(".wav").to_owned(),
        album: "T".to_owned(),
        genres: genres.iter().map(|genre| (*genre).to_owned()).collect(),
        genre_raw: raw.map(str::to_owned),
    });
    let path = dj_library::sidecar::file_of(&track).expect("record path");
    dj_library::sidecar::write(&path, &meta).expect("record");
    path
}

fn run(root: &Path, extra: &[&str]) -> String {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_dj-genres"))
        .arg("--roots")
        .arg(root.join("collection"))
        .arg("--database")
        .arg(root.join("library.db"))
        .args(extra)
        .output()
        .expect("dj-genres runs");
    assert!(
        output.status.success(),
        "dj-genres failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn genres_of(path: &Path) -> Vec<String> {
    dj_library::sidecar::read(path)
        .expect("record")
        .tags
        .expect("tags")
        .genres
}

/// The index answers in its own order (by name): compare sets, not sequences.
fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

fn key_of(path: &Path) -> String {
    dj_library::sidecar::read(path)
        .expect("record")
        .fingerprint
        .key()
}

#[test]
fn a_whole_tag_is_split_into_the_styles_it_names() {
    let root = scratch("four");
    let collection = root.join("collection");
    let whole = "Electro Dance Pop International Pop Disco";
    let path = record(&collection, "One.wav", &[whole], Some(whole));

    let report = run(&root, &[]);
    assert!(report.contains("1 changed"), "report: {report}");
    assert!(
        report.contains("what changed:") && report.contains("Dance-Pop"),
        "the report names what it did: {report}"
    );
    assert_eq!(
        genres_of(&path),
        vec!["Electro", "Dance-Pop", "International Pop", "Disco"]
    );

    let index = Index::open(&root.join("library.db")).expect("index");
    assert_eq!(
        sorted(index.genres_of(&key_of(&path)).expect("genres")),
        sorted(vec![
            "Electro".to_owned(),
            "Dance-Pop".to_owned(),
            "International Pop".to_owned(),
            "Disco".to_owned(),
        ]),
        "the index says the same as the record"
    );
    assert_eq!(index.genre_list().expect("list").len(), 4);
}

#[test]
fn a_second_run_changes_nothing() {
    let root = scratch("again");
    let whole = "Melodic House & Techno, DnB";
    let path = record(&root.join("collection"), "One.wav", &[whole], Some(whole));

    run(&root, &[]);
    let after_first = std::fs::read(&path).expect("record");
    let report = run(&root, &[]);
    assert!(
        report.contains("0 records, 0 changed") || report.contains("1 records, 0 changed"),
        "the second run has nothing to do: {report}"
    );
    assert_eq!(
        std::fs::read(&path).expect("record"),
        after_first,
        "a record that is already right is not written again"
    );
    assert_eq!(
        genres_of(&path),
        vec!["Melodic House", "Techno", "Drum & Bass"]
    );
}

#[test]
fn a_dry_run_writes_nothing() {
    let root = scratch("dry");
    let whole = "Electro Dance Pop International Pop Disco";
    let path = record(&root.join("collection"), "One.wav", &[whole], Some(whole));
    let before = std::fs::read(&path).expect("record");

    let report = run(&root, &["--dry-run"]);
    assert!(report.contains("dry run"), "report: {report}");
    assert_eq!(
        std::fs::read(&path).expect("record"),
        before,
        "the record stayed as it was"
    );
    assert!(
        !root.join("library.db").exists(),
        "a dry run does not build the index either"
    );
}

#[test]
fn a_record_without_a_raw_tag_is_split_from_the_list_it_carries() {
    // A record written before the field existed: the only thing left of the tag is the list, and the file
    // beside it is not audio, so the tool has to fall back on the list.
    let root = scratch("fallback");
    let path = record(
        &root.join("collection"),
        "One.wav",
        &["Electro Dance Pop International Pop Disco"],
        None,
    );
    run(&root, &[]);
    assert_eq!(
        genres_of(&path),
        vec!["Electro", "Dance-Pop", "International Pop", "Disco"]
    );
    assert_eq!(
        dj_library::sidecar::read(&path)
            .expect("record")
            .tags
            .expect("tags")
            .genre_raw,
        Some("Electro Dance Pop International Pop Disco".to_owned()),
        "the tag it was split from is kept for the next pass"
    );
}

#[test]
fn the_style_table_holds_only_the_styles_the_tracks_have() {
    let root = scratch("db-rule");
    let collection = root.join("collection");
    let soul = record(&collection, "One.wav", &["R&B/Soul"], Some("R&B/Soul"));
    let unknown = record(
        &collection,
        "Two.wav",
        &["Various Artists"],
        Some("Various Artists"),
    );

    run(&root, &[]);
    let index = Index::open(&root.join("library.db")).expect("index");
    let listed: Vec<String> = index
        .genre_list()
        .expect("list")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        sorted(listed.clone()),
        sorted(vec![
            "R&B".to_owned(),
            "Soul".to_owned(),
            UNKNOWN_STYLE.to_owned()
        ])
    );
    assert_eq!(genres_of(&soul), vec!["R&B", "Soul"]);
    assert_eq!(genres_of(&unknown), vec![UNKNOWN_STYLE]);
    assert!(
        !listed.iter().any(|name| name == "Bhajan"),
        "a name only the dictionary knows is not in the table"
    );
    assert_eq!(
        index.genre_list().expect("list").len(),
        3,
        "the table is exactly the styles the tracks carry"
    );
}

#[test]
fn a_run_that_names_one_root_of_two_says_the_index_shrank() {
    // The rebuild starts from nothing: a run given half the roots fills the index with half the collection.
    // It is still the operator's call, but it must not happen in silence.
    let root = scratch("two-roots");
    let first = root.join("collection");
    let second = root.join("second");
    std::fs::create_dir_all(&second).expect("second root");
    let one = record(&first, "One.wav", &["Хаус"], Some("Хаус"));
    record(&second, "Two.wav", &["Транс"], Some("Транс"));

    let both = std::process::Command::new(env!("CARGO_BIN_EXE_dj-genres"))
        .arg("--roots")
        .arg(&first)
        .arg("--roots")
        .arg(&second)
        .arg("--database")
        .arg(root.join("library.db"))
        .output()
        .expect("dj-genres runs");
    assert!(
        both.status.success(),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );
    let report = String::from_utf8_lossy(&both.stdout).to_string();
    assert!(
        report.contains("2 tracks"),
        "both roots are in the index: {report}"
    );

    let only_one = std::process::Command::new(env!("CARGO_BIN_EXE_dj-genres"))
        .arg("--roots")
        .arg(&first)
        .arg("--database")
        .arg(root.join("library.db"))
        .output()
        .expect("dj-genres runs");
    assert!(only_one.status.success());
    let report = String::from_utf8_lossy(&only_one.stdout).to_string();
    assert!(
        report.contains("warning: the index held 2 tracks and now holds 1"),
        "the shrink is named: {report}"
    );
    assert_eq!(genres_of(&one), vec!["House"]);
}

#[test]
fn progress_goes_to_the_error_stream_and_the_report_stays_clean() {
    // The point of the line is a person watching a terminal: it must not end up inside the report somebody
    // pipes into a file, or the numbers stop being the first thing on the screen.
    let root = scratch("progress");
    let collection = root.join("collection");
    for (name, tag) in [
        ("One.wav", "Хаус"),
        ("Two.wav", "Транс"),
        ("Three.wav", "Техно"),
    ] {
        record(&collection, name, &[tag], Some(tag));
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_dj-genres"))
        .arg("--roots")
        .arg(&collection)
        .arg("--database")
        .arg(root.join("library.db"))
        .output()
        .expect("dj-genres runs");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        stderr.contains("3 records under"),
        "the start of the run is said out loud: {stderr}"
    );
    assert!(
        !stdout.contains("records of"),
        "progress is not part of the report: {stdout}"
    );
    assert!(
        !stdout.contains('\r'),
        "the report carries no carriage returns: {stdout:?}"
    );
    assert!(
        stdout.starts_with("dj-genres: 3 records"),
        "report: {stdout}"
    );
}
