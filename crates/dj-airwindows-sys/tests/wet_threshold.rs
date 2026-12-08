//! The delay an effect puts on a signal, measured so that a wrong answer cannot look right.
//!
//! Four earlier attempts failed for one shared reason: an unnormalised sum always has a largest value, so a random lag
//! won and looked like a delay. Here each window is scored with the correlation coefficient itself - the sum divided by
//! the energies of both windows - and a window only counts when that coefficient reaches 0.9, which is what "this is a
//! copy of the input, later" actually means. Windows that do not reach it are reported, not averaged in.

use dj_airwindows_sys::AirwindowsEffect;

const RATE: f32 = 48_000.0;
const DECIMATION: usize = 16;
const SLOW_RATE: f32 = RATE / DECIMATION as f32;
/// Half a second of searching: enough for the library's chorus, and twenty-five times shorter than the run.
const MAX_LAG: usize = 1_500;
const WINDOW: usize = 32;
const HOP: usize = 32;
/// What counts as "the same signal, later".
const TRUST: f32 = 0.90;

fn noise(seconds: f32) -> Vec<f32> {
    let total = (seconds * RATE) as usize;
    let mut state: u32 = 0x1234_5678;
    let mut out = Vec::with_capacity(total);
    for _ in 0..total {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        out.push(0.25 * (((state >> 8) as f32 / 8_388_608.0) - 1.0));
    }
    out
}

fn decimate(samples: &[f32]) -> Vec<f32> {
    let mut out = Vec::with_capacity(samples.len() / DECIMATION);
    let mut index = 0;
    while index + DECIMATION <= samples.len() {
        out.push(samples[index..index + DECIMATION].iter().sum::<f32>() / DECIMATION as f32);
        index += DECIMATION;
    }
    out
}

fn run(mut effect: AirwindowsEffect, input: &[f32]) -> Vec<f32> {
    let total = input.len();
    let mut output = vec![0.0f32; total];
    let mut left = vec![0.0f32; 512];
    let mut right = vec![0.0f32; 512];
    for start in (0..total).step_by(512) {
        let frames = (start + 512).min(total) - start;
        left[..frames].copy_from_slice(&input[start..start + frames]);
        right[..frames].copy_from_slice(&left[..frames]);
        left[frames..].fill(0.0);
        right[frames..].fill(0.0);
        effect.process(&mut left, &mut right, 512);
        output[start..start + frames].copy_from_slice(&left[..frames]);
    }
    output
}

struct Reading {
    valid_share: f32,
    delays: Vec<f32>,
}

fn read(input: &[f32], output: &[f32]) -> Reading {
    let slow_in = decimate(input);
    let slow_out = decimate(output);
    let mut delays = Vec::new();
    let mut total = 0usize;
    let mut start = WINDOW;
    while start + WINDOW <= slow_out.len() {
        total += 1;
        let output_energy: f32 = slow_out[start..start + WINDOW].iter().map(|s| s * s).sum();
        if output_energy <= 1.0e-12 {
            start += HOP;
            continue;
        }
        let limit = MAX_LAG.min(start);
        let mut best = 0.0f32;
        let mut best_lag = 0usize;
        for lag in 0..limit {
            let mut sum = 0.0f32;
            let mut input_energy = 0.0f32;
            for index in 0..WINDOW {
                let sample = slow_in[start + index - lag];
                sum += sample * slow_out[start + index];
                input_energy += sample * sample;
            }
            if input_energy <= 1.0e-12 {
                continue;
            }
            let coefficient = sum / (input_energy.sqrt() * output_energy.sqrt());
            if coefficient > best {
                best = coefficient;
                best_lag = lag;
            }
        }
        if best >= TRUST {
            delays.push(best_lag as f32 / SLOW_RATE * 1_000.0);
        }
        start += HOP;
    }
    let valid_share = if total > 0 {
        delays.len() as f32 / total as f32
    } else {
        0.0
    };
    Reading {
        valid_share,
        delays,
    }
}

/// What the library's modulation effects actually do to the signal, measured with a threshold so that a wrong answer
/// cannot look right: a window counts as a copy of the input only when the correlation coefficient reaches 0.90.
///
/// The result decides what may replace our own units. `Tremolo` and `AutoPan` copy the input at zero delay in every
/// window — they move the level, not the time, so they cannot be used as a chorus. `Vibrato` copies at zero delay in
/// most windows, because its movement is smaller than this measure's resolution of a third of a millisecond. `Chorus`
/// does not copy the input in any window: it moves the tap so far inside a ten-millisecond window that the copy smears.
#[test]
fn the_modulation_effects_do_not_delay_the_signal_the_way_a_chorus_does() {
    let input = noise(6.0);

    let measure = |build: fn(f64) -> AirwindowsEffect, knob: f32| {
        let mut effect = build(RATE as f64);
        let count = effect.parameters();
        for index in 0..count {
            effect.set_parameter(index, if index == 0 { knob } else { 0.60 });
        }
        read(&input, &run(effect, &input))
    };

    for (name, build) in [
        (
            "tremolo",
            AirwindowsEffect::tremolo as fn(f64) -> AirwindowsEffect,
        ),
        ("autopan", AirwindowsEffect::autopan),
    ] {
        for knob in [0.25f32, 0.50, 0.75] {
            let reading = measure(build, knob);
            assert!(
                reading.valid_share >= 0.95,
                "{name} at {knob:.2} copied the input in only {:.0}% of windows, which is not a level-only effect",
                reading.valid_share * 100.0
            );
            let median = {
                let mut sorted = reading.delays.clone();
                sorted.sort_by(f32::total_cmp);
                sorted[sorted.len() / 2]
            };
            assert!(
                median.abs() < 1.0,
                "{name} at {knob:.2} arrives {median:.2} ms late, so it does delay the signal"
            );
        }
    }

    for knob in [0.25f32, 0.50, 0.75] {
        let chorus = measure(AirwindowsEffect::chorus, knob);
        assert!(
            chorus.valid_share < 0.50,
            "the chorus copied the input in {:.0}% of windows at {knob:.2}: it is not smearing the tap the way a chorus \
             with a long buffer does, and the reason we kept our own would no longer hold",
            chorus.valid_share * 100.0
        );
    }

    for knob in [0.25f32, 0.50, 0.75] {
        let vibrato = measure(AirwindowsEffect::vibrato, knob);
        assert!(
            vibrato.valid_share >= 0.60,
            "vibrato copied the input in only {:.0}% of windows at {knob:.2}, so its movement is bigger than expected \
             and this measure needs a shorter window",
            vibrato.valid_share * 100.0
        );
    }
}
