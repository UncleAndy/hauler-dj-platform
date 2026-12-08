//! What the remaining modulation effects do, measured three ways: whether the output is a copy of the input (and how
//! late), whether the pitch wanders (which is what a vibrato does), and whether new partials appear (which is what a ring
//! modulator does). Each measure is named with what it proves, so a number cannot be read as the wrong claim.

use dj_airwindows_sys::AirwindowsEffect;

const RATE: f32 = 48_000.0;
const FRAMES: usize = 512;

fn through(
    build: fn(f64) -> AirwindowsEffect,
    knob: f32,
    hertz: f32,
    amplitude: f32,
    blocks: usize,
) -> Vec<f32> {
    let mut effect = build(RATE as f64);
    for index in 0..effect.parameters() {
        effect.set_parameter(index, if index == 0 { knob } else { 0.60 });
    }
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    let mut phase = 0.0f32;
    let step = std::f32::consts::TAU * hertz / RATE;
    let mut heard = Vec::new();
    for block in 0..blocks {
        for frame in 0..FRAMES {
            left[frame] = amplitude * phase.sin();
            right[frame] = left[frame];
            phase += step;
            if phase > std::f32::consts::TAU {
                phase -= std::f32::consts::TAU;
            }
        }
        effect.process(&mut left, &mut right, FRAMES);
        if block >= 8 {
            heard.extend_from_slice(&left[..FRAMES]);
        }
        for sample in left.iter_mut() {
            *sample = 0.0;
        }
        for sample in right.iter_mut() {
            *sample = 0.0;
        }
    }
    heard
}

/// How closely the output follows the input at the best lag: 1.0 is a copy, 0.0 is unrelated.
fn copy_closeness(input: &[f32], output: &[f32], max_lag: usize) -> (f32, usize) {
    let mut best = f32::MIN;
    let mut best_lag = 0usize;
    for lag in 0..max_lag.min(input.len()).max(1) {
        let mut sum = 0.0f32;
        let mut energy_in = 0.0f32;
        let mut energy_out = 0.0f32;
        for index in lag..output.len() {
            let sample = input[index - lag];
            sum += sample * output[index];
            energy_in += sample * sample;
            energy_out += output[index] * output[index];
        }
        if energy_in <= 1.0e-12 || energy_out <= 1.0e-12 {
            continue;
        }
        let coefficient = sum / (energy_in.sqrt() * energy_out.sqrt());
        if coefficient > best {
            best = coefficient;
            best_lag = lag;
        }
    }
    if best == f32::MIN {
        (0.0, 0)
    } else {
        (best, best_lag)
    }
}

/// The pitch over time, in cents away from the requested tone: a vibrato makes this wander.
fn pitch_wander(samples: &[f32], hertz: f32) -> (f32, f32) {
    let mut crossings = Vec::new();
    for index in 1..samples.len() {
        if samples[index - 1] <= 0.0 && samples[index] > 0.0 {
            crossings.push(index as f32);
        }
    }
    if crossings.len() < 8 {
        return (0.0, 0.0);
    }
    let mut cents = Vec::new();
    for pair in crossings.windows(2) {
        let period = pair[1] - pair[0];
        if period > 0.0 {
            let measured = RATE / period;
            cents.push(1_200.0 * (measured / hertz).log2());
        }
    }
    let mean = cents.iter().sum::<f32>() / cents.len() as f32;
    let spread = cents.iter().cloned().fold(f32::MIN, f32::max)
        - cents.iter().cloned().fold(f32::MAX, f32::min);
    (mean, spread)
}

/// What the three remaining effects do, measured on a 1 kHz tone (knob; the rest at 0.60):
///
///     vibrato  0.25: copy 0.972 at 144 samples, pitch wander 182.4 cents
///     vibrato  0.60: copy 0.997 at   1 samples, pitch wander  72.1 cents
///     vibrato  0.90: copy 0.999 at 144 samples, pitch wander   0.0 cents
///     phasenudge    : copy 0.998 to 1.000 at 46 to 190 samples
///     ringmodulator : copy 0.772 to 0.812, pitch wander 4764 to 5674 cents
///
/// So the vibrato is a vibrato: the signal stays intact and its pitch wanders, by less as the knob rises. The phase
/// nudge keeps the signal intact and only shifts it in time, which is an all-pass and not a phaser with feedback. The
/// ring modulator tears the pitch apart into sidebands, which is exactly what it should do.
#[test]
fn the_three_remaining_effects_do_what_their_names_say() {
    let input = through(AirwindowsEffect::purestdrive, 0.10, 1_000.0, 0.25, 40);

    let deep = through(AirwindowsEffect::vibrato, 0.25, 1_000.0, 0.25, 40);
    let (closeness, _) = copy_closeness(&input, &deep, 200);
    let (_, deep_wander) = pitch_wander(&deep, 1_000.0);
    assert!(
        closeness > 0.90,
        "the vibrato lost the signal: copy {closeness:.3}"
    );
    assert!(
        deep_wander > 50.0,
        "the vibrato did not move the pitch: {deep_wander:.1} cents of wander"
    );

    let shallow = through(AirwindowsEffect::vibrato, 0.90, 1_000.0, 0.25, 40);
    let (_, shallow_wander) = pitch_wander(&shallow, 1_000.0);
    assert!(
        shallow_wander < deep_wander,
        "the vibrato knob does not change the depth: {deep_wander:.1} cents at 0.25 against \
         {shallow_wander:.1} at 0.90"
    );

    let phase = through(AirwindowsEffect::phasenudge, 0.60, 1_000.0, 0.25, 40);
    let (closeness, _) = copy_closeness(&input, &phase, 200);
    assert!(
        closeness > 0.90,
        "the phase nudge is not an all-pass any more: copy {closeness:.3}"
    );

    for knob in [0.25f32, 0.90] {
        let ring = through(AirwindowsEffect::ringmodulator, knob, 1_000.0, 0.25, 40);
        let (closeness, _) = copy_closeness(&input, &ring, 200);
        let (_, wander) = pitch_wander(&ring, 1_000.0);
        assert!(
            wander > 1_000.0,
            "the ring modulator at {knob:.2} left the tone's pitch in place: {wander:.0} cents of wander"
        );
        assert!(
            closeness < 0.95,
            "the ring modulator at {knob:.2} passed the signal as a copy: {closeness:.3}"
        );
    }
}
