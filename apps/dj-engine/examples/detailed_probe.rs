//! One file through the cheap Detailed pass: what it measures and how long it takes.
//!
//! `DJ_KEYMODEL=<openkeyscan3.onnx> ORT_DYLIB_PATH=<libonnxruntime.so> \
//!   cargo run --release -p dj-engine --example detailed_probe -- <audio>`

use std::path::Path;
use std::time::Instant;

fn main() {
    let Some(argument) = std::env::args().nth(1) else {
        eprintln!("usage: detailed_probe <audio>");
        return;
    };
    let path = Path::new(&argument);
    let started = Instant::now();
    let Ok((mono, rate)) = dj_analysis::tempo::decode_mono(path) else {
        eprintln!("could not decode {}", path.display());
        return;
    };
    let decoded = started.elapsed();
    let key = dj_engine::keymodel::analyse(path)
        .map(|(key, _)| key)
        .or_else(|| dj_analysis::key::analyse(path).ok().flatten());
    let tempo = dj_analysis::tempo::analyse(path).ok().flatten();
    let confidence = tempo.as_ref().map_or(0.0, |tempo| tempo.confidence);
    let features = dj_analysis::detailed::analyse(&mono, rate, key, confidence);
    match features {
        Some(features) => {
            println!(
                "energy {:.3} loudness {:.1} dB balance {:?}",
                features.energy, features.loudness_db, features.band_balance
            );
            println!(
                "onsets {:.2}/s bass {:.3} dance {:.3} arousal {:.3} valence-proxy {:.3}",
                features.onset_density,
                features.bass_punch,
                features.danceability,
                features.arousal,
                features.valence_proxy
            );
            println!(
                "curve {:?}",
                features
                    .energy_curve
                    .iter()
                    .map(|value| (value * 100.0).round() / 100.0)
                    .collect::<Vec<_>>()
            );
            println!("decode {:?}, total {:?}", decoded, started.elapsed());
        }
        None => eprintln!("too short for the detailed pass"),
    }
}
