//! The slow master level control: silent until switched on, bounded to three decibels, and never
//! boosting silence.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::cast_precision_loss)]

use dj_dsp::auto_level::{MAX_CORRECTION_DB, SlowLevel, TARGET_RMS_DB};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn sine_rms(amplitude: f32, hertz: f32, frames: usize) -> Vec<f32> {
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let phase = std::f64::consts::TAU * f64::from(hertz) * frame as f64 / f64::from(RATE);
        let value = amplitude * phase.sin() as f32;
        samples.push(value);
        samples.push(value);
    }
    samples
}

/// Run `seconds` of a steady tone through the control in blocks; returns the gain in force at the end.
fn run(slow: &mut SlowLevel, amplitude: f32, seconds: f32) -> f32 {
    let frames = (seconds * RATE as f32) as usize;
    let mut done = 0;
    let mut gain = 0.0;
    while done < frames {
        let now = (frames - done).min(BLOCK);
        let mut block = sine_rms(amplitude, 220.0, now);
        gain = slow.process(&mut block, now);
        done += now;
    }
    gain
}

#[test]
fn switched_off_it_passes_the_signal_untouched() {
    let mut slow = SlowLevel::new(RATE);
    let input = sine_rms(0.05, 220.0, BLOCK);
    let mut block = input.clone();
    slow.process(&mut block, BLOCK);
    assert!(
        (slow.gain_db()).abs() < 1e-6,
        "an off control moved the level"
    );
    let mut worst = 0.0f32;
    for (out, dry) in block.iter().zip(input.iter()) {
        worst = worst.max((out - dry).abs());
    }
    assert!(worst < 1e-9, "an off control changed a sample by {worst}");
}

#[test]
fn a_quiet_master_is_lifted_towards_the_target() {
    // −24 dBFS RMS (amplitude 0.089 · 1/√2) is far below the −12 dBFS target; the correction is
    // bounded to +3 dB, and the follower must reach that bound and stay there.
    let mut slow = SlowLevel::new(RATE);
    slow.set_active(true);
    let gain = run(&mut slow, 0.089, 30.0);
    assert!(gain > 2.5, "a quiet master was lifted only {gain} dB");
    assert!(
        gain <= MAX_CORRECTION_DB + 1e-4,
        "the correction ran past its bound: {gain}"
    );
}

#[test]
fn a_level_at_the_target_is_left_alone() {
    // −12 dBFS RMS is the target: inside the deadband the gain does not move at all.
    let mut slow = SlowLevel::new(RATE);
    slow.set_active(true);
    let gain = run(
        &mut slow,
        10f32.powf(TARGET_RMS_DB / 20.0) * std::f32::consts::SQRT_2,
        30.0,
    );
    assert!(
        gain.abs() < 0.2,
        "a master already at the target was moved by {gain} dB"
    );
}

#[test]
fn silence_is_not_boosted() {
    let mut slow = SlowLevel::new(RATE);
    slow.set_active(true);
    for _ in 0..4_000 {
        let mut block = vec![0.0f32; BLOCK * 2];
        slow.process(&mut block, BLOCK);
    }
    assert!(
        slow.gain_db().abs() < 1e-6,
        "silence wound the gain to {}",
        slow.gain_db()
    );
}

#[test]
fn switching_off_walks_the_gain_home() {
    let mut slow = SlowLevel::new(RATE);
    slow.set_active(true);
    let lifted = run(&mut slow, 0.089, 30.0);
    assert!(
        lifted > 2.5,
        "the control did not lift the quiet master: {lifted}"
    );
    slow.set_active(false);
    let home = run(&mut slow, 0.089, 20.0);
    assert!(
        home.abs() < 0.05,
        "the gain stayed at {home} dB after the control was switched off"
    );
}

#[test]
fn the_correction_never_exceeds_its_bound_in_either_direction() {
    for amplitude in [0.001f32, 0.02, 0.9] {
        let mut slow = SlowLevel::new(RATE);
        slow.set_active(true);
        let gain = run(&mut slow, amplitude, 30.0);
        assert!(
            gain.abs() <= MAX_CORRECTION_DB + 1e-4,
            "amplitude {amplitude} asked for {gain} dB"
        );
    }
}
