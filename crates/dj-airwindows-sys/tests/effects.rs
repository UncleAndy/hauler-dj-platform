//! The C ABI puts real audio through each effect: an impulse in, a tail out.
//!
//! Compiling is not the same as working. Each effect is fed a single loud sample and then silence; what comes back has
//! to be finite, has to be quiet in the end, and has to have carried something — a tail is the whole point of a reverb.

use dj_airwindows_sys::AirwindowsEffect;

const RATE: f32 = 48_000.0;
const FRAMES: usize = 256;

fn render(effect: &mut AirwindowsEffect, blocks: usize) -> (Vec<f32>, Vec<f32>) {
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    let mut out_left = Vec::new();
    let mut out_right = Vec::new();
    for block in 0..blocks {
        for frame in 0..FRAMES {
            let value = if block == 0 && frame == 0 { 0.5 } else { 0.0 };
            left[frame] = value;
            right[frame] = value;
        }
        effect.process(&mut left, &mut right, FRAMES);
        out_left.extend_from_slice(&left);
        out_right.extend_from_slice(&right);
    }
    (out_left, out_right)
}

fn energy(samples: &[f32]) -> f32 {
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
}

fn check(name: &str, mut effect: AirwindowsEffect) {
    assert!(
        effect.parameters() >= 1,
        "{name} reported {} parameters",
        effect.parameters()
    );
    // Every parameter at a third: a room that is neither shut nor open, which is where a reverb still has a tail.
    for index in 0..effect.parameters() {
        effect.set_parameter(index, 0.35);
    }
    let (left, right) = render(&mut effect, 64);
    assert!(
        left.iter().all(|sample| sample.is_finite()),
        "{name} produced a non-finite sample"
    );
    assert!(
        right.iter().all(|sample| sample.is_finite()),
        "{name} produced a non-finite sample"
    );
    let tail = energy(&left[FRAMES * 8..]);
    assert!(tail > 1.0e-7, "{name} gave no tail at all: {tail}");
    assert!(tail < 1.0, "{name} is out of control: {tail}");
    assert!(
        left.iter()
            .fold(0.0f32, |worst, sample| worst.max(sample.abs()))
            <= 4.0,
        "{name} went well past full scale"
    );
}

#[test]
fn verbity_carries_a_tail() {
    check("verbity", AirwindowsEffect::verbity(RATE as f64));
}

#[test]
fn galactic_carries_a_tail() {
    check("galactic", AirwindowsEffect::galactic(RATE as f64));
}

#[test]
fn chamber_carries_a_tail() {
    check("chamber", AirwindowsEffect::chamber(RATE as f64));
}

/// A modulation effect has to do something to the signal: same input, a different output, finite, in range.
fn touched(name: &str, mut effect: AirwindowsEffect) {
    const FRAMES: usize = 256;
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    let mut worst = 0.0f32;
    let mut difference = 0.0f32;
    for index in 0..effect.parameters() {
        effect.set_parameter(index, 0.60);
    }
    for block in 0..200 {
        for frame in 0..FRAMES {
            let phase = (block * FRAMES + frame) as f32 * 0.0576;
            left[frame] = 0.25 * phase.sin();
            right[frame] = 0.25 * phase.cos();
        }
        let before = left.clone();
        effect.process(&mut left, &mut right, FRAMES);
        for (index, sample) in left.iter().enumerate() {
            assert!(sample.is_finite(), "{name} went non-finite");
            worst = worst.max(sample.abs());
            difference = difference.max((sample - before[index]).abs());
        }
    }
    assert!(worst > 1.0e-4, "{name} left the signal at zero");
    assert!(worst < 4.0, "{name} ran away to {worst}");
    assert!(
        difference > 1.0e-4,
        "{name} passed the signal through untouched: the largest change was {difference}"
    );
}

#[test]
fn a_modulation_changes_the_signal() {
    touched("...", AirwindowsEffect::chorus(RATE as f64));
    touched("...", AirwindowsEffect::tremolo(RATE as f64));
    touched("...", AirwindowsEffect::vibrato(RATE as f64));
    touched("...", AirwindowsEffect::autopan(RATE as f64));
    touched("...", AirwindowsEffect::ringmodulator(RATE as f64));
    touched("...", AirwindowsEffect::phasenudge(RATE as f64));
}
