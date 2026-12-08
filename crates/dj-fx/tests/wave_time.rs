//! Wave 1 of the effect catalogue: the five time-and-echo effects, measured rather than described.
//!
//! Each new kind has to pass the same claims the older ones do (DJP-FX-004): silence in is silence out, a signal in is
//! finite signal out, and the effect actually does something to it. What is *not* asserted here is a sound: the shape of
//! a ping-pong pattern is a matter for ears and for the reference inventory, and a test that pinned it would turn a
//! wrong-sounding delay into a passing one.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_fx::{BeatDelay, FilteredDelay, FxUnit, PingPong, StutterGate, Tape};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 512;

/// The knob and the beat, reachable through the trait: the effects expose them as their own methods, and the tests
/// need one door for all five.
trait Controlled: FxUnit {
    fn control(&mut self, amount: f32, beat: f32);
}

macro_rules! controlled {
    ($kind:ty) => {
        impl Controlled for $kind {
            fn control(&mut self, amount: f32, beat: f32) {
                self.set_amount(amount);
                self.set_beat(beat);
            }
        }
    };
}

controlled!(PingPong);
controlled!(Tape);
controlled!(FilteredDelay);
controlled!(BeatDelay);
controlled!(StutterGate);

fn silence(frames: usize) -> Vec<f32> {
    vec![0.0; frames * 2]
}

/// A one-frame click: short enough that any answer must come from the effect, not from the dry signal.
fn click(frames: usize) -> Vec<f32> {
    let mut block = vec![0.0f32; frames * 2];
    block[0] = 0.5;
    block[1] = -0.5;
    block
}

fn process(unit: &mut dyn FxUnit, input: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; input.len()];
    unit.process(input, &mut out, input.len() / 2);
    out
}

fn loudest(block: &[f32]) -> f32 {
    block
        .iter()
        .fold(0.0f32, |held, sample| held.max(sample.abs()))
}

fn units() -> Vec<(&'static str, Box<dyn Controlled>)> {
    vec![
        ("ping-pong", Box::new(PingPong::new())),
        ("tape", Box::new(Tape::new())),
        ("filtered", Box::new(FilteredDelay::new())),
        ("beat delay", Box::new(BeatDelay::new())),
        ("stutter gate", Box::new(StutterGate::new())),
    ]
}

#[test]
fn silence_in_is_silence_out() {
    for (name, unit) in units().iter_mut() {
        unit.prepare(RATE, FRAMES);
        unit.control(1.0, 0.5);
        let mut heard = 0.0f32;
        for _ in 0..8 {
            heard = heard.max(loudest(&process(unit.as_mut(), &silence(FRAMES))));
        }
        assert!(heard == 0.0, "{name} made sound out of silence: {heard}");
    }
}

#[test]
fn a_click_comes_back_finite_and_audible() {
    for (name, unit) in units().iter_mut() {
        unit.prepare(RATE, FRAMES);
        unit.control(0.9, 0.5);
        unit.engage(true);
        let mut heard = 0.0f32;
        let mut finite = true;
        for _ in 0..64 {
            let block = process(unit.as_mut(), &click(FRAMES));
            finite &= block.iter().all(|sample| sample.is_finite());
            heard = heard.max(loudest(&block));
        }
        assert!(finite, "{name} wrote a non-finite sample");
        assert!(heard > 0.05, "{name} did not answer a click: {heard}");
    }
}

#[test]
fn a_reset_forgets_the_tail() {
    // Switching away and back must not replay a tail from a minute ago: that is what `reset` is for, and every kind
    // that owns a line has to honour it.
    for (name, unit) in units().iter_mut() {
        unit.prepare(RATE, FRAMES);
        unit.control(1.0, 0.5);
        for _ in 0..4 {
            let _ = process(unit.as_mut(), &click(FRAMES));
        }
        unit.reset();
        let after = process(unit.as_mut(), &silence(FRAMES));
        assert!(
            loudest(&after) == 0.0,
            "{name} kept a tail after a reset: {}",
            loudest(&after)
        );
    }
}

#[test]
fn the_knob_does_not_run_away() {
    // Feedback at the far end of the knob must stay under control: a delay that grows without a bound is not an
    // effect, it is a fault. The tail is measured over a second of silence after the input stops.
    for (name, unit) in units().iter_mut() {
        unit.prepare(RATE, FRAMES);
        unit.control(1.0, 0.25);
        unit.engage(true);
        for _ in 0..32 {
            let _ = process(unit.as_mut(), &click(FRAMES));
        }
        let mut tail = 0.0f32;
        for _ in 0..96 {
            tail = tail.max(loudest(&process(unit.as_mut(), &silence(FRAMES))));
        }
        assert!(
            tail < 4.0,
            "{name} rang away into {tail} — the feedback is not bounded"
        );
    }
}
