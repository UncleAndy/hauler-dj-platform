//! The tape unit: Airwindows `TapeDelay2` with its time taken from the beat.
//!
//! The library's delay is not tempo-aware — its first knob is a time, and it runs backwards (1.83 s at 0.10 down to
//! 0.07 s at 1.00). A DJ delay has to land on the grid, so the knob is computed from the beat through a table measured
//! on the effect itself (`crates/dj-airwindows-sys/tests/delay_calibration.rs` keeps that table honest).
//!
//! The second knob is the feedback: with the time knob held and one knob raised at a time, only that one changed how
//! loud the tail was a second later (0.049 against 0.008 or less for the others).

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

/// The measured pairs: knob position, and the delay it gives in seconds.
const TIMES: [(f32, f32); 10] = [
    (0.10, 1.8312),
    (0.20, 1.7652),
    (0.30, 1.5266),
    (0.40, 1.1194),
    (0.50, 0.7164),
    (0.60, 0.4330),
    (0.70, 0.2621),
    (0.80, 0.1633),
    (0.90, 0.1055),
    (1.00, 0.0706),
];

/// Which way the knob turns for a delay of `seconds`: the table runs backwards, so the search does too.
fn knob_for(seconds: f32) -> f32 {
    let seconds = seconds.clamp(TIMES[TIMES.len() - 1].1, TIMES[0].1);
    for pair in TIMES.windows(2) {
        let (longer_knob, longer_time) = pair[0];
        let (shorter_knob, shorter_time) = pair[1];
        if seconds <= longer_time && seconds >= shorter_time {
            let span = longer_time - shorter_time;
            let share = if span > 0.0 {
                (longer_time - seconds) / span
            } else {
                0.0
            };
            return longer_knob + (shorter_knob - longer_knob) * share;
        }
    }
    TIMES[TIMES.len() - 1].0
}

/// The knob that decides how much comes back.
const FEEDBACK_KNOB: i32 = 1;
/// The tape's own character, left where the library ships it: these were not measured to do anything else.
const CHARACTER: [f32; 4] = [0.50, 0.50, 0.50, 0.50];
/// How much of the beat a tap is, either side of the middle of the knob.
const SHORT_BEAT_SHARE: f32 = 0.25;
const LONG_BEAT_SHARE: f32 = 0.5;
const DEFAULT_BEAT: f32 = 0.5;

/// A delay with the imperfections of tape.
pub struct Tape {
    rate: f32,
    amount: f32,
    beat: f32,
    effect: AirwindowsEffect,
    wet: f32,
    left: Vec<f32>,
    right: Vec<f32>,
    seen_signal: bool,
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Tape")
            .field("amount", &self.amount)
            .field("beat", &self.beat)
            .finish_non_exhaustive()
    }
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
            effect: AirwindowsEffect::tapedelay2(48_000.0),
            wet: 0.0,
            left: Vec::new(),
            right: Vec::new(),
            seen_signal: false,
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

    /// The tap for the current beat: the left half of the knob is a shorter note than the right half.
    fn tap_seconds(&self) -> f32 {
        let share = if self.amount < 0.0 {
            SHORT_BEAT_SHARE
        } else {
            LONG_BEAT_SHARE
        };
        self.beat * share
    }

    fn apply(&mut self) {
        self.effect.set_parameter(0, knob_for(self.tap_seconds()));
        // More travel means more of what came back returns again.
        self.effect
            .set_parameter(FEEDBACK_KNOB, 0.30 + 0.55 * self.travel());
        for (offset, value) in CHARACTER.iter().enumerate() {
            self.effect
                .set_parameter(FEEDBACK_KNOB + 1 + offset as i32, *value);
        }
    }
}

impl FxUnit for Tape {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = AirwindowsEffect::tapedelay2(self.rate as f64);
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        self.effect = AirwindowsEffect::tapedelay2(self.rate as f64);
        self.apply();
        self.wet = 0.0;
        self.seen_signal = false;
        for sample in &mut self.left {
            *sample = 0.0;
        }
        for sample in &mut self.right {
            *sample = 0.0;
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 || frames == 0 {
            return;
        }
        let frames = samples / 2;
        if self.left.len() < frames {
            self.left.resize(frames, 0.0);
            self.right.resize(frames, 0.0);
        }
        // The time and the feedback follow the beat and the knob, so they are set once per block rather than per sample.
        self.apply();
        for frame in 0..frames {
            self.left[frame] = input[frame * 2];
            self.right[frame] = input[frame * 2 + 1];
            if input[frame * 2].abs() > 1.0e-6 || input[frame * 2 + 1].abs() > 1.0e-6 {
                self.seen_signal = true;
            }
        }
        self.effect.process(&mut self.left, &mut self.right, frames);

        let target = self.travel();
        let step = (target - self.wet) / frames as f32;
        for frame in 0..frames {
            self.wet += step;
            let wet = self.wet.clamp(0.0, 1.0);
            let tape_left = if self.seen_signal {
                dj_dsp::flush_denormal(self.left[frame])
            } else {
                0.0
            };
            let tape_right = if self.seen_signal {
                dj_dsp::flush_denormal(self.right[frame])
            } else {
                0.0
            };
            out[frame * 2] = input[frame * 2] * (1.0 - wet) + tape_left * wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - wet) + tape_right * wet;
        }
        self.wet = target;
    }
}
