//! Wave 4 of the catalogue: the seven modulation effects, measured by what they do to a steady tone.
//!
//! Modulation has claims that can be counted: a tremolo must make the level move, a pan must make the two sides differ, a
//! frequency shifter must put its tone at a new frequency, and a formant must lift a vowel's band. Each of those is a
//! number here, not an impression.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_fx::{AutoPan, Chorus, Formant, FrequencyShifter, FxUnit, RingModulator, Tremolo, Vibrato};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 4_096;

fn sine(hz: f32, frames: usize) -> Vec<f32> {
    let mut block = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let value = (std::f32::consts::TAU * hz * frame as f32 / RATE).sin() * 0.5;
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

/// The energy at one frequency: the Goertzel sum, which is a single-bin Fourier transform.
fn energy_at(block: &[f32], hz: f32) -> f32 {
    let omega = std::f32::consts::TAU * hz / RATE;
    let coeff = 2.0 * omega.cos();
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    for frame in 0..block.len() / 2 {
        let sample = block[frame * 2];
        let s0 = sample + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0).sqrt() / (block.len() / 2) as f32
}

fn units() -> Vec<(&'static str, Box<dyn FxUnit>)> {
    vec![
        ("chorus", Box::new(Chorus::new())),
        ("tremolo", Box::new(Tremolo::new())),
        ("auto-pan", Box::new(AutoPan::new())),
        ("vibrato", Box::new(Vibrato::new())),
        ("ring modulator", Box::new(RingModulator::new())),
        ("frequency shifter", Box::new(FrequencyShifter::new())),
        ("formant", Box::new(Formant::new())),
    ]
}

#[test]
fn silence_in_is_silence_out() {
    for (name, mut unit) in units() {
        unit.prepare(RATE, FRAMES);
        let heard = process(unit.as_mut(), &silent(FRAMES));
        assert!(
            heard.iter().all(|sample| *sample == 0.0),
            "{name} made sound out of silence"
        );
    }
}

#[test]
fn the_tremolo_moves_the_level() {
    let mut unit = Tremolo::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(1.0);
    let mut levels = Vec::new();
    for _ in 0..12 {
        levels.push(rms(&process(&mut unit, &sine(220.0, FRAMES))));
    }
    let low = levels.iter().cloned().fold(f32::MAX, f32::min);
    let high = levels.iter().cloned().fold(0.0f32, f32::max);
    assert!(
        high > low * 2.0,
        "the tremolo moved the level from {low} to {high} — that is not a tremolo"
    );
}

#[test]
fn the_pan_makes_the_two_sides_differ() {
    let mut unit = AutoPan::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(1.0);
    let mut widest = 0.0f32;
    for _ in 0..12 {
        let block = process(&mut unit, &sine(220.0, FRAMES));
        let mut left = Vec::with_capacity(block.len() / 2);
        let mut right = Vec::with_capacity(block.len() / 2);
        for frame in 0..block.len() / 2 {
            left.push(block[frame * 2]);
            right.push(block[frame * 2 + 1]);
        }
        widest = widest.max((rms(&left) - rms(&right)).abs());
    }
    assert!(
        widest > 0.05,
        "the pan left the sides {widest} apart — that is mono"
    );
}

#[test]
fn the_shifter_moves_the_tone_by_hertz() {
    // A tone at 440 Hz with the knob to the top moves up by 300 Hz, because the shift is a number of hertz and not a
    // ratio — that is the whole difference between this and a pitch shifter.
    let mut unit = FrequencyShifter::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(1.0);
    let mut block = Vec::new();
    for _ in 0..6 {
        block = process(&mut unit, &sine(440.0, FRAMES));
    }
    let moved = energy_at(&block, 740.0);
    let original = energy_at(&block, 440.0);
    assert!(
        moved > original,
        "the shifter left the tone at 440 ({original}) rather than moving it to 740 ({moved})"
    );
}

#[test]
fn the_formant_lifts_its_vowel_band() {
    // The bottom of the knob is the vowel A, whose first formant is around 800 Hz: that band must come up against a band
    // far from every formant.
    let mut unit = Formant::new();
    unit.prepare(RATE, FRAMES);
    // A tenth of the knob: the vowel A, fully in.
    unit.set_amount(-0.1);
    let mut block = Vec::new();
    for _ in 0..6 {
        block = process(&mut unit, &sine(800.0, FRAMES));
    }
    let at_formant = energy_at(&block, 800.0);
    unit.reset();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(-0.1);
    let mut away = Vec::new();
    for _ in 0..6 {
        away = process(&mut unit, &sine(5_000.0, FRAMES));
    }
    let far = energy_at(&away, 5_000.0);
    assert!(
        at_formant > far * 2.0,
        "the formant lifted {at_formant} at its own band against {far} far away"
    );
}
