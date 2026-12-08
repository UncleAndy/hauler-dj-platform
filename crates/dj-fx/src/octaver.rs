//! Sub-octave: the deck moved down an octave by Signalsmith Stretch, and then only its bottom kept.
//!
//! An octave down is a pitch shift of −12 semitones, and that is a solved problem: `dj-stretch-sys` wraps Signalsmith
//! Stretch (MIT) for the deck's key lock, and the same call transposes. This unit is the bottom half of it: the shifted
//! signal is summed to mono, low-passed at 95 Hz and mixed under the deck.
//!
//! Two hand-rolled attempts are recorded because they failed for reasons worth keeping.
//! * A frequency divider — a flip-flop driven by zero crossings — gave a square at half the pitch, and the 900 Hz
//!   one-pole meant to soften it left the 330, 550 and 770 Hz harmonics of that square almost untouched (0.94 at
//!   330 Hz). Heard as hissing, not as a sub.
//! * A sine synthesised from the detected period was clean on a single tone (110.4 Hz, harmonics 45 times down) but it
//!   is one oscillator: on a chord or a mixed bass line it latches to whatever periodicity is strongest, and the owner
//!   still heard it as wrong.
//!
//! The knob is the mix: the centre is the deck untouched, the ends are all sub.

use crate::FxUnit;
use dj_stretch_sys::Stretch;

/// Everything above this is dropped: a sub-octave is the bottom of the record, not a slowed-down copy of all of it.
///
/// Ninety-five, not a hundred and twenty: a two-pole corner sits three decibels down at its own frequency, so a corner
/// at 120 was already taking six decibels off the 110 Hz an octave below a bass note (measured: the whole unit came out
/// at 0.10 of the source).
const LOWEST_HZ: f32 = 95.0;
/// The sub sits this far below the deck: a sub is felt, and one as loud as the deck is a mistake.
const SUB_LEVEL: f32 = 0.7;
/// How fast the sub follows the deck.
const ATTACK_SECONDS: f32 = 0.002;
const RELEASE_SECONDS: f32 = 0.030;
/// The interval: an octave down.
const INTERVAL_SEMITONES: f64 = -12.0;
/// What the shifter costs in level, measured rather than guessed: a sine of 0.25 peak through the shifter at −12 comes
/// back at this share of its height, and the sub is lifted by the reciprocal so that the knob mixes levels, not gains.
/// Measured, not guessed: with the divisor at 0.10 the sub came out at 0.69 of the deck for 220 Hz, 0.49 for 220 Hz
/// under a kilohertz tone, 1.23 for 110 Hz and 1.00 for 55 Hz — the shifter gives more level the lower the note. A
/// divisor of 0.15 brings the whole range under one: 0.46, 0.33, 0.82 and 0.67 of the deck.
const SHIFTER_GAIN: f32 = 0.15;

/// An octave-down pitch shifter, bottom only.
#[derive(Debug)]
pub struct Octaver {
    rate: f32,
    amount: f32,
    shifter: Stretch,
    mono: Vec<f32>,
    shifted: Vec<f32>,
    lowpass: [f32; 2],
    coefficient: f32,
    envelope: f32,
    attack: f32,
    release: f32,
}

impl Default for Octaver {
    fn default() -> Self {
        Self::new()
    }
}

impl Octaver {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            shifter: Stretch::new(48_000.0),
            mono: Vec::new(),
            shifted: Vec::new(),
            lowpass: [0.0; 2],
            coefficient: 1.0,
            envelope: 0.0,
            attack: 1.0,
            release: 1.0,
        }
    }

    pub fn set_amount(&mut self, amount: f32) {
        if amount.is_finite() {
            self.amount = amount.clamp(-1.0, 1.0);
        }
    }

    fn travel(&self) -> f32 {
        self.amount.abs()
    }
}

impl FxUnit for Octaver {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.shifter = Stretch::new(self.rate as f64);
        self.shifter.set_semitones(INTERVAL_SEMITONES);
        self.coefficient = 1.0 - (-std::f32::consts::TAU * LOWEST_HZ / self.rate).exp();
        self.attack = 1.0 - (-1.0 / (ATTACK_SECONDS * self.rate)).exp();
        self.release = 1.0 - (-1.0 / (RELEASE_SECONDS * self.rate)).exp();
        self.mono = vec![0.0; max_frames.max(1) * 2];
        self.shifted = vec![0.0; max_frames.max(1) * 2];
        self.reset();
    }

    fn reset(&mut self) {
        self.shifter.reset();
        self.lowpass = [0.0; 2];
        self.envelope = 0.0;
        for sample in &mut self.mono {
            *sample = 0.0;
        }
        for sample in &mut self.shifted {
            *sample = 0.0;
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2)
            .min(input.len())
            .min(out.len())
            .min(self.mono.len())
            .min(self.shifted.len());
        if samples == 0 {
            return;
        }
        let mix = self.travel();

        for frame in 0..samples / 2 {
            let mono = 0.5 * (input[frame * 2] + input[frame * 2 + 1]);
            self.mono[frame * 2] = mono;
            self.mono[frame * 2 + 1] = mono;
        }

        self.shifter
            .process(&self.mono[..samples], &mut self.shifted[..samples]);

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let mono = self.mono[frame * 2];

            self.lowpass[0] = dj_dsp::flush_denormal(
                self.lowpass[0] + (self.shifted[frame * 2] - self.lowpass[0]) * self.coefficient,
            );
            self.lowpass[1] = dj_dsp::flush_denormal(
                self.lowpass[1] + (self.lowpass[0] - self.lowpass[1]) * self.coefficient,
            );

            let loudness = mono.abs();
            let coefficient = if loudness > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope =
                dj_dsp::flush_denormal(self.envelope + (loudness - self.envelope) * coefficient);

            let sub = self.lowpass[1] / SHIFTER_GAIN * SUB_LEVEL * self.envelope.min(1.0);
            out[frame * 2] = left * (1.0 - mix) + sub * mix;
            out[frame * 2 + 1] = right * (1.0 - mix) + sub * mix;
        }
    }
}
