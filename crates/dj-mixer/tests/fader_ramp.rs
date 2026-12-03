//! A channel fader that moves between blocks does not step in the sound.
//!
//! The playlist player writes the faders of two channels while the sound runs (owner's request, 03.12). A fade
//! that arrived once per block would step the gain at every boundary — a hundred and ninety steps a second at
//! 48 kHz — and a step in gain is a click. The fader rides the block, frame by frame, exactly as the
//! crossfader already did.
//!
//! The master carries the limiter's lookahead, so the first samples of a block hold the *previous* block's
//! sound; every measurement here skips that head and reads the steady part.

use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, Mixer};

const FRAMES: usize = 2048;
const RATE: u32 = 48_000;
/// Samples the master path delays the sound by; nothing at a block's head belongs to that block.
const LOOKAHEAD: usize = 512;

fn mixer(fader: f32) -> Mixer {
    let mut mixer = Mixer::new(2);
    mixer.prepare(RATE, FRAMES);
    mixer.set_curve(CrossfaderCurve::ConstantPower);
    // The crossfader sits at this channel's side, so the master carries this channel and nothing else.
    mixer.set_crossfader(0.0);
    mixer.set_channel(
        0,
        ChannelSettings {
            trim_db: 0.0,
            fader,
            assign: CrossAssign::A,
            cue: false,
        },
    );
    mixer
}

fn set_fader(mixer: &mut Mixer, fader: f32) {
    mixer.set_channel(
        0,
        ChannelSettings {
            trim_db: 0.0,
            fader,
            assign: CrossAssign::A,
            cue: false,
        },
    );
}

/// One block of a flat signal: out of the master, the value is the strip's gain.
fn block(mixer: &mut Mixer) -> Vec<f32> {
    let input = vec![1.0f32; FRAMES * 2];
    mixer.begin_block(FRAMES);
    mixer.mix_channel(0, &input);
    mixer.finish_block();
    mixer.master()[..FRAMES * 2].to_vec()
}

fn left(block: &[f32]) -> Vec<f32> {
    block.chunks(2).map(|pair| pair[0]).collect()
}

#[test]
fn a_fade_from_block_to_block_has_no_step() {
    let mut mixer = mixer(1.0);
    let settled = left(&block(&mut mixer));
    let open = settled[LOOKAHEAD];
    assert!(open > 0.5, "the channel is audible before the fade: {open}");

    // The next block arrives with the fader thrown to silence: the gain must walk down.
    set_fader(&mut mixer, 0.0);
    let fading = left(&block(&mut mixer));
    let mut biggest = 0.0f32;
    for pair in fading[LOOKAHEAD..].windows(2) {
        biggest = biggest.max((pair[1] - pair[0]).abs());
    }
    assert!(
        biggest <= 1.0 / FRAMES as f32 * 1.05,
        "the largest step between two samples was {biggest}; a block may only walk one {FRAMES}th of the way \
         at a time"
    );
    // The joint is the point: no sample may leave the block where the last one of the block before stood.
    assert!(
        (fading[0] - settled[FRAMES - 1]).abs() < 0.02,
        "the block boundary is a step: {} after {}",
        fading[0],
        settled[FRAMES - 1]
    );

    // And the block after it holds silence, from the first sample that belongs to it.
    let quiet = left(&block(&mut mixer));
    let tail = quiet[FRAMES - 8];
    assert!(
        tail.abs() < open * 0.01,
        "a closed fader is silence: the tail reads {tail}, and the open channel read {open}"
    );
}

#[test]
fn a_fader_that_does_not_move_costs_nothing() {
    let mut mixer = mixer(0.5);
    let _ = block(&mut mixer);
    let first = left(&block(&mut mixer));
    let second = left(&block(&mut mixer));
    assert_eq!(
        &first[LOOKAHEAD..],
        &second[LOOKAHEAD..],
        "a still fader is the same gain in every block"
    );
    assert!((second[LOOKAHEAD] - 0.5).abs() < 1e-3);
}
