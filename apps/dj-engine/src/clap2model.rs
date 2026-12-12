//! CLAP2 in the engine: one opinion beside the proxy, never the only one.
//!
//! The 673 MB audio tower is looked up in the model store (`models/clap2.toml`) or at
//! `DJ_CLAP2`; no model, no library, a failed load or `DJ_CLAP2=off` — Detailed writes the deep-1
//! proxy only, and that is a normal path, not an error. The text tower is not part of the runtime:
//! `dj-clap2` carries the four precomputed mood vectors.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use dj_clap2::{Clap2Model, MoodScores};
use dj_models::{Store, parse_manifest};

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

static SESSION: Mutex<Session> = Mutex::new(Session {
    model: None,
    tried: false,
});

/// `mood_model = "off"` in the settings: no session, no work.
static ENABLED: AtomicBool = AtomicBool::new(true);

/// Turn the CLAP2 opinion on or off from the settings.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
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
    let mut session = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    session.model = None;
    session.tried = false;
}

/// Give the audio tower a mono track: loads on first use, `None` when there is no model.
pub fn analyse(mono: &[f32], rate: f64) -> Option<MoodScores> {
    if !ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    let mut session = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    if !session.tried {
        session.tried = true;
        if let (Some(path), Some(library)) = (model_path(), library()) {
            match Clap2Model::load(&library, &path) {
                Ok(model) => {
                    eprintln!(
                        "dj-engine: CLAP2 mood opinion ready: clap2-large-audioxl-s1B (Apache-2.0)"
                    );
                    session.model = Some(model);
                }
                Err(error) => {
                    eprintln!("dj-engine: {error}; Detailed writes the proxy opinion only");
                }
            }
        }
    }
    session
        .model
        .as_mut()
        .and_then(|model| model.analyse(mono, rate).ok())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_parses() {
        assert!(parse_manifest(MANIFEST).is_ok());
    }
}
