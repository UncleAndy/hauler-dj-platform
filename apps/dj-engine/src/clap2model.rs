//! CLAP2 in the engine: one opinion beside the proxy, never the only one.
//!
//! The 673 MB audio tower is looked up in the model store (`models/clap2.toml`) or at
//! `DJ_CLAP2`; no model, no library, a failed load or `DJ_CLAP2=off` — Detailed writes the deep-1
//! proxy only, and that is a normal path, not an error. The text tower is not part of the runtime:
//! `dj-clap2` carries the four precomputed mood vectors.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use dj_clap2::{Clap2Model, MoodScores};
use dj_models::{Store, parse_manifest};

use crate::model_pool::ModelPool;

/// The audio tower's manifest: description only, no weights in the repository.
const MANIFEST: &str = include_str!("../../../models/clap2.toml");

/// The model this module knows.
const ID: &str = "clap2_audio";

/// One loaded session per process: the model is 673 MB on disk and about 1.4 GB in memory.
#[derive(Default)]
struct Session {
    model: Option<Clap2Model>,
    tried: bool,
}

static POOL: OnceLock<ModelPool<Session>> = OnceLock::new();

fn pool() -> &'static ModelPool<Session> {
    POOL.get_or_init(ModelPool::new)
}

/// Set how many independent ONNX sessions this model may keep for parallel workers.
pub fn set_jobs(jobs: usize) {
    pool().set_jobs(jobs);
}

/// `mood_model = "off"` in the settings: no session, no work.
static ENABLED: AtomicBool = AtomicBool::new(true);

/// Where the session should run: `auto`, `cpu` or `cuda`.
static DEVICE: Mutex<dj_ort::Device> = Mutex::new(dj_ort::Device::Auto);

/// Turn the CLAP2 opinion on or off from the settings.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Read `analysis.stem_device`; `DJ_STEMMODEL_DEVICE` overrides it for a run.
pub fn seed_device(configured: &str) {
    let value = std::env::var("DJ_CLAP2_DEVICE")
        .or_else(|_| std::env::var("DJ_STEMMODEL_DEVICE"))
        .unwrap_or_else(|_| configured.to_string());
    let device = dj_ort::Device::parse(&value);
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner()) = device;
    eprintln!(
        "dj-engine: detailed model device: {:?} (from {})",
        device,
        if std::env::var("DJ_CLAP2_DEVICE").is_ok() {
            "DJ_CLAP2_DEVICE"
        } else if std::env::var("DJ_STEMMODEL_DEVICE").is_ok() {
            "DJ_STEMMODEL_DEVICE"
        } else {
            "settings"
        }
    );
}

fn device() -> dj_ort::Device {
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner())
}

/// The mood labels as points on the valence/arousal plane.
///
/// These are coordinates of the labels, not measurements of the track: the score-weighted point
/// says what the model's four opinions add up to, and it stays a second opinion beside the proxy.
pub fn axes(scores: [f32; 4]) -> (f32, f32) {
    const VALENCE: [f32; 4] = [0.55, 0.20, 0.35, 0.85];
    const AROUSAL: [f32; 4] = [0.20, 0.30, 0.85, 0.80];
    let total: f32 = scores.iter().map(|score| score.max(0.0)).sum();
    if !total.is_finite() || total <= 0.0 {
        return (0.5, 0.5);
    }
    let valence = scores
        .iter()
        .zip(VALENCE)
        .map(|(score, value)| score.max(0.0) * value)
        .sum::<f32>()
        / total;
    let arousal = scores
        .iter()
        .zip(AROUSAL)
        .map(|(score, value)| score.max(0.0) * value)
        .sum::<f32>()
        / total;
    (valence.clamp(0.0, 1.0), arousal.clamp(0.0, 1.0))
}

/// Where the audio tower is: `DJ_CLAP2` first, then the installed store entry.
fn model_path() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("DJ_CLAP2") {
        if value == "off" {
            return None;
        }
        if !value.is_empty() {
            let path = PathBuf::from(value);
            if path.is_file() {
                return Some(path);
            }
            crate::log::error(format!(
                "DJ_CLAP2={} is not a file; Detailed writes the proxy opinion only",
                path.display()
            ));
            return None;
        }
    }
    let manifest = parse_manifest(MANIFEST).ok()?;
    let store = Store::new(Store::default_root());
    let entry = manifest
        .model
        .iter()
        .find(|entry| entry.id == ID && store.is_installed(entry))?;
    Some(store.path(entry))
}

/// The ONNX Runtime library, through the same ladder as the beat model.
fn library() -> Option<PathBuf> {
    crate::beatmodel::ort_library()
}

/// Whether a session could be loaded right now.
pub fn available() -> bool {
    model_path().is_some() && library().is_some()
}

/// Forget the loaded session: the next track reloads the store.
#[allow(dead_code)]
pub fn invalidate() {
    pool().invalidate();
}

fn load_into(session: &mut Session) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if !session.tried {
        session.tried = true;
        if let (Some(path), Some(library)) = (model_path(), library()) {
            let requested = device();
            let loaded = Clap2Model::load(&library, &path, requested).or_else(|error| {
                if requested == dj_ort::Device::Cpu {
                    return Err(error);
                }
                eprintln!("dj-engine: CLAP2 GPU initialization failed ({error}); retrying on CPU");
                Clap2Model::load(&library, &path, dj_ort::Device::Cpu)
            });
            match loaded {
                Ok(model) => {
                    eprintln!(
                        "dj-engine: CLAP2 mood opinion ready: clap2-large-audioxl-s1B (Apache-2.0), device {} {}",
                        model.device(),
                        model.note().unwrap_or("")
                    );
                    session.model = Some(model);
                }
                Err(error) => {
                    eprintln!("dj-engine: {error}; Detailed writes the proxy opinion only");
                }
            }
        }
    }
}

/// Load every configured session now instead of on the first track.
pub fn preload() {
    pool().preload(load_into);
}

/// Give the audio tower a mono track: loads on first use, `None` when there is no model.
pub fn analyse(mono: &[f32], rate: f64) -> Option<MoodScores> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    pool().with_session(|session| {
        load_into(session);
        session
            .model
            .as_mut()
            .and_then(|model| model.analyse(mono, rate).ok())
    })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_parses() {
        assert!(parse_manifest(MANIFEST).is_ok());
    }

    #[test]
    fn the_mood_axes_follow_the_label_scores() {
        let (calm_v, calm_a) = axes([1.0, 0.0, 0.0, 0.0]);
        let (happy_v, happy_a) = axes([0.0, 0.0, 0.0, 1.0]);
        assert!(happy_v > calm_v, "{happy_v} {calm_v}");
        assert!(happy_a > calm_a, "{happy_a} {calm_a}");
        assert_eq!(axes([0.0; 4]), (0.5, 0.5));
    }
}
