//! What the master maximizer promises: the ceiling holds, quiet material comes through untouched,
//! the release follows the programme, and three bands add back to the signal.
//!
//! The method is the one recorded in `docs/adr/0014-master-processing-patent-chart.md`: one gain
//! envelope with a programme-dependent release, not a bank of candidate envelopes scored against
//! masking thresholds.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::cast_precision_loss)]

use dj_dsp::maximizer::{Maximizer, MaximizerSettings};

const RATE: u32 = 48_000;

fn settings() -> MaximizerSettings {
    MaximizerSettings {
        boost_db: 0.0,
        ceiling_db: -0.3,
        character: 5.0,
        true_peak: false,
        bands: 1,
    }
}

fn ceiling(settings: &MaximizerSettings) -> f32 {
    10f32.powf(settings.ceiling_db / 20.0)
}

/// Render `input` through the maximizer in blocks of `block` frames.
fn render(mut maximizer: Maximizer, input: &[f32], block: usize) -> (Vec<f32>, f32) {
    let frames = input.len() / 2;
    let mut out = vec![0.0f32; frames * 2];
    let mut smallest = 1.0f32;
    let mut done = 0;
    while done < frames {
        let frames_now = (frames - done).min(block);
        let from = done * 2;
        let to = from + frames_now * 2;
        out[from..to].copy_from_slice(&input[from..to]);
        let gain = maximizer.process(&mut out[from..to], frames_now);
        smallest = smallest.min(gain);
        done += frames_now;
    }
    (out, smallest)
}

fn sine(amplitude: f32, hertz: f32, frames: usize) -> Vec<f32> {
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let phase = std::f64::consts::TAU * f64::from(hertz) * frame as f64 / f64::from(RATE);
        let value = amplitude * phase.sin() as f32;
        samples.push(value);
        samples.push(value);
    }
    samples
}

fn silence(frames: usize) -> Vec<f32> {
    vec![0.0f32; frames * 2]
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0f32, |acc, sample| acc.max(sample.abs()))
}

fn rms(samples: &[f32]) -> f32 {
    let sum: f64 = samples
        .iter()
        .map(|sample| f64::from(*sample) * f64::from(*sample))
        .sum();
    (sum / samples.len().max(1) as f64).sqrt() as f32
}

#[test]
fn silence_stays_silent() {
    let (out, _) = render(Maximizer::new(RATE, 256, settings()), &silence(4_800), 256);
    assert_eq!(peak(&out), 0.0);
}

#[test]
fn a_quiet_signal_passes_with_only_the_delay() {
    // Below the ceiling the maximizer is a delay line, not a processor: the samples come back
    // shifted by the look-ahead and unchanged. Anything else would colour every quiet passage.
    let maximizer = Maximizer::new(RATE, 256, settings());
    let delay = maximizer.latency_frames() as usize;
    let input = sine(0.05, 440.0, 24_000);
    let (out, smallest) = render(maximizer, &input, 256);
    assert!(
        (smallest - 1.0).abs() < 1e-6,
        "quiet material was limited: {smallest}"
    );
    let mut worst = 0.0f32;
    for index in (2 * delay)..input.len() {
        worst = worst.max((out[index] - input[index - 2 * delay]).abs());
    }
    assert!(
        worst < 1e-6,
        "the quiet signal came back changed by {worst}"
    );
}

#[test]
fn the_ceiling_holds_on_a_hot_block() {
    let settings = settings();
    let limit = ceiling(&settings);
    let input = sine(1.5, 220.0, 24_000);
    let (out, smallest) = render(Maximizer::new(RATE, 256, settings), &input, 256);
    let reached = peak(&out[2 * 4096..]);
    assert!(
        reached <= limit + 1e-4,
        "the maximizer let {reached} through, ceiling {limit}"
    );
    assert!(
        smallest < 0.9,
        "the maximizer reports no reduction on a hot block"
    );
}

#[test]
fn boost_lifts_the_level_and_the_ceiling_still_holds() {
    let mut settings = settings();
    settings.boost_db = 12.0;
    let limit = ceiling(&settings);
    let quiet = sine(0.05, 330.0, 24_000);
    let mut flat = settings;
    flat.boost_db = 0.0;
    let (dry, _) = render(Maximizer::new(RATE, 256, flat), &quiet, 256);
    let (out, _) = render(Maximizer::new(RATE, 256, settings), &quiet, 256);
    assert!(
        rms(&out[2 * 4096..]) > 2.0 * rms(&dry[2 * 4096..]),
        "boost did not lift the level"
    );
    assert!(
        peak(&out) <= limit + 1e-4,
        "boost pushed the peak past the ceiling: {}",
        peak(&out)
    );
}

/// Frames from the end of a burst until the gain is back above -0.5 dB.
fn recovery_frames(maximizer: Maximizer, burst_hz: f32, quiet_hz: f32) -> usize {
    let lead = 2_400usize;
    let burst = 4_800usize;
    let quiet = 24_000usize;
    let delay = maximizer.latency_frames() as usize;
    let mut input = silence(lead);
    input.extend(sine(1.5, burst_hz, burst));
    input.extend(sine(0.05, quiet_hz, quiet));
    let (out, _) = render(maximizer, &input, 256);
    // The quiet tail begins at this frame of the output: the look-ahead delays everything.
    let start = lead + burst + delay;
    let window = 480usize; // 10 ms envelope
    let frames = input.len() / 2;
    let mut recovered = 0usize;
    // The envelope window must start after the burst has left it, or the measurement reads the
    // burst itself as "not yet recovered" and reports zero for every material.
    for frame in (start + window)..frames.saturating_sub(window) {
        let mut level = 0.0f32;
        for back in (frame - window)..=frame {
            level = level.max(out[back * 2].abs());
        }
        if level > 0.05 * 0.9 {
            recovered = frame - start;
            break;
        }
    }
    recovered
}

#[test]
fn a_bass_note_is_released_more_slowly_than_a_transient() {
    // The whole point of a programme-dependent release: a sustained low tone must not be let go at
    // the speed a transient is, or every kick pumps the bass line under it.
    let bass = recovery_frames(Maximizer::new(RATE, 256, settings()), 60.0, 440.0);
    let transient = recovery_frames(Maximizer::new(RATE, 256, settings()), 2_000.0, 3_000.0);
    assert!(
        bass > 0 && transient > 0,
        "no recovery was measured: bass {bass}, transient {transient}"
    );
    assert!(
        bass > transient,
        "the bass recovered in {bass} frames, the transient in {transient}: no programme dependence"
    );
}

#[test]
fn a_higher_character_releases_more_slowly() {
    let mut quick = settings();
    quick.character = 0.0;
    let mut slow = settings();
    slow.character = 10.0;
    let quick_recovery = recovery_frames(Maximizer::new(RATE, 256, quick), 60.0, 440.0);
    let slow_recovery = recovery_frames(Maximizer::new(RATE, 256, slow), 60.0, 440.0);
    assert!(
        slow_recovery > quick_recovery,
        "character did not move the ballistics: {quick_recovery} vs {slow_recovery}"
    );
}

#[test]
fn true_peak_catches_what_the_samples_miss() {
    // A sine at a quarter of the rate, sampled at 45 degrees: every sample sits at 0.636 while the
    // analogue peak is 0.9. With true peak off the limiter sees 0.636 and leaves it alone; with it on
    // the detector sees the peak and the ceiling holds it.
    let amplitude = 0.9f32;
    let mut samples = Vec::with_capacity(48_000);
    for frame in 0..24_000 {
        let phase = std::f64::consts::TAU * 0.25 * frame as f64 + std::f64::consts::FRAC_PI_4;
        let value = amplitude * phase.sin() as f32;
        samples.push(value);
        samples.push(value);
    }
    let mut without = settings();
    without.ceiling_db = -3.0;
    without.true_peak = false;
    let mut with = without;
    with.true_peak = true;
    let (plain, plain_gain) = render(Maximizer::new(RATE, 256, without), &samples, 256);
    let (caught, caught_gain) = render(Maximizer::new(RATE, 256, with), &samples, 256);
    assert!(
        plain_gain > 0.999,
        "the sample peak already tripped the limiter"
    );
    assert!(
        caught_gain < 0.99,
        "true peak detection found nothing to reduce"
    );
    assert!(
        peak(&caught) <= ceiling(&with) + 1e-3,
        "true peak did not hold the ceiling"
    );
    assert!(
        peak(&plain) > peak(&caught),
        "true peak made no difference to the output"
    );
}

#[test]
fn three_bands_add_up_to_the_signal() {
    // A Linkwitz-Riley pair sums flat, so with the ceiling untouched the bands must come back to the
    // dry signal in level. A crossover that does not sum would quietly change the tone of the master.
    let mut settings = settings();
    settings.bands = 3;
    let frames = 24_000;
    let mut mixed = sine(0.05, 60.0, frames);
    for (index, sample) in mixed.iter_mut().enumerate() {
        let frame = index / 2;
        let high =
            0.05 * (std::f64::consts::TAU * 4_000.0 * frame as f64 / f64::from(RATE)).sin() as f32;
        *sample += high;
    }
    let delay = Maximizer::new(RATE, 256, settings).latency_frames() as usize;
    let (out, _) = render(Maximizer::new(RATE, 256, settings), &mixed, 256);
    let dry = rms(&mixed[2 * 4096..]);
    let wet = rms(&out[2 * (4096 + delay)..]);
    let ratio = wet / dry;
    assert!(
        (ratio - 1.0).abs() < 0.02,
        "three bands changed the level by {ratio}"
    );
}

#[test]
fn the_block_gain_is_the_reduction_in_force() {
    // The caller publishes this number as gain reduction; a limiter that says "1.0" while it is
    // pulling the level down leaves the DJ blind.
    let loud = sine(2.0, 100.0, 12_000);
    let (_out, smallest) = render(Maximizer::new(RATE, 256, settings()), &loud, 256);
    assert!(smallest < 0.75, "a 2.0 input reported a gain of {smallest}");
}
