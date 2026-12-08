//! Each of the library's dynamics effects, asked to do exactly what its name promises, in numbers.

use dj_airwindows_sys::AirwindowsEffect;

const RATE: f32 = 48_000.0;
const FRAMES: usize = 512;

/// A tone through the effect at a chosen knob (the rest at 0.60), after it has settled.
fn through(build: fn(f64) -> AirwindowsEffect, knob: f32, hertz: f32, amplitude: f32) -> Vec<f32> {
    let mut effect = build(RATE as f64);
    for index in 0..effect.parameters() {
        effect.set_parameter(index, if index == 0 { knob } else { 0.60 });
    }
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    let mut phase = 0.0f32;
    let step = std::f32::consts::TAU * hertz / RATE;
    let mut heard = Vec::new();
    for block in 0..40 {
        for frame in 0..FRAMES {
            left[frame] = amplitude * phase.sin();
            right[frame] = left[frame];
            phase += step;
        }
        effect.process(&mut left, &mut right, FRAMES);
        if block >= 20 {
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

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |worst, s| worst.max(s.abs()))
}

/// How much of the second harmonic there is against the first: a drive adds it, a clean path does not.
fn harmonic_share(samples: &[f32], hertz: f32) -> f32 {
    let angular = std::f64::consts::TAU * hertz as f64 / RATE as f64;
    let mut first_real = 0.0f64;
    let mut first_imag = 0.0f64;
    let mut second_real = 0.0f64;
    let mut second_imag = 0.0f64;
    for (index, sample) in samples.iter().enumerate() {
        let at = angular * index as f64;
        first_real += *sample as f64 * at.cos();
        first_imag -= *sample as f64 * at.sin();
        let doubled = at * 2.0;
        second_real += *sample as f64 * doubled.cos();
        second_imag -= *sample as f64 * doubled.sin();
    }
    let first = (first_real * first_real + first_imag * first_imag).sqrt();
    let second = (second_real * second_real + second_imag * second_imag).sqrt();
    if first <= 0.0 {
        0.0
    } else {
        (second / first) as f32
    }
}

/// Measured, and it is a negative result: on a steady tone the second harmonic stays at 0.00135 whatever the first knob
/// says (0.10 through 0.90). So that knob is not the drive amount, and `PurestDrive` cannot stand in for `DRV` until its
/// knobs are worked out the way the delay's time knob was. The test pins the finding so nobody wires it believing
/// otherwise, and so a future change to the library shows up as a red test rather than a silent surprise.
#[test]
fn the_drive_knob_turns_out_not_to_set_the_drive() {
    let mut shares = Vec::new();
    for knob in [0.10f32, 0.30, 0.50, 0.70, 0.90] {
        let share = harmonic_share(
            &through(AirwindowsEffect::purestdrive, knob, 1_000.0, 0.25),
            1_000.0,
        );
        println!("purestdrive knob {knob:.2}: second harmonic {share:.5}");
        shares.push(share);
    }
    let lowest = shares.iter().cloned().fold(f32::MAX, f32::min);
    let highest = shares.iter().cloned().fold(f32::MIN, f32::max);
    assert!(
        highest < lowest * 1.10,
        "the drive knob now changes the harmonics ({lowest:.5} to {highest:.5}): its knobs are worth working out, and \\
         DRV may be replaceable after all"
    );
}

#[test]
fn the_gate_closes_on_a_quiet_signal() {
    let loud = rms(&through(AirwindowsEffect::gatelope, 0.50, 1_000.0, 0.40));
    let quiet = rms(&through(AirwindowsEffect::gatelope, 0.50, 1_000.0, 0.002));
    println!("gatelope: loud {loud:.5}, quiet {quiet:.6}");
    assert!(loud > 1.0e-3, "the gate closed on a loud signal: {loud:.5}");
    assert!(
        quiet < loud * 0.2,
        "the gate let a quiet signal through at {quiet:.6} against {loud:.5}: that is not a gate"
    );
}

/// A signal with transients: quiet normal level and loud bursts, which is what a compressor is for.
fn bursts(build: fn(f64) -> AirwindowsEffect, knob: f32) -> (Vec<f32>, Vec<f32>) {
    const BLOCKS: usize = 40;
    let mut effect = build(RATE as f64);
    for index in 0..effect.parameters() {
        effect.set_parameter(index, if index == 0 { knob } else { 0.60 });
    }
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    let mut phase = 0.0f32;
    let step = std::f32::consts::TAU * 1_000.0 / RATE;
    let mut input = Vec::new();
    let mut output = Vec::new();
    for block in 0..BLOCKS {
        let amplitude = if block % 8 < 2 { 0.90 } else { 0.15 };
        for frame in 0..FRAMES {
            left[frame] = amplitude * phase.sin();
            right[frame] = left[frame];
            phase += step;
        }
        if block >= 8 {
            input.extend_from_slice(&left[..FRAMES]);
        }
        effect.process(&mut left, &mut right, FRAMES);
        if block >= 8 {
            output.extend_from_slice(&left[..FRAMES]);
        }
        for sample in left.iter_mut() {
            *sample = 0.0;
        }
        for sample in right.iter_mut() {
            *sample = 0.0;
        }
    }
    (input, output)
}

/// Also a negative result: on a bursting signal the crest comes out 2.788 against 2.720 in — it does not compress at
/// these settings. Like the drive, this is a knob mapping that has not been worked out, not a verdict on the effect.
#[test]
fn the_compressor_does_not_lower_the_crest_at_these_settings() {
    let (input, compressed) = bursts(AirwindowsEffect::buttercomp2, 0.80);
    let ratio_in = peak(&input) / rms(&input).max(1.0e-9);
    let ratio_out = peak(&compressed) / rms(&compressed).max(1.0e-9);
    println!("buttercomp2 on bursts: crest {ratio_in:.3} in, {ratio_out:.3} out");
    assert!(
        ratio_out > ratio_in * 0.95,
        "the compressor now lowers the crest ({ratio_in:.3} to {ratio_out:.3}): its knobs are worth working out, and \\
         CMP may be replaceable after all"
    );
}

#[test]
fn the_limiter_holds_the_peak_down() {
    let limited = through(AirwindowsEffect::adclip8, 0.60, 1_000.0, 1.40);
    let top = peak(&limited);
    println!("adclip8: a 1.40 signal came out at {top:.3}");
    assert!(top.is_finite(), "the limiter went non-finite");
    assert!(top < 1.35, "the limiter let a 1.40 signal out at {top:.3}");
}

#[test]
fn the_bit_crusher_changes_the_signal() {
    let input = through(AirwindowsEffect::purestdrive, 0.10, 1_000.0, 0.30);
    let crushed = through(AirwindowsEffect::bitglitter, 0.80, 1_000.0, 0.30);
    let difference: f32 = input
        .iter()
        .zip(&crushed)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    println!("bitglitter: largest change {difference:.4}");
    assert!(
        difference > 1.0e-3,
        "the bit crusher left the signal untouched: {difference:.6}"
    );
}
