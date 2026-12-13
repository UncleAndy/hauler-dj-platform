//! Run htdemucs_6s on raw mono f32 PCM (44.1 kHz) and print the summary.
//!
//! Usage:
//!   ffmpeg -ss 60 -t 30 -i track.mp3 -ac 1 -ar 44100 -f f32le /tmp/track.pcm
//!   DJ_STEMMODEL=... ORT_DYLIB_PATH=... \
//!   cargo run -p dj-stemmodel --example probe_file -- /tmp/track.pcm

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Instant;

use dj_stemmodel::StemModel;

fn main() {
    let path = std::env::args().nth(1).expect("a pcm path");
    let model_path = std::env::var("DJ_STEMMODEL").expect("DJ_STEMMODEL");
    let library = std::env::var("ORT_DYLIB_PATH").expect("ORT_DYLIB_PATH");
    let bytes = std::fs::read(&path).expect("read");
    let mono: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    println!(
        "{} samples, {:.1} s",
        mono.len(),
        mono.len() as f64 / 44_100.0
    );
    let mut model = StemModel::load(
        std::path::Path::new(&library),
        std::path::Path::new(&model_path),
        dj_ort::Device::Auto,
    )
    .expect("load");
    let started = Instant::now();
    let summary = model.analyse(&mono, 44_100.0).expect("run");
    println!("took {} ms", started.elapsed().as_millis());
    println!("vocal_score {:.4}", summary.vocal_score);
    println!("harmonic_ratio {:.4}", summary.harmonic_ratio);
    println!(
        "clean_intro {} clean_outro {}",
        summary.clean_intro, summary.clean_outro
    );
    println!("stem_balance {:?}", summary.stem_balance);
    println!("vocal_activity {:?}", &summary.vocal_activity[..8]);
}
