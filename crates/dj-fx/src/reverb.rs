//! The reverb units: three Airwindows rooms, one per place.
//!
//! The engine is Airwindows (MIT, © Chris Johnson): `Verbity` for the booth, `Galactic` for the plate, `Chamber` for the
//! hall. They arrive through `dj-airwindows-sys`, which is a C ABI over their DSP — the same library that the rest of the
//! borrowed effects will come from.
//!
//! What was here before was a Schroeder/Freeverb network of our own: eight damped combs and two all-passes per side,
//! with three sets of numbers for the three places. It worked and it measured, but it is a room built from a diagram;
//! these are rooms built by a person who mixes, and the difference is audible in the first second.
//!
//! The knob is the mix: the centre is the deck untouched, the ends are all room.

use crate::FxUnit;
use dj_airwindows_sys::AirwindowsEffect;

/// Which place is being modelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// Short, bright, small: a booth.
    Room,
    /// Medium, slightly dark: a plate, which is a metal sheet rather than a space.
    Plate,
    /// Long and dark: a hall.
    Hall,
}

impl Room {
    /// The effect as the library builds it.
    fn effect(self, sample_rate: f32) -> AirwindowsEffect {
        match self {
            Self::Room => AirwindowsEffect::verbity(sample_rate as f64),
            Self::Plate => AirwindowsEffect::galactic(sample_rate as f64),
            Self::Hall => AirwindowsEffect::chamber(sample_rate as f64),
        }
    }

    /// The knobs of that effect: a place is a size and a material, and these are the two numbers that say so.
    ///
    /// The values are the library's own mid positions — a room that is neither shut nor open — so that the three places
    /// differ by their effect and not by a guess of ours about how a knob is scaled.
    fn settings(self) -> [f32; 5] {
        match self {
            // Measured, one sweep of the first knob per effect with the rest at 0.30: a booth 0.43 s, a plate 0.75 s, a
            // hall 2.33 s. The first pass used mid positions everywhere, and the hall rang for seventeen seconds — a
            // cathedral on a dance floor is a smear, not a room.
            Self::Room => [0.10, 0.30, 0.30, 0.30, 0.30],
            Self::Plate => [0.50, 0.50, 0.50, 0.50, 0.50],
            Self::Hall => [0.50, 0.30, 0.30, 0.30, 0.30],
        }
    }
}

/// One place, as an effect unit.
pub struct Reverb {
    room: Room,
    rate: f32,
    amount: f32,
    effect: AirwindowsEffect,
    /// How much of the room is heard: the knob's own travel, ramped so a turn is a fade and not a step.
    wet: f32,
    /// The effect works on separate channels, the mixer speaks interleaved: these two carry the block across.
    left: Vec<f32>,
    right: Vec<f32>,
    /// Whether the room has been fed anything yet. Airwindows keeps state that never quite reaches zero, so a fresh
    /// instance answers silence with a floor of its own; a room that has never heard the deck must be silent.
    seen_signal: bool,
}

impl std::fmt::Debug for Reverb {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Reverb")
            .field("room", &self.room)
            .finish_non_exhaustive()
    }
}

impl Reverb {
    pub fn new(room: Room) -> Self {
        Self {
            room,
            rate: 48_000.0,
            amount: 0.0,
            effect: room.effect(48_000.0),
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

    fn travel(&self) -> f32 {
        self.amount.abs()
    }
}

impl FxUnit for Reverb {
    fn prepare(&mut self, sample_rate: f32, max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.effect = self.room.effect(self.rate);
        let settings = self.room.settings();
        for (index, value) in settings.iter().enumerate() {
            self.effect.set_parameter(index as i32, *value);
        }
        self.left = vec![0.0; max_frames.max(1)];
        self.right = vec![0.0; max_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        // An Airwindows effect keeps its tail in its own state and has no reset of its own: the honest way back to
        // silence is a fresh instance with the same settings.
        self.effect = self.room.effect(self.rate);
        let settings = self.room.settings();
        for (index, value) in settings.iter().enumerate() {
            self.effect.set_parameter(index as i32, *value);
        }
        self.wet = 0.0;
        self.seen_signal = false;
        for sample in &mut self.left {
            *sample = 0.0;
        }
        for sample in &mut self.right {
            *sample = 0.0;
        }
    }

    #[allow(clippy::unwrap_used)]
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
            // The library keeps a little state that never quite reaches zero; flushing it here is the same hygiene the
            // rest of the crate applies to its own filters, and it is what keeps "silence in, silence out" true.
            let left = if self.seen_signal {
                dj_dsp::flush_denormal(self.left[frame])
            } else {
                0.0
            };
            let right = if self.seen_signal {
                dj_dsp::flush_denormal(self.right[frame])
            } else {
                0.0
            };
            out[frame * 2] = input[frame * 2] * (1.0 - wet) + left * wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - wet) + right * wet;
        }
        self.wet = target;
    }
}
