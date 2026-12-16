//! Duality in the engine: lead/backing when the graph is installed.
//!
//! The graph is an external artifact (ADR-0012): it is looked up in the model store through
//! `models/stems.toml`, or at `DJ_DUALITY` for a local run; the `.onnx.data` companion must sit
//! beside it. No model, no library, a failed load or `DJ_DUALITY=off` — Detailed keeps the htdemucs
//! vocal curve and writes no lead/backing fields.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

pub use dj_duality::{BarGrid, Summary as DualitySummary};
use dj_duality::{DualityModel, Summary};
use dj_models::{Store, parse_manifest};

use crate::model_pool::ModelPool;

/// The stem manifest: description only, the weights live outside the repository.
const MANIFEST: &str = include_str!("../../../models/stems.toml");
/// The model this module knows.
const ID: &str = "stems_duality";

#[derive(Default)]
struct Session {
    model: Option<DualityModel>,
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

static ENABLED: AtomicBool = AtomicBool::new(true);

/// Where the session should run: `auto`, `cpu` or `cuda`.
static DEVICE: Mutex<dj_ort::Device> = Mutex::new(dj_ort::Device::Auto);

/// Turn the lead/backing pass on or off with the stem setting.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Read `analysis.stem_device`; `DJ_STEMMODEL_DEVICE` overrides it for a run.
pub fn seed_device(configured: &str) {
    let value = std::env::var("DJ_DUALITY_DEVICE")
        .or_else(|_| std::env::var("DJ_STEMMODEL_DEVICE"))
        .unwrap_or_else(|_| configured.to_string());
    let device = dj_ort::Device::parse(&value);
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner()) = device;
    eprintln!(
        "dj-engine: detailed model device: {:?} (from {})",
        device,
        if std::env::var("DJ_DUALITY_DEVICE").is_ok() {
            "DJ_DUALITY_DEVICE"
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

fn model_path() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("DJ_DUALITY") {
        if value == "off" {
            return None;
        }
        if !value.is_empty() {
            let path = PathBuf::from(value);
            if path.is_file() {
                return Some(path);
            }
            crate::log::error(format!(
                "DJ_DUALITY={} is not a file; trying the model store",
                path.display()
            ));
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

fn library() -> Option<PathBuf> {
    crate::beatmodel::ort_library()
}

/// Whether a session could be loaded right now.
pub fn available() -> bool {
    model_path().is_some() && library().is_some()
}

fn load_into(session: &mut Session) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if !session.tried {
        session.tried = true;
        if let (Some(path), Some(library)) = (model_path(), library()) {
            let requested = device();
            let loaded = DualityModel::load(&library, &path, requested).or_else(|error| {
                if requested == dj_ort::Device::Cpu {
                    return Err(error);
                }
                eprintln!(
                    "dj-engine: duality GPU initialization failed ({error}); retrying on CPU"
                );
                DualityModel::load(&library, &path, dj_ort::Device::Cpu)
            });
            match loaded {
                Ok(model) => {
                    eprintln!(
                        "dj-engine: duality lead/backing ready (Apache-2.0), device {} {}",
                        model.device(),
                        model.note().unwrap_or("")
                    );
                    session.model = Some(model);
                }
                Err(error) => {
                    eprintln!("dj-engine: {error}; Detailed writes no lead/backing fields");
                }
            }
        }
    }
}

/// Load every configured session now instead of on the first track.
pub fn preload() {
    pool().preload(load_into);
}

/// Give the graph a mono track: loads on first use.
pub fn analyse(mono: &[f32], rate: f64, grid: Option<BarGrid>) -> Option<Summary> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    pool().with_session(|session| {
        load_into(session);
        session
            .model
            .as_mut()
            .and_then(|model| model.analyse(mono, rate, grid).ok())
    })
}
