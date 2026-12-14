//! Write the canonical stem sidecars for a check, without a separation model.
//!
//! The UI check has to play a track whose stems are real FLAC files that the engine's own loader reads.
//! Downloading a separator to make them would put a model and a network into a gate; the writer under
//! test is enough, and its 44.1 kHz output exercises the resampling onto a 48 kHz deck on the way.
use dj_engine::stems::{playback_stem_paths, write_flac_stems};
use std::path::Path;

/// Three seconds, the length of the track the check loads.
const SECONDS: usize = 3;
/// The rate the canonical stem writer emits; a deck at another rate has to be resampled onto.
const STEM_RATE: usize = 44_100;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("expected a WAV track path")?;
    let path = Path::new(&path);
    let frames = STEM_RATE * SECONDS;
    // Writer order is drums, bass, other, vocals, guitar, piano. Every lane carries a tone; the gains
    // keep drums and vocals, so the check can require the other two lanes to be unavailable.
    let stems: [Vec<f32>; 6] = std::array::from_fn(|lane| {
        (0..frames * 2)
            .map(|sample| {
                let time = (sample / 2) as f32 / STEM_RATE as f32;
                (time * 440.0 * std::f32::consts::TAU).sin() * (lane + 1) as f32 * 0.05
            })
            .collect()
    });
    write_flac_stems(path, &stems, &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
        .map_err(|error| format!("write deterministic stems: {error}"))?;
    let written: Vec<String> = playback_stem_paths(path)
        .into_iter()
        .flatten()
        .filter_map(|lane| {
            lane.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .collect();
    println!(
        "stem fixture: {} written for {}",
        written.join(", "),
        path.display()
    );
    Ok(())
}
