//! A hand takes a channel fader only by coming close to where the strip stands.
//!
//! The rule is the owner's (03.12): one percent of the fader's travel takes it when the hand arrives from
//! elsewhere, five percent right after the hand was already driving — and anything the mix itself writes
//! (the playlist player's fade) makes the hand let go, or the next little move would pull the fader back to a
//! position the DJ left minutes ago.

use dj_mixer::faders::FaderBank;
use dj_mixer::{ChannelSettings, CrossAssign, Mixer};

const RATE: u32 = 48_000;

fn bank(software: f32) -> FaderBank {
    let mut bank = FaderBank::new(1, RATE);
    bank.adopt(0, software);
    // `new` starts attached: a strip that was never moved behind the DJ's back belongs to the hand. A pickup
    // is what happens after something else took it, so the tests start from a released fader.
    bank.set_software(0, software);
    bank
}

#[test]
fn a_hand_that_is_far_away_does_not_take_the_fader() {
    let mut faders = bank(1.0);
    assert!(!faders.attached(0));
    assert!(
        !faders.hardware_moved(0, 0.5, 0),
        "halfway down is not a grab"
    );
    assert_eq!(faders.software(0), 1.0, "the mix keeps the level it had");
    assert_eq!(
        faders.hardware(0),
        0.5,
        "but the hand's position is remembered for the mark"
    );

    assert!(
        faders.hardware_moved(0, 0.995, 1),
        "within one step it grabs"
    );
    assert_eq!(faders.software(0), 0.995);
    assert!(faders.attached(0));

    // Once grabbed, the hand drives it: no radius is looked at again.
    assert!(faders.hardware_moved(0, 0.2, 2));
    assert_eq!(faders.software(0), 0.2);
}

#[test]
fn a_fader_that_was_just_under_the_hand_takes_a_fast_move() {
    let mut faders = FaderBank::new(1, RATE);
    faders.adopt(0, 0.5);
    assert!(
        faders.hardware_moved(0, 0.505, 0),
        "the hand takes the fader it already had"
    );
    faders.set_software(0, 0.5);
    assert!(!faders.attached(0));

    // A second later the hand comes back four percent away: the wider radius remembers who was here.
    assert!(
        faders.hardware_moved(0, 0.54, RATE as u64),
        "within five percent after recent control"
    );
    assert_eq!(faders.software(0), 0.54);
    faders.set_software(0, 0.54);

    // Three seconds later the window has passed and the radius is a percent again.
    assert!(
        !faders.hardware_moved(0, 0.70, 3 * RATE as u64),
        "fifteen percent away is not a grab"
    );
    assert_eq!(faders.software(0), 0.54);
}

#[test]
fn a_non_hand_writer_releases_the_fader() {
    let mut faders = FaderBank::new(1, RATE);
    faders.adopt(0, 1.0);
    assert!(faders.hardware_moved(0, 1.0, 0), "the hand took it");
    faders.set_software(0, 0.3);
    assert!(!faders.attached(0), "the mix moved it, so the hand let go");
    assert!(
        !faders.hardware_moved(0, 0.9, 10),
        "the hand must not pull it back"
    );
    assert_eq!(faders.software(0), 0.3);
}

#[test]
fn the_strip_follows_only_when_the_hand_has_taken_it() {
    let mut mixer = Mixer::new(2);
    mixer.prepare(RATE, 256);
    mixer.set_channel(
        0,
        ChannelSettings {
            trim_db: 0.0,
            fader: 1.0,
            assign: CrossAssign::A,
            cue: false,
        },
    );
    // Something takes the fader away from the hand — the player's fade, in the end.
    mixer.set_fader_software(0, 1.0);
    assert!(
        !mixer.fader_hand_moved(0, 0.3, 0),
        "a hand arriving from far away does not take it"
    );
    assert_eq!(mixer.channel(0).map(|strip| strip.fader), Some(1.0));
    assert!(!mixer.fader_attached(0));
    assert!(
        (mixer.fader_hardware(0) - 0.3).abs() < 1e-6,
        "the mark knows where the hand is"
    );

    assert!(mixer.fader_hand_moved(0, 0.995, 1));
    assert_eq!(mixer.channel(0).map(|strip| strip.fader), Some(0.995));
    assert!(mixer.fader_attached(0));
}
