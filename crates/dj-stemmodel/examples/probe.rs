//! Run htdemucs_6s on a synthetic 8 s tone and print what the stems say.
//!
//! Usage:
//!   DJ_STEMMODEL=/path/htdemucs_6s.onnx \
//!   ORT_DYLIB_PATH=/path/libonnxruntime.so \
//!   cargo run -p dj-stemmodel --example probe

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Instant;

use dj_stemmodel::{SAMPLE_RATE, StemModel, Summary};

fn main() {
    let model_path = std::env::var("DJ_STEMMODEL").expect("DJ_STEMMODEL");
    let library = std::env::var("ORT_DYLIB_PATH").expect("ORT_DYLIB_PATH");
    let mut model = StemModel::load(
        std::path::Path::new(&library),
        std::path::Path::new(&model_path),
        dj_ort::Device::Auto,
    )
    .expect("load");
    let seconds = 8.0;
    let samples = (SAMPLE_RATE * seconds) as usize;
    let mono: Vec<f32> = (0..samples)
        .map(|index| {
            let t = index as f64 / SAMPLE_RATE;
            (0.2 * (std::f64::consts::TAU * 440.0 * t).sin()) as f32
        })
        .collect();
    let started = Instant::now();
    let summary = model.analyse(&mono, SAMPLE_RATE).expect("run");
    print(&summary, started.elapsed().as_millis());
}

fn print(summary: &Summary, millis: u128) {
    println!("took {millis} ms");
    println!("vocal_score {:.4}", summary.vocal_score);
    println!("harmonic_ratio {:.4}", summary.harmonic_ratio);
    println!(
        "clean_intro {} clean_outro {}",
        summary.clean_intro, summary.clean_outro
    );
    println!("stem_balance {:?}", summary.stem_balance);
}
