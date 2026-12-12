//! Constant-Q frontend for the external key model (openkeyscan3).
//!
//! The model was trained on `log1p(|CQT|)` at 44 100 Hz, hop 8 820, 105 bins,
//! 24 bins per octave from 65 Hz. librosa computes that with a recursive
//! per-octave downsampling; a single 32 768-point STFT with the full wavelet
//! basis agrees with it to ~0.2 % in log-magnitude and produces the same
//! openkeyscan3 key on all 20 checked GiantSteps tracks
//! (`tmp/keybench/cqt_fullbasis.py`). This module is that single-STFT path:
//!
//!   rectangular STFT (32 768, hop 8 820, centered, constant padding)
//!     -> fixed sparse basis `crates/dj-analysis/assets/cqt_44100.bin`
//!     -> / sqrt(lengths) -> log1p(|.|)
//!
//! Note: the training code slices `spec[:, 0:-2]` on a `(105, frames)` array,
//! so it drops the **last two time frames**, not two frequency bins. The model
//! therefore sees 105 bins; the same slice is applied here.
//!
//! - Requirements: DJP-MEDIA-007

use std::sync::OnceLock;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

/// Sample rate the basis was designed for.
pub const SAMPLE_RATE: f64 = 44_100.0;
/// Samples between CQT columns (0.2 s).
const HOP: usize = 8_820;
/// STFT size: the longest wavelet (23 498 samples) fits in the next power of two.
const N_FFT: usize = 32_768;
/// CQT bins in the basis.
const N_BINS: usize = 105;
/// Frames the training slice removes from the end (`spec[:, 0:-2]`).
const DROPPED_FRAMES: usize = 2;
/// Half the analysis window: how much silence is padded on each side.
const PAD: usize = N_FFT / 2;
/// The generated basis (see `tmp/keybench/make_cqt_basis.py`).
const BASIS_BYTES: &[u8] = include_bytes!("../assets/cqt_44100.bin");

/// Parsed sparse wavelet basis: one row per CQT bin.
struct Basis {
    lengths: [f32; N_BINS],
    offsets: [u32; N_BINS + 1],
    indices: Vec<u32>,
    real: Vec<f32>,
    imaginary: Vec<f32>,
}

impl Basis {
    fn parse(bytes: &[u8]) -> Self {
        assert_eq!(&bytes[0..8], b"DJCQT1\0\0", "CQT basis: bad magic");
        let read_u32 = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let read_f32 = |at: usize| {
            f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let bins = read_u32(8) as usize;
        let n_fft_bins = read_u32(12) as usize;
        let nnz = read_u32(16) as usize;
        assert_eq!(bins, N_BINS, "CQT basis: bin count");
        assert_eq!(n_fft_bins, N_FFT / 2 + 1, "CQT basis: FFT bin count");

        let mut at = 20;
        let mut lengths = [0.0_f32; N_BINS];
        for length in &mut lengths {
            *length = read_f32(at);
            at += 4;
        }
        let mut offsets = [0_u32; N_BINS + 1];
        for offset in &mut offsets {
            *offset = read_u32(at);
            at += 4;
        }
        let mut indices = Vec::with_capacity(nnz);
        for _ in 0..nnz {
            indices.push(read_u32(at));
            at += 4;
        }
        let mut real = Vec::with_capacity(nnz);
        for _ in 0..nnz {
            real.push(read_f32(at));
            at += 4;
        }
        let mut imaginary = Vec::with_capacity(nnz);
        for _ in 0..nnz {
            imaginary.push(read_f32(at));
            at += 4;
        }
        assert_eq!(at, bytes.len(), "CQT basis: trailing bytes");
        assert_eq!(offsets[N_BINS] as usize, nnz, "CQT basis: row offsets");
        Self {
            lengths,
            offsets,
            indices,
            real,
            imaginary,
        }
    }
}

fn basis() -> &'static Basis {
    static BASIS: OnceLock<Basis> = OnceLock::new();
    BASIS.get_or_init(|| Basis::parse(BASIS_BYTES))
}

/// A log-magnitude CQT: 105 bins, row-major `[bin * frames + frame]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cqt {
    frames: usize,
    data: Vec<f32>,
}

impl Cqt {
    /// CQT bins (105).
    pub fn bins(&self) -> usize {
        N_BINS
    }

    /// Time frames after the training slice; zero for a clip too short to hold one.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The values in model order, `(bins, frames)` row-major.
    pub fn data(&self) -> &[f32] {
        &self.data
    }

    /// One value, `bin` from the bottom of the CQT range.
    pub fn at(&self, bin: usize, frame: usize) -> f32 {
        self.data[bin * self.frames + frame]
    }
}

/// Compute the CQT of a mono signal already at [`SAMPLE_RATE`].
///
/// The caller resamples: `dj_analysis` has no resampler of its own, and the
/// engine already carries one for the beat model. `None` when the clip is too
/// short to hold a single hop or the rate is not the one the basis was built for.
pub fn analyse(mono: &[f32], rate: f64) -> Option<Cqt> {
    if !rate.is_finite() || (rate - SAMPLE_RATE).abs() > 0.5 || mono.len() < HOP {
        return None;
    }
    // librosa's centered STFT: n_fft/2 zeros on each side, hop 8 820.
    let padded = mono.len() + 2 * PAD;
    let total_frames = (padded - N_FFT) / HOP + 1;
    if total_frames <= DROPPED_FRAMES {
        return None;
    }
    let frames = total_frames - DROPPED_FRAMES;
    let basis = basis();

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let mut buffer = vec![Complex::new(0.0_f32, 0.0_f32); N_FFT];
    let mut data = vec![0.0_f32; N_BINS * frames];

    for frame in 0..total_frames {
        let start = frame * HOP;
        for (index, slot) in buffer.iter_mut().enumerate() {
            let position = start + index;
            let value = if position >= PAD && position - PAD < mono.len() {
                mono[position - PAD]
            } else {
                0.0
            };
            *slot = Complex::new(value, 0.0);
        }
        fft.process(&mut buffer);

        if frame >= frames {
            continue;
        }
        for bin in 0..N_BINS {
            let start = basis.offsets[bin] as usize;
            let end = basis.offsets[bin + 1] as usize;
            let mut real = 0.0_f32;
            let mut imaginary = 0.0_f32;
            for tap in start..end {
                let index = basis.indices[tap] as usize;
                let spectrum = buffer[index];
                real += basis.real[tap] * spectrum.re - basis.imaginary[tap] * spectrum.im;
                imaginary += basis.real[tap] * spectrum.im + basis.imaginary[tap] * spectrum.re;
            }
            let magnitude = real.hypot(imaginary) / basis.lengths[bin].sqrt();
            data[bin * frames + frame] = (1.0 + magnitude).ln();
        }
    }
    Some(Cqt { frames, data })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    const PCM: &[u8] = include_bytes!("../tests/fixtures/cqt/fixture.pcm");
    const EXPECTED: &[u8] = include_bytes!("../tests/fixtures/cqt/fixture_cqt.bin");

    fn fixture_pcm() -> Vec<f32> {
        PCM.chunks_exact(4)
            .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
            .collect()
    }

    fn expected() -> (usize, usize, Vec<f32>) {
        assert_eq!(&EXPECTED[0..8], b"DJCQF1\0\0");
        let bins =
            u32::from_le_bytes([EXPECTED[8], EXPECTED[9], EXPECTED[10], EXPECTED[11]]) as usize;
        let frames =
            u32::from_le_bytes([EXPECTED[12], EXPECTED[13], EXPECTED[14], EXPECTED[15]]) as usize;
        let data = EXPECTED[16..]
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
            .collect();
        (bins, frames, data)
    }

    #[test]
    fn matches_the_librosa_fixture() {
        let mono = fixture_pcm();
        let cqt = analyse(&mono, SAMPLE_RATE).expect("a CQT");
        let (bins, frames, expected) = expected();
        assert_eq!(cqt.bins(), bins);
        assert_eq!(cqt.frames(), frames);
        let mut worst = 0.0_f32;
        for (found, want) in cqt.data().iter().zip(expected.iter()) {
            worst = worst.max((found - want).abs());
        }
        assert!(
            worst < 1e-4,
            "CQT differs from the fixture by {worst:.6} (frames {}, want {frames})",
            cqt.frames()
        );
    }

    #[test]
    fn a_440_hz_sine_lands_on_its_bin() {
        let mut mono = Vec::with_capacity(88_200);
        for index in 0..88_200 {
            let phase = std::f64::consts::TAU * 440.0 * index as f64 / SAMPLE_RATE;
            mono.push((0.25 * phase.sin()) as f32);
        }
        let cqt = analyse(&mono, SAMPLE_RATE).expect("a CQT");
        let frame = cqt.frames() / 2;
        let mut loudest = 0_usize;
        for bin in 1..cqt.bins() {
            if cqt.at(bin, frame) > cqt.at(loudest, frame) {
                loudest = bin;
            }
        }
        // 440 / 65 = 6.77 -> 24 * log2(6.77) = 66.2 bins up.
        assert!(
            (65..=67).contains(&loudest),
            "440 Hz landed on bin {loudest}, expected 66"
        );
    }

    #[test]
    fn a_clip_too_short_has_no_cqt() {
        assert!(analyse(&[0.0_f32; 100], SAMPLE_RATE).is_none());
        assert!(analyse(&[0.0_f32; 44_100], 48_000.0).is_none());
    }
}
