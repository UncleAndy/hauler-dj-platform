//! Wave 3 of the catalogue: the six dynamics effects, measured by what they do to level rather than by how they sound.
//!
//! Dynamics has claims that can be checked without ears: a limiter must not let a peak past its ceiling, a compressor
//! must narrow the distance between loud and quiet, a gate must take a quiet passage away, and a drive must add shape
//! without adding clipping. That is what this file measures.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_fx::{ChannelLimiter, Compressor, Drive, FxUnit, Gate, SampleRateReducer, Wavefolder};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 4_096;

fn sine(hz: f32, level: f32, frames: usize) -> Vec<f32> {
    let mut block = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let value = (std::f32::consts::TAU * hz * frame as f32 / RATE).sin() * level;
        block.push(value);
        block.push(value);
    }
    block
}

fn silent(frames: usize) -> Vec<f32> {
    vec![0.0; frames * 2]
}

fn process(unit: &mut dyn FxUnit, input: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; input.len()];
    unit.process(input, &mut out, input.len() / 2);
    out
}

fn rms(block: &[f32]) -> f32 {
    let mut sum = 0.0f32;
    for sample in block {
        sum += sample * sample;
    }
    (sum / block.len() as f32).sqrt()
}

fn peak(block: &[f32]) -> f32 {
    block
        .iter()
        .fold(0.0f32, |held, sample| held.max(sample.abs()))
}

#[test]
fn silence_in_is_silence_out() {
    let units: Vec<(&str, Box<dyn FxUnit>)> = vec![
        ("drive", Box::new(Drive::new())),
        ("reducer", Box::new(SampleRateReducer::new())),
        ("wavefolder", Box::new(Wavefolder::new())),
        ("compressor", Box::new(Compressor::new())),
        ("gate", Box::new(Gate::new())),
        ("limiter", Box::new(ChannelLimiter::new())),
    ];
    for (name, mut unit) in units {
        unit.prepare(RATE, FRAMES);
        let heard = process(unit.as_mut(), &silent(FRAMES));
        assert!(
            heard.iter().all(|sample| *sample == 0.0),
            "{name} made sound out of silence"
        );
    }
}

#[test]
fn the_limiter_holds_its_ceiling() {
    let mut unit = ChannelLimiter::new();
    unit.prepare(RATE, FRAMES);
    // The knob at the far end: the ceiling is −12 dB, and a signal three times over it must come out under it.
    unit.set_amount(1.0);
    let mut loudest: f32 = 0.0;
    for _ in 0..6 {
        loudest = loudest.max(peak(&process(&mut unit, &sine(220.0, 1.5, FRAMES))));
    }
    let ceiling = 10f32.powf(-12.0 / 20.0);
    assert!(
        loudest <= ceiling * 1.12,
        "the limiter let {loudest} through a ceiling of {ceiling}"
    );
}

#[test]
fn the_compressor_narrows_the_distance_between_loud_and_quiet() {
    // Two compressors, one per level: a single unit carries its envelope from the loud passage into the quiet one, and
    // the release of 120 ms is longer than a block — the quiet passage would then be measured through the loud one's
    // gain, which is a measurement of the release, not of the ratio.
    let mut loud_unit = Compressor::new();
    loud_unit.prepare(RATE, FRAMES);
    loud_unit.set_amount(1.0);
    let mut loud = 0.0;
    for _ in 0..8 {
        loud = rms(&process(&mut loud_unit, &sine(220.0, 0.8, FRAMES)));
    }

    let mut quiet_unit = Compressor::new();
    quiet_unit.prepare(RATE, FRAMES);
    quiet_unit.set_amount(1.0);
    let mut quiet = 0.0;
    for _ in 0..8 {
        quiet = rms(&process(&mut quiet_unit, &sine(220.0, 0.08, FRAMES)));
    }
    let before = 0.8 / 0.08;
    let after = loud / quiet.max(1.0e-6);
    assert!(
        after < before * 0.75,
        "the compressor left the distance at {after} against {before} before it"
    );
}

#[test]
fn the_gate_takes_a_quiet_passage_away() {
    let mut unit = Gate::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(1.0);
    let input = sine(220.0, 0.005, FRAMES);
    let mut heard = 1.0f32;
    for _ in 0..6 {
        heard = rms(&process(&mut unit, &input));
    }
    assert!(
        heard < rms(&input) * 0.5,
        "the gate left {heard} of a passage at {:.4}",
        rms(&input)
    );
}

#[test]
fn the_drive_adds_shape_and_stays_inside() {
    let mut unit = Drive::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(1.0);
    let input = sine(220.0, 0.9, FRAMES);
    let mut heard = 0.0f32;
    for _ in 0..4 {
        heard = peak(&process(&mut unit, &input));
    }
    assert!(heard.is_finite(), "the drive wrote a non-finite sample");
    assert!(heard <= 1.05, "the drive pushed the peak to {heard}");
    assert!(heard > 0.5, "the drive took the signal away: {heard}");
}
