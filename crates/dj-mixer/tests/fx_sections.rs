//! Global sections: two buses of four slots, applied in parallel (owner's decision, 06.12).
//!
//! The mixer is the witness. A channel that sends is heard through the section; a channel that does not send is not; a
//! disabled section changes nothing; and two slots carrying the same effect give exactly twice the contribution of one,
//! which is the whole difference between parallel and serial slots.

use dj_domain::{FxKind, FxPatch};
use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, MasterProcessing, Mixer};

const FRAMES: usize = 256;
const RATE: u32 = 48_000;
const BLOCKS: usize = 8;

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

fn silent(frames: usize) -> Vec<f32> {
    vec![0.0; frames * 2]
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

/// An effect heard immediately: the routing is what these tests measure, and a delay would hide it behind its own
/// length (the first echo of half a beat arrives after forty-seven blocks of two hundred and fifty-six frames).
fn colour(enabled: bool) -> FxPatch {
    FxPatch {
        kind: FxKind::Filter,
        amount: 0.8,
        enabled,
    }
}

/// A delay, for the one test that is about the tail outliving the channel that fed it.
fn echo(enabled: bool) -> FxPatch {
    FxPatch {
        kind: FxKind::Echo,
        amount: 0.8,
        enabled,
    }
}

/// Render the same material through the mixer for a few blocks and return the master, block by block.
fn render(mixer: &mut Mixer, left: &[f32], right: &[f32]) -> Vec<Vec<f32>> {
    let mut out = Vec::with_capacity(BLOCKS);
    for _ in 0..BLOCKS {
        mixer.begin_block(FRAMES);
        mixer.mix_channel(0, left);
        mixer.mix_channel(1, right);
        mixer.finish_block();
        out.push(mixer.master().to_vec());
    }
    out
}

fn energy(blocks: &[Vec<f32>], other: &[Vec<f32>]) -> f32 {
    let mut sum = 0.0f32;
    for (block, reference) in blocks.iter().zip(other.iter()) {
        for (sample, base) in block.iter().zip(reference.iter()) {
            let difference = sample - base;
            sum += difference * difference;
        }
    }
    sum.sqrt()
}

#[test]
fn a_channel_that_sends_is_heard_through_the_section_and_one_that_does_not_is_not() {
    let material = tone(220.0, FRAMES);
    let nothing = silent(FRAMES);

    let mut baseline = new_mixer();
    let plain = render(&mut baseline, &material, &nothing);

    // Channel 0 sends to the left section, whose first slot holds an echo.
    let mut sending = new_mixer();
    sending.set_channel_send(0, 0, 1.0);
    sending.set_section_slot(0, 0, colour(true));
    let heard = render(&mut sending, &material, &nothing);
    assert!(
        energy(&heard, &plain) > 1.0e-3,
        "the section added nothing to the master"
    );

    // Channel 1 sends instead: its material is silence, so the section must add nothing.
    let mut other_side = new_mixer();
    other_side.set_channel_send(1, 0, 1.0);
    other_side.set_section_slot(0, 0, colour(true));
    let unheard = render(&mut other_side, &material, &nothing);
    assert!(
        energy(&unheard, &plain) < 1.0e-6,
        "the section was fed by a channel that does not send to it"
    );
}

#[test]
fn both_sends_carry_the_channel_into_both_sections() {
    let material = tone(220.0, FRAMES);
    let nothing = silent(FRAMES);

    let mut baseline = new_mixer();
    let plain = render(&mut baseline, &material, &nothing);

    let mut left_only = new_mixer();
    left_only.set_channel_send(0, 0, 1.0);
    left_only.set_section_slot(0, 0, colour(true));
    let left = render(&mut left_only, &material, &nothing);

    let mut both = new_mixer();
    both.set_channel_send(0, 0, 1.0);
    both.set_channel_send(0, 1, 1.0);
    both.set_section_slot(0, 0, colour(true));
    both.set_section_slot(1, 0, colour(true));
    let all = render(&mut both, &material, &nothing);

    let one = energy(&left, &plain);
    let two = energy(&all, &plain);
    assert!(
        two > one * 1.5,
        "two sections added {two} against one section's {one} — the second send is not reaching it"
    );
}

#[test]
fn a_disabled_section_changes_nothing() {
    let material = tone(220.0, FRAMES);
    let nothing = silent(FRAMES);

    let mut baseline = new_mixer();
    let plain = render(&mut baseline, &material, &nothing);

    let mut quiet = new_mixer();
    quiet.set_channel_send(0, 0, 1.0);
    quiet.set_section_slot(0, 0, colour(false));
    let heard = render(&mut quiet, &material, &nothing);
    assert!(
        energy(&heard, &plain) == 0.0,
        "a switched-off slot changed the master"
    );
}

#[test]
fn slots_are_parallel_so_the_same_effect_twice_is_twice_the_contribution() {
    let material = tone(220.0, FRAMES);
    let nothing = silent(FRAMES);

    let mut baseline = new_mixer();
    let plain = render(&mut baseline, &material, &nothing);

    let mut one = new_mixer();
    one.set_channel_send(0, 0, 1.0);
    one.set_section_slot(0, 0, colour(true));
    let single = render(&mut one, &material, &nothing);

    let mut two = new_mixer();
    two.set_channel_send(0, 0, 1.0);
    two.set_section_slot(0, 0, colour(true));
    two.set_section_slot(0, 1, colour(true));
    let double = render(&mut two, &material, &nothing);

    // Serial slots would multiply the effects instead of adding them, and the ratio would not be two.
    let one_block = energy(&single, &plain);
    let two_block = energy(&double, &plain);
    assert!(
        (two_block / one_block.max(1.0e-9) - 2.0).abs() < 0.1,
        "two slots of the same effect gave {two_block} against one slot's {one_block} — not a parallel sum"
    );

    // And where the effect stands inside the section does not matter.
    let mut elsewhere = new_mixer();
    elsewhere.set_channel_send(0, 0, 1.0);
    elsewhere.set_section_slot(0, 3, colour(true));
    let moved = render(&mut elsewhere, &material, &nothing);
    assert!(
        energy(&moved, &single) < 1.0e-6,
        "the same effect in another slot gave a different result — the slots are not independent"
    );
}

#[test]
fn four_bypassed_slots_do_not_multiply_the_dry_signal() {
    let material = tone(220.0, FRAMES);
    let nothing = silent(FRAMES);

    let mut baseline = new_mixer();
    let plain = render(&mut baseline, &material, &nothing);

    let mut bypass = new_mixer();
    bypass.set_channel_send(0, 0, 1.0);
    for slot in 0..4 {
        // The centre of the knob is the deck's own signal: a slot at the centre is dry, and four dry slots must add up
        // to nothing rather than four copies of the dry channel.
        bypass.set_section_slot(
            0,
            slot,
            FxPatch {
                kind: FxKind::Filter,
                amount: 0.0,
                enabled: true,
            },
        );
    }
    let heard = render(&mut bypass, &material, &nothing);
    assert!(
        energy(&heard, &plain) < 1.0e-6,
        "four dry slots added the dry signal back into the mix"
    );
}

#[test]
fn a_section_never_touches_a_channel_that_does_not_send() {
    let left = silent(FRAMES);
    let right = tone(330.0, FRAMES);

    let mut baseline = new_mixer();
    let plain = render(&mut baseline, &left, &right);

    let mut sending = new_mixer();
    sending.set_channel_send(0, 0, 1.0);
    sending.set_section_slot(0, 0, colour(true));
    let heard = render(&mut sending, &left, &right);
    assert!(
        energy(&heard, &plain) < 1.0e-6,
        "a channel with no send was coloured by the section"
    );
}
