//! Duality in the engine: lead/backing when the graph is installed.
//!
//! The graph is an external artifact (ADR-0012). `DJ_DUALITY` points at the `.onnx` file for a
//! local run; the `.onnx.data` companion must sit beside it. No model, no library, a failed load or
//! `DJ_DUALITY=off` — Detailed keeps the htdemucs vocal curve and writes no lead/backing fields.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub use dj_duality::{BarGrid, Summary as DualitySummary};
use dj_duality::{DualityModel, Summary};

#[derive(Default)]
struct Session {
    model: Option<DualityModel>,
    tried: bool,
}

static SESSION: Mutex<Session> = Mutex::new(Session {
    model: None,
    tried: false,
});

static ENABLED: AtomicBool = AtomicBool::new(true);

/// Turn the lead/backing pass on or off with the stem setting.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

fn model_path() -> Option<PathBuf> {
    let value = std::env::var("DJ_DUALITY").ok()?;
    if value == "off" {
        return None;
    }
    let path = PathBuf::from(value);
    if path.is_file() {
        Some(path)
    } else {
        crate::log::error(format!(
            "DJ_DUALITY={} is not a file; Detailed writes no lead/backing fields",
            path.display()
        ));
        None
    }
}

fn library() -> Option<PathBuf> {
    crate::beatmodel::ort_library()
}

/// Whether a session could be loaded right now.
pub fn available() -> bool {
    model_path().is_some() && library().is_some()
}

/// Give the graph a mono track: loads on first use.
pub fn analyse(mono: &[f32], rate: f64, grid: Option<BarGrid>) -> Option<Summary> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    let mut session = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    if !session.tried {
        session.tried = true;
        if let (Some(path), Some(library)) = (model_path(), library()) {
            match DualityModel::load(&library, &path) {
                Ok(model) => {
                    eprintln!("dj-engine: duality lead/backing ready (Apache-2.0)");
                    session.model = Some(model);
                }
                Err(error) => {
                    eprintln!("dj-engine: {error}; Detailed writes no lead/backing fields");
                }
            }
        }
    }
    session
        .model
        .as_mut()
        .and_then(|model| model.analyse(mono, rate, grid).ok())
}
