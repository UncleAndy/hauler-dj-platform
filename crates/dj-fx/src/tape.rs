//! Tape: a delay that is not perfect on purpose — the repeats drift, saturate and lose their top.
//!
//! The three faults are the effect (Zölzer, *DAFX*, tape-delay models): wow is a slow drift of the read pointer
//! (0.4 Hz, about two and a half milliseconds), flutter is a fast, shallow one (6 Hz, a quarter of a millisecond), and
//! the feedback path soft-clips and loses its highs. The read is fractional — a tape head between two samples — so the
//! line is interpolated rather than stepped; a stepped pointer would click where the tape should wobble.

use crate::FxUnit;
use crate::delay::DelayLine;
use crate::smooth::OnePole;

const BUFFER_SECONDS: f32 = 2.0;
const DEFAULT_BEAT: f32 = 0.5;
const SHORT_BEAT_SHARE: f32 = 0.25;
const LONG_BEAT_SHARE: f32 = 0.5;
const FEEDBACK_FROM: f32 = 0.15;
const FEEDBACK_TO: f32 = 0.55;
/// Wow: depth in seconds and the rate of the drift.
const WOW_SECONDS: f32 = 0.0025;
const WOW_HZ: f32 = 0.4;
/// Flutter: a fast, shallow wobble on top of the wow.
const FLUTTER_SECONDS: f32 = 0.00025;
const FLUTTER_HZ: f32 = 6.0;
/// Where the repeats stop keeping their top end.
const DAMP_HZ: f32 = 3_500.0;
/// How hard the feedback path is pushed before it clips.
const SATURATION: f32 = 1.8;

/// A delay with the imperfections of tape.
#[derive(Debug, Clone)]
pub struct Tape {
    rate: f32,
    amount: f32,
    beat: f32,
    delay: DelayLine,
    damp: [OnePole; 2],
    wet: f32,
    feedback: f32,
    wow_phase: f32,
    flutter_phase: f32,
}

impl Default for Tape {
    fn default() -> Self {
        Self::new()
    }
}

impl Tape {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            delay: DelayLine::with_capacity(1),
            damp: [OnePole::new(), OnePole::new()],
            wet: 0.0,
            feedback: FEEDBACK_FROM,
            wow_phase: 0.0,
            flutter_phase: 0.0,
        }
    }

    pub fn set_amount(&mut self, amount: f32) {
        if amount.is_finite() {
            self.amount = amount.clamp(-1.0, 1.0);
        }
    }

    pub fn set_beat(&mut self, seconds_per_beat: f32) {
        if seconds_per_beat.is_finite() && seconds_per_beat > 0.0 {
            self.beat = seconds_per_beat;
        }
    }

    fn travel(&self) -> f32 {
        self.amount.abs()
    }

    fn base_tap(&self) -> f32 {
        let share = if self.amount < 0.0 {
            SHORT_BEAT_SHARE
        } else {
            LONG_BEAT_SHARE
        };
        (self.beat * share * self.rate).max(1.0)
    }

    /// A fractional read: the tape head stands between two samples.
    fn read(&self, delay_frames: f32, channel: usize) -> f32 {
        let cap = self.delay.capacity();
        let clamped = delay_frames.clamp(1.0, (cap.saturating_sub(1)) as f32);
        let whole = clamped.floor();
        let fraction = clamped - whole;
        let first = self.delay.read_back(whole as usize, channel);
        let next = self.delay.read_back((whole as usize + 1).min(cap - 1), channel);
        first * (1.0 - fraction) + next * fraction
    }
}

impl FxUnit for Tape {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.delay.prepare(sample_rate, BUFFER_SECONDS);
        // A one-pole at this corner: the time constant of a six-decibel-per-octave knee.
        let seconds = 1.0 / (std::f32::consts::TAU * DAMP_HZ);
        self.damp[0].set_time(self.rate, seconds);
        self.damp[1].set_time(self.rate, seconds);
        self.reset();
    }

    fn reset(&mut self) {
        self.delay.clear();
        self.damp[0].reset(0.0);
        self.damp[1].reset(0.0);
        self.wet = 0.0;
        self.feedback = FEEDBACK_FROM;
        self.wow_phase = 0.0;
        self.flutter_phase = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wet_target = self.travel();
        let feedback_target = FEEDBACK_FROM + (FEEDBACK_TO - FEEDBACK_FROM) * self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let feedback_step = (feedback_target - self.feedback) / frames as f32;
        let base = self.base_tap();
        let wow_step = WOW_HZ / self.rate;
        let flutter_step = FLUTTER_HZ / self.rate;

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];

            self.wow_phase = (self.wow_phase + wow_step).fract();
            self.flutter_phase = (self.flutter_phase + flutter_step).fract();
            let wow = (self.wow_phase * std::f32::consts::TAU).sin() * WOW_SECONDS * self.rate;
            let flutter =
                (self.flutter_phase * std::f32::consts::TAU).sin() * FLUTTER_SECONDS * self.rate;
            let tap = base + wow + flutter;

            let delayed_left = self.read(tap, 0);
            let delayed_right = self.read(tap, 1);

            // The feedback path is the tape: it soft-clips and it loses its top with every pass.
            let saturated_left = (delayed_left * SATURATION).tanh() / SATURATION.tanh();
            let saturated_right = (delayed_right * SATURATION).tanh() / SATURATION.tanh();
            let damped_left = self.damp[0].process(saturated_left);
            let damped_right = self.damp[1].process(saturated_right);

            self.delay
                .push(left + damped_left * self.feedback, right + damped_right * self.feedback);

            self.wet += wet_step;
            self.feedback += feedback_step;
            out[frame * 2] = left + delayed_left * self.wet;
            out[frame * 2 + 1] = right + delayed_right * self.wet;
        }
        self.wet = wet_target;
        self.feedback = feedback_target;
    }
}
