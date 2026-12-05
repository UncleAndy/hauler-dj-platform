//! Every effect of the catalogue is installable on a deck (owner's requirement, 05.12).
//!
//! The deck's slot is the same strip the mixer already has, so a new kind needs no new surface — but it has to *work*
//! there, and «off» has to mean the same block a deck without any effect produces, for every kind, not only for the
//! seven that existed when the slot was written. The test walks `FxKind::ALL`, so a kind added to the catalogue cannot
//! skip the deck: either it stands in the slot and passes both claims, or the gate stays red.
//!
//! «Off» is compared with a render of the same mixer that never had an effect, not with the buffer handed in: the strip
//! has its own timing, and a promise measured against the wrong reference measures the wrong thing.

use dj_domain::{FxKind, FxPatch};
use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, Mixer};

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
    let mut mixer = Mixer::new(2);
    mixer.prepare(RATE, FRAMES);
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
    mixer.process_fx(0, block, FRAMES);
    mixer.mix_channel(0, block);
    mixer.finish_block();
    mixer.master().to_vec()
}

/// What the same strip writes with no effect in it at all: the reference «off» is measured against.
fn reference() -> Vec<f32> {
    let mut mixer = new_mixer();
    let mut block = tone(FRAMES);
    render(&mut mixer, &mut block)
}

#[test]
fn every_kind_stands_in_the_deck_slot_and_off_is_off() {
    let reference = reference();

    for kind in FxKind::ALL {
        // On: the slot holds this kind and writes samples a room could hear — finite, and not silence.
        let mut mixer = new_mixer();
        mixer.set_deck_fx(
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
            "{kind:?} wrote a non-finite sample on the deck"
        );
        assert!(
            out.iter().any(|value| value.abs() > 0.0),
            "{kind:?} silenced the deck"
        );

        // Off from the first block: the strip writes exactly what it writes with no effect at all.
        let mut mixer = new_mixer();
        mixer.set_deck_fx(
            0,
            FxPatch {
                kind,
                amount: 0.5,
                enabled: false,
            },
        );
        let mut block = tone(FRAMES);
        let out = render(&mut mixer, &mut block);
        assert_eq!(out.len(), reference.len());
        for (index, (heard, dry)) in out.iter().zip(reference.iter()).enumerate() {
            assert!(
                (heard - dry).abs() < 1e-6,
                "{kind:?} is audible while off at sample {index}: {heard} against {dry}"
            );
        }
    }
}

#[test]
fn the_slot_can_be_reloaded_with_another_kind_between_blocks() {
    // A DJ scrolls through the kinds with the switch on; that is one slot changing its occupant, not a new slot. The
    // fade is the slot's business — what is measured here is that every occupant writes a finite block while being
    // switched to, and that the strip survives a pass through the whole catalogue and back.
    let mut mixer = new_mixer();
    for kind in FxKind::ALL
        .iter()
        .copied()
        .chain(FxKind::ALL.iter().copied())
    {
        mixer.set_deck_fx(
            0,
            FxPatch {
                kind,
                amount: 0.25,
                enabled: true,
            },
        );
        let mut block = tone(FRAMES);
        let out = render(&mut mixer, &mut block);
        assert!(
            out.iter().all(|value| value.is_finite()),
            "{kind:?} wrote a non-finite sample while being switched to"
        );
    }
}

#[test]
fn a_kind_switched_off_returns_the_block_to_the_deck() {
    // On, then off: the slot fades out over 20 ms, and after that the block must be the deck's own again. Measured on
    // the channel block — what the slot promises — and not on the master bus, which has a limiter with a lookahead of
    // its own and would shift the comparison by its latency.
    for kind in FxKind::ALL {
        let mut mixer = new_mixer();
        mixer.set_deck_fx(
            0,
            FxPatch {
                kind,
                amount: 1.0,
                enabled: true,
            },
        );
        let mut block = tone(FRAMES);
        mixer.process_fx(0, &mut block, FRAMES);

        mixer.set_deck_fx(
            0,
            FxPatch {
                kind,
                amount: 1.0,
                enabled: false,
            },
        );
        // The switch fades for 20 ms; a block is 5.3 ms, so six blocks are past the fade.
        for _ in 0..6 {
            let mut settling = tone(FRAMES);
            mixer.process_fx(0, &mut settling, FRAMES);
        }

        let dry = tone(FRAMES);
        let mut block = dry.clone();
        mixer.process_fx(0, &mut block, FRAMES);
        for (index, (heard, deck)) in block.iter().zip(dry.iter()).enumerate() {
            assert!(
                (heard - deck).abs() < 1e-6,
                "{kind:?} left the block changed after being switched off at sample {index}: {heard} against {deck}"
            );
        }
    }
}
