//! openkeyscan3 in the product: a CQT in, one of 24 keys and its confidence out.
//!
//! The model is an ONNX export of `openkeyscan3.pt` (MIT, 18.8 MB). The input is
//! `(1, 1, 105, frames)` log-magnitude CQT, exactly what `dj_analysis::cqt` produces;
//! the output is 24 logits in Camelot order (`dj_analysis::key::Key::from_camelot_index`).
//!
//! Weights never live in the repository (ADR-0012): the engine finds them in the model store
//! or by `DJ_KEYMODEL`, and the ONNX Runtime library through the same ladder as the beat model.
//!
//! - Requirements: DJP-MEDIA-007

use std::path::Path;

use dj_analysis::Cqt;
use dj_analysis::key::Key;

/// What went wrong while loading or running the model.
#[derive(Debug)]
pub enum ModelError {
    /// The ONNX Runtime library or the model file did not load.
    Load(String),
    /// The model refused to run.
    Run(String),
    /// The answer was not 24 logits.
    Shape(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(reason) => write!(formatter, "key model did not load: {reason}"),
            Self::Run(reason) => write!(formatter, "key model did not run: {reason}"),
            Self::Shape(reason) => write!(formatter, "key model answer: {reason}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// The model's answer: the key and how sure it is (softmax of the winning logit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prediction {
    /// The winning key, in the notation the rest of the app uses.
    pub key: Key,
    /// Softmax probability of the winner, 0…1.
    pub confidence: f32,
}

/// A loaded openkeyscan3 session.
pub struct KeyModel {
    /// The session was created from this environment; it must outlive it.
    _environment: ort::environment::Environment,
    session: ort::session::Session,
}

impl KeyModel {
    /// Load the model from `model`, with the ONNX Runtime library at `library`.
    pub fn load(library: &Path, model: &Path) -> Result<Self, ModelError> {
        let environment = ort::init_from(library)
            .map_err(|error| ModelError::Load(error.to_string()))?
            .build()
            .map_err(|error| ModelError::Load(error.to_string()))?;
        let session = ort::session::Session::builder(&environment)
            .map_err(|error| ModelError::Load(error.to_string()))?
            .commit_from_file(model)
            .map_err(|error| ModelError::Load(error.to_string()))?;
        Ok(Self {
            _environment: environment,
            session,
        })
    }

    /// Run the model on one CQT.
    pub fn predict(&mut self, cqt: &Cqt) -> Result<Prediction, ModelError> {
        if cqt.frames() == 0 {
            return Err(ModelError::Shape("empty CQT".to_string()));
        }
        let input = ort::value::Tensor::from_array((
            [1_usize, 1, cqt.bins(), cqt.frames()],
            cqt.data().to_vec(),
        ))
        .map_err(|error| ModelError::Run(error.to_string()))?;
        let outputs = self
            .session
            .run(ort::inputs!["cqt" => input])
            .map_err(|error| ModelError::Run(error.to_string()))?;

        let mut logits: Option<Vec<f32>> = None;
        for (name, value) in outputs.iter() {
            if name == "logits" {
                let (_, data) = value
                    .try_extract_tensor::<f32>()
                    .map_err(|error| ModelError::Shape(error.to_string()))?;
                logits = Some(data.to_vec());
            }
        }
        let logits = logits.ok_or_else(|| ModelError::Shape("no logits output".to_string()))?;
        if logits.len() != 24 {
            return Err(ModelError::Shape(format!(
                "{} logits instead of 24",
                logits.len()
            )));
        }
        let (index, confidence) = softmax_best(&logits)
            .ok_or_else(|| ModelError::Shape("no finite logits".to_string()))?;
        let key = Key::from_camelot_index(index as u8)
            .ok_or_else(|| ModelError::Shape(format!("class {index} is not a key")))?;
        Ok(Prediction { key, confidence })
    }
}

/// The winning class and its softmax probability.
fn softmax_best(logits: &[f32]) -> Option<(usize, f32)> {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if !max.is_finite() {
        return None;
    }
    let mut sum = 0.0_f32;
    let mut best = 0_usize;
    let mut best_value = f32::NEG_INFINITY;
    for (index, logit) in logits.iter().enumerate() {
        let value = (logit - max).exp();
        sum += value;
        if value > best_value {
            best_value = value;
            best = index;
        }
    }
    (sum > 0.0).then(|| (best, best_value / sum))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_peaked_softmax_names_one_class() {
        let mut logits = [0.0_f32; 24];
        logits[7] = 10.0;
        let (index, confidence) = softmax_best(&logits).expect("a winner");
        assert_eq!(index, 7);
        assert!(confidence > 0.99, "{confidence}");
    }

    #[test]
    fn a_flat_softmax_is_one_in_twenty_four() {
        let logits = [0.0_f32; 24];
        let (_, confidence) = softmax_best(&logits).expect("a winner");
        assert!((confidence - 1.0 / 24.0).abs() < 1e-6, "{confidence}");
    }
}
