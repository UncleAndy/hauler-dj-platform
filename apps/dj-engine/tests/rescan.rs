//! A rescan the DJ stops: the walk stops walking, keeps what it wrote, and says so.
//!
//! The button that did nothing (owner's report, 27.11) was not a window's fault: the walk never looked at a flag, so
//! there was nothing for a Cancel to set. These cases pin the walk itself — one stopped before it starts, one stopped in
//! the middle, and one left alone — because a press that arrives after the last file has nothing to stop.

#![allow(clippy::expect_used)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use dj_engine::{StateCells, rescan_workers, run_rescan};

/// A file the walk will find: the contents do not matter here — the step is the test's, not the engine's.
fn place(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), b"").expect("a file to walk");
}

fn cells_state(cells: &StateCells) -> dj_domain::ImportState {
    cells.import().expect("the walk publishes its state")
}

#[test]
fn a_rescan_that_is_stopped_before_it_starts_walks_nothing() {
    let dir = std::env::temp_dir().join(format!("dj-rescan-stop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    for name in ["one.wav", "two.wav", "three.wav"] {
        place(&dir, name);
    }
    let cells = Arc::new(StateCells::new());
    let cancel = AtomicBool::new(false);
    let running = AtomicBool::new(true);
    let measured = AtomicUsize::new(0);
    // The DJ pressed Cancel before the first file was reached — the window he sees is already saying "stopping".
    cancel.store(true, Ordering::Relaxed);

    let step = |_file: &Path, _index: Option<&mut dj_library::Index>| {
        measured.fetch_add(1, Ordering::Relaxed);
        true
    };
    run_rescan(
        &[dir.display().to_string()],
        &cells,
        &cancel,
        &running,
        1,
        &step,
        None,
    );

    assert_eq!(measured.load(Ordering::Relaxed), 0, "no file was measured");
    let state = cells_state(&cells);
    assert_eq!(state.total, 3, "the walk knew how many files there were");
    assert_eq!(state.done, 0, "and it did not count any of them as done");
    assert!(
        !state.running,
        "the walk says it is over, whatever the reason"
    );
    assert!(
        !running.load(Ordering::Relaxed),
        "the loop that answers a Cancel is told there is nothing left to stop"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_rescan_that_is_stopped_in_the_middle_keeps_what_it_wrote() {
    let dir = std::env::temp_dir().join(format!("dj-rescan-half-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    for name in ["one.wav", "two.wav", "three.wav"] {
        place(&dir, name);
    }
    let cells = Arc::new(StateCells::new());
    let cancel = AtomicBool::new(false);
    let running = AtomicBool::new(true);
    let measured = AtomicUsize::new(0);

    // The press lands while the first file is being written: that file's record stays, and nothing after it starts.
    let step = |_file: &Path, _index: Option<&mut dj_library::Index>| {
        measured.fetch_add(1, Ordering::Relaxed);
        cancel.store(true, Ordering::Relaxed);
        true
    };
    run_rescan(
        &[dir.display().to_string()],
        &cells,
        &cancel,
        &running,
        1,
        &step,
        None,
    );

    assert_eq!(
        measured.load(Ordering::Relaxed),
        1,
        "the file in hand was finished, and the two behind it were not started"
    );
    let state = cells_state(&cells);
    assert_eq!(state.done, 1, "one of three is what the window shows");
    assert_eq!(state.total, 3);
    assert!(!state.running);
    assert!(!running.load(Ordering::Relaxed));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_rescan_that_is_not_stopped_walks_every_file() {
    let dir = std::env::temp_dir().join(format!("dj-rescan-all-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    for name in ["one.wav", "two.wav"] {
        place(&dir, name);
    }
    let cells = Arc::new(StateCells::new());
    let cancel = AtomicBool::new(false);
    let running = AtomicBool::new(true);
    let measured = AtomicUsize::new(0);
    let step = |_file: &Path, _index: Option<&mut dj_library::Index>| {
        measured.fetch_add(1, Ordering::Relaxed);
        true
    };
    run_rescan(
        &[dir.display().to_string()],
        &cells,
        &cancel,
        &running,
        1,
        &step,
        None,
    );

    assert_eq!(
        measured.load(Ordering::Relaxed),
        2,
        "both files were walked"
    );
    let state = cells_state(&cells);
    assert_eq!(state.done, 2);
    assert_eq!(state.placed, 2, "and both were counted as measured");
    assert!(!state.running);
    assert!(!running.load(Ordering::Relaxed));
    std::fs::remove_dir_all(&dir).ok();
}

/// A step that takes its time, so several workers are actually in flight at once: without it the whole walk can finish
/// on the first thread before the second one is scheduled, and "it is parallel" would be an untested claim.
fn slow_step<'a>(
    seen: &'a AtomicUsize,
    threads: &'a std::sync::Mutex<Vec<std::thread::ThreadId>>,
) -> impl Fn(&Path, Option<&mut dj_library::Index>) -> bool + Sync + 'a {
    move |_file, _index| {
        seen.fetch_add(1, Ordering::Relaxed);
        {
            let mut kept = match threads.lock() {
                Ok(kept) => kept,
                Err(poisoned) => poisoned.into_inner(),
            };
            kept.push(std::thread::current().id());
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
        true
    }
}

#[test]
fn a_walk_with_several_workers_reaches_every_file_once() {
    let dir = std::env::temp_dir().join(format!("dj-rescan-many-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    for at in 0..24 {
        place(&dir, &format!("track-{at:02}.wav"));
    }
    let cells = Arc::new(StateCells::new());
    let cancel = AtomicBool::new(false);
    let running = AtomicBool::new(true);
    let seen = AtomicUsize::new(0);
    let threads = std::sync::Mutex::new(Vec::new());
    let step = slow_step(&seen, &threads);

    run_rescan(
        &[dir.display().to_string()],
        &cells,
        &cancel,
        &running,
        4,
        &step,
        None,
    );

    assert_eq!(
        seen.load(Ordering::Relaxed),
        24,
        "every file was walked exactly once"
    );
    let state = cells_state(&cells);
    assert_eq!(state.total, 24);
    assert_eq!(state.done, 24);
    assert_eq!(state.placed, 24, "each file counted once");
    assert!(!state.running);

    let ids = {
        let kept = match threads.lock() {
            Ok(kept) => kept,
            Err(poisoned) => poisoned.into_inner(),
        };
        kept.clone()
    };
    let mut distinct: Vec<std::thread::ThreadId> = Vec::new();
    for id in ids {
        if !distinct.contains(&id) {
            distinct.push(id);
        }
    }
    assert!(
        distinct.len() > 1,
        "one file per worker means more than one thread did the work, and {distinct:?} is one"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_parallel_walk_stops_between_files_and_says_how_far_it_got() {
    let dir = std::env::temp_dir().join(format!("dj-rescan-many-stop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    for at in 0..40 {
        place(&dir, &format!("track-{at:02}.wav"));
    }
    let cells = Arc::new(StateCells::new());
    let cancel = AtomicBool::new(false);
    let running = AtomicBool::new(true);
    let seen = AtomicUsize::new(0);
    let step = |_file: &Path, _index: Option<&mut dj_library::Index>| {
        let at = seen.fetch_add(1, Ordering::Relaxed) + 1;
        // The DJ's press arrives while the first few files are in hand: what is in hand finishes, the rest never starts.
        if at >= 4 {
            cancel.store(true, Ordering::Relaxed);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        true
    };
    run_rescan(
        &[dir.display().to_string()],
        &cells,
        &cancel,
        &running,
        3,
        &step,
        None,
    );

    let state = cells_state(&cells);
    assert!(
        state.done < 40,
        "a stopped walk did not walk everything: {} of 40",
        state.done
    );
    assert!(!state.running, "the walk says it is over");
    assert!(!running.load(Ordering::Relaxed));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_walk_leaves_two_cores_for_the_mix() {
    let machine = std::thread::available_parallelism().map_or(1, |count| count.get());
    let workers = rescan_workers();
    assert!(workers >= 1, "a walk always has a worker");
    if machine > 2 {
        assert_eq!(
            workers,
            machine - 2,
            "one file per worker, and two cores stay with the audio callback and the window"
        );
    }
}

/// A record for a file, written the way the walk's step writes one — without decoding anything. The rebuild reads these
/// records; the test is about the list, not about measurement.
fn record(dir: &Path, store: &dj_library::Store, file: &Path) -> bool {
    let print = dj_library::fingerprint::of_path(file).expect("a fingerprint");
    let mut meta = dj_library::TrackMeta::new(print, 1_000);
    meta.tags = Some(dj_library::meta::FileTags {
        artist: "Artist".to_owned(),
        album: "Album".to_owned(),
        title: file
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default(),
        genres: vec!["House".to_owned()],
        genre_raw: None,
    });
    store.save("vol", dir, file, &meta).is_ok()
}

#[test]
fn a_stopped_walk_still_leaves_its_tracks_in_the_collection() {
    // The owner's question (02.12): the tracks that were already processed before Cancel — do they reach the collection?
    // They do: the rebuild reads the records and decodes nothing, so it runs even when the walk was stopped. What the
    // stop saves is the measuring, not the listing.
    let dir = std::env::temp_dir().join(format!("dj-rescan-list-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    for (at, name) in ["one.wav", "two.wav", "three.wav", "four.wav"]
        .into_iter()
        .enumerate()
    {
        // Bytes, not an empty file — a record is made from the file's own fingerprint — and different bytes in each:
        // four copies of one file are one track, and the row key is the fingerprint.
        let bytes: Vec<u8> = (0..4096).map(|byte| (byte + at) as u8).collect();
        std::fs::write(dir.join(name), bytes).expect("a file to walk");
    }
    let store = dj_library::Store::new(dir.join("mirror"));
    let index_dir = dir.join("index");
    let index = dj_library::Index::open_in(&index_dir).expect("an index of its own");
    let cells = Arc::new(StateCells::new());
    let cancel = AtomicBool::new(false);
    let running = AtomicBool::new(true);
    let walked = AtomicUsize::new(0);
    let unwritten = AtomicUsize::new(0);
    // Which files the walk actually got through. The walk's order is the file system's, not the alphabet's, so the
    // check compares sets and not names in a row.
    let reached: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let step = |file: &Path, _index: Option<&mut dj_library::Index>| {
        let at = walked.fetch_add(1, Ordering::Relaxed) + 1;
        let wrote = record(&dir, &store, file);
        if !wrote {
            unwritten.fetch_add(1, Ordering::Relaxed);
        }
        {
            let mut kept = match reached.lock() {
                Ok(kept) => kept,
                Err(poisoned) => poisoned.into_inner(),
            };
            kept.push(
                file.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
        }
        // The DJ's Cancel arrives after the second file: two records are on disk, two were never looked at.
        if at >= 2 {
            cancel.store(true, Ordering::Relaxed);
        }
        wrote
    };
    run_rescan(
        &[dir.display().to_string()],
        &cells,
        &cancel,
        &running,
        1,
        &step,
        Some(index),
    );

    let state = cells_state(&cells);
    assert!(
        unwritten.load(Ordering::Relaxed) == 0,
        "a record the test wrote by hand did not reach the mirror, so the page below proves nothing"
    );
    assert!(
        state.done < 4,
        "the walk stopped early: {} of 4",
        state.done
    );
    let page = dj_library::Index::open_in(&index_dir)
        .expect("the index the walk rebuilt")
        .page(&dj_library::index::PageQuery {
            order: Vec::new(),
            genres: Vec::new(),
            search: None,
            offset: 0,
            limit: 10,
            roots: vec![dir.clone()],
            bpm_min: None,
            bpm_max: None,
            keys: Vec::new(),
            lock: None,
        })
        .expect("a page of the collection");
    assert_eq!(
        page.total, state.done,
        "every track the walk got through is in the collection, and nothing else is"
    );
    let mut titled: Vec<String> = page.rows.iter().map(|row| row.title.clone()).collect();
    titled.sort();
    let mut expected = match reached.lock() {
        Ok(kept) => kept.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    expected.sort();
    assert_eq!(
        titled, expected,
        "the collection holds exactly the tracks the walk got through"
    );
    std::fs::remove_dir_all(&dir).ok();
}
