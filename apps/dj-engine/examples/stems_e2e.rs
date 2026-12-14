#![allow(clippy::expect_used, clippy::unwrap_used)]

//! One file through `run_detailed` with the stem model env set, then read the record back.
//!
//! `DJ_STEMMODEL=<htdemucs_6s.onnx> ORT_DYLIB_PATH=<libonnxruntime.so> \
//!   cargo run -p dj-engine --example stems_e2e -- <audio>`

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn main() {
    let Some(argument) = std::env::args().nth(1) else {
        eprintln!("usage: stems_e2e <audio>");
        return;
    };
    let configured = std::env::var("DJ_STEMMODEL_DEVICE").unwrap_or_else(|_| "auto".to_string());
    dj_engine::stemmodel::seed_device(&configured);
    dj_engine::clap2model::seed_device(&configured);
    dj_engine::duality::seed_device(&configured);
    let source = Path::new(&argument);
    let dir = std::env::temp_dir().join(format!("dj-stems-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let track = dir.join("Song.wav");
    std::fs::copy(source, &track).expect("copy");
    let store = dj_library::Store::new(dir.join("mirror"));
    let target = dj_engine::AnalysisTarget {
        store: store.clone(),
        volume: "vol".to_string(),
        root: dir.clone(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(true));
    dj_engine::run_detailed(
        vec![track.display().to_string()],
        Arc::new(dj_engine::StateCells::new()),
        target,
        cancel,
        Arc::clone(&running),
        false,
    );
    let loaded = store.load("vol", &dir, &track).expect("record");
    let detailed = loaded.meta.detailed.expect("detailed");
    println!("vocal_score {:?}", detailed.vocal_score);
    println!(
        "vocal_activity {:?} {:?}",
        detailed.vocal_activity.as_ref().map(Vec::len),
        detailed.vocal_activity.as_ref().map(|values| &values[..4])
    );
    println!("energy_curve {:?}", &detailed.energy_curve[..4]);
    println!("timbre_len {:?}", detailed.timbre_vec.len());
    println!("harmonic_ratio {:?}", detailed.harmonic_ratio);
    println!("drum_onset_density {:?}", detailed.drum_onset_density);
    println!("intro_end_ms {:?}", detailed.intro_end_ms);
    println!("outro_start_ms {:?}", detailed.outro_start_ms);
    println!(
        "clean {:?} {:?}",
        detailed.clean_intro, detailed.clean_outro
    );
    println!("model {:?}", detailed.model);
    println!("mood_clap2 {:?}", detailed.mood_clap2_label);
    println!("mood_scores {:?}", detailed.mood_clap2_scores);
    println!("mood_margin {:?}", detailed.mood_clap2_margin);
    println!("mood_proxy {:?}", detailed.mood_proxy_label);
    println!("mood_agreement {:?}", detailed.mood_agreement);
    println!(
        "valence {:?} arousal {:?}",
        detailed.valence, detailed.arousal
    );
    println!(
        "lead {:?} backing {:?}",
        detailed.lead_score, detailed.backing_score
    );
    println!(
        "lead_activity {:?}",
        detailed.lead_activity.as_ref().map(|values| &values[..4])
    );
    let _ = std::fs::remove_dir_all(&dir);
}
