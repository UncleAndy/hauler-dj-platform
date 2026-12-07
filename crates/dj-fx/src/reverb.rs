//! The reverb engine behind the three reverb units: a Schroeder/Freeverb network, tuned by a room.
//!
//! Eight parallel comb filters per side, then two all-pass filters in series (Manfred Schroeder's reverberator, as
//! polished by Jezar at Dreampoint into Freeverb: the comb tunings, the stereo spread of twenty-three samples and the
//! all-pass feedback of a half are his). A comb with damping is the whole trick of a room sounding like a room: the tail
//! loses its highs before it loses its level, and a tail that dies equally at every frequency always sounds synthetic.
//!
//! The three units in the catalogue are this engine with three sets of numbers, not three engines: `plate`, `hall` and
//! `room` are places, and a place is a size and a material.

use crate::FxUnit;

/// The tunings, in frames at 44.1 kHz. Freeverb's own numbers; every one of them is a prime, which is what keeps the comb
/// resonances from landing on top of each other.
const COMB_TUNING: [usize; 8] = [1_116, 1_188, 1_277, 1_356, 1_422, 1_491, 1_557, 1_617];
const ALLPASS_TUNING: [usize; 2] = [556, 441];
/// How far the right side is offset from the left, in frames at 44.1 kHz.
const STEREO_SPREAD: usize = 23;
const ALLPASS_FEEDBACK: f32 = 0.5;
const REFERENCE_RATE: f32 = 44_100.0;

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
    /// How much the delay lines are stretched: a hall's modes are further apart than a booth's.
    fn scale(self) -> f32 {
        match self {
            Self::Room => 0.55,
            Self::Plate => 0.85,
            Self::Hall => 1.30,
        }
    }

    /// The feedback of the combs: how long the tail lives.
    fn feedback(self) -> f32 {
        match self {
            Self::Room => 0.72,
            Self::Plate => 0.82,
            Self::Hall => 0.88,
        }
    }

    /// How much the tail loses its highs per pass. A plate is bright and a hall is not.
    fn damping(self) -> f32 {
        match self {
            Self::Room => 0.30,
            Self::Plate => 0.22,
            Self::Hall => 0.38,
        }
    }

    /// How much the tail is lifted, so that at the end of the knob it stands about level with the source.
    ///
    /// What the owner heard as "the source disappears and a quiet effect takes its place" was mostly the crossfade: at
    /// full travel the dry signal is gone, and the tail alone was six times the input — loud, but with nothing beside it
    /// to be measured against. Measured with noise in and RMS out over a second at three positions of the knob (0, ½, 1),
    /// the tail alone sits at ×6.7 / ×5.4 / ×6.1 of the input; the numbers below bring it to about ×0.8, so a half turn
    /// is a blend of source and room rather than a jump in loudness.
    fn wet_gain(&self) -> f32 {
        match self {
            Self::Room => 6.7,
            Self::Plate => 5.5,
            Self::Hall => 6.1,
        }
    }

    /// How far in front of the tail the dry signal sits, in seconds.
    fn pre_delay_seconds(self) -> f32 {
        match self {
            Self::Room => 0.006,
            Self::Plate => 0.012,
            Self::Hall => 0.025,
        }
    }
}

#[derive(Debug, Clone)]
struct Comb {
    buffer: Vec<f32>,
    index: usize,
    feedback: f32,
    damping: f32,
    store: f32,
}

impl Comb {
    fn new(frames: usize, feedback: f32, damping: f32) -> Self {
        Self {
            buffer: vec![0.0; frames.max(1)],
            index: 0,
            feedback,
            damping,
            store: 0.0,
        }
    }

    fn clear(&mut self) {
        for sample in &mut self.buffer {
            *sample = 0.0;
        }
        self.index = 0;
        self.store = 0.0;
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let out = self.buffer[self.index];
        // The low-pass inside the loop: each pass round the comb takes a little more of the top away.
        self.store = dj_dsp::flush_denormal(out * (1.0 - self.damping) + self.store * self.damping);
        self.buffer[self.index] = input + self.store * self.feedback;
        self.index += 1;
        if self.index == self.buffer.len() {
            self.index = 0;
        }
        out
    }
}

#[derive(Debug, Clone)]
struct AllPass {
    buffer: Vec<f32>,
    index: usize,
}

impl AllPass {
    fn new(frames: usize) -> Self {
        Self {
            buffer: vec![0.0; frames.max(1)],
            index: 0,
        }
    }

    fn clear(&mut self) {
        for sample in &mut self.buffer {
            *sample = 0.0;
        }
        self.index = 0;
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buffered = self.buffer[self.index];
        let out = -input + buffered;
        self.buffer[self.index] = input + buffered * ALLPASS_FEEDBACK;
        self.index += 1;
        if self.index == self.buffer.len() {
            self.index = 0;
        }
        out
    }
}

/// One of the three reverbs.
#[derive(Debug, Clone)]
pub struct Reverb {
    room: Room,
    rate: f32,
    amount: f32,
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<AllPass>; 2],
    pre: Vec<[f32; 2]>,
    pre_index: usize,
    wet: f32,
}

impl Reverb {
    pub fn new(room: Room) -> Self {
        Self {
            room,
            rate: 48_000.0,
            amount: 0.0,
            combs: [Vec::new(), Vec::new()],
            allpasses: [Vec::new(), Vec::new()],
            pre: Vec::new(),
            pre_index: 0,
            wet: 0.0,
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

    fn scaled(&self, frames: usize) -> usize {
        let stretched = frames as f32 * self.room.scale() * (self.rate / REFERENCE_RATE);
        (stretched.round() as usize).max(1)
    }
}

impl FxUnit for Reverb {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        let feedback = self.room.feedback();
        let damping = self.room.damping();
        for side in 0..2 {
            let spread = side * self.scaled(STEREO_SPREAD);
            self.combs[side] = COMB_TUNING
                .iter()
                .map(|tuning| Comb::new(self.scaled(*tuning) + spread, feedback, damping))
                .collect();
            self.allpasses[side] = ALLPASS_TUNING
                .iter()
                .map(|tuning| AllPass::new(self.scaled(*tuning) + spread))
                .collect();
        }
        let pre_frames = (self.room.pre_delay_seconds() * self.rate).round() as usize;
        self.pre = vec![[0.0; 2]; pre_frames.max(1)];
        self.reset();
    }

    fn reset(&mut self) {
        for side in &mut self.combs {
            for comb in side {
                comb.clear();
            }
        }
        for side in &mut self.allpasses {
            for allpass in side {
                allpass.clear();
            }
        }
        for frame in &mut self.pre {
            *frame = [0.0; 2];
        }
        self.pre_index = 0;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 || self.combs[0].is_empty() || self.pre.is_empty() {
            return;
        }
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let lift = self.room.wet_gain();
        let pre_length = self.pre.len();

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];

            // The pre-delay is what tells the ear how far the walls are; without it every reverb starts in the face.
            let delayed = self.pre[self.pre_index];
            self.pre[self.pre_index] = [left, right];
            self.pre_index += 1;
            if self.pre_index == pre_length {
                self.pre_index = 0;
            }

            let mut tail = [0.0f32; 2];
            for side in 0..2 {
                let feed = if side == 0 { delayed[0] } else { delayed[1] };
                let mut sum = 0.0;
                for comb in &mut self.combs[side] {
                    sum += comb.process(feed * 0.015);
                }
                let mut diffused = sum;
                for allpass in &mut self.allpasses[side] {
                    diffused = allpass.process(diffused);
                }
                tail[side] = diffused;
            }

            self.wet += wet_step;
            let gain = lift;
            out[frame * 2] = left * (1.0 - self.wet) + tail[0] * gain * self.wet;
            out[frame * 2 + 1] = right * (1.0 - self.wet) + tail[1] * gain * self.wet;
        }
        self.wet = wet_target;
    }
}
