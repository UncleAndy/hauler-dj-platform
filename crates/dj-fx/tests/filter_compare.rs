//! Throwaway: how steep is each filter at its closed setting, and is ours steeper than the library's.

use dj_airwindows_sys::AirwindowsEffect;
use dj_fx::FxUnit;
use dj_fx::filter::DjFilter;

const RATE: f32 = 48_000.0;
const FRAMES: usize = 512;

fn db(value: f32) -> f32 {
    if value <= 0.0 {
        -120.0
    } else {
        20.0 * value.log10()
    }
}

fn level_of_requested(build: fn(f64) -> AirwindowsEffect, knob: f32, hertz: f32) -> f32 {
    let mut effect = build(RATE as f64);
    for index in 0..effect.parameters() {
        effect.set_parameter(index, if index == 0 { knob } else { 0.60 });
    }
    let mut left = vec![0.0f32; FRAMES];
    let mut right = vec![0.0f32; FRAMES];
    let mut phase = 0.0f32;
    let step = std::f32::consts::TAU * hertz / RATE;
    let mut level = 0.0f32;
    for block in 0..40 {
        for frame in 0..FRAMES {
            left[frame] = 0.25 * phase.sin();
            right[frame] = left[frame];
            phase += step;
        }
        effect.process(&mut left, &mut right, FRAMES);
        if block >= 20 {
            level = level.max((left.iter().map(|s| s * s).sum::<f32>() / FRAMES as f32).sqrt());
        }
        for sample in left.iter_mut() {
            *sample = 0.0;
        }
        for sample in right.iter_mut() {
            *sample = 0.0;
        }
    }
    level
}

fn level_of_ours(knob: f32, hertz: f32) -> f32 {
    let mut unit = DjFilter::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(knob);
    let mut phase = 0.0f32;
    let step = std::f32::consts::TAU * hertz / RATE;
    let mut level = 0.0f32;
    for block in 0..40 {
        let mut input = Vec::with_capacity(FRAMES * 2);
        for _ in 0..FRAMES {
            let sample = 0.25 * phase.sin();
            phase += step;
            input.push(sample);
            input.push(sample);
        }
        let mut out = vec![0.0f32; FRAMES * 2];
        unit.process(&input, &mut out, FRAMES);
        if block >= 20 {
            let rms = (out.iter().map(|s| s * s).sum::<f32>() / (FRAMES * 2) as f32).sqrt();
            level = level.max(rms);
        }
    }
    level
}

/// Why the filter stays ours, measured: with both set as closed as they go and a 0.25 tone in, the level out is
///
///     100 Hz: ours -10.35 dB, library lowpass -15.71 dB, lowpass2 -15.84 dB
///     1 kHz:  ours -47.76 dB, library lowpass -22.03 dB, lowpass2 -23.61 dB
///     2 kHz:  ours -60.04 dB, library lowpass -22.51 dB, lowpass2 -23.15 dB
///     8 kHz:  ours -85.78 dB, library lowpass -22.69 dB, lowpass2 -22.99 dB
///
/// The house filter falls about thirty-eight decibels per octave; the library's two sit at twenty-two and stop there,
/// which is one pole's worth. A DJ filter that cannot take the top off a track is not a filter, so this test pins the
/// reason the catalogue did not switch - and it will fail if our own filter ever loses its slope.
#[test]
fn the_house_filter_is_steeper_than_the_library_ones() {
    for hertz in [1_000.0f32, 2_000.0, 8_000.0] {
        let ours = db(level_of_ours(-1.0, hertz));
        let library = db(level_of_requested(AirwindowsEffect::lowpass, 0.10, hertz));
        let second = db(level_of_requested(AirwindowsEffect::lowpass2, 0.10, hertz));
        println!(
            "{hertz:>6.0} Hz: ours {ours:>7.2} dB, lowpass {library:>7.2} dB, lowpass2 {second:>7.2} dB"
        );
        assert!(
            ours < library - 15.0,
            "at {hertz:.0} Hz our filter is at {ours:.2} dB and the library's at {library:.2} dB: the gap that \
             justified keeping ours is gone"
        );
    }
    let top = db(level_of_ours(-1.0, 8_000.0));
    assert!(
        top < -60.0,
        "our filter only reached {top:.2} dB at 8 kHz: it has lost its slope"
    );
}
