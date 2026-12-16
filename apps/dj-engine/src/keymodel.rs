//! openkeyscan3 in the engine: the key from the model when it is installed.
//!
//! The model is an external artifact (ADR-0012): the manifest lives in the repository, the
//! weights do not. It is looked up in the user's model store (`models/key.toml`), or at the
//! path in `DJ_KEYMODEL` for a local run. No model, no library, a failed load, `DJ_KEYMODEL=off`
//! — the built-in chroma detector answers, and that is a normal path, not an error.
//!
//! Detailed Analyzer inherits this answer: it does not measure the key again.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dj_analysis::key::Key;
use dj_keymodel::KeyModel;
use dj_models::{Store, parse_manifest};

use crate::model_pool::ModelPool;

/// The key model's manifest: description only, no weights in the repository.
const MANIFEST: &str = include_str!("../../../models/key.toml");

/// The model this module knows.
const ID: &str = "openkeyscan3";

/// One loaded session per process: loading costs a moment and an analysis run has many tracks.
#[derive(Default)]
struct Session {
    model: Option<KeyModel>,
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

/// Where the model file is: `DJ_KEYMODEL` first, then the installed store entry.
fn model_path() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("DJ_KEYMODEL") {
        if value == "off" {
            return None;
        }
        if !value.is_empty() {
            let path = PathBuf::from(value);
            if path.is_file() {
                return Some(path);
            }
            crate::log::error(format!(
                "DJ_KEYMODEL={} is not a file; the key comes from the built-in detector",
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

/// Forget the loaded session: the next track reloads the store.
pub fn invalidate() {
    pool().invalidate();
}

fn load_into(session: &mut Session) {
    if !session.tried {
        session.tried = true;
        if let (Some(path), Some(library)) = (model_path(), library()) {
            match KeyModel::load(&library, &path) {
                Ok(model) => {
                    eprintln!("dj-engine: key model ready: openkeyscan3 (MIT)");
                    session.model = Some(model);
                }
                Err(error) => {
                    eprintln!("dj-engine: {error}; using the built-in key detector");
                }
            }
        }
    }
}

/// Load every configured session now instead of on the first track.
pub fn preload() {
    pool().preload(load_into);
}

/// Give the model a CQT: loads on first use, `None` when there is no model or it did not load.
fn with_model<T>(work: impl FnOnce(&mut KeyModel) -> T) -> Option<T> {
    pool().with_session(|session| {
        load_into(session);
        session.model.as_mut().map(work)
    })
}

/// The key by the model, or `None` when the model is absent or failed.
///
/// The file is decoded once, resampled to the rate the CQT basis was designed for (44 100 Hz),
/// and the model answers on the whole track. `confidence` is the softmax of the winning class.
pub fn analyse(path: &Path) -> Option<(Key, f32)> {
    if model_path().is_none() || library().is_none() {
        return None;
    }
    let (mono, rate) = match dj_analysis::tempo::decode_mono(path) {
        Ok(decoded) => decoded,
        Err(error) => {
            crate::log::error(format!("{}: {error}", path.display()));
            return None;
        }
    };
    analyse_decoded(path, &mono, rate)
}

/// The same model key on audio that was already decoded once for a batch pass.
pub fn analyse_decoded(path: &Path, mono: &[f32], rate: f64) -> Option<(Key, f32)> {
    if model_path().is_none() || library().is_none() {
        return None;
    }
    let resampled = if (rate - dj_analysis::cqt::SAMPLE_RATE).abs() > 0.5 {
        dj_beatmodel::resample(mono, rate, dj_analysis::cqt::SAMPLE_RATE)
    } else {
        mono.to_vec()
    };
    let cqt = dj_analysis::cqt::analyse(&resampled, dj_analysis::cqt::SAMPLE_RATE)?;
    let prediction = with_model(|model| model.predict(&cqt).ok()).flatten()?;
    crate::log::info(format!(
        "{}: key by openkeyscan3 (confidence {:.3})",
        path.display(),
        prediction.confidence
    ));
    Some((prediction.key, prediction.confidence))
}

/// Which path measured the key: for the log and for tests.
pub fn source() -> &'static str {
    if model_path().is_some() && library().is_some() {
        "openkeyscan3"
    } else {
        "built-in detector"
    }
}

/// Say at start which path will measure the key: a silent fallback looks like a working model.
pub fn announce() {
    match (model_path(), library()) {
        (Some(path), Some(_)) => {
            eprintln!("dj-engine: key model openkeyscan3 from {}", path.display())
        }
        (Some(_), None) => eprintln!(
            "dj-engine: key model openkeyscan3 is installed but libonnxruntime.so was not found — \
             using the built-in key detector"
        ),
        _ => eprintln!(
            "dj-engine: no key model installed — the key comes from the built-in detector"
        ),
    }
}
