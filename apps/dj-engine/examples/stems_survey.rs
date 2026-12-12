//! Measure deep-2 features over files or folders and print one TSV row per track.
//!
//! This is the survey behind the plan's validation stage: run it on real records before any
//! feature goes into the playlist generator. Each track is decoded whole, then cut to `--seconds`
//! for the stems; a row says what the first `--seconds` say.
//!
//! `DJ_STEMMODEL=<htdemucs_6s.onnx> ORT_DYLIB_PATH=<libonnxruntime.so> \
//!   cargo run --release -p dj-engine --example stems_survey -- \
//!   --seconds 30 --limit 10 <folder-or-file> ...`

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() {
    let mut seconds = 30.0_f64;
    let mut limit = 10_usize;
    let mut targets = Vec::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--seconds" => {
                seconds = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(30.0);
            }
            "--limit" => {
                limit = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(10);
            }
            _ => targets.push(PathBuf::from(argument)),
        }
    }
    if targets.is_empty() {
        eprintln!("usage: stems_survey [--seconds N] [--limit N] <folder-or-file> ...");
        return;
    }
    if !dj_engine::stemmodel::available() {
        eprintln!("no stem model: set DJ_STEMMODEL and ORT_DYLIB_PATH");
        return;
    }
    let mut files = Vec::new();
    for target in targets {
        if target.is_dir() {
            walk(&target, &mut files);
        } else if target.is_file() {
            files.push(target);
        }
    }
    files.sort();
    files.dedup();
    files.truncate(limit);

    println!(
        "path\tseconds\tvocal\tharmonic\tclean_in\tclean_out\tdrums\tbass\tother\tvocals\tguitar\tpiano\tactivity_mean"
    );
    for file in files {
        let Ok((mut mono, rate)) = dj_analysis::tempo::decode_mono(&file) else {
            eprintln!("skip (decode): {}", file.display());
            continue;
        };
        let original = mono.len() as f64 / rate;
        let take = (seconds * rate).round() as usize;
        if take > 0 && mono.len() > take {
            mono.truncate(take);
        }
        let started = Instant::now();
        let Some(summary) = dj_engine::stemmodel::analyse(&mono, rate) else {
            eprintln!("skip (model): {}", file.display());
            continue;
        };
        let mean = if summary.vocal_activity.is_empty() {
            0.0
        } else {
            summary.vocal_activity.iter().sum::<f32>() / summary.vocal_activity.len() as f32
        };
        println!(
            "{}\t{:.1}\t{:.4}\t{:.4}\t{}\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}ms",
            file.display(),
            original,
            summary.vocal_score,
            summary.harmonic_ratio,
            summary.clean_intro,
            summary.clean_outro,
            summary.stem_balance[0],
            summary.stem_balance[1],
            summary.stem_balance[2],
            summary.stem_balance[3],
            summary.stem_balance[4],
            summary.stem_balance[5],
            mean,
            started.elapsed().as_millis()
        );
    }
}

fn walk(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, files);
        } else if is_audio(&path) {
            files.push(path);
        }
    }
}

fn is_audio(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("mp3" | "flac" | "wav" | "ogg" | "m4a")
    )
}
