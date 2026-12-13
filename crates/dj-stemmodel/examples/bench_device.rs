//! Repeat htdemucs_6s on one PCM buffer and print every inference time.
//!
//! Usage:
//!   ffmpeg -ss 60 -t 8 -i track.mp3 -ac 1 -ar 44100 -f f32le /tmp/track.pcm
//!   DJ_STEMMODEL=<htdemucs_6s.onnx> ORT_DYLIB_PATH=<libonnxruntime.so> \
//!   cargo run -p dj-stemmodel --release --example bench_device -- /tmp/track.pcm cuda 3
//!
//! `cpu`, `cuda` and `auto` use the same `dj-ort` provider selection as the engine. The first
//! inference is reported separately from the rest: cuDNN warm-up and lazy kernel loading belong
//! there, and mixing them into the steady-state number hides the reason a GPU run looks slow.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;
use std::time::Instant;

use dj_stemmodel::StemModel;

fn main() {
    let path = std::env::args().nth(1).expect("a pcm path");
    let device = dj_ort::Device::parse(
        &std::env::args()
            .nth(2)
            .unwrap_or_else(|| "auto".to_string()),
    );
    let runs: usize = std::env::args()
        .nth(3)
        .unwrap_or_else(|| "3".to_string())
        .parse()
        .expect("runs");
    let model_path = std::env::var("DJ_STEMMODEL").expect("DJ_STEMMODEL");
    let library = std::env::var("ORT_DYLIB_PATH").expect("ORT_DYLIB_PATH");
    let bytes = std::fs::read(&path).expect("read");
    let mono: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    println!(
        "{} samples, {:.2} s, requested {:?}",
        mono.len(),
        mono.len() as f64 / 44_100.0,
        device
    );

    let started = Instant::now();
    let mut model =
        StemModel::load(Path::new(&library), Path::new(&model_path), device).expect("load");
    println!(
        "load {} ms, device {}, note {}",
        started.elapsed().as_millis(),
        model.device(),
        model.note().unwrap_or("-")
    );

    for run in 1..=runs {
        let started = Instant::now();
        let summary = model.analyse(&mono, 44_100.0).expect("run");
        println!(
            "run {run}: {} ms, vocal {:.4}, harmonic {:.4}, clean {}/{}",
            started.elapsed().as_millis(),
            summary.vocal_score,
            summary.harmonic_ratio,
            summary.clean_intro,
            summary.clean_outro
        );
    }
}
