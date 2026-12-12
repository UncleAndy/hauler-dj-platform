//! One ONNX Runtime environment for the whole process.
//!
//! ORT allows only one environment per process. The beat model needs it first on a normal
//! analysis run, and the key model then asks for the same one; a second `init_from` fails with
//! "only one environment is allowed per process" and the key silently falls back to the built-in
//! detector. Both models therefore come through here: the first caller loads the dynamic library
//! and builds the environment, every later caller gets the same one.
//!
//! - Requirements: DJP-MEDIA-004, DJP-MEDIA-007

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ort::environment::Environment;

static ENVIRONMENT: OnceLock<Environment> = OnceLock::new();
/// Serializes the first build: `get_or_init` may run its closure more than once under a race,
/// and a second `Environment` is an ORT error even if it is dropped immediately.
static INIT: Mutex<()> = Mutex::new(());

/// The process environment, loading `library` on the first call.
pub fn environment(library: &Path) -> Result<&'static Environment, String> {
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment);
    }
    let _guard = INIT.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment);
    }
    let environment = ort::init_from(library)
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;
    Ok(ENVIRONMENT.get_or_init(|| environment))
}
