//! Wave 5 of the catalogue: the five rhythm effects, measured by what they do to time.
//!
//! Rhythm has claims a level meter can check: a gate must open and close on the beat, a reverse must play its window
//! from loud to quiet (or the other way, but backwards), a tape stop must make a steady tone fall in pitch, and the
//! slicer and the jump must give back material that is not simply the input.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_fx::{BeatSlicer, FxUnit, Reverse, StutterJump, TapeStop, TranceGate};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 4_096;
const BEAT: f32 = 0.5;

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

fn rms(block: &[f32]) -> f32 {
    let mut sum = 0.0f32;
    for sample in block {
        sum += sample * sample;
    }
    (sum / block.len() as f32).sqrt()
}

/// How often the signal crosses zero: a stand-in for the frequency of a steady tone, which is all this needs.
fn crossings(block: &[f32]) -> usize {
    let mut count = 0;
    let mut previous = 0.0f32;
    for frame in 0..block.len() / 2 {
        let sample = block[frame * 2];
        if previous <= 0.0 && sample > 0.0 {
            count += 1;
        }
        previous = sample;
    }
    count
}

#[test]
fn silence_in_is_silence_out() {
    // Each effect is set up before it is boxed: `set_amount` belongs to the effect, not to the trait, because an effect
    // that has no knob has no business being told about one.
    let mut gate = TranceGate::new();
    gate.prepare(RATE, FRAMES);
    gate.set_amount(1.0);
    let mut slice = BeatSlicer::new();
    slice.prepare(RATE, FRAMES);
    slice.set_amount(1.0);
    let mut reverse = Reverse::new();
    reverse.prepare(RATE, FRAMES);
    reverse.set_amount(1.0);
    let mut stop = TapeStop::new();
    stop.prepare(RATE, FRAMES);
    stop.set_amount(1.0);
    let mut jump = StutterJump::new();
    jump.prepare(RATE, FRAMES);
    jump.set_amount(1.0);

    let mut units: Vec<(&str, Box<dyn FxUnit>)> = vec![
        ("trance gate", Box::new(gate)),
        ("slice", Box::new(slice)),
        ("reverse", Box::new(reverse)),
        ("tape stop", Box::new(stop)),
        ("stutter jump", Box::new(jump)),
    ];
    for (name, unit) in units.iter_mut() {
        let heard = process(unit.as_mut(), &silent(FRAMES));
        assert!(
            heard.iter().all(|sample| *sample == 0.0),
            "{name} made sound out of silence"
        );
    }
}

#[test]
fn the_gate_opens_and_closes_on_the_beat() {
    // The steps are 31 ms long at this tempo, so the level is measured in blocks of about 5 ms: a block of 85 ms would
    // average three steps together and report a gate that barely moves.
    const SMALL: usize = 256;
    let mut gate = TranceGate::new();
    gate.prepare(RATE, SMALL);
    gate.set_beat(BEAT);
    gate.set_amount(1.0);
    let input = tone(220.0, SMALL, 0.5);
    let mut levels = Vec::new();
    for _ in 0..320 {
        levels.push(rms(&process(&mut gate, &input)));
    }
    let low = levels.iter().cloned().fold(f32::MAX, f32::min);
    let high = levels.iter().cloned().fold(0.0f32, f32::max);
    assert!(
        low < high * 0.4,
        "the gate moved between {low} and {high} — its steps are not being heard"
    );
}

#[test]
fn the_reverse_plays_its_window_backwards() {
    // The material has to grow over the whole span, and the buffer has to be filled before anything can be read: a
    // reverse reads *behind* the write head, so a fresh unit is silent until a window of material has gone by (the probe
    // measured 0.0 for the first second). A ramp read backwards is a descending stair — every step down, and one snap
    // back up per window.
    const SMALL: usize = 1_024;
    const BLOCKS: usize = 104; // 2.2 s, enough for two windows of a second
    let mut reverse = Reverse::new();
    reverse.prepare(RATE, SMALL);
    reverse.set_beat(BEAT);
    reverse.set_amount(1.0);

    // One continuous ramp across the whole span: per-block steps would be undone by a window that spans many blocks.
    let mut material = Vec::with_capacity(SMALL * 2 * BLOCKS);
    for frame in 0..SMALL * BLOCKS {
        let level = 0.02 + 0.6 * frame as f32 / (SMALL * BLOCKS) as f32;
        let value = (std::f32::consts::TAU * 220.0 * frame as f32 / RATE).sin() * level;
        material.push(value);
        material.push(value);
    }

    let mut levels = Vec::new();
    for index in 0..BLOCKS {
        let block = &material[index * SMALL * 2..(index + 1) * SMALL * 2];
        let heard = process(&mut reverse, block);
        if index >= 50 {
            levels.push(rms(&heard));
        }
    }

    let mut descents = 0;
    let mut steps = 0;
    for pair in levels.windows(2) {
        if pair[1] < pair[0] * 0.995 {
            descents += 1;
        }
        steps += 1;
    }
    assert!(
        descents as f32 > steps as f32 * 0.6,
        "the reverse fell on {descents} of {steps} block edges — that is not a window played backwards"
    );
}

#[test]
fn the_tape_stop_falls_in_pitch() {
    let mut stop = TapeStop::new();
    stop.prepare(RATE, FRAMES);
    // The knob to the top: the whole signal goes through the slowing head. At half the knob the dry deck is still half
    // of the output, and its crossings hide the fall (measured: 0.0092 against 0.0092).
    stop.set_amount(1.0);
    let input = tone(440.0, FRAMES, 0.5);
    let mut early = Vec::new();
    let mut late = Vec::new();
    // A fall of four seconds: the first blocks and the blocks two seconds in are far apart in speed.
    for index in 0..26 {
        let block = process(&mut stop, &input);
        if index < 4 {
            early.extend_from_slice(&block);
        } else if index > 18 {
            late.extend_from_slice(&block);
        }
    }
    let fast = crossings(&early) as f32 / (early.len() / 2) as f32;
    let slow = crossings(&late) as f32 / (late.len() / 2) as f32;
    assert!(
        slow < fast * 0.8,
        "the tape stop crossed {fast} then {slow} — the deck did not slow down"
    );
}

#[test]
fn the_slicer_and_the_jump_give_back_material_of_their_own() {
    let input = tone(220.0, FRAMES, 0.5);
    let mut slicer = BeatSlicer::new();
    slicer.prepare(RATE, FRAMES);
    slicer.set_amount(1.0);
    let mut jump = StutterJump::new();
    jump.prepare(RATE, FRAMES);
    jump.set_amount(1.0);
    for (name, mut unit) in [
        ("slice", Box::new(slicer) as Box<dyn FxUnit>),
        ("jump", Box::new(jump) as Box<dyn FxUnit>),
    ] {
        let mut last = Vec::new();
        let mut differs = false;
        for _ in 0..30 {
            last = process(unit.as_mut(), &input);
            let difference: f32 = last
                .iter()
                .zip(input.iter())
                .map(|(heard, dry)| (heard - dry).abs())
                .fold(0.0f32, f32::max);
            differs |= difference > 0.05;
        }
        assert!(differs, "{name} gave the input back untouched");
        assert!(
            rms(&last) > 0.05,
            "{name} left {:.4} of the material — it is there but quiet",
            rms(&last)
        );
        assert!(
            last.iter().all(|sample| sample.is_finite()),
            "{name} wrote a non-finite sample"
        );
    }
}
