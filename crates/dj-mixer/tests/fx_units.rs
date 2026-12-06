//! The four master units (DJP-FX-002): one rack each, any kind of the catalogue, and a switch that means dry.
//!
//! These units are the block the shell will draw: four slots on the master insert, after the master gain and before
//! the slow level and the processing. What is measured here is the engine's side of that promise — a unit takes the
//! kind it is given, a kind that is off is not heard, units are independent of each other, and the whole catalogue can
//! stand in a unit without writing anything a room could not hear (finite, no NaN) and without silencing the mix.

use dj_domain::{FxKind, FxPatch};
use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, FX_UNITS, MasterProcessing, Mixer};

const FRAMES: usize = 256;
const RATE: u32 = 48_000;

fn tone(frames: usize) -> Vec<f32> {
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let phase = 2.0 * std::f32::consts::PI * 220.0 * frame as f32 / RATE as f32;
        let value = 0.25 * phase.sin();
        samples.push(value);
        samples.push(value);
    }
    samples
}

fn new_mixer() -> Mixer {
    let mut mixer = Mixer::new(1);
    mixer.prepare(RATE, FRAMES);
    // The limiter is switched out for the measurements: its look-ahead delays the bus, and a comparison of blocks
    // through it would measure its latency instead of the units.
    mixer.set_master_processing(MasterProcessing::Off);
    mixer.set_curve(CrossfaderCurve::ConstantPower);
    mixer.set_crossfader(0.0);
    mixer.set_cue_mix(1.0);
    mixer.set_channel(
        0,
        ChannelSettings {
            trim_db: 0.0,
            fader: 1.0,
            assign: CrossAssign::A,
            cue: false,
        },
    );
    mixer
}

fn render(mixer: &mut Mixer, block: &mut [f32]) -> Vec<f32> {
    mixer.begin_block(FRAMES);
    mixer.mix_channel(0, block);
    mixer.finish_block();
    mixer.master().to_vec()
}

#[test]
fn there_are_four_units_and_a_fresh_one_is_dry() {
    let mixer = new_mixer();
    assert_eq!(FX_UNITS, 4);
    for unit in 0..FX_UNITS {
        let patch = mixer.unit_fx(unit);
        assert_eq!(patch, FxPatch::default(), "unit {unit} is not fresh");
        assert!(!patch.enabled, "unit {unit} starts switched on");
    }
}

#[test]
fn every_kind_stands_in_a_master_unit_and_off_is_dry() {
    let mut reference_mixer = new_mixer();
    let mut block = tone(FRAMES);
    let reference = render(&mut reference_mixer, &mut block);

    for kind in FxKind::ALL {
        // On: the unit holds this kind and the master carries finite sound.
        let mut mixer = new_mixer();
        mixer.set_unit_fx(
            0,
            FxPatch {
                kind,
                amount: 0.5,
                enabled: true,
            },
        );
        let mut block = tone(FRAMES);
        let out = render(&mut mixer, &mut block);
        assert!(
            out.iter().all(|value| value.is_finite()),
            "{kind:?} wrote a non-finite sample on the master"
        );
        assert!(
            out.iter().any(|value| value.abs() > 0.0),
            "{kind:?} silenced the master"
        );

        // Off: the master is the reference, sample for sample.
        let mut mixer = new_mixer();
        mixer.set_unit_fx(
            0,
            FxPatch {
                kind,
                amount: 0.5,
                enabled: false,
            },
        );
        let mut block = tone(FRAMES);
        let out = render(&mut mixer, &mut block);
        for (index, (heard, dry)) in out.iter().zip(reference.iter()).enumerate() {
            assert!(
                (heard - dry).abs() < 1e-6,
                "{kind:?} is heard while off at sample {index}: {heard} against {dry}"
            );
        }
    }
}

#[test]
fn units_are_independent_of_each_other() {
    // One unit working must not change what another unit says it holds, and two units working must not cancel each
    // other out: a DJ stacking a filter and a delay expects both.
    let mut mixer = new_mixer();
    mixer.set_unit_fx(
        0,
        FxPatch {
            kind: FxKind::Filter,
            amount: 0.8,
            enabled: true,
        },
    );
    mixer.set_unit_fx(
        1,
        FxPatch {
            kind: FxKind::Bitcrusher,
            amount: 0.8,
            enabled: true,
        },
    );
    assert_eq!(mixer.unit_fx(0).kind, FxKind::Filter);
    assert_eq!(mixer.unit_fx(1).kind, FxKind::Bitcrusher);
    assert_eq!(mixer.unit_fx(2), FxPatch::default());

    let mut block = tone(FRAMES);
    let both = render(&mut mixer, &mut block);
    assert!(both.iter().all(|value| value.is_finite()));

    // The same mix with only the first unit working has to differ from both: a second unit that changes nothing is a
    // unit that is not in the path.
    let mut single = new_mixer();
    single.set_unit_fx(
        0,
        FxPatch {
            kind: FxKind::Filter,
            amount: 0.8,
            enabled: true,
        },
    );
    let mut block = tone(FRAMES);
    let one = render(&mut single, &mut block);
    assert!(
        one.iter()
            .zip(both.iter())
            .any(|(a, b)| (a - b).abs() > 1e-4),
        "the second unit did not reach the master"
    );
}
