//! The joint itself: two channel faders, one equal-power curve, and the sum that stays the same size.
//!
//! This is the arithmetic the callback runs, block by block: each block sets the end-of-block gain for the two
//! channels and the mixer walks the fader from where the last block left it. A curve that is right in the middle
//! and right at both ends is what makes a joint inaudible as a joint (owner's request, 03.12).

use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, Mixer};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// Two seconds of overlap.
const FADE_FRAMES: u64 = 2 * RATE as u64;
const QUARTER: f32 = std::f32::consts::FRAC_PI_2;

fn strip() -> Mixer {
    let mut mixer = Mixer::new(2);
    mixer.prepare(RATE, BLOCK);
    mixer.set_curve(CrossfaderCurve::ConstantPower);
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

/// Of a flat signal on one channel, the gain the curve asks for at the end of the block that starts at `elapsed`.
fn gain_at(channel: usize, elapsed: u64) -> f32 {
    let mut mixer = strip();
    let end = ((elapsed + BLOCK as u64) as f32 / FADE_FRAMES as f32).clamp(0.0, 1.0);
    mixer.set_fader_software(0, (end * QUARTER).cos());
    mixer.set_fader_software(1, (end * QUARTER).sin());
    let input = vec![1.0f32; BLOCK * 2];
    mixer.begin_block(BLOCK);
    mixer.mix_channel(channel, &input);
    mixer.finish_block();
    // The limiter's lookahead holds the head of the block back: the last sample belongs to this block.
    mixer.master()[(BLOCK - 1) * 2]
}

#[test]
fn the_joint_holds_its_power_from_one_end_to_the_other() {
    // The limiter holds the master down, so the numbers are compared with each other: what must stay put is
    // the sum of the two gains squared — that is what equal power means.
    let reference = {
        let outgoing = gain_at(0, 0);
        let incoming = gain_at(1, 0);
        outgoing * outgoing + incoming * incoming
    };
    let mut worst = 0.0f32;
    let mut elapsed = 0u64;
    while elapsed + BLOCK as u64 <= FADE_FRAMES {
        let outgoing = gain_at(0, elapsed);
        let incoming = gain_at(1, elapsed);
        let power = (outgoing * outgoing + incoming * incoming) / reference;
        worst = worst.max((power - 1.0).abs());
        let share = elapsed as f32 / FADE_FRAMES as f32;
        if (0.49..0.51).contains(&share) {
            assert!(
                (outgoing - incoming).abs() < outgoing.max(incoming) * 0.1,
                "at {share} of the joint the two faders are {outgoing} and {incoming}"
            );
        }
        elapsed += BLOCK as u64;
    }
    assert!(
        worst < 0.02,
        "the two gains squared added up to the same power to within {worst} all the way through"
    );
}

#[test]
fn both_ends_of_the_joint_are_where_they_belong() {
    let opening = gain_at(0, 0);
    assert!(
        opening > 0.5,
        "the joint begins with the outgoing channel open: {opening}"
    );
    let last = FADE_FRAMES - BLOCK as u64;
    let closing = gain_at(0, last);
    assert!(
        closing < opening * 0.1,
        "and ends with it shut: {closing} against {opening} at the start"
    );
    let arriving = gain_at(1, last);
    assert!(
        arriving > opening * 0.9,
        "while the incoming one is open: {arriving} against {opening} at the start"
    );
}
