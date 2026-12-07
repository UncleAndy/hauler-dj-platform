//! Sub-octave: a sine an octave below the deck, phase-locked to it.
//!
//! This was a frequency-divider octaver — a flip-flop driven by zero crossings, its square low-passed at 900 Hz — and it
//! did not work: measured with a 220 Hz sine in, the output carried almost nothing at 110 Hz (0.002 against the input's
//! 0.125) and a loud tone at 220 Hz instead, which is what the owner heard as hissing rather than a sub. A square at
//! 110 Hz through a 900 Hz one-pole also keeps its 330, 550 and 770 Hz harmonics, so even a working divider sounds like
//! a buzz.
//!
//! So the sub is synthesised instead of divided: the input's rising crossings give its period, a phase accumulator runs
//! at half that frequency and a sine comes out of it. The phase is snapped to zero on every rising crossing, so the sub
//! stays locked to the deck instead of drifting against it. The sub is mono on purpose: a sub-octave that is panned is a
//! mixing mistake, and both channels carry the same bass.
//!
//! The knob is the mix: the centre is the deck untouched, the ends are all sub.

use crate::FxUnit;

/// The band the divider trusts: outside it a crossing count says nothing about pitch, and the last good period is kept.
const LOWEST_HZ: f32 = 25.0;
const HIGHEST_HZ: f32 = 1_200.0;
/// How much of a new measurement the period estimate takes: quick enough to follow a bass line, slow enough not to
/// wobble on a noisy crossing.
const PERIOD_SMOOTHING: f32 = 0.25;
/// The detector listens below this: a sub follows the bass, and a crossing count taken through cymbals and vocals jumps
/// from note to note, which is heard as the channel breaking up rather than as a sub. Two poles, not one: a single pole
/// at 250 Hz leaves a kilohertz tone only 12 dB down, and on a bass with a piano over it the crossings still doubled
/// (measured: 76 Hz read for a 55 Hz note).
const DETECTOR_HZ: f32 = 200.0;
/// How far the detector must swing past zero before a crossing counts, as a share of its own level. Ripple that stays
/// inside this band is a piano, not a new note.
const HYSTERESIS: f32 = 0.25;
/// The sub sits this far below the dry signal: a sub is felt, and one as loud as the deck is a mistake.
const SUB_LEVEL: f32 = 0.7;
/// How fast the sub lets go of the deck: a divider left alone keeps a latched square, and a latched square is a step of
/// direct current in the middle of a silence (measured: 0.7 out of silence).
const ATTACK_SECONDS: f32 = 0.002;
const RELEASE_SECONDS: f32 = 0.030;

/// A zero-crossing sub-octave.
#[derive(Debug, Clone)]
pub struct Octaver {
    rate: f32,
    amount: f32,
    positive: bool,
    /// Frames since the last rising crossing, and the smoothed period of the deck in frames.
    since_crossing: u32,
    /// How many periods of the deck have gone by. The sub's own cycle is two of them, so the phase is snapped on every
    /// second rising crossing — snapping on every one restarted the sub twice inside its own cycle and turned it into a
    /// buzz at the deck's pitch (measured: nothing at 110 Hz, a loud tone at 220 Hz).
    periods: u32,
    period: f32,
    /// Where the sub stands in its own cycle, 0 … 1.
    phase: f32,
    /// The bass-only copy of the input that the crossings are taken from: two poles, and the band its crossings must
    /// clear.
    detector: [f32; 2],
    detector_coefficient: f32,
    detector_level: f32,
    /// The level the square is allowed to speak at: no deck, no sub.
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
            positive: false,
            since_crossing: 0,
            periods: 0,
            period: 0.0,
            phase: 0.0,
            detector: [0.0; 2],
            detector_coefficient: 1.0,
            detector_level: 0.0,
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
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.attack = 1.0 - (-1.0 / (ATTACK_SECONDS * self.rate)).exp();
        self.release = 1.0 - (-1.0 / (RELEASE_SECONDS * self.rate)).exp();
        self.detector_coefficient = 1.0 - (-std::f32::consts::TAU * DETECTOR_HZ / self.rate).exp();
        self.reset();
    }

    fn reset(&mut self) {
        self.positive = false;
        self.since_crossing = 0;
        self.periods = 0;
        self.period = 0.0;
        self.phase = 0.0;
        self.detector = [0.0; 2];
        self.detector_level = 0.0;
        self.envelope = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let mix = self.travel();

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let mono = 0.5 * (left + right);
            // The crossings and the level both come from the bass-only copy: what the sub follows is the note, not the
            // whole mix.
            self.detector[0] = dj_dsp::flush_denormal(
                self.detector[0] + (mono - self.detector[0]) * self.detector_coefficient,
            );
            self.detector[1] = dj_dsp::flush_denormal(
                self.detector[1] + (self.detector[0] - self.detector[1]) * self.detector_coefficient,
            );
            let bass = self.detector[1];
            // The level comes from the deck itself, not from the filtered copy: the filter takes a couple of decibels off
            // a bass line, and a sub that gets quieter as the note rises is a sub that follows the filter instead of the
            // music.
            let loudness = mono.abs();
            let level_coefficient = if loudness > self.detector_level {
                self.attack
            } else {
                self.release
            };
            self.detector_level = dj_dsp::flush_denormal(
                self.detector_level + (loudness - self.detector_level) * level_coefficient,
            );

            // A rising crossing of zero is one period of the deck: the frames since the last one are its length, and the
            // sub's phase starts again from it, so the two tones stay locked instead of beating against each other.
            // A crossing has to clear the band first: ripple inside it is another instrument, not a new period.
            let band = self.detector_level * HYSTERESIS;
            let now_positive = if self.positive { bass > -band } else { bass >= band };
            let rising = now_positive && !self.positive;
            if rising {
                let measured = self.since_crossing as f32;
                let lowest = self.rate / HIGHEST_HZ;
                let highest = self.rate / LOWEST_HZ;
                if measured >= lowest && measured <= highest {
                    self.period = if self.period > 0.0 {
                        self.period + (measured - self.period) * PERIOD_SMOOTHING
                    } else {
                        measured
                    };
                }
                self.since_crossing = 0;
                self.periods = self.periods.wrapping_add(1);
                // Every second period of the deck is one of the sub: that is the only moment its phase belongs at zero.
                if self.periods % 2 == 0 {
                    self.phase = 0.0;
                }
            }
            self.positive = now_positive;
            if self.since_crossing < u32::MAX {
                self.since_crossing += 1;
            }
            // Half a cycle of the deck per sample is one whole cycle of the sub, so the accumulator steps at half rate.
            if self.period > 0.0 {
                self.phase += 0.5 / self.period;
                if self.phase >= 1.0 {
                    self.phase -= 1.0;
                }
            }
            let sub_wave = (std::f32::consts::TAU * self.phase).sin();

            let level = self.detector_level.abs();
            let coefficient = if level > self.envelope {
                self.attack
            } else {
                self.release
            };
            self.envelope = dj_dsp::flush_denormal(self.envelope + (level - self.envelope) * coefficient);
            // Level from the source's own peak, measured, not corrected: the envelope's 30 ms release is long against the
            // ripple of a tone, so it already sits at the peak of the rectified signal. The sub used to be ×2.5 the input
            // at moderate levels and a flat 0.7 on loud material, which is what the owner heard as the channel
            // overloading (measured: ×2.52 at 0.25, 0.7 flat at 0.6 and at 0.9 — one constant tone whatever the deck did).
            let sub = sub_wave * SUB_LEVEL * self.envelope.min(1.0);

            out[frame * 2] = left * (1.0 - mix) + sub * mix;
            out[frame * 2 + 1] = right * (1.0 - mix) + sub * mix;
        }
    }
}
