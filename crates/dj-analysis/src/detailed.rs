//! Cheap features for the Detailed Analyzer: one pass over the decoded audio.
//!
//! These are the features that need no model and no stems: loudness, energy, band balance,
//! onset density, bass punch, a danceability proxy and a valence proxy from the key's mode and
//! the spectrum's brightness. Everything is computed from one FFT pass, so a Detailed run costs
//! one decode, not one per feature.
//!
//! The proxies are named proxies on purpose. `danceability` is tempo confidence weighted by
//! onset density, and `valence_proxy` is mode plus brightness — not a mood classifier. The model
//! path (CLAP, stems) replaces them where it is measured, and the UI must say "proxy".
//!
//! - Requirements: DJP-MEDIA-007

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

use crate::key::{Key, Mode};

/// FFT size: 46 ms at 44.1 kHz, enough to separate a bass line from a hat.
const N_FFT: usize = 2048;
/// Hop between spectra: 23 ms, fine enough for onset density.
const HOP: usize = 1024;
/// Points on the energy curve.
pub const ENERGY_CURVE: usize = 32;
/// Width of the timbre vector: 14 MFCC means, 14 deviations and 4 spectral shapes.
pub const TIMBRE_BANDS: usize = 32;
/// Mel filters behind the MFCC.
const MEL_BINS: usize = 26;
/// Cepstral coefficients kept, including the energy one.
const MFCC_COEFFICIENTS: usize = 14;
/// The floor a silent track is reported at.
const SILENCE_DB: f32 = -80.0;
/// Frames below this level are silence for the integrated loudness.
const ABSOLUTE_GATE_DB: f64 = -70.0;
/// The second gate sits this far below the ungated mean.
const RELATIVE_GATE_DB: f64 = 10.0;
/// Lowest and highest frequencies the band split and the timbre vector see.
const LOW_HZ: f32 = 20.0;
const HIGH_HZ: f32 = 20_000.0;

/// What the cheap pass measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Detailed {
    /// Gated level, dBFS.
    pub loudness_db: f32,
    /// Spread between the quiet and loud gated frames, dB.
    pub lra: f32,
    /// Peak over RMS, dB.
    pub crest_factor: f32,
    /// Level mapped to 0…1 (`-60 dB` → 0, `0 dB` → 1).
    pub energy: f32,
    /// Low / mid / high share of the spectrum, sums to 1 (or zeros on silence).
    pub band_balance: [f32; 3],
    /// Spectral-flux peaks per second.
    pub onset_density: f32,
    /// Low-band flux peaks per second, 0…1.
    pub bass_punch: f32,
    /// Tempo confidence weighted by onset density: a proxy, not a classifier.
    pub danceability: f32,
    /// `energy`: arousal is the level, by definition of this proxy.
    pub arousal: f32,
    /// Mode and brightness: a proxy, not a mood classifier.
    pub valence_proxy: f32,
    /// RMS over the bar grid, resampled to 32 points and normalised.
    pub energy_curve: Vec<f32>,
    /// Where the strongest energy rise in the first half sits, milliseconds.
    pub intro_end_ms: Option<u32>,
    /// Where the strongest energy drop in the second half sits, milliseconds.
    pub outro_start_ms: Option<u32>,
    /// 14 MFCC means, 14 deviations, then centroid/rolloff/flatness/bandwidth.
    pub timbre_vec: Vec<f32>,
}

/// Measure the cheap features of a mono signal.
///
/// `key` is the answer Base already has, `tempo_confidence` is the grid's confidence. Both may be
/// absent/zero: the proxies then lean on the spectrum only.
/// The part of a grid the cheap pass needs: where the first beat is and how fast it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatGrid {
    /// Seconds from the start of the file to the first beat.
    pub first_beat_seconds: f64,
    /// Tempo, BPM.
    pub bpm: f64,
    /// Beats in a bar, as the Base pass measured them.
    pub beats_per_bar: u8,
}

pub fn analyse(
    mono: &[f32],
    rate: f64,
    key: Option<Key>,
    tempo_confidence: f32,
) -> Option<Detailed> {
    analyse_with_grid(mono, rate, key, tempo_confidence, None)
}

/// Measure the cheap features against a beat grid, when the Base pass has one.
pub fn analyse_with_grid(
    mono: &[f32],
    rate: f64,
    key: Option<Key>,
    tempo_confidence: f32,
    grid: Option<BeatGrid>,
) -> Option<Detailed> {
    if !rate.is_finite() || rate <= 0.0 || mono.len() < N_FFT {
        return None;
    }
    let frames = (mono.len() - N_FFT) / HOP + 1;
    let frame_seconds = HOP as f64 / rate;

    let window: Vec<f32> = (0..N_FFT)
        .map(|index| {
            let phase = std::f64::consts::TAU * index as f64 / N_FFT as f64;
            (0.5 - 0.5 * phase.cos()) as f32
        })
        .collect();

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let mut buffer = vec![Complex::new(0.0_f32, 0.0_f32); N_FFT];

    let mut low = 0.0_f64;
    let mut mid = 0.0_f64;
    let mut high = 0.0_f64;
    let mut bands = [0.0_f64; TIMBRE_BANDS];
    let mut centroid = 0.0_f64;
    let mut magnitude_sum = 0.0_f64;
    let mut mel_frames = Vec::with_capacity(frames);
    let mut rolloff_sum = 0.0_f64;
    let mut flatness_sum = 0.0_f64;
    let mut bandwidth_sum = 0.0_f64;
    let mut spectral_frames = 0_usize;
    let mut flux = Vec::with_capacity(frames);
    let mut frame_powers = Vec::with_capacity(frames);
    let mut low_flux = Vec::with_capacity(frames);
    let mut previous = vec![0.0_f32; N_FFT / 2 + 1];
    let mut sample_power = 0.0_f64;

    let log_low = f64::from(LOW_HZ).ln();
    let log_span = (f64::from(HIGH_HZ) / f64::from(LOW_HZ)).ln();
    let nyquist = rate / 2.0;
    let mel_filters = mel_filters(rate);

    for frame in 0..frames {
        let start = frame * HOP;
        let mut power = 0.0_f64;
        for (index, slot) in buffer.iter_mut().enumerate() {
            let sample = f64::from(mono[start + index]);
            power += sample * sample;
            *slot = Complex::new(mono[start + index] * window[index], 0.0);
        }
        sample_power += power;
        frame_powers.push(power / N_FFT as f64);
        fft.process(&mut buffer);

        let mut frame_flux = 0.0_f64;
        let mut frame_low_flux = 0.0_f64;
        let mut frame_centroid = 0.0_f64;
        let mut frame_magnitude = 0.0_f64;
        for bin in 0..=N_FFT / 2 {
            let magnitude = buffer[bin].re.hypot(buffer[bin].im);
            let frequency = bin as f64 * rate / N_FFT as f64;
            frame_magnitude += f64::from(magnitude);
            frame_centroid += frequency * f64::from(magnitude);
            let delta = magnitude - previous[bin];
            if delta > 0.0 {
                frame_flux += f64::from(delta);
                if frequency <= 280.0 {
                    frame_low_flux += f64::from(delta);
                }
            }
            previous[bin] = magnitude;

            if frequency >= f64::from(LOW_HZ) && frequency <= f64::from(HIGH_HZ) {
                if frequency < 280.0 {
                    low += f64::from(magnitude);
                } else if frequency < 3_500.0 {
                    mid += f64::from(magnitude);
                } else {
                    high += f64::from(magnitude);
                }
                let position =
                    ((frequency.ln() - log_low) / log_span).clamp(0.0, 1.0) * (TIMBRE_BANDS as f64);
                let index = (position as usize).min(TIMBRE_BANDS - 1);
                bands[index] += f64::from(magnitude);
            }
        }
        let mut mel = [0.0_f64; MEL_BINS];
        for (index, filter) in mel_filters.iter().enumerate() {
            for &(bin, weight) in filter {
                mel[index] += f64::from(buffer[bin].norm_sqr()) * weight;
            }
        }
        mel_frames.push(mel);
        if frame_magnitude > 0.0 {
            spectral_frames += 1;
            let target = 0.85 * frame_magnitude;
            let mut cumulative = 0.0_f64;
            for (bin, value) in buffer.iter().enumerate().take(N_FFT / 2 + 1) {
                cumulative += f64::from(value.re.hypot(value.im));
                if cumulative >= target {
                    rolloff_sum += (bin as f64 * rate / N_FFT as f64 / nyquist).clamp(0.0, 1.0);
                    break;
                }
            }
            let centroid_hz = frame_centroid / frame_magnitude;
            let mut bandwidth = 0.0_f64;
            let mut power_sum = 0.0_f64;
            let mut log_power = 0.0_f64;
            let mut bins_with_power = 0_usize;
            for (bin, value) in buffer.iter().enumerate().take(N_FFT / 2 + 1).skip(1) {
                let frequency = bin as f64 * rate / N_FFT as f64;
                let power = f64::from(value.norm_sqr());
                let magnitude = f64::from(value.re.hypot(value.im));
                bandwidth += (frequency - centroid_hz).powi(2) * magnitude;
                if power > 0.0 {
                    power_sum += power;
                    log_power += power.ln();
                    bins_with_power += 1;
                }
            }
            bandwidth_sum += (bandwidth / frame_magnitude).sqrt() / nyquist;
            if bins_with_power > 0 && power_sum > 0.0 {
                let geometric = (log_power / bins_with_power as f64).exp();
                let arithmetic = power_sum / bins_with_power as f64;
                flatness_sum += (geometric / arithmetic).clamp(0.0, 1.0);
            }
        }
        flux.push(frame_flux);
        low_flux.push(frame_low_flux);
        if frame_magnitude > 0.0 {
            centroid += frame_centroid;
            magnitude_sum += frame_magnitude;
        }
    }

    let rms = (sample_power / (frames * N_FFT) as f64).sqrt();
    let frame_levels: Vec<f64> = frame_powers
        .iter()
        .map(|power| 10.0 * power.max(1e-12).log10())
        .collect();
    let above_absolute: Vec<f64> = frame_powers
        .iter()
        .zip(&frame_levels)
        .filter(|(_, level)| **level > ABSOLUTE_GATE_DB)
        .map(|(power, _)| *power)
        .collect();
    let relative_gate = if above_absolute.is_empty() {
        ABSOLUTE_GATE_DB
    } else {
        10.0 * (above_absolute.iter().sum::<f64>() / above_absolute.len() as f64)
            .max(1e-12)
            .log10()
            - RELATIVE_GATE_DB
    };
    let gated: Vec<(f64, f64)> = frame_powers
        .iter()
        .zip(&frame_levels)
        .filter(|(_, level)| **level > ABSOLUTE_GATE_DB && **level > relative_gate)
        .map(|(power, level)| (*power, *level))
        .collect();
    let loudness_db = if gated.is_empty() {
        SILENCE_DB
    } else {
        let mean = gated.iter().map(|(power, _)| *power).sum::<f64>() / gated.len() as f64;
        ((10.0 * mean.max(1e-12).log10()) as f32).max(SILENCE_DB)
    };
    let mut gated_levels: Vec<f64> = gated.iter().map(|(_, level)| *level).collect();
    gated_levels.sort_by(|left, right| left.total_cmp(right));
    let lra = if gated_levels.len() >= 2 {
        (percentile(&gated_levels, 0.95) - percentile(&gated_levels, 0.10)) as f32
    } else {
        0.0
    };
    let peak = mono
        .iter()
        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    let crest_factor = if rms > 0.0 {
        (20.0 * (f64::from(peak) / rms).log10()) as f32
    } else {
        0.0
    };
    let energy = ((loudness_db - SILENCE_DB) / (0.0 - SILENCE_DB)).clamp(0.0, 1.0);
    let total = low + mid + high;
    let band_balance = if total > 0.0 {
        [
            (low / total) as f32,
            (mid / total) as f32,
            (high / total) as f32,
        ]
    } else {
        [0.0, 0.0, 0.0]
    };
    let onset_density = peak_rate(&flux, frame_seconds);
    let bass_punch = (peak_rate(&low_flux, frame_seconds) / 8.0).clamp(0.0, 1.0);
    let danceability = (tempo_confidence.clamp(0.0, 1.0)
        * (0.4 + 0.6 * (onset_density / 4.0).min(1.0)))
    .clamp(0.0, 1.0);
    let brightness = if magnitude_sum > 0.0 {
        (centroid / magnitude_sum / nyquist).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let mode = match key.map(|key| key.mode) {
        Some(Mode::Major) => 1.0_f32,
        Some(Mode::Minor) => -1.0_f32,
        None => 0.0_f32,
    };
    let valence_proxy =
        (0.5 + 0.25 * mode + 0.25 * (brightness as f32 * 2.0 - 1.0)).clamp(0.0, 1.0);

    let energy_curve = grid
        .and_then(|grid| bar_curve(mono, rate, grid))
        .unwrap_or_else(|| curve(mono));
    let segment_seconds = mono.len() as f64 / ENERGY_CURVE as f64 / rate;
    let (intro_end_ms, outro_start_ms) = novelty_ends(&energy_curve, segment_seconds);

    Some(Detailed {
        loudness_db,
        lra,
        crest_factor,
        energy,
        band_balance,
        onset_density,
        bass_punch,
        danceability,
        arousal: energy,
        valence_proxy,
        energy_curve,
        intro_end_ms,
        outro_start_ms,
        timbre_vec: if mel_frames.is_empty() {
            normalised_bands(&bands)
        } else {
            timbre(
                &mel_frames,
                if magnitude_sum > 0.0 {
                    (centroid / magnitude_sum / nyquist).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                if spectral_frames > 0 {
                    rolloff_sum / spectral_frames as f64
                } else {
                    0.0
                },
                if spectral_frames > 0 {
                    flatness_sum / spectral_frames as f64
                } else {
                    0.0
                },
                if spectral_frames > 0 {
                    bandwidth_sum / spectral_frames as f64
                } else {
                    0.0
                },
            )
        },
    })
}

/// RMS over the grid's bars, resampled to 32 points.
///
/// A grid of fewer than two bars cannot name a curve; the caller falls back to equal time.
fn bar_curve(mono: &[f32], rate: f64, grid: BeatGrid) -> Option<Vec<f32>> {
    if !grid.bpm.is_finite() || grid.bpm <= 0.0 || !grid.first_beat_seconds.is_finite() {
        return None;
    }
    let duration = mono.len() as f64 / rate;
    let first = grid.first_beat_seconds.max(0.0);
    if first >= duration {
        return None;
    }
    let period = 60.0 / grid.bpm * f64::from(grid.beats_per_bar.max(1));
    let bars = ((duration - first) / period).floor() as usize + 1;
    if bars < 2 {
        return None;
    }
    let mut curve = Vec::with_capacity(ENERGY_CURVE);
    for point in 0..ENERGY_CURVE {
        let start_bar = point * bars / ENERGY_CURVE;
        let end_bar = ((point + 1) * bars / ENERGY_CURVE)
            .max(start_bar + 1)
            .min(bars);
        let start = ((first + start_bar as f64 * period) * rate).floor() as usize;
        let end = ((first + end_bar as f64 * period) * rate).floor() as usize;
        let end = end.min(mono.len());
        let start = start.min(end);
        if end > start {
            let sum: f64 = mono[start..end]
                .iter()
                .map(|sample| f64::from(*sample).powi(2))
                .sum();
            curve.push((sum / (end - start) as f64).sqrt() as f32);
        } else {
            curve.push(0.0);
        }
    }
    let peak = curve.iter().copied().fold(0.0_f32, f32::max);
    if peak <= 0.0 {
        return Some(vec![0.0; ENERGY_CURVE]);
    }
    Some(curve.into_iter().map(|value| value / peak).collect())
}

/// The strongest rise in the first half and the strongest drop in the second.
///
/// This is a cheap novelty proxy on the energy curve, not Foote's self-similarity: it names the
/// rough moment where the arrangement opens and where it starts to leave. A change smaller than
/// two percent of full scale is not a change.
fn novelty_ends(curve: &[f32], segment_seconds: f64) -> (Option<u32>, Option<u32>) {
    if curve.len() < 4 || !segment_seconds.is_finite() || segment_seconds <= 0.0 {
        return (None, None);
    }
    let half = curve.len() / 2;
    let mut intro = None;
    let mut best_rise = 0.02_f32;
    for index in 1..half {
        let rise = curve[index] - curve[index - 1];
        if rise > best_rise {
            best_rise = rise;
            intro = Some(index);
        }
    }
    let mut outro = None;
    let mut best_drop = 0.02_f32;
    for index in half..curve.len() {
        let drop = curve[index - 1] - curve[index];
        if drop > best_drop {
            best_drop = drop;
            outro = Some(index);
        }
    }
    let at = |index: usize| Some((index as f64 * segment_seconds * 1000.0).round() as u32);
    (intro.and_then(at), outro.and_then(at))
}

/// Peaks in a flux series, per second.
fn peak_rate(flux: &[f64], frame_seconds: f64) -> f32 {
    if flux.is_empty() || frame_seconds <= 0.0 {
        return 0.0;
    }
    let mean = flux.iter().sum::<f64>() / flux.len() as f64;
    let variance = flux.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / flux.len() as f64;
    let threshold = mean + 0.5 * variance.sqrt();
    let peaks = flux.iter().filter(|value| **value > threshold).count();
    (peaks as f64 / (flux.len() as f64 * frame_seconds)) as f32
}

/// The value at a fraction of the sorted series.
fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

/// RMS in 32 equal segments, normalised to the loudest.
fn curve(mono: &[f32]) -> Vec<f32> {
    let length = (mono.len() / ENERGY_CURVE).max(1);
    let mut values = Vec::with_capacity(ENERGY_CURVE);
    for segment in 0..ENERGY_CURVE {
        let start = segment * length;
        let end = (start + length).min(mono.len());
        if start >= end {
            values.push(0.0);
            continue;
        }
        let energy = mono[start..end]
            .iter()
            .map(|sample| f64::from(*sample).powi(2))
            .sum::<f64>()
            / (end - start) as f64;
        values.push(energy.sqrt() as f32);
    }
    let loudest = values.iter().copied().fold(0.0_f32, f32::max);
    if loudest > 0.0 {
        for value in &mut values {
            *value /= loudest;
        }
    }
    values
}

/// Log band energies, normalised to the loudest band.
fn normalised_bands(bands: &[f64; TIMBRE_BANDS]) -> Vec<f32> {
    let mut values: Vec<f32> = bands
        .iter()
        .map(|value| (1.0 + value * 1000.0).ln() as f32)
        .collect();
    let loudest = values.iter().copied().fold(0.0_f32, f32::max);
    if loudest > 0.0 {
        for value in &mut values {
            *value /= loudest;
        }
    }
    values
}

/// Mel filters over the positive-frequency bins: triangular, 26 of them.
fn mel_filters(rate: f64) -> Vec<Vec<(usize, f64)>> {
    let nyquist = rate / 2.0;
    let high = f64::from(HIGH_HZ).min(nyquist);
    let low = f64::from(LOW_HZ).min(high);
    let to_mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
    let from_mel = |mel: f64| 700.0 * (10.0_f64.powf(mel / 2595.0) - 1.0);
    let low_mel = to_mel(low);
    let high_mel = to_mel(high);
    let points: Vec<f64> = (0..MEL_BINS + 2)
        .map(|index| {
            let mel = low_mel + (high_mel - low_mel) * index as f64 / (MEL_BINS + 1) as f64;
            from_mel(mel)
        })
        .collect();
    let bin_hz = rate / N_FFT as f64;
    (0..MEL_BINS)
        .map(|filter| {
            let left = points[filter];
            let centre = points[filter + 1];
            let right = points[filter + 2];
            (1..=N_FFT / 2)
                .filter_map(|bin| {
                    let frequency = bin as f64 * bin_hz;
                    let weight = if frequency >= left && frequency <= centre {
                        (frequency - left) / (centre - left).max(f64::EPSILON)
                    } else if frequency > centre && frequency <= right {
                        (right - frequency) / (right - centre).max(f64::EPSILON)
                    } else {
                        0.0
                    };
                    (weight > 0.0).then_some((bin, weight))
                })
                .collect()
        })
        .collect()
}

/// DCT-II, the transform behind MFCC.
fn dct2(input: &[f64], coefficient: usize) -> f64 {
    let count = input.len() as f64;
    let scale = if coefficient == 0 {
        (1.0 / count).sqrt()
    } else {
        (2.0 / count).sqrt()
    };
    let sum: f64 = input
        .iter()
        .enumerate()
        .map(|(index, value)| {
            value * (std::f64::consts::PI * coefficient as f64 * (index as f64 + 0.5) / count).cos()
        })
        .sum();
    scale * sum
}

/// MFCC means and deviations, then centroid/rolloff/flatness/bandwidth.
fn timbre(
    mel_frames: &[[f64; MEL_BINS]],
    centroid: f64,
    rolloff: f64,
    flatness: f64,
    bandwidth: f64,
) -> Vec<f32> {
    let count = mel_frames.len().max(1) as f64;
    let mut sum = [0.0_f64; MFCC_COEFFICIENTS];
    let mut square = [0.0_f64; MFCC_COEFFICIENTS];
    for mel in mel_frames {
        let log: Vec<f64> = mel.iter().map(|value| (value + 1e-12).ln()).collect();
        for (coefficient, (sum, square)) in sum.iter_mut().zip(square.iter_mut()).enumerate() {
            let value = dct2(&log, coefficient);
            *sum += value;
            *square += value * value;
        }
    }
    let mut vector = Vec::with_capacity(TIMBRE_BANDS);
    for (sum, square) in sum.iter().zip(square.iter()) {
        let mean = sum / count;
        vector.push(mean as f32);
        vector.push((square / count - mean * mean).max(0.0).sqrt() as f32);
    }
    vector.push(centroid as f32);
    vector.push(rolloff as f32);
    vector.push(flatness as f32);
    vector.push(bandwidth as f32);
    vector
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn sine(frequency: f32, seconds: f32, rate: f64) -> Vec<f32> {
        let count = (f64::from(seconds) * rate) as usize;
        (0..count)
            .map(|index| {
                let phase = std::f64::consts::TAU * f64::from(frequency) * index as f64 / rate;
                (0.25 * phase.sin()) as f32
            })
            .collect()
    }

    #[test]
    fn silence_is_quiet_and_has_no_nan() {
        let measured = analyse(&[0.0_f32; 44_100], 44_100.0, None, 0.5).expect("a result");
        assert_eq!(measured.loudness_db, SILENCE_DB);
        assert_eq!(measured.lra, 0.0);
        assert_eq!(measured.crest_factor, 0.0);
        assert_eq!(measured.energy, 0.0);
        assert_eq!(measured.band_balance, [0.0, 0.0, 0.0]);
        assert!(measured.valence_proxy.is_finite());
    }

    #[test]
    fn a_sine_sits_in_the_middle_band() {
        let measured = analyse(&sine(440.0, 2.0, 44_100.0), 44_100.0, None, 0.5).expect("a result");
        assert!(
            measured.band_balance[1] > 0.9,
            "440 Hz should be mid: {:?}",
            measured.band_balance
        );
        assert!(measured.energy > 0.0);
        assert!(measured.loudness_db < 0.0);
    }

    #[test]
    fn the_timbre_vector_is_mfcc_plus_spectral_shape() {
        let measured = analyse(&sine(440.0, 2.0, 44_100.0), 44_100.0, None, 0.5).expect("a result");
        assert_eq!(measured.timbre_vec.len(), TIMBRE_BANDS);
        assert!(
            measured.timbre_vec.iter().all(|value| value.is_finite()),
            "timbre: {:?}",
            measured.timbre_vec
        );
        assert!(measured.timbre_vec.iter().any(|value| value.abs() > 0.0));
    }

    #[test]
    fn a_beat_curve_is_taken_over_the_grid() {
        let rate = 44_100.0;
        let mut mono = vec![0.0_f32; 44_100 * 4];
        for beat in 0..8 {
            let at = beat * 22_050;
            for offset in 0..500 {
                mono[at + offset] = 0.9;
            }
        }
        let measured = analyse_with_grid(
            &mono,
            rate,
            None,
            0.8,
            Some(BeatGrid {
                first_beat_seconds: 0.0,
                bpm: 120.0,
                beats_per_bar: 4,
            }),
        )
        .expect("a result");
        assert_eq!(measured.energy_curve.len(), ENERGY_CURVE);
        assert!(
            measured.energy_curve.iter().any(|value| *value > 0.0),
            "{:?}",
            measured.energy_curve
        );
        assert!(measured.timbre_vec.iter().all(|value| value.is_finite()));
    }

    #[test]
    fn a_rise_and_a_drop_name_the_ends() {
        let curve = [0.1, 0.1, 0.8, 0.9, 0.9, 0.2, 0.1, 0.1];
        let (intro, outro) = novelty_ends(&curve, 0.25);
        assert_eq!(intro, Some(500));
        assert_eq!(outro, Some(1250));
        assert_eq!(novelty_ends(&[0.5; 8], 0.25), (None, None));
    }

    #[test]
    fn a_click_train_has_onsets() {
        let rate = 44_100.0;
        let mut mono = vec![0.0_f32; 44_100 * 2];
        for click in 0..20 {
            let at = click * 4_410;
            for offset in 0..200 {
                mono[at + offset] = 0.9;
            }
        }
        let measured = analyse(&mono, rate, None, 0.8).expect("a result");
        assert!(
            measured.onset_density > 1.0,
            "20 clicks in 2 s gave {}",
            measured.onset_density
        );
        assert!(measured.bass_punch > 0.0);
    }

    #[test]
    fn major_and_minor_lean_the_proxy_apart() {
        let mono = sine(440.0, 1.0, 44_100.0);
        let major = analyse(
            &mono,
            44_100.0,
            Some(Key {
                tonic: 0,
                mode: Mode::Major,
                score: 1.0,
                margin: 1.0,
                tuning_hz: 440.0,
            }),
            0.5,
        )
        .expect("major");
        let minor = analyse(
            &mono,
            44_100.0,
            Some(Key {
                tonic: 9,
                mode: Mode::Minor,
                score: 1.0,
                margin: 1.0,
                tuning_hz: 440.0,
            }),
            0.5,
        )
        .expect("minor");
        assert!(
            major.valence_proxy > minor.valence_proxy,
            "major {} vs minor {}",
            major.valence_proxy,
            minor.valence_proxy
        );
        assert!((major.valence_proxy - minor.valence_proxy - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_clip_too_short_has_no_features() {
        assert!(analyse(&[0.0_f32; 100], 44_100.0, None, 0.5).is_none());
    }
}
