//! Duality lead/backing ONNX core.
//!
//! The graph is a two-mask Mel-Band Roformer exported from `build_lead_backing_onnx.py`:
//! input `[1, 2050, 1100, 2]` (two channels packed into the frequency axis) and output
//! `[2, 2050, 1100, 2]`. Mask 0 is the vocal stem; mask 1 is the backing share *of that stem*,
//! so lead and backing spectra are `mix · m0 · (1 − m1)` and `mix · m0 · m1`.
//!
//! Only the masks and their energies are used here: the Detailed passport needs scores and a
//! 64-position curve, not another pair of audio files on disk. The front-end follows the
//! product STFT (`2048` FFT, `512` hop, periodic Hann, reflect padding, 1100 frames).
//!
//! - Requirements: DJP-MEDIA-007

use std::path::Path;

use ort::value::Tensor;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

/// The rate the model was trained at.
pub const SAMPLE_RATE: f64 = 44_100.0;
/// FFT size.
pub const N_FFT: usize = 2_048;
/// Hop between frames.
pub const HOP: usize = 512;
/// Frames in one model call.
pub const FRAMES: usize = 1_100;
/// Positive-frequency bins.
pub const FREQS: usize = N_FFT / 2 + 1;
/// Two channels packed into the frequency axis.
pub const PACKED: usize = FREQS * 2;
/// Samples in one model call.
pub const CHUNK: usize = HOP * (FRAMES - 1);
/// Positions in the lead/backing curve.
pub const BINS: usize = 64;

/// The part of the grid the vocal split needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarGrid {
    /// Seconds from the start of the file to the first beat.
    pub first_beat_seconds: f64,
    /// Tempo, BPM.
    pub bpm: f64,
    /// Beats in a bar.
    pub beats_per_bar: u8,
}

/// What the lead/backing pass measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// Vocal energy over the mixture, 0…1.
    pub vocal_score: f32,
    /// Lead share of the vocal energy, 0…1.
    pub lead_score: f32,
    /// Backing share of the vocal energy, 0…1.
    pub backing_score: f32,
    /// Lead share in 64 positions over the bar grid.
    pub lead_activity: Vec<f32>,
    /// Backing share in the same 64 positions.
    pub backing_activity: Vec<f32>,
}

impl Summary {
    fn silent() -> Self {
        Self {
            vocal_score: 0.0,
            lead_score: 0.0,
            backing_score: 0.0,
            lead_activity: vec![0.0; BINS],
            backing_activity: vec![0.0; BINS],
        }
    }
}

/// What went wrong while loading or running the model.
#[derive(Debug)]
pub enum ModelError {
    /// The ONNX Runtime library or the model file did not load.
    Load(String),
    /// The model refused to run.
    Run(String),
    /// The answer was not two masks of the expected shape.
    Shape(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(reason) => write!(formatter, "duality model did not load: {reason}"),
            Self::Run(reason) => write!(formatter, "duality model did not run: {reason}"),
            Self::Shape(reason) => write!(formatter, "duality model answer: {reason}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// A loaded Duality session.
pub struct DualityModel {
    session: ort::session::Session,
    device: &'static str,
    note: Option<String>,
}

impl DualityModel {
    /// Load the graph from `model`, with the ONNX Runtime library at `library`.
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

    /// Measure lead/backing on `mono`; the model is fed two identical channels.
    pub fn analyse(
        &mut self,
        mono: &[f32],
        rate: f64,
        grid: Option<BarGrid>,
    ) -> Result<Summary, ModelError> {
        if mono.is_empty() || !rate.is_finite() || rate <= 0.0 {
            return Err(ModelError::Shape("empty signal or bad rate".to_string()));
        }
        let resampled;
        let signal = if (rate - SAMPLE_RATE).abs() > 0.5 {
            resampled = resample_signal(mono, rate);
            resampled.as_slice()
        } else {
            mono
        };
        if signal.is_empty() {
            return Ok(Summary::silent());
        }

        let duration = signal.len() as f64 / SAMPLE_RATE;
        let bars = grid.filter(|grid| {
            grid.bpm.is_finite()
                && grid.bpm > 0.0
                && grid.first_beat_seconds.is_finite()
                && grid.first_beat_seconds < duration
        });
        let bar_period = bars.map(|grid| 60.0 / grid.bpm * f64::from(grid.beats_per_bar.max(1)));
        let positions = if let (Some(grid), Some(period)) = (bars, bar_period) {
            ((duration - grid.first_beat_seconds.max(0.0)) / period).floor() as usize + 1
        } else {
            BINS
        }
        .max(1);
        let mut lead = vec![0.0_f64; positions];
        let mut backing = vec![0.0_f64; positions];
        let mut mixture = 0.0_f64;
        let mut vocals = 0.0_f64;

        for start in (0..signal.len()).step_by(CHUNK) {
            let end = (start + CHUNK).min(signal.len());
            let metrics = self.measure_chunk(
                &signal[start..end],
                start,
                duration,
                bars,
                bar_period,
                positions,
            )?;
            mixture += metrics.mixture;
            vocals += metrics.vocals;
            for index in 0..positions {
                lead[index] += metrics.lead[index];
                backing[index] += metrics.backing[index];
            }
        }

        let vocal_energy = lead.iter().sum::<f64>() + backing.iter().sum::<f64>();
        let lead_score = if vocal_energy > 0.0 {
            (lead.iter().sum::<f64>() / vocal_energy) as f32
        } else {
            0.0
        };
        let backing_score = if vocal_energy > 0.0 {
            (backing.iter().sum::<f64>() / vocal_energy) as f32
        } else {
            0.0
        };
        let lead_activity = resample(&lead, &backing);
        let backing_activity = lead_activity
            .iter()
            .map(|value| 1.0 - value)
            .collect::<Vec<_>>();
        Ok(Summary {
            vocal_score: if mixture > 0.0 {
                (vocals / mixture).clamp(0.0, 1.0) as f32
            } else {
                0.0
            },
            lead_score,
            backing_score,
            lead_activity,
            backing_activity,
        })
    }

    fn measure_chunk(
        &mut self,
        chunk: &[f32],
        offset: usize,
        duration: f64,
        bars: Option<BarGrid>,
        bar_period: Option<f64>,
        positions: usize,
    ) -> Result<ChunkMetrics, ModelError> {
        let mut padded = vec![0.0_f32; CHUNK];
        padded[..chunk.len()].copy_from_slice(chunk);
        let input = pack_stft(&padded);
        let tensor = Tensor::from_array(([1_usize, PACKED, FRAMES, 2], input.clone()))
            .map_err(|error| ModelError::Run(error.to_string()))?;
        let outputs = self
            .session
            .run(ort::inputs!["stft_repr" => tensor])
            .map_err(|error| ModelError::Run(error.to_string()))?;
        let mut masks = None;
        for (name, value) in outputs.iter() {
            if name == "masks" {
                let (shape, data) = value
                    .try_extract_tensor::<f32>()
                    .map_err(|error| ModelError::Shape(error.to_string()))?;
                masks = Some((shape.iter().copied().collect::<Vec<_>>(), data.to_vec()));
                break;
            }
        }
        let Some((shape, masks)) = masks else {
            return Err(ModelError::Shape("no masks output".to_string()));
        };
        let expected = 2 * PACKED * FRAMES * 2;
        if masks.len() != expected {
            return Err(ModelError::Shape(format!(
                "masks {:?} hold {} values, expected {expected}",
                shape,
                masks.len()
            )));
        }

        let mut metrics = ChunkMetrics::new(positions);
        for frame in 0..FRAMES {
            let time = (offset + frame * HOP) as f64 / SAMPLE_RATE;
            let position = position(time, duration, bars, bar_period, positions);
            for freq in 0..PACKED {
                let base = (freq * FRAMES + frame) * 2;
                let mix_re = input[base];
                let mix_im = input[base + 1];
                let mix_power = f64::from(mix_re * mix_re + mix_im * mix_im);
                let mask_at = (freq * FRAMES + frame) * 2;
                let lead_re = f64::from(masks[mask_at]);
                let lead_im = f64::from(masks[mask_at + 1]);
                let backing_at = PACKED * FRAMES * 2 + mask_at;
                let backing_re = f64::from(masks[backing_at]);
                let backing_im = f64::from(masks[backing_at + 1]);
                let vocal_power = mix_power * (lead_re * lead_re + lead_im * lead_im);
                let lead_mask = (1.0 - backing_re).powi(2) + backing_im.powi(2);
                let backing_mask = backing_re * backing_re + backing_im * backing_im;
                metrics.mixture += mix_power;
                metrics.vocals += vocal_power;
                metrics.lead[position] += vocal_power * lead_mask;
                metrics.backing[position] += vocal_power * backing_mask;
            }
        }
        Ok(metrics)
    }
}

struct ChunkMetrics {
    mixture: f64,
    vocals: f64,
    lead: Vec<f64>,
    backing: Vec<f64>,
}

impl ChunkMetrics {
    fn new(positions: usize) -> Self {
        Self {
            mixture: 0.0,
            vocals: 0.0,
            lead: vec![0.0; positions],
            backing: vec![0.0; positions],
        }
    }
}

fn position(
    time: f64,
    duration: f64,
    bars: Option<BarGrid>,
    bar_period: Option<f64>,
    positions: usize,
) -> usize {
    if let (Some(grid), Some(period)) = (bars, bar_period) {
        let first = grid.first_beat_seconds.max(0.0);
        let bar = ((time - first) / period).floor();
        if bar >= 0.0 && (bar as usize) < positions {
            return bar as usize;
        }
        return positions.saturating_sub(1);
    }
    // No grid: the 64 positions are equal time over the whole signal.
    ((time / duration.max(f64::EPSILON) * positions as f64) as usize).min(positions - 1)
}

fn resample(lead: &[f64], backing: &[f64]) -> Vec<f32> {
    if lead.len() != backing.len() || lead.is_empty() {
        return vec![0.0; BINS];
    }
    let source = lead.len();
    (0..BINS)
        .map(|bin| {
            let start = bin * source / BINS;
            let end = ((bin + 1) * source / BINS).max(start + 1).min(source);
            let lead: f64 = lead[start..end].iter().sum();
            let backing: f64 = backing[start..end].iter().sum();
            let total = lead + backing;
            if total > 0.0 {
                (lead / total) as f32
            } else {
                0.0
            }
        })
        .collect()
}

/// Pack a mono chunk as the model's `[1, 2050, 1100, 2]` STFT.
fn pack_stft(chunk: &[f32]) -> Vec<f32> {
    let pad = N_FFT / 2;
    let padded = reflect_pad(chunk, pad);
    let window: Vec<f32> = (0..N_FFT)
        .map(|index| {
            let phase = std::f64::consts::TAU * index as f64 / N_FFT as f64;
            (0.5 - 0.5 * phase.cos()) as f32
        })
        .collect();
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let mut buffer = vec![Complex::new(0.0_f32, 0.0_f32); N_FFT];
    let mut packed = vec![0.0_f32; PACKED * FRAMES * 2];
    for frame in 0..FRAMES {
        let start = frame * HOP;
        for (index, slot) in buffer.iter_mut().enumerate() {
            *slot = Complex::new(padded[start + index] * window[index], 0.0);
        }
        fft.process(&mut buffer);
        for (freq, value) in buffer.iter().enumerate().take(FREQS) {
            for channel in 0..2 {
                let at = ((freq * 2 + channel) * FRAMES + frame) * 2;
                packed[at] = value.re;
                packed[at + 1] = value.im;
            }
        }
    }
    packed
}

fn reflect_pad(signal: &[f32], pad: usize) -> Vec<f32> {
    let mut padded = vec![0.0_f32; signal.len() + pad * 2];
    padded[pad..pad + signal.len()].copy_from_slice(signal);
    if signal.len() < 2 {
        return padded;
    }
    for index in 0..pad {
        padded[pad - 1 - index] = signal[(index + 1).min(signal.len() - 1)];
        padded[pad + signal.len() + index] = signal[signal.len().saturating_sub(2 + index)];
    }
    padded
}

fn resample_signal(mono: &[f32], rate: f64) -> Vec<f32> {
    let ratio = SAMPLE_RATE / rate;
    let length = (mono.len() as f64 * ratio).round().max(1.0) as usize;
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
    fn the_stft_has_the_model_shape() {
        let packed = pack_stft(&vec![0.1_f32; CHUNK]);
        assert_eq!(packed.len(), PACKED * FRAMES * 2);
        assert!(packed.iter().all(|value| value.is_finite()));
    }

    #[test]
    fn a_flat_signal_has_no_lead_or_backing_bias() {
        let lead = [1.0, 1.0, 1.0, 1.0];
        let backing = [1.0, 1.0, 1.0, 1.0];
        let curve = resample(&lead, &backing);
        assert_eq!(curve, vec![0.5; BINS]);
    }

    #[test]
    fn silence_has_no_scores() {
        let summary = Summary::silent();
        assert_eq!(summary.lead_score, 0.0);
        assert_eq!(summary.backing_activity.len(), BINS);
    }
}
