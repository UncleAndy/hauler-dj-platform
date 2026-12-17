//! The master processing switch (DJP-MIX-006, DJP-MIX-010).
//!
//! Three things have to stay true: the default is the limiter every earlier build shipped, the
//! maximizer holds the same ceiling while reporting its reduction, and a bypass adds neither delay
//! nor gain. The method behind the numbers is recorded in `docs/adr/0014-master-processing-patent-chart.md`.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::cast_precision_loss)]

use dj_mixer::{ChannelSettings, CrossAssign, MasterMaximizerSettings, MasterProcessing, Mixer};

fn channel(fader: f32) -> ChannelSettings {
    ChannelSettings {
        trim_db: 0.0,
        fader,
        assign: CrossAssign::Thru,
        cue: false,
    }
}

fn sine(amplitude: f32, hertz: f32, frames: usize) -> Vec<f32> {
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let phase = std::f64::consts::TAU * f64::from(hertz) * frame as f64 / 48_000.0;
        let value = amplitude * phase.sin() as f32;
        samples.push(value);
        samples.push(value);
    }
    samples
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0f32, |acc, sample| acc.max(sample.abs()))
}

/// Render `input` through one channel strip in blocks of `block` frames.
fn render(mut mixer: Mixer, input: &[f32], block: usize) -> (Vec<f32>, f32) {
    let frames = input.len() / 2;
    let mut out = vec![0.0f32; frames * 2];
    let mut smallest = 1.0f32;
    let mut done = 0;
    while done < frames {
        let now = (frames - done).min(block);
        mixer.begin_block(now);
        mixer.mix_channel(0, &input[done * 2..(done + now) * 2]);
        mixer.finish_block();
        out[done * 2..(done + now) * 2].copy_from_slice(mixer.master());
        smallest = smallest.min(mixer.meters().limiter_gain);
        done += now;
    }
    (out, smallest)
}

fn maximizer(boost_db: f32) -> MasterProcessing {
    MasterProcessing::Adaptive(MasterMaximizerSettings {
        boost_db,
        ceiling_db: -0.3,
        character: 5.0,
        true_peak: false,
        bands: 1,
    })
}

#[test]
fn the_default_is_the_peak_limiter() {
    let mut mixer = Mixer::new(1);
    assert_eq!(mixer.master_processing(), MasterProcessing::Peak);
    mixer.prepare(48_000, 256);
    assert_eq!(
        mixer.latency_frames(),
        240,
        "the look-ahead of the peak limiter"
    );
}

#[test]
fn every_processing_type_declares_its_own_delay() {
    let mut adaptive = Mixer::new(1);
    adaptive.set_master_processing(maximizer(0.0));
    adaptive.prepare(48_000, 256);
    assert_eq!(
        adaptive.latency_frames(),
        240,
        "a change of type must not move the master against the cue bus"
    );

    let mut bypass = Mixer::new(1);
    bypass.set_master_processing(MasterProcessing::Off);
    bypass.prepare(48_000, 256);
    assert_eq!(bypass.latency_frames(), 0, "a bypass costs no latency");
}

#[test]
fn master_processing_can_be_switched_after_prepare_without_rebuilding_the_mixer() {
    let mut mixer = Mixer::new(1);
    mixer.prepare(48_000, 256);
    assert_eq!(mixer.latency_frames(), 240);

    mixer.set_master_processing(MasterProcessing::Off);
    assert_eq!(mixer.latency_frames(), 0, "a bypass costs no latency");

    mixer.set_master_processing(maximizer(6.0));
    assert_eq!(mixer.latency_frames(), 240);

    let three_bands = MasterProcessing::Adaptive(MasterMaximizerSettings {
        boost_db: 6.0,
        ceiling_db: -0.3,
        character: 5.0,
        true_peak: false,
        bands: 3,
    });
    mixer.set_master_processing(three_bands);
    assert_eq!(mixer.latency_frames(), 240);

    mixer.set_channel(0, channel(1.0));
    let input = sine(0.5, 220.0, 12_000);
    let (out, _) = render(mixer, &input, 256);
    let ceiling = 10f32.powf(-0.3 / 20.0);
    let reached = peak(&out[2 * 4096..]);
    assert!(
        reached <= ceiling + 1e-3,
        "a live switch let {reached} through, ceiling {ceiling}"
    );
}

#[test]
fn the_maximizer_holds_the_ceiling_and_says_so() {
    let mut mixer = Mixer::new(1);
    mixer.set_master_processing(maximizer(6.0));
    mixer.prepare(48_000, 256);
    mixer.set_channel(0, channel(1.0));
    let ceiling = 10f32.powf(-0.3 / 20.0);
    let input = sine(0.5, 220.0, 24_000);
    let (out, smallest) = render(mixer, &input, 256);
    let reached = peak(&out[2 * 4096..]);
    assert!(
        reached <= ceiling + 1e-3,
        "the maximizer let {reached} through, ceiling {ceiling}"
    );
    // 0.5 boosted by 6 dB peaks at 1.0, so the gain the ceiling asks for is 0.966; the point is
    // that the meter reports the reduction rather than a fixed 1.0.
    assert!(
        smallest < 0.99,
        "the maximizer reported no reduction: {smallest}"
    );
}

#[test]
fn a_bypass_leaves_the_master_dry() {
    let mut mixer = Mixer::new(1);
    mixer.set_master_processing(MasterProcessing::Off);
    mixer.prepare(48_000, 256);
    mixer.set_channel(0, channel(1.0));
    let input = sine(0.3, 440.0, 4_800);
    let (out, smallest) = render(mixer, &input, 256);
    assert!(
        (smallest - 1.0).abs() < 1e-6,
        "a bypass applied gain: {smallest}"
    );
    let mut worst = 0.0f32;
    for index in 0..input.len() {
        worst = worst.max((out[index] - input[index]).abs());
    }
    assert!(worst < 1e-6, "the bypass changed the master by {worst}");
}
