//! htdemucs_6s in the product: a stereo chunk in, six stems and their features out.
//!
//! The model is an ONNX export of `htdemucs_6s` (MIT, 258 MB): input `(1, 2, 343980)` — 7.8 s at
//! 44.1 kHz — and output `(1, 6, 2, 343980)` in `drums, bass, other, vocals, guitar, piano` order.
//! The chunking and the fade window follow the model's own reference inference; the features below
//! are computed from the weighted stem energies, not from six stem files on disk.
//!
//! Weights never live in the repository (ADR-0012); the engine finds them in the model store or by
//! `DJ_STEMMODEL`. This crate knows the session, the chunking and the geometry; the engine knows
//! where the file is.
//!
//! - Requirements: DJP-MEDIA-007

use std::path::Path;

use ort::value::Tensor;

mod fft;
mod stft;

use stft::Spectrogram;

/// The rate the model was trained at.
pub const SAMPLE_RATE: f64 = 44_100.0;
/// Samples in one model call (7.8 s).
pub const SEGMENT: usize = 343_980;
/// Stereo.
pub const CHANNELS: usize = 2;
/// Stems in the model's output order.
pub const STEMS: usize = 6;
/// The model's stem order.
pub const STEM_NAMES: [&str; STEMS] = ["drums", "bass", "other", "vocals", "guitar", "piano"];
/// Time bins the vocal curve is measured in.
pub const BINS: usize = 64;
/// Chunks overlap by a quarter of a segment, as the reference inference does.
const OVERLAP: usize = SEGMENT / 4;
/// Distance between chunk starts.
const STRIDE: usize = SEGMENT - OVERLAP;
/// The stem whose energy is "vocal".
const VOCALS: usize = 3;
/// The stem whose energy is "percussive".
const DRUMS: usize = 0;
/// A clean intro/outro is quieter than this in vocals…
const CLEAN_VOCAL: f64 = 0.02;
/// …and quieter than this in drums.
const CLEAN_DRUMS: f64 = 0.05;
/// How much of the ends "clean" looks at.
const CLEAN_SECONDS: f64 = 8.0;
/// Frame of the drum-onset envelope, 20 ms.
const DRUM_FRAME_SECONDS: f64 = 0.02;
/// Samples in that frame at the model rate.
const DRUM_FRAME_SAMPLES: usize = (SAMPLE_RATE * DRUM_FRAME_SECONDS) as usize;

/// What went wrong while loading or running the model.
#[derive(Debug)]
pub enum ModelError {
    /// The ONNX Runtime library or the model file did not load.
    Load(String),
    /// The model refused to run.
    Run(String),
    /// The answer was not six stereo segments.
    Shape(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(reason) => write!(formatter, "stem model did not load: {reason}"),
            Self::Run(reason) => write!(formatter, "stem model did not run: {reason}"),
            Self::Shape(reason) => write!(formatter, "stem model answer: {reason}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// The part of a grid the vocal curve needs: where the first beat is and how fast it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatGrid {
    /// Seconds from the start of the file to the first beat.
    pub first_beat_seconds: f64,
    /// Tempo, BPM.
    pub bpm: f64,
    /// Beats in a bar, as the Base pass measured them.
    pub beats_per_bar: u8,
}

/// What the stems say about a track.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// Vocal energy over all stem energy, 0…1.
    pub vocal_score: f32,
    /// Vocal share in each of 64 positions over the bar grid, 0…1.
    pub vocal_activity: Vec<f32>,
    /// Share of each stem's energy, in `STEM_NAMES` order.
    pub stem_balance: [f32; STEMS],
    /// Everything but the drums over everything: a tonal/percussive proxy.
    pub harmonic_ratio: f32,
    /// The first seconds have no vocals and no drums.
    pub clean_intro: bool,
    /// The last seconds have no vocals and no drums.
    pub clean_outro: bool,
    /// Positive peaks per second in the drum-stem energy envelope.
    pub drum_onset_density: f32,
}

impl Summary {
    /// Silence: nothing sung, nothing played.
    fn silent() -> Self {
        Self {
            vocal_score: 0.0,
            vocal_activity: vec![0.0; BINS],
            stem_balance: [0.0; STEMS],
            harmonic_ratio: 0.0,
            clean_intro: false,
            clean_outro: false,
            drum_onset_density: 0.0,
        }
    }
}

fn dims(outlet: &ort::value::Outlet) -> Option<Vec<i64>> {
    match outlet.dtype() {
        ort::value::ValueType::Tensor { shape, .. } => Some(shape.iter().copied().collect()),
        _ => None,
    }
}

fn sidecar_path(model: &Path) -> Option<std::path::PathBuf> {
    // The export writes `htdemucs_6s.json` beside the graph. A model-store install may
    // rename the graph to `model.onnx`, so accept `model.json` as well.
    let direct = model.with_extension("json");
    if direct.is_file() {
        return Some(direct);
    }
    let parent = model.parent()?;
    let generic = parent.join("model.json");
    if generic.is_file() {
        return Some(generic);
    }
    // A locally copied export may keep `htdemucs_6s.json` while the graph was renamed
    // to `model.onnx`. The model directory has exactly one sidecar, so take it.
    let mut candidates = std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .filter_map(|item| {
            let path = item.path();
            (path.is_file() && path.extension().is_some_and(|ext| ext == "json")).then_some(path)
        });
    let sidecar = candidates.next()?;
    candidates.next().is_none().then_some(sidecar)
}

fn read_sidecar(model: &Path) -> Option<serde_json::Value> {
    let path = sidecar_path(model)?;
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// A loaded htdemucs_6s session.
pub struct StemModel {
    session: ort::session::Session,
    split: Box<Split>,
    device: &'static str,
    note: Option<String>,
}

/// The host-side half of a split graph.
struct Split {
    spectrogram: Spectrogram,
    mix_name: String,
    mag_name: String,
    spec_name: String,
    wav_name: String,
    /// Canonical `STEM_NAMES` order -> source index in this graph, `None` when missing.
    source_for: [Option<usize>; STEMS],
}

impl Split {
    fn detect(session: &ort::session::Session, model: &Path) -> Result<Option<Self>, ModelError> {
        let mix = session
            .inputs()
            .iter()
            .find(|outlet| dims(outlet).is_some_and(|shape| shape.len() == 3));
        let mag = session
            .inputs()
            .iter()
            .find(|outlet| dims(outlet).is_some_and(|shape| shape.len() == 4));
        let (Some(mix), Some(mag)) = (mix, mag) else {
            return Ok(None);
        };
        let Some(mix_shape) = dims(mix) else {
            return Ok(None);
        };
        let Some(mag_shape) = dims(mag) else {
            return Ok(None);
        };
        if mix_shape.len() != 3 || mag_shape.len() != 4 {
            return Ok(None);
        }
        let channels = mix_shape[1].max(1) as usize;
        let segment = mix_shape[2].max(1) as usize;
        let freq_bins = mag_shape[2].max(1) as usize;
        let frames = mag_shape[3].max(1) as usize;
        let nfft = freq_bins * 2;
        let sidecar = read_sidecar(model);
        let hop = sidecar
            .as_ref()
            .and_then(|value| value.get("hop"))
            .and_then(serde_json::Value::as_u64)
            .map_or(nfft / 4, |value| value as usize);
        if hop == 0 || !nfft.is_multiple_of(hop) {
            return Err(ModelError::Shape(format!(
                "split model has nfft {nfft} and hop {hop}, which do not fit"
            )));
        }
        let spectrogram = Spectrogram::new(nfft, hop, channels, segment);
        if spectrogram.frames() != frames {
            return Err(ModelError::Shape(format!(
                "split model expects {frames} frames but its STFT geometry makes {}",
                spectrogram.frames()
            )));
        }

        let spec = session
            .outputs()
            .iter()
            .find(|outlet| dims(outlet).is_some_and(|shape| shape.len() == 5));
        let wav = session
            .outputs()
            .iter()
            .find(|outlet| dims(outlet).is_some_and(|shape| shape.len() == 4));
        let (Some(spec), Some(wav)) = (spec, wav) else {
            return Err(ModelError::Shape(
                "split model needs a spec and a wav output".to_string(),
            ));
        };
        let source_count = dims(spec)
            .and_then(|shape| shape.get(1).copied())
            .filter(|count| *count > 0)
            .map_or_else(
                || {
                    sidecar
                        .as_ref()
                        .and_then(|value| value.get("sources"))
                        .and_then(serde_json::Value::as_array)
                        .map_or(0, Vec::len)
                },
                |count| count as usize,
            );
        let mut names: Vec<String> = sidecar
            .as_ref()
            .and_then(|value| value.get("sources"))
            .and_then(serde_json::Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            names = STEM_NAMES
                .iter()
                .take(source_count)
                .map(ToString::to_string)
                .collect();
        }
        if names.len() < source_count {
            return Err(ModelError::Shape(format!(
                "split model produces {source_count} sources but the sidecar names {}",
                names.len()
            )));
        }
        let mut source_for = [None; STEMS];
        for (canonical, name) in STEM_NAMES.iter().enumerate() {
            source_for[canonical] = names
                .iter()
                .take(source_count)
                .position(|candidate| candidate.eq_ignore_ascii_case(name));
        }
        eprintln!(
            "dj-stemmodel: split graph: {} sources {:?}, nfft {nfft}, hop {hop}, frames {frames}",
            source_count,
            &names[..source_count.min(names.len())]
        );
        Ok(Some(Self {
            spectrogram,
            mix_name: mix.name().to_string(),
            mag_name: mag.name().to_string(),
            spec_name: spec.name().to_string(),
            wav_name: wav.name().to_string(),
            source_for,
        }))
    }

    fn separate(
        &self,
        session: &mut ort::session::Session,
        planar: &[f32],
    ) -> Result<Vec<f32>, ModelError> {
        let channels = self.spectrogram.channels();
        let segment = self.spectrogram.length();
        let freq_bins = self.spectrogram.freq_bins();
        let frames = self.spectrogram.frames();
        let mag_len = 2 * channels * freq_bins * frames;
        let mut mag = vec![0.0_f32; mag_len];
        self.spectrogram.forward(planar, 1, &mut mag);

        let mix_tensor = Tensor::from_array(([1_usize, channels, segment], planar.to_vec()))
            .map_err(|error| ModelError::Run(error.to_string()))?;
        let mag_tensor = Tensor::from_array(([1_usize, 2 * channels, freq_bins, frames], mag))
            .map_err(|error| ModelError::Run(error.to_string()))?;
        let outputs = session
            .run(ort::inputs![
                self.mix_name.as_str() => mix_tensor,
                self.mag_name.as_str() => mag_tensor,
            ])
            .map_err(|error| ModelError::Run(error.to_string()))?;
        let spec = outputs[self.spec_name.as_str()]
            .try_extract_tensor::<f32>()
            .map_err(|error| ModelError::Shape(error.to_string()))?;
        let wav = outputs[self.wav_name.as_str()]
            .try_extract_tensor::<f32>()
            .map_err(|error| ModelError::Shape(error.to_string()))?;
        let spec = spec.1;
        let wav = wav.1;
        let source_count = self.source_for.iter().flatten().count();
        let spec_stride = 2 * channels * freq_bins * frames;
        let wav_stride = channels * segment;
        if spec.len() < source_count * spec_stride || wav.len() < source_count * wav_stride {
            return Err(ModelError::Shape(format!(
                "split outputs are {} spec and {} wav values, too short",
                spec.len(),
                wav.len()
            )));
        }

        let mut result = vec![0.0_f32; STEMS * channels * segment];
        let mut time = vec![0.0_f32; channels * segment];
        for (canonical, source) in self.source_for.iter().enumerate() {
            let Some(source) = source else {
                continue;
            };
            let spec_at = source * spec_stride;
            self.spectrogram
                .inverse(&spec[spec_at..spec_at + spec_stride], 1, &mut time);
            let wav_at = source * wav_stride;
            let target = &mut result[canonical * channels * segment..][..channels * segment];
            for index in 0..channels * segment {
                target[index] = time[index] + wav[wav_at + index];
            }
        }
        Ok(result)
    }
}

type AnalysisResult = Result<(Summary, Option<[Vec<f32>; STEMS]>), ModelError>;

impl StemModel {
    /// Load the model from `model`, with the ONNX Runtime library at `library`.
    pub fn load(library: &Path, model: &Path, device: dj_ort::Device) -> Result<Self, ModelError> {
        let environment = dj_ort::environment(library).map_err(ModelError::Load)?;
        let opened =
            dj_ort::open_session(environment, library, model, device).map_err(ModelError::Load)?;
        let split = Split::detect(&opened.session, model)
            .map_err(|error| ModelError::Load(error.to_string()))?
            .ok_or_else(|| {
                ModelError::Load(
                    "the stem model is not a split graph: expected mix+mag -> spec+wav".to_string(),
                )
            })?;
        Ok(Self {
            session: opened.session,
            split: Box::new(split),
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

    /// Run one chunk: planar stereo, `[left…, right…]`, length `2 * SEGMENT`.
    pub fn separate_chunk(&mut self, planar: &[f32]) -> Result<Vec<f32>, ModelError> {
        if planar.len() != CHANNELS * SEGMENT {
            return Err(ModelError::Shape(format!(
                "{} samples instead of {}",
                planar.len(),
                CHANNELS * SEGMENT
            )));
        }
        self.split.separate(&mut self.session, planar)
    }

    /// Separate `mono` in overlapping chunks and summarise the stems.
    ///
    /// The mono signal is duplicated into both channels: the model is stereo, and a mono file has
    /// nothing else to give it. The last chunk is padded with silence, as the reference does.
    pub fn analyse(&mut self, mono: &[f32], rate: f64) -> Result<Summary, ModelError> {
        self.analyse_with_grid(mono, rate, None)
    }

    /// Separate and summarise, measuring the vocal curve on the beat grid when there is one.
    pub fn analyse_with_grid(
        &mut self,
        mono: &[f32],
        rate: f64,
        grid: Option<BeatGrid>,
    ) -> Result<Summary, ModelError> {
        self.analyse_with_grid_impl(mono, None, rate, grid, false)
            .map(|(summary, _)| summary)
    }

    /// Separate stereo input and return its summary plus six interleaved stereo stems.
    pub fn analyse_with_grid_and_stems(
        &mut self,
        mono: &[f32],
        stereo: &[f32],
        rate: f64,
        grid: Option<BeatGrid>,
    ) -> Result<(Summary, [Vec<f32>; STEMS]), ModelError> {
        if stereo.len() != mono.len().saturating_mul(CHANNELS) {
            return Err(ModelError::Shape(format!(
                "{} stereo samples do not match {} mono frames",
                stereo.len(),
                mono.len()
            )));
        }
        let (summary, stems) = self.analyse_with_grid_impl(mono, Some(stereo), rate, grid, true)?;
        let stems =
            stems.ok_or_else(|| ModelError::Shape("stem audio was not retained".to_string()))?;
        Ok((summary, stems))
    }

    fn analyse_with_grid_impl(
        &mut self,
        mono: &[f32],
        stereo: Option<&[f32]>,
        rate: f64,
        grid: Option<BeatGrid>,
        retain_audio: bool,
    ) -> AnalysisResult {
        if mono.is_empty() {
            return Ok((
                Summary::silent(),
                retain_audio.then(|| std::array::from_fn(|_| Vec::new())),
            ));
        }
        if stereo.is_some_and(|audio| audio.len() != mono.len().saturating_mul(CHANNELS)) {
            return Err(ModelError::Shape(
                "stereo input does not match mono frames".to_string(),
            ));
        }
        let resampled_mono;
        let mono = if (rate - SAMPLE_RATE).abs() > 0.5 {
            resampled_mono = resample(mono, rate);
            resampled_mono.as_slice()
        } else {
            mono
        };
        let resampled_stereo = if (rate - SAMPLE_RATE).abs() > 0.5 {
            stereo.map(|audio| resample_stereo(audio, rate))
        } else {
            None
        };
        let stereo = resampled_stereo.as_deref().or(stereo);
        if mono.is_empty() {
            return Ok((
                Summary::silent(),
                retain_audio.then(|| std::array::from_fn(|_| Vec::new())),
            ));
        }
        let total = mono.len();
        if stereo.is_some_and(|audio| audio.len() != total.saturating_mul(CHANNELS)) {
            return Err(ModelError::Shape(
                "resampled stereo length does not match mono frames".to_string(),
            ));
        }
        let chunks = total.div_ceil(STRIDE).max(1);
        let mut energy = [[0.0_f64; BINS]; STEMS];
        let mut drum_frames = vec![0.0_f64; total.div_ceil(DRUM_FRAME_SAMPLES)];
        let mut separated =
            retain_audio.then(|| std::array::from_fn(|_| vec![0.0_f32; total * CHANNELS]));
        let mut audio_weights = retain_audio.then(|| vec![0.0_f32; total]);
        let beat_grid = grid.filter(|grid| {
            grid.bpm.is_finite() && grid.bpm > 0.0 && grid.first_beat_seconds.is_finite()
        });
        let bar_count = beat_grid.map_or(0, |grid| {
            let duration = total as f64 / SAMPLE_RATE;
            let first = grid.first_beat_seconds.max(0.0);
            let period = 60.0 / grid.bpm * f64::from(grid.beats_per_bar.max(1));
            ((duration - first).max(0.0) / period).floor() as usize + 1
        });
        let mut bar_vocal = beat_grid.map(|_| vec![0.0_f64; bar_count]);
        let mut bar_total = beat_grid.map(|_| vec![0.0_f64; bar_count]);
        for chunk in 0..chunks {
            let start = chunk * STRIDE;
            if start >= total {
                break;
            }
            let end = (start + SEGMENT).min(total);
            let length = end - start;
            let mut planar = vec![0.0_f32; CHANNELS * SEGMENT];
            for index in 0..length {
                if let Some(stereo) = stereo {
                    planar[index] = stereo[(start + index) * CHANNELS];
                    planar[SEGMENT + index] = stereo[(start + index) * CHANNELS + 1];
                } else {
                    let sample = mono[start + index];
                    planar[index] = sample;
                    planar[SEGMENT + index] = sample;
                }
            }
            let model_stems = self.separate_chunk(&planar)?;
            for (stem, bins) in energy.iter_mut().enumerate() {
                let left = stem * CHANNELS * SEGMENT;
                let right = left + SEGMENT;
                for index in 0..length {
                    let weight = f64::from(window(index));
                    let value = (f64::from(model_stems[left + index]).powi(2)
                        + f64::from(model_stems[right + index]).powi(2))
                        * weight;
                    let position = start + index;
                    let bin = ((position * BINS) / total).min(BINS - 1);
                    bins[bin] += value;
                    if stem == DRUMS {
                        let frame = (position / DRUM_FRAME_SAMPLES).min(drum_frames.len() - 1);
                        drum_frames[frame] += value;
                    }
                    if let (Some(grid), Some(vocal), Some(total)) =
                        (beat_grid, bar_vocal.as_mut(), bar_total.as_mut())
                    {
                        let seconds = position as f64 / SAMPLE_RATE;
                        let period = 60.0 / grid.bpm * f64::from(grid.beats_per_bar.max(1));
                        let bar = ((seconds - grid.first_beat_seconds) / period).floor() as isize;
                        if bar >= 0 && (bar as usize) < total.len() {
                            let bar = bar as usize;
                            total[bar] += value;
                            if stem == VOCALS {
                                vocal[bar] += value;
                            }
                        }
                    }
                    if let (Some(audio), Some(weights)) =
                        (separated.as_mut(), audio_weights.as_mut())
                    {
                        let audio_weight = window(index).max(f32::EPSILON);
                        if stem == 0 {
                            weights[position] += audio_weight;
                        }
                        audio[stem][position * CHANNELS] +=
                            model_stems[left + index] * audio_weight;
                        audio[stem][position * CHANNELS + 1] +=
                            model_stems[right + index] * audio_weight;
                    }
                }
            }
        }
        let mut stem_total = [0.0_f64; STEMS];
        for (stem, bins) in energy.iter().enumerate() {
            stem_total[stem] = bins.iter().sum();
        }
        let total_energy: f64 = stem_total.iter().sum();
        let summary = if total_energy <= 0.0 {
            Summary::silent()
        } else {
            let mut bin_total = [0.0_f64; BINS];
            for bins in &energy {
                for (bin, value) in bins.iter().enumerate() {
                    bin_total[bin] += value;
                }
            }
            let vocal_activity = match (bar_vocal.as_deref(), bar_total.as_deref()) {
                (Some(vocal), Some(total)) if !vocal.is_empty() => {
                    resample_shares(vocal, total, BINS)
                }
                _ => {
                    let mut activity = vec![0.0_f32; BINS];
                    for (bin, value) in activity.iter_mut().enumerate() {
                        if bin_total[bin] > 0.0 {
                            *value = (energy[VOCALS][bin] / bin_total[bin]) as f32;
                        }
                    }
                    activity
                }
            };
            let mut stem_balance = [0.0_f32; STEMS];
            for (stem, share) in stem_balance.iter_mut().enumerate() {
                *share = (stem_total[stem] / total_energy) as f32;
            }
            let seconds = total as f64 / SAMPLE_RATE;
            let span = ((CLEAN_SECONDS / seconds) * BINS as f64)
                .ceil()
                .clamp(1.0, BINS as f64) as usize;
            Summary {
                vocal_score: (stem_total[VOCALS] / total_energy) as f32,
                vocal_activity,
                stem_balance,
                harmonic_ratio: ((total_energy - stem_total[DRUMS]) / total_energy) as f32,
                clean_intro: clean_end(&energy, 0..span),
                clean_outro: clean_end(&energy, (BINS - span)..BINS),
                drum_onset_density: onset_rate(&drum_frames, DRUM_FRAME_SECONDS),
            }
        };
        let separated = match (separated, audio_weights) {
            (Some(mut audio), Some(weights)) => {
                for position in 0..total {
                    let weight = weights[position];
                    if weight > 0.0 {
                        for stem in &mut audio {
                            stem[position * CHANNELS] /= weight;
                            stem[position * CHANNELS + 1] /= weight;
                        }
                    }
                }
                Some(audio)
            }
            _ => None,
        };
        Ok((summary, separated))
    }
}

/// Linear resampling of interleaved stereo, independently per channel.
fn resample_stereo(stereo: &[f32], rate: f64) -> Vec<f32> {
    let left: Vec<f32> = stereo.iter().step_by(CHANNELS).copied().collect();
    let right: Vec<f32> = stereo.iter().skip(1).step_by(CHANNELS).copied().collect();
    let left = resample(&left, rate);
    let right = resample(&right, rate);
    left.into_iter()
        .zip(right)
        .flat_map(|(left, right)| [left, right])
        .collect()
}

/// Vocal share in `bins` positions over a beat-indexed series.
fn resample_shares(vocal: &[f64], total: &[f64], bins: usize) -> Vec<f32> {
    if vocal.is_empty() || total.len() != vocal.len() || bins == 0 {
        return vec![0.0; bins];
    }
    let beats = vocal.len();
    (0..bins)
        .map(|bin| {
            let start = bin * beats / bins;
            let end = ((bin + 1) * beats / bins).max(start + 1).min(beats);
            let sung: f64 = vocal[start..end].iter().sum();
            let all: f64 = total[start..end].iter().sum();
            if all > 0.0 { (sung / all) as f32 } else { 0.0 }
        })
        .collect()
}

/// Positive peaks per second in an energy envelope.
fn onset_rate(frames: &[f64], frame_seconds: f64) -> f32 {
    if frames.len() < 2 || frame_seconds <= 0.0 {
        return 0.0;
    }
    let flux: Vec<f64> = frames
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).max(0.0))
        .collect();
    let mean = flux.iter().sum::<f64>() / flux.len() as f64;
    let variance = flux.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / flux.len() as f64;
    let threshold = mean + 0.5 * variance.sqrt();
    let peaks = flux.iter().filter(|value| **value > threshold).count();
    (peaks as f64 / (flux.len() as f64 * frame_seconds)) as f32
}

/// Are these bins free of vocals and drums?
fn clean_end(energy: &[[f64; BINS]; STEMS], bins: std::ops::Range<usize>) -> bool {
    let vocal: f64 = bins.clone().map(|bin| energy[VOCALS][bin]).sum();
    let drums: f64 = bins.clone().map(|bin| energy[DRUMS][bin]).sum();
    let total: f64 = (0..STEMS)
        .map(|stem| bins.clone().map(|bin| energy[stem][bin]).sum::<f64>())
        .sum();
    total > 0.0 && vocal / total < CLEAN_VOCAL && drums / total < CLEAN_DRUMS
}

/// Linear resampling to the model's rate; good enough for a stem summary.
fn resample(mono: &[f32], rate: f64) -> Vec<f32> {
    if mono.is_empty() || !rate.is_finite() || rate <= 0.0 {
        return Vec::new();
    }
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

/// The fade window: zero at both edges, one in the middle.
fn window(index: usize) -> f32 {
    if index < OVERLAP {
        index as f32 / (OVERLAP - 1) as f32
    } else if index >= SEGMENT - OVERLAP {
        (SEGMENT - 1 - index) as f32 / (OVERLAP - 1) as f32
    } else {
        1.0
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fades_in_and_out() {
        assert_eq!(window(0), 0.0);
        assert_eq!(window(OVERLAP - 1), 1.0);
        assert_eq!(window(SEGMENT / 2), 1.0);
        assert_eq!(window(SEGMENT - 1), 0.0);
    }

    #[test]
    fn the_window_never_leaves_zero_one() {
        for index in 0..SEGMENT {
            let value = window(index);
            assert!((0.0..=1.0).contains(&value), "{index}: {value}");
        }
    }

    #[test]
    fn a_48_k_track_is_resampled_to_the_model_rate() {
        let resampled = resample(&[0.0_f32; 48_000], 48_000.0);
        assert_eq!(resampled.len(), 44_100);
    }

    #[test]
    fn stereo_resampling_keeps_the_channels_separate() {
        let input: Vec<f32> = (0..48_000).flat_map(|_| [0.25_f32, -0.5_f32]).collect();
        let output = resample_stereo(&input, 48_000.0);
        assert_eq!(output.len(), 44_100 * CHANNELS);
        assert!(output.chunks_exact(2).all(|frame| frame == [0.25, -0.5]));
    }

    #[test]
    fn a_beat_series_resamples_to_the_curve_width() {
        let vocal = [0.0, 1.0, 0.5, 0.0];
        let total = [1.0, 1.0, 1.0, 1.0];
        let curve = resample_shares(&vocal, &total, 2);
        assert_eq!(curve.len(), 2);
        assert!(curve[0] > 0.0);
        assert!(curve[1] > 0.0);
    }

    #[test]
    fn a_click_train_has_a_drum_onset_rate() {
        let mut frames = vec![0.0_f64; 100];
        for at in (0..100).step_by(10) {
            frames[at] = 1.0;
        }
        let rate = onset_rate(&frames, 0.02);
        assert!(rate > 1.0, "{rate}");
        assert_eq!(onset_rate(&[0.0; 100], 0.02), 0.0);
    }

    #[test]
    fn silence_is_an_empty_summary() {
        assert_eq!(Summary::silent().vocal_score, 0.0);
        assert_eq!(Summary::silent().vocal_activity.len(), BINS);
    }
}
