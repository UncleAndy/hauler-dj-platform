//! CLAP2 large (`laion/clap2-large-audioxl-s1B`) in the product.
//!
//! The audio tower is a single ONNX graph with its own STFT/mel/patch front end: it takes a raw
//! mono waveform at 32 kHz (1024 samples … 30 s) and returns a normalised 960-dim embedding. The
//! text tower is **not** shipped: the four fixed mood vectors were computed offline and live in
//! `assets/mood_clap2.bin` (rows in [`LABELS`] order, 960 little-endian f32 each), so the runtime
//! carries 15 KB instead of a 696 MB text encoder and a tokenizer.
//!
//! CLAP2 is one opinion, not the only one: the engine stores these scores beside the deep-1
//! `valence_proxy`/`arousal` and marks agreement. When the two disagree the track is uncertain.
//!
//! - Requirements: DJP-MEDIA-007

use std::path::Path;

use ort::value::Tensor;

/// The model's input rate.
pub const SAMPLE_RATE: f64 = 32_000.0;
/// Seconds in one model call.
pub const WINDOW: f64 = 10.0;
/// One embedding dimension.
pub const DIM: usize = 960;
/// The mood labels, in the matrix row order.
pub const LABELS: [&str; 4] = ["calm", "sad", "aggressive", "euphoric"];
/// Four normalised mood vectors, each 960 f32; built by `tmp/mood-bench/make_clap2_matrix.py`.
const MOOD_BYTES: &[u8] = include_bytes!("../assets/mood_clap2.bin");

/// What went wrong while loading or running the audio tower.
#[derive(Debug)]
pub enum ModelError {
    /// The ONNX Runtime library or the model file did not load.
    Load(String),
    /// The model refused to run.
    Run(String),
    /// The answer was not a 960-dim embedding.
    Shape(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(reason) => write!(formatter, "CLAP2 model did not load: {reason}"),
            Self::Run(reason) => write!(formatter, "CLAP2 model did not run: {reason}"),
            Self::Shape(reason) => write!(formatter, "CLAP2 model answer: {reason}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// The four mood scores and the winner.
#[derive(Debug, Clone, PartialEq)]
pub struct MoodScores {
    /// Winning label, in [`LABELS`] order.
    pub label: &'static str,
    /// Cosine score per label, in [`LABELS`] order.
    pub scores: [f32; 4],
    /// Winning score minus the second one; small means uncertain.
    pub margin: f32,
}

/// A loaded CLAP2 audio tower.
pub struct Clap2Model {
    session: ort::session::Session,
    device: &'static str,
    note: Option<String>,
}

impl Clap2Model {
    /// Load the audio tower from `model`, with ONNX Runtime at `library`.
    pub fn load(library: &Path, model: &Path, device: dj_ort::Device) -> Result<Self, ModelError> {
        let environment = dj_ort::environment(library).map_err(ModelError::Load)?;
        let opened =
            dj_ort::open_session(environment, library, model, device).map_err(ModelError::Load)?;
        Ok(Self {
            session: opened.session,
            device: opened.device,
            note: opened.note,
        })
    }

    /// The provider that took this session: `cuda` or `cpu`.
    pub fn device(&self) -> &'static str {
        self.device
    }

    /// Why CUDA did not take it, when it did not.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Score the four moods of `mono`; any input rate is resampled to 32 kHz.
    pub fn analyse(&mut self, mono: &[f32], rate: f64) -> Result<MoodScores, ModelError> {
        if mono.is_empty() || !rate.is_finite() || rate <= 0.0 {
            return Err(ModelError::Shape("empty signal or bad rate".to_string()));
        }
        let resampled;
        let signal = if (rate - SAMPLE_RATE).abs() > 0.5 {
            resampled = resample(mono, rate);
            resampled.as_slice()
        } else {
            mono
        };
        if signal.len() < 1024 {
            return Err(ModelError::Shape(
                "signal shorter than 1024 samples".to_string(),
            ));
        }
        let duration = signal.len() as f64 / SAMPLE_RATE;
        let starts = if duration <= WINDOW {
            vec![0.0]
        } else {
            let room = duration - WINDOW;
            vec![0.1 * room, 0.5 * room, 0.9 * room]
        };
        let mut sum = [0.0_f64; DIM];
        let mut count = 0_usize;
        for start in starts {
            let begin = (start * SAMPLE_RATE) as usize;
            let end = ((start + WINDOW) * SAMPLE_RATE) as usize;
            let piece = &signal[begin.min(signal.len())..end.min(signal.len())];
            if piece.len() < 1024 {
                continue;
            }
            let input = Tensor::from_array(([1_usize, piece.len()], piece.to_vec()))
                .map_err(|error| ModelError::Run(error.to_string()))?;
            let outputs = self
                .session
                .run(ort::inputs!["waveform" => input])
                .map_err(|error| ModelError::Run(error.to_string()))?;
            let mut found = false;
            for (name, value) in outputs.iter() {
                if name == "audio_embeds" {
                    let (_, data) = value
                        .try_extract_tensor::<f32>()
                        .map_err(|error| ModelError::Shape(error.to_string()))?;
                    if data.len() != DIM {
                        return Err(ModelError::Shape(format!(
                            "{} values instead of {DIM}",
                            data.len()
                        )));
                    }
                    for (slot, value) in sum.iter_mut().zip(data) {
                        *slot += f64::from(*value);
                    }
                    count += 1;
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(ModelError::Shape("no audio_embeds output".to_string()));
            }
        }
        if count == 0 {
            return Err(ModelError::Shape("no usable window".to_string()));
        }
        let mut embedding = [0.0_f32; DIM];
        for (slot, value) in embedding.iter_mut().zip(sum) {
            *slot = (value / count as f64) as f32;
        }
        normalise(&mut embedding);
        Ok(score(&embedding))
    }
}

/// Cosine against each of the four precomputed mood vectors.
fn score(embedding: &[f32; DIM]) -> MoodScores {
    let mut scores = [0.0_f32; 4];
    for (label, slot) in scores.iter_mut().enumerate() {
        let vector = mood_vector(label);
        *slot = vector
            .iter()
            .zip(embedding)
            .map(|(left, right)| left * right)
            .sum();
    }
    let mut best = 0_usize;
    let mut second = 1_usize;
    if scores[1] > scores[0] {
        best = 1;
        second = 0;
    }
    for index in 2..4 {
        if scores[index] > scores[best] {
            second = best;
            best = index;
        } else if scores[index] > scores[second] {
            second = index;
        }
    }
    MoodScores {
        label: LABELS[best],
        scores,
        margin: scores[best] - scores[second],
    }
}

/// One row of the mood matrix.
fn mood_vector(label: usize) -> [f32; DIM] {
    let mut vector = [0.0_f32; DIM];
    let base = label * DIM * 4;
    for (index, slot) in vector.iter_mut().enumerate() {
        let at = base + index * 4;
        *slot = f32::from_le_bytes([
            MOOD_BYTES[at],
            MOOD_BYTES[at + 1],
            MOOD_BYTES[at + 2],
            MOOD_BYTES[at + 3],
        ]);
    }
    vector
}

/// Make a vector unit length.
fn normalise(values: &mut [f32]) {
    let norm = values.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in values {
            *value /= norm;
        }
    }
}

/// Linear resampling to 32 kHz.
fn resample(mono: &[f32], rate: f64) -> Vec<f32> {
    let ratio = SAMPLE_RATE / rate;
    let length = ((mono.len() as f64) * ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(length);
    for index in 0..length {
        let source = index as f64 / ratio;
        let left = source.floor() as usize;
        let fraction = source - left as f64;
        let a = mono[left.min(mono.len() - 1)];
        let b = mono[(left + 1).min(mono.len() - 1)];
        out.push(a + (b - a) * fraction as f32);
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_matrix_holds_four_unit_vectors() {
        assert_eq!(MOOD_BYTES.len(), 4 * DIM * 4);
        for label in 0..4 {
            let vector = mood_vector(label);
            let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 1e-4, "{label}: {norm}");
        }
    }

    #[test]
    fn a_48_k_signal_is_resampled_to_32_k() {
        let resampled = resample(&[0.0_f32; 48_000], 48_000.0);
        assert_eq!(resampled.len(), 32_000);
    }

    #[test]
    fn the_labels_are_the_matrix_order() {
        assert_eq!(LABELS, ["calm", "sad", "aggressive", "euphoric"]);
    }
}
