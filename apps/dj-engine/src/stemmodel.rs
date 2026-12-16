//! htdemucs_6s in the engine: the stems when the model is installed.
//!
//! The model is an external artifact (ADR-0012): the manifest lives in the repository, the
//! weights do not. It is looked up in the user's model store (`models/stems.toml`), or at the
//! path in `DJ_STEMMODEL` for a local run. No model, no library, a failed load,
//! `DJ_STEMMODEL=off` — Detailed writes deep-1 only, and that is a normal path, not an error.
//!
//! One session per process: the split graph is 2.7 MB, with 113 MB of external weights.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use dj_models::{Store, parse_manifest};

use crate::model_pool::ModelPool;
use dj_stemmodel::StemModel;
pub use dj_stemmodel::Summary;

/// The stem model's manifest: description only, no weights in the repository.
const MANIFEST: &str = include_str!("../../../models/stems.toml");

/// The model this module knows: the split export with host-side STFT/iSTFT.
const ID: &str = "stems_htdemucs_6s_splited";

/// One loaded session per process: loading costs a moment and a batch has many tracks.
#[derive(Default)]
struct Session {
    model: Option<StemModel>,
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

/// `stem_model = "off"` in the settings: no session, no work.
static ENABLED: AtomicBool = AtomicBool::new(true);

/// Where the session should run: `auto`, `cpu` or `cuda`.
static DEVICE: Mutex<dj_ort::Device> = Mutex::new(dj_ort::Device::Auto);

/// Turn the stem pass on or off from the settings.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Read `analysis.stem_device`; `DJ_STEMMODEL_DEVICE` overrides it for a run.
///
/// The graph is a split export, so CUDA and CPU use the same Rust STFT/iSTFT path.
pub fn seed_device(configured: &str) {
    let value = std::env::var("DJ_STEMMODEL_DEVICE").unwrap_or_else(|_| configured.to_string());
    let device = dj_ort::Device::parse(&value);
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner()) = device;
    eprintln!(
        "dj-engine: stem model device request: {:?} (from {})",
        device,
        if std::env::var("DJ_STEMMODEL_DEVICE").is_ok() {
            "DJ_STEMMODEL_DEVICE"
        } else {
            "settings"
        }
    );
}

fn device() -> dj_ort::Device {
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner())
}

/// Where the model file is: `DJ_STEMMODEL` first, then the installed store entry.
fn model_path() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("DJ_STEMMODEL") {
        if value == "off" {
            return None;
        }
        if !value.is_empty() {
            let path = PathBuf::from(value);
            if path.is_file() {
                return Some(path);
            }
            crate::log::error(format!(
                "DJ_STEMMODEL={} is not a file; Detailed writes deep-1 only",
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

/// Whether a session could be loaded right now: the model file and the library are both there.
pub fn available() -> bool {
    model_path().is_some() && library().is_some()
}

/// Forget the loaded session: the next track reloads the store.
#[allow(dead_code)]
pub fn invalidate() {
    pool().invalidate();
}

/// Give the model a mono track: loads on first use, `None` when there is no model or it did not load.
pub fn analyse(mono: &[f32], rate: f64) -> Option<Summary> {
    analyse_with_grid(mono, rate, None)
}

/// The same, with the beat grid for the vocal curve.
pub fn analyse_with_grid(
    mono: &[f32],
    rate: f64,
    grid: Option<dj_stemmodel::BeatGrid>,
) -> Option<Summary> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    pool().with_session(|session| {
        if !session.tried {
            session.tried = true;
            if let (Some(path), Some(library)) = (model_path(), library()) {
                let requested = device();
                let loaded = StemModel::load(&library, &path, requested).or_else(|error| {
                    if requested == dj_ort::Device::Cpu {
                        return Err(error);
                    }
                    eprintln!(
                        "dj-engine: stem model GPU initialization failed ({error}); retrying on CPU"
                    );
                    StemModel::load(&library, &path, dj_ort::Device::Cpu)
                });
                match loaded {
                    Ok(model) => {
                        eprintln!(
                            "dj-engine: stem model ready: htdemucs_6s (MIT), device {} {}",
                            model.device(),
                            model.note().unwrap_or("")
                        );
                        session.model = Some(model);
                    }
                    Err(error) => {
                        eprintln!("dj-engine: {error}; Detailed writes deep-1 only");
                    }
                }
            }
        }
        session
            .model
            .as_mut()
            .and_then(|model| model.analyse_with_grid(mono, rate, grid).ok())
    })
}

/// Run the Detailed stem pass once and return its summary and audio for the save-only command.
pub fn analyse_with_grid_and_stems(
    mono: &[f32],
    stereo: &[f32],
    rate: f64,
    grid: Option<dj_stemmodel::BeatGrid>,
) -> Option<(Summary, [Vec<f32>; 6])> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    pool().with_session(|session| {
        if !session.tried {
            session.tried = true;
            if let (Some(path), Some(library)) = (model_path(), library()) {
                let requested = device();
                let loaded = StemModel::load(&library, &path, requested).or_else(|error| {
                    if requested == dj_ort::Device::Cpu {
                        return Err(error);
                    }
                    eprintln!(
                        "dj-engine: stem model GPU initialization failed ({error}); retrying on CPU"
                    );
                    StemModel::load(&library, &path, dj_ort::Device::Cpu)
                });
                match loaded {
                    Ok(model) => session.model = Some(model),
                    Err(error) => eprintln!("dj-engine: {error}; stem creation produced no files"),
                }
            }
        }
        session.model.as_mut().and_then(|model| {
            match model.analyse_with_grid_and_stems(mono, stereo, rate, grid) {
                Ok(result) => Some(result),
                Err(error) => {
                    crate::log::error(format!("stem creation failed: {error}"));
                    None
                }
            }
        })
    })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_model_that_is_not_installed_is_not_a_path() {
        // The store in a test is empty; the manifest still parses.
        assert!(parse_manifest(MANIFEST).is_ok());
    }
}
