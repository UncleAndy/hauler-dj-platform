#![allow(clippy::expect_used, clippy::unwrap_used)]

//! One file through the create-only stem path, then inspect its manifest and FLAC outputs.
//!
//! `DJ_STEMMODEL=<htdemucs_6s.onnx> ORT_DYLIB_PATH=<libonnxruntime.so> \
//!   cargo run -p dj-engine --example stems_e2e -- <audio>`

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn main() {
    let Some(argument) = std::env::args().nth(1) else {
        eprintln!("usage: stems_e2e <audio>");
        return;
    };
    let configured = std::env::var("DJ_STEMMODEL_DEVICE").unwrap_or_else(|_| "auto".to_string());
    dj_engine::stemmodel::seed_device(&configured);
    let source = Path::new(&argument);
    let dir = std::env::temp_dir().join(format!("dj-stems-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let track = dir.join("Song.wav");
    std::fs::copy(source, &track).expect("copy");
    let cancel = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(false));
    dj_engine::run_stem_creation(
        vec![track.display().to_string()],
        Arc::new(dj_engine::StateCells::new()),
        cancel,
        Arc::clone(&running),
    );
    assert!(
        !running.load(Ordering::Relaxed),
        "the stem operation must stop"
    );
    assert!(
        !dir.join("mirror").exists(),
        "stem creation must not create an analysis mirror"
    );
    let output = dir.join(".dj-stems/Song");
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.join(".dj-stems/Song.json")).expect("stem manifest"),
    )
    .expect("valid stem manifest");
    let files: Vec<_> = std::fs::read_dir(&output)
        .expect("stem directory")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "flac")
        })
        .collect();
    assert!(
        !files.is_empty(),
        "the model should produce at least one audible stem"
    );
    println!("manifest {}", dir.join(".dj-stems/Song.json").display());
    println!("stem files {}", files.len());
    println!(
        "stem records {}",
        manifest["stems"].as_array().map_or(0, Vec::len)
    );
    for entry in files {
        let path = entry.path();
        let bytes = std::fs::read(&path).expect("read FLAC");
        assert!(bytes.starts_with(b"fLaC"), "{} is not FLAC", path.display());
        println!(
            "{} {} bytes",
            path.file_name().unwrap_or_default().to_string_lossy(),
            bytes.len()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
