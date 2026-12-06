//! Wave 2 of the catalogue: the five filters, measured by what they let through rather than by what they look like.
//!
//! A filter's promise is a shape, so the tests here measure shapes: the band-pass must favour its own centre over a
//! frequency far from it, the isolator must take a band away and leave the rest, and the tilt must swap which end of the
//! spectrum wins when the knob crosses the middle.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use dj_fx::{BandPass, ChannelEqUnit, Comb, FxUnit, IsolatorUnit, Tilt};

const RATE: f32 = 48_000.0;
const FRAMES: usize = 4_096;

trait Controlled: FxUnit {
    fn knob(&mut self, amount: f32);
}

macro_rules! controlled {
    ($kind:ty) => {
        impl Controlled for $kind {
            fn knob(&mut self, amount: f32) {
                self.set_amount(amount);
            }
        }
    };
}

controlled!(BandPass);
controlled!(Comb);
controlled!(Tilt);
controlled!(ChannelEqUnit);
controlled!(IsolatorUnit);

fn sine(hz: f32, frames: usize) -> Vec<f32> {
    let mut block = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let value = (std::f32::consts::TAU * hz * frame as f32 / RATE).sin() * 0.25;
        block.push(value);
        block.push(value);
    }
    block
}

fn silent(frames: usize) -> Vec<f32> {
    vec![0.0; frames * 2]
}

fn process(unit: &mut dyn FxUnit, input: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; input.len()];
    unit.process(input, &mut out, input.len() / 2);
    out
}

/// The level the effect settled at: the last half of the block, away from the switch-on ramp.
fn settled_rms(block: &[f32]) -> f32 {
    let start = block.len() / 2;
    let mut sum = 0.0f32;
    for sample in &block[start..] {
        sum += sample * sample;
    }
    (sum / (block.len() - start) as f32).sqrt()
}

#[test]
fn silence_in_is_silence_out() {
    let units: Vec<(&str, Box<dyn Controlled>)> = vec![
        ("band-pass", Box::new(BandPass::new())),
        ("comb", Box::new(Comb::new())),
        ("tilt", Box::new(Tilt::new())),
        ("channel eq", Box::new(ChannelEqUnit::new())),
        ("isolator", Box::new(IsolatorUnit::new())),
    ];
    for (name, mut unit) in units {
        unit.prepare(RATE, FRAMES);
        unit.knob(1.0);
        let heard = process(unit.as_mut(), &silent(FRAMES));
        assert!(
            heard.iter().all(|sample| *sample == 0.0),
            "{name} made sound out of silence"
        );
    }
}

#[test]
fn a_band_pass_favours_its_own_centre() {
    // With the knob fully down the band sits low; a tone at that corner must survive better than one six octaves up.
    let mut unit = BandPass::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(-1.0);
    let low = settled_rms(&process(&mut unit, &sine(180.0, FRAMES)));
    unit.reset();
    let high = settled_rms(&process(&mut unit, &sine(7_000.0, FRAMES)));
    assert!(
        low > high * 3.0,
        "the band-pass let {high} through at 7 kHz against {low} at 180 Hz — it is not filtering"
    );
}

#[test]
fn the_isolator_takes_a_band_away_and_leaves_the_rest() {
    let mut unit = IsolatorUnit::new();
    unit.prepare(RATE, FRAMES);
    // Knob fully down: the lows are killed.
    unit.set_amount(-1.0);
    // The gain is smoothed over a block, so the measurement is taken after a few of them.
    let mut low = 0.0;
    let mut high = 0.0;
    for _ in 0..8 {
        low = settled_rms(&process(&mut unit, &sine(60.0, FRAMES)));
        high = settled_rms(&process(&mut unit, &sine(2_500.0, FRAMES)));
    }
    assert!(
        low < high * 0.25,
        "the kill left {low} of the bass against {high} of the rest"
    );
}

#[test]
fn the_tilt_swaps_which_end_wins() {
    let mut unit = Tilt::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(1.0);
    let mut brighter_low = 0.0;
    let mut brighter_high = 0.0;
    for _ in 0..6 {
        brighter_low = settled_rms(&process(&mut unit, &sine(80.0, FRAMES)));
        brighter_high = settled_rms(&process(&mut unit, &sine(9_000.0, FRAMES)));
    }
    assert!(
        brighter_high > brighter_low,
        "a tilt up did not favour the top: {brighter_high} against {brighter_low}"
    );

    let mut unit = Tilt::new();
    unit.prepare(RATE, FRAMES);
    unit.set_amount(-1.0);
    let mut darker_low = 0.0;
    let mut darker_high = 0.0;
    for _ in 0..6 {
        darker_low = settled_rms(&process(&mut unit, &sine(80.0, FRAMES)));
        darker_high = settled_rms(&process(&mut unit, &sine(9_000.0, FRAMES)));
    }
    assert!(
        darker_low > darker_high,
        "a tilt down did not favour the bottom: {darker_low} against {darker_high}"
    );
}
