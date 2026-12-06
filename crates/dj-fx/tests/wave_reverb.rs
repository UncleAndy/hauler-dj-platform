//! Wave 6 of the catalogue: the three reverbs, measured by how long they ring and what they do with the top of the tail.
//!
//! A reverb is the one effect whose whole job is a number: how long the tail lives. These checks measure the tail after a
//! single impulse and assert the three places are in the order their names promise — a booth shorter than a plate, a
//! plate shorter than a hall — and that the tail loses its highs before its level, which is what separates a room from a
//! synthetic echo.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_fx::{FxUnit, Reverb, Room};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 512;

fn rms(block: &[f32]) -> f32 {
    let mut sum = 0.0f32;
    for sample in block {
        sum += sample * sample;
    }
    (sum / block.len() as f32).sqrt()
}

fn process(unit: &mut dyn FxUnit, input: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; input.len()];
    unit.process(input, &mut out, input.len() / 2);
    out
}

fn silent(frames: usize) -> Vec<f32> {
    vec![0.0; frames * 2]
}

/// How loud a block is, in a way that does not care about the sign.
fn level(block: &[f32]) -> f32 {
    rms(block)
}

/// The tail of a single impulse, block by block, for as long as it is audible.
///
/// The early blocks are silent on purpose: a hall's first comb is longer than a block, so nothing comes back for a few
/// blocks. Breaking on the first silent block would measure the pre-delay instead of the tail (measured: a hall reported
/// one block).
fn tail(room: Room, blocks: usize) -> Vec<f32> {
    let mut reverb = Reverb::new(room);
    reverb.prepare(RATE, FRAMES);
    reverb.set_amount(1.0);

    let mut impulse = silent(FRAMES);
    impulse[0] = 0.5;
    impulse[1] = 0.5;
    let mut levels = vec![level(&process(&mut reverb, &impulse))];

    let silence = silent(FRAMES);
    for _ in 0..blocks {
        levels.push(level(&process(&mut reverb, &silence)));
    }
    levels
}

/// The last block of the tail that is still above the floor of hearing this test uses.
fn tail_length(levels: &[f32]) -> usize {
    levels
        .iter()
        .rposition(|value| *value > 2.0e-4)
        .map(|index| index + 1)
        .unwrap_or(0)
}

#[test]
fn silence_in_is_silence_out() {
    for room in [Room::Room, Room::Plate, Room::Hall] {
        let mut reverb = Reverb::new(room);
        reverb.prepare(RATE, FRAMES);
        reverb.set_amount(1.0);
        let heard = process(&mut reverb, &silent(FRAMES));
        assert!(
            heard.iter().all(|sample| *sample == 0.0),
            "{room:?} made sound out of silence"
        );
    }
}

#[test]
fn the_three_places_are_in_the_order_their_names_promise() {
    let room = tail_length(&tail(Room::Room, 600));
    let plate = tail_length(&tail(Room::Plate, 600));
    let hall = tail_length(&tail(Room::Hall, 600));
    assert!(
        room < plate && plate < hall,
        "the tails came out {room} / {plate} / {hall} blocks — a booth, a plate and a hall must be in that order"
    );
    // Not just ordered but audibly different: a hall must outlast a booth by more than a quarter of its own length.
    assert!(
        hall > room * 5 / 4,
        "a hall rang for {hall} blocks against a booth's {room} — too close to be two different places"
    );
}

#[test]
fn the_knob_at_zero_lets_the_deck_through_untouched() {
    let mut reverb = Reverb::new(Room::Hall);
    reverb.prepare(RATE, FRAMES);
    reverb.set_amount(0.0);
    let mut input = Vec::with_capacity(FRAMES * 2);
    for frame in 0..FRAMES {
        let value = (std::f32::consts::TAU * 220.0 * frame as f32 / RATE).sin() * 0.4;
        input.push(value);
        input.push(value);
    }
    let heard = process(&mut reverb, &input);
    let worst = heard
        .iter()
        .zip(input.iter())
        .map(|(out, dry)| (out - dry).abs())
        .fold(0.0f32, f32::max);
    assert!(
        worst < 1.0e-6,
        "at the bottom of the knob the reverb changed the deck by {worst}"
    );
}

#[test]
fn the_tail_loses_its_highs_before_its_level() {
    // Brightness is measured as the energy of the first difference against the energy of the signal: a bright tail
    // changes quickly from sample to sample, a dark one slides. Both sides are divided by their own level, so the tail
    // growing quieter cannot be mistaken for the tail growing darker.
    let mut reverb = Reverb::new(Room::Hall);
    reverb.prepare(RATE, FRAMES);
    reverb.set_amount(1.0);

    let mut impulse = silent(FRAMES);
    impulse[0] = 0.5;
    impulse[1] = 0.5;
    let mut blocks = vec![process(&mut reverb, &impulse)];
    let silence = silent(FRAMES);
    for _ in 0..600 {
        blocks.push(process(&mut reverb, &silence));
    }

    let brightness = |block: &[f32]| {
        let mut difference = 0.0f32;
        let mut energy = 0.0f32;
        for frame in 1..block.len() / 2 {
            let now = block[frame * 2];
            let previous = block[(frame - 1) * 2];
            difference += (now - previous) * (now - previous);
            energy += now * now;
        }
        difference / energy.max(1.0e-12)
    };

    let first_audible = blocks
        .iter()
        .position(|block| level(block) > 2.0e-4)
        .expect("the hall never produced a tail");
    let length = tail_length(&blocks.iter().map(|block| level(block)).collect::<Vec<_>>());
    let last_audible = length.saturating_sub(1).max(first_audible);

    let start = brightness(&blocks[first_audible]);
    let end = brightness(&blocks[last_audible]);
    assert!(
        end < start * 0.75,
        "the tail stayed as bright as its own start ({start:.4} then {end:.4}) — the damping is not in the loop"
    );
}
