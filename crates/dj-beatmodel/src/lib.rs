//! Фронтенд внешней модели удара: лог-мел-спектрограмма и (дальше) сессия ONNX.
//!
//! Параметры не наши: они часть контракта модели (`models/model.toml`, блок `[io]`) — 22 050 Гц,
//! окно 1024, шаг 441, 128 мел-бин от 30 до 11 000 Гц по шкале Слэйни с нормировкой площади,
//! `ln(1 + 1000·x)`. Сверка с эталоном — `docs/qa/evidence/A15/raveform.md`, раздел про фронтенд:
//! расхождение с torchaudio обязано быть в пределах float32, иначе активации разъедутся.

pub mod dbn;
pub mod mel;
pub mod model;
pub mod resample;

pub use dbn::{DbnConfig, decode_beats};
pub use mel::{MelConfig, log_mel, mel_filterbank};
pub use model::{
    BeatModel, Device, ModelError, Prior, beats, prior, prior_and_beats, prior_from_beats,
};
pub use resample::resample;
