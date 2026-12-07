//! A filter has to filter: a lowpass keeps the low tone and drops the high one, a highpass the other way round. That is
//! cheap to measure and it is what the name promises, so it is a test and not a claim.

use dj_airwindows_sys::AirwindowsEffect;

const RATE: f32 = 48_000.0;
const FRAMES: usize = 512;

/// The level a steady tone comes out at, after the effect has settled.
fn level_at(build: fn(f64) -> AirwindowsEffect, hertz: f32) -> f32 {
    level_at_knob(build, 0.40, hertz)
}

/// The same at a chosen first knob.
fn level_at_knob(build: fn(f64) -> AirwindowsEffect, knob: f32, hertz: f32) -> f32 {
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
            let rms = (left.iter().map(|s| s * s).sum::<f32>() / FRAMES as f32).sqrt();
            level = level.max(rms);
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

/// What the knob does, measured (first knob; the rest at 0.60; a 0.25 tone in, level at the output):
///
///     lowpass  0.10: 100 Hz 0.164, 1 kHz 0.079, 8 kHz 0.073   <- highest cut, as a lowpass should be
///     lowpass  0.90: 100 Hz 0.182, 1 kHz 0.176, 8 kHz 0.137
///     highpass 0.10: 100 Hz 0.182, 1 kHz 0.178, 8 kHz 0.177   <- nothing removed yet
///     highpass 0.90: 100 Hz 0.073, 1 kHz 0.078, 8 kHz 0.126   <- low end gone, as a highpass should
///
/// Both are gentle: one pole's worth of slope, some seven decibels down an octave-low setting at eight kilohertz. That
/// is what the library offers, and the assertions below say exactly that much and no more.
#[test]
fn the_library_filters_cut_the_end_their_names_promise() {
    let low = level_at_knob(AirwindowsEffect::lowpass, 0.10, 100.0);
    let high = level_at_knob(AirwindowsEffect::lowpass, 0.10, 8_000.0);
    println!("lowpass at 0.10: 100 Hz {low:.4}, 8 kHz {high:.4}");
    assert!(low > 1.0e-3, "the lowpass left nothing of the low tone: {low}");
    assert!(
        high < low * 0.7,
        "at its lowest setting the lowpass let 8 kHz through at {high:.4} against {low:.4} at 100 Hz"
    );

    let low = level_at_knob(AirwindowsEffect::highpass, 0.90, 100.0);
    let high = level_at_knob(AirwindowsEffect::highpass, 0.90, 8_000.0);
    println!("highpass at 0.90: 100 Hz {low:.4}, 8 kHz {high:.4}");
    assert!(high > 1.0e-3, "the highpass left nothing of the high tone: {high}");
    assert!(
        low < high * 0.8,
        "at its highest setting the highpass let 100 Hz through at {low:.4} against {high:.4} at 8 kHz"
    );

    // The knob moves the corner the way the names lead you to expect: a higher setting on the lowpass passes more of
    // the high tone, and a higher setting on the highpass removes more of the low one.
    let soft = level_at_knob(AirwindowsEffect::lowpass, 0.10, 8_000.0);
    let open = level_at_knob(AirwindowsEffect::lowpass, 0.90, 8_000.0);
    assert!(
        open > soft * 1.4,
        "the lowpass knob did not open the corner: 8 kHz came out at {soft:.4} and {open:.4}"
    );
    let pass = level_at_knob(AirwindowsEffect::highpass, 0.10, 100.0);
    let cut = level_at_knob(AirwindowsEffect::highpass, 0.90, 100.0);
    assert!(
        cut < pass * 0.7,
        "the highpass knob did not raise the corner: 100 Hz came out at {pass:.4} and {cut:.4}"
    );
}
