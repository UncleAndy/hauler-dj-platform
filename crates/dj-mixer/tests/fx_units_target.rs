//! A unit that sits in a channel hears that channel and nothing else (owner's requirement, 05.12: an effect put on a
//! deck must not touch the other deck).
//!
//! The mixer is the witness: the same block is rendered twice, once with a unit on channel 0 and once without, and the
//! two comparisons say whether the unit is where it was told to be. Master units are measured the other way round — a
//! unit on the master must be heard on every channel's material in the sum.

use dj_domain::{FxKind, FxPatch};
use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, FxTarget, MasterProcessing, Mixer};

const FRAMES: usize = 256;
const RATE: u32 = 48_000;

fn tone(frequency: f32, frames: usize) -> Vec<f32> {
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let phase = 2.0 * std::f32::consts::PI * frequency * frame as f32 / RATE as f32;
        let value = 0.25 * phase.sin();
        samples.push(value);
        samples.push(value);
    }
    samples
}

fn new_mixer() -> Mixer {
    let mut mixer = Mixer::new(2);
    mixer.prepare(RATE, FRAMES);
    mixer.set_master_processing(MasterProcessing::Off);
    mixer.set_curve(CrossfaderCurve::ConstantPower);
    mixer.set_crossfader(0.0);
    mixer.set_cue_mix(1.0);
    for channel in 0..2 {
        mixer.set_channel(
            channel,
            ChannelSettings {
                trim_db: 0.0,
                fader: 1.0,
                assign: CrossAssign::A,
                cue: false,
            },
        );
    }
    mixer
}

fn render(mixer: &mut Mixer, blocks: [&[f32]; 2]) -> Vec<f32> {
    mixer.begin_block(FRAMES);
    mixer.mix_channel(0, blocks[0]);
    mixer.mix_channel(1, blocks[1]);
    mixer.finish_block();
    mixer.master().to_vec()
}

#[test]
fn a_unit_on_a_channel_leaves_the_other_channel_alone() {
    let silent = vec![0.0f32; FRAMES * 2];
    let other = tone(330.0, FRAMES);

    let mut reference_mixer = new_mixer();
    let reference = render(&mut reference_mixer, [&silent, &other]);

    // The unit sits on channel 0, which is silent: channel 1's material must come out exactly as it did.
    let mut mixer = new_mixer();
    mixer.set_unit_fx(
        0,
        FxPatch {
            kind: FxKind::Bitcrusher,
            amount: 0.9,
            enabled: true,
        },
    );
    mixer.set_unit_target(0, FxTarget::Channel(0));
    assert_eq!(mixer.unit_target(0), FxTarget::Channel(0));
    let out = render(&mut mixer, [&silent, &other]);
    for (index, (heard, dry)) in out.iter().zip(reference.iter()).enumerate() {
        assert!(
            (heard - dry).abs() < 1e-6,
            "the unit on channel 0 coloured channel 1 at sample {index}: {heard} against {dry}"
        );
    }
}

#[test]
fn a_unit_on_a_channel_colours_that_channel() {
    let own = tone(220.0, FRAMES);
    let silent = vec![0.0f32; FRAMES * 2];

    let mut reference_mixer = new_mixer();
    let reference = render(&mut reference_mixer, [&own, &silent]);

    let mut mixer = new_mixer();
    mixer.set_unit_fx(
        0,
        FxPatch {
            kind: FxKind::Bitcrusher,
            amount: 0.9,
            enabled: true,
        },
    );
    mixer.set_unit_target(0, FxTarget::Channel(0));
    let out = render(&mut mixer, [&own, &silent]);
    assert!(
        out.iter()
            .zip(reference.iter())
            .any(|(a, b)| (a - b).abs() > 1e-4),
        "the unit on channel 0 did not reach its own channel"
    );
}

#[test]
fn a_unit_on_the_master_is_heard_through_every_channel() {
    let left = tone(220.0, FRAMES);
    let right = tone(330.0, FRAMES);

    let mut reference_mixer = new_mixer();
    let reference = render(&mut reference_mixer, [&left, &right]);

    let mut mixer = new_mixer();
    mixer.set_unit_fx(
        0,
        FxPatch {
            kind: FxKind::Bitcrusher,
            amount: 0.9,
            enabled: true,
        },
    );
    assert_eq!(
        mixer.unit_target(0),
        FxTarget::Master,
        "a fresh unit is on the master"
    );
    let out = render(&mut mixer, [&left, &right]);
    assert!(
        out.iter()
            .zip(reference.iter())
            .any(|(a, b)| (a - b).abs() > 1e-4),
        "the master unit was not heard on the sum"
    );
}
