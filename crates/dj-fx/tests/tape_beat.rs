//! The tape has to land on the grid: the library's knob is a time, the unit turns it from the beat.

use dj_fx::FxUnit;
use dj_fx::tape::Tape;

const RATE: f32 = 48_000.0;
const FRAMES: usize = 512;

/// Where the first repeat lands, in seconds.
fn first_repeat(amount: f32, beat: f32) -> f32 {
    let mut tape = Tape::new();
    tape.prepare(RATE, FRAMES);
    tape.set_beat(beat);
    tape.set_amount(amount);
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    let mut heard = Vec::new();
    for block in 0..400 {
        let mut block_left = left.clone();
        let mut block_right = right.clone();
        if block == 0 {
            block_left[0] = 0.5;
            block_right[0] = 0.5;
        }
        let mut input = Vec::with_capacity(FRAMES * 2);
        for frame in 0..FRAMES {
            input.push(block_left[frame]);
            input.push(block_right[frame]);
        }
        let mut out = vec![0.0f32; FRAMES * 2];
        tape.process(&input, &mut out, FRAMES);
        for frame in 0..FRAMES {
            heard.push(out[frame * 2]);
        }
        left.clear();
        right.clear();
        left.resize(FRAMES, 0.0);
        right.resize(FRAMES, 0.0);
        let _ = block;
    }
    for (index, sample) in heard.iter().enumerate() {
        if index > 64 && sample.abs() > 2.0e-3 {
            return index as f32 / RATE;
        }
    }
    -1.0
}

#[test]
fn the_repeat_lands_on_the_beat() {
    let beat = 0.5;
    let arrived = first_repeat(0.8, beat);
    assert!(arrived > 0.0, "the tape gave no repeat at all");
    let expected = beat * 0.5;
    let error = (arrived - expected).abs() / expected;
    assert!(
        error < 0.30,
        "the repeat came at {arrived:.3} s for a beat of {beat} s: expected about {expected:.3} s"
    );
}
