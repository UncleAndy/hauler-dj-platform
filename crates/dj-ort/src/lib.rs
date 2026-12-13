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

/// Where an ONNX session should run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Device {
    /// CUDA when it works; CPU otherwise.
    #[default]
    Auto,
    /// CPU only.
    Cpu,
    /// CUDA only: a provider failure is an error, not a silent fallback.
    Cuda,
}

impl Device {
    /// Read `auto`, `cpu` or `cuda`; anything else is `auto`.
    pub fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "cpu" => Self::Cpu,
            "cuda" | "gpu" => Self::Cuda,
            _ => Self::Auto,
        }
    }
}

/// A session, the provider that actually took it, and the reason CUDA did not.
pub struct OpenedSession {
    pub session: ort::session::Session,
    pub device: &'static str,
    pub note: Option<String>,
}

/// Open `model` on `device`, with the CUDA provider when requested.
///
/// `Auto` tries CUDA first and falls back to the CPU provider of the same library; the failure text
/// is kept in `note` so the caller can log why the card was not used. `Cuda` never falls back.
pub fn open_session(
    environment: &ort::environment::Environment,
    library: &Path,
    model: &Path,
    device: Device,
) -> Result<OpenedSession, String> {
    match device {
        Device::Cpu => cpu(environment, model),
        Device::Cuda => cuda(environment, library, model),
        Device::Auto => match cuda(environment, library, model) {
            Ok(opened) => Ok(opened),
            Err(error) => {
                let mut opened = cpu(environment, model)?;
                opened.note = Some(error);
                Ok(opened)
            }
        },
    }
}

fn cpu(environment: &ort::environment::Environment, model: &Path) -> Result<OpenedSession, String> {
    let session = ort::session::Session::builder(environment)
        .map_err(|error| error.to_string())?
        .commit_from_file(model)
        .map_err(|error| error.to_string())?;
    Ok(OpenedSession {
        session,
        device: "cpu",
        note: None,
    })
}

fn cuda(
    environment: &ort::environment::Environment,
    library: &Path,
    model: &Path,
) -> Result<OpenedSession, String> {
    fn conv_search() -> ort::ep::cuda::ConvAlgorithmSearch {
        match std::env::var("DJ_ORT_CUDA_SEARCH")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "exhaustive" => ort::ep::cuda::ConvAlgorithmSearch::Exhaustive,
            "default" => ort::ep::cuda::ConvAlgorithmSearch::Default,
            _ => ort::ep::cuda::ConvAlgorithmSearch::Heuristic,
        }
    }
    let search = conv_search();
    eprintln!("dj-ort: CUDA convolution search: {search}");
    let mut builder = ort::session::Session::builder(environment)
        .map_err(|error| error.to_string())?
        .with_execution_providers([ort::ep::CUDA::default()
            .with_arena_extend_strategy(ort::ep::ArenaExtendStrategy::SameAsRequested)
            // The CUDA EP defaults to EXHAUSTIVE: it benchmarks every cuDNN convolution algorithm on the first
            // inference, which can cost tens of seconds per distinct shape and looks like "GPU is slower". The
            // heuristic is the right default for interactive track analysis; exhaustive is a batch-tuning mode.
            // `DJ_ORT_CUDA_SEARCH=default|exhaustive` isolates a bad heuristic choice when a model is unusable.
            .with_conv_algorithm_search(search)
            .build()
            .error_on_failure()])
        .map_err(|error| {
            format!(
                "провайдер CUDA не встал на библиотеке {}: {error}",
                library.display()
            )
        })?;
    let session = builder
        .commit_from_file(model)
        .map_err(|error| error.to_string())?;
    Ok(OpenedSession {
        session,
        device: "cuda",
        note: None,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn device_names_are_read() {
        assert_eq!(Device::parse("auto"), Device::Auto);
        assert_eq!(Device::parse("cpu"), Device::Cpu);
        assert_eq!(Device::parse("CUDA"), Device::Cuda);
        assert_eq!(Device::parse("gpu"), Device::Cuda);
        assert_eq!(Device::parse("what"), Device::Auto);
    }
}
