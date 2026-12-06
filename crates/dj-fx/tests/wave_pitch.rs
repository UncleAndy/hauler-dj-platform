//! Wave 7 of the catalogue: the two pitch effects, measured by where the tone comes out.
//!
//! Pitch has the cleanest claim in the catalogue: a tone goes in at one frequency and comes out at another. The shifter
//! must move it by an octave either way, the octaver must halve it, and both must leave silence alone.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_fx::{FxUnit, Octaver, PitchShifter};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 8_192;

fn tone(hz: f32, frames: usize, level: f32) -> Vec<f32> {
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

/// The energy at one frequency: a single-bin Fourier transform, the Goertzel sum.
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

#[test]
fn silence_in_is_silence_out() {
    let mut shifter = PitchShifter::new();
    shifter.prepare(RATE, FRAMES);
    shifter.set_amount(1.0);
    let heard = process(&mut shifter, &silent(FRAMES));
    assert!(
        heard.iter().all(|sample| *sample == 0.0),
        "the pitch shifter made sound out of silence"
    );

    let mut octaver = Octaver::new();
    octaver.prepare(RATE, FRAMES);
    octaver.set_amount(1.0);
    let heard = process(&mut octaver, &silent(FRAMES));
    assert!(
        heard.iter().all(|sample| *sample == 0.0),
        "the octaver made sound out of silence"
    );
}

#[test]
fn the_shifter_moves_an_octave_up() {
    let mut shifter = PitchShifter::new();
    shifter.prepare(RATE, FRAMES);
    shifter.set_amount(1.0);
    let input = tone(440.0, FRAMES, 0.4);
    let mut heard = Vec::new();
    for _ in 0..4 {
        heard = process(&mut shifter, &input);
    }
    let up = energy_at(&heard, 880.0);
    let left = energy_at(&heard, 440.0);
    assert!(
        up > left * 2.0,
        "the shifter left {up} at 880 against {left} at 440 — the tone did not move an octave up"
    );
}

#[test]
fn the_shifter_moves_an_octave_down() {
    let mut shifter = PitchShifter::new();
    shifter.prepare(RATE, FRAMES);
    shifter.set_amount(-1.0);
    let input = tone(440.0, FRAMES, 0.4);
    let mut heard = Vec::new();
    for _ in 0..4 {
        heard = process(&mut shifter, &input);
    }
    let down = energy_at(&heard, 220.0);
    let left = energy_at(&heard, 440.0);
    assert!(
        down > left * 2.0,
        "the shifter left {down} at 220 against {left} at 440 — the tone did not move an octave down"
    );
}

#[test]
fn the_octaver_halves_the_frequency() {
    let mut octaver = Octaver::new();
    octaver.prepare(RATE, FRAMES);
    octaver.set_amount(1.0);
    let input = tone(440.0, FRAMES, 0.4);
    let mut heard = Vec::new();
    for _ in 0..3 {
        heard = process(&mut octaver, &input);
    }
    let sub = energy_at(&heard, 220.0);
    let above = energy_at(&heard, 880.0);
    assert!(
        sub > above * 2.0,
        "the octaver put {sub} at 220 against {above} at 880 — there is no sub an octave below"
    );
}

#[test]
fn the_shifter_at_the_centre_is_the_deck_itself() {
    let mut shifter = PitchShifter::new();
    shifter.prepare(RATE, FRAMES);
    shifter.set_amount(0.0);
    let input = tone(440.0, FRAMES, 0.4);
    let heard = process(&mut shifter, &input);
    let worst = heard
        .iter()
        .zip(input.iter())
        .map(|(out, dry)| (out - dry).abs())
        .fold(0.0f32, f32::max);
    assert!(
        worst < 1.0e-6,
        "at the centre of the knob the shifter changed the deck by {worst}"
    );
}
