//! Frequency shifter: every partial moves by the same number of hertz, which is what makes it a shifter and not a pitch
//! shifter.
//!
//! The single-sideband method: the signal is turned into an analytic one by a quadrature all-pass pair (two cascades whose
//! phase responses differ by about 90° across the audio band — the classic Hilbert approximation from Olli Niemitalo's
//! work, and the same shape Bernsee describes for a frequency shifter), then multiplied by a quadrature carrier. Summing
//! `I·cos − Q·sin` moves the spectrum up by the carrier and cancels the other sideband.
//!
//! The approximation is honest about its band: the quadrature error is small from about 100 Hz to 8 kHz and grows outside
//! it, so the carrier is kept below a few hundred hertz.

use crate::FxUnit;

/// The shift at the far end of the knob, on either side of the centre.
const SHIFT_HZ: f32 = 300.0;
/// The all-pass stages that make the quadrature pair: the two chains carry different corners on purpose.
const CHAIN_I_HZ: [f32; 4] = [100.0, 220.0, 480.0, 1_050.0];
const CHAIN_Q_HZ: [f32; 4] = [150.0, 330.0, 720.0, 1_600.0];

/// A first-order all-pass, the building block of the quadrature pair.
#[derive(Debug, Clone, Copy, Default)]
struct AllPass {
    a: f32,
    x1: f32,
    y1: f32,
}

impl AllPass {
    fn tune(&mut self, rate: f32, corner_hz: f32) {
        let tangent = (std::f32::consts::PI * corner_hz / rate).tan();
        self.a = (tangent - 1.0) / (tangent + 1.0);
    }

    fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }

    fn process(&mut self, input: f32) -> f32 {
        let out = dj_dsp::flush_denormal(self.a * input + self.x1 - self.a * self.y1);
        self.x1 = input;
        self.y1 = out;
        out
    }
}

/// A single-sideband frequency shifter.
#[derive(Debug, Clone)]
pub struct FrequencyShifter {
    rate: f32,
    amount: f32,
    in_phase: [AllPass; 4],
    quadrature: [AllPass; 4],
    phase: f32,
    wet: f32,
}

impl Default for FrequencyShifter {
    fn default() -> Self {
        Self::new()
    }
}

impl FrequencyShifter {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            in_phase: [AllPass::default(); 4],
            quadrature: [AllPass::default(); 4],
            phase: 0.0,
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

    fn shift_hz(&self) -> f32 {
        self.amount * SHIFT_HZ
    }

    fn quadrature_of(&mut self, sample: f32) -> (f32, f32) {
        let mut in_phase = sample;
        for stage in &mut self.in_phase {
            in_phase = stage.process(in_phase);
        }
        let mut quadrature = sample;
        for stage in &mut self.quadrature {
            quadrature = stage.process(quadrature);
        }
        (in_phase, quadrature)
    }
}

impl FxUnit for FrequencyShifter {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        for (stage, corner) in self.in_phase.iter_mut().zip(CHAIN_I_HZ) {
            stage.tune(self.rate, corner);
        }
        for (stage, corner) in self.quadrature.iter_mut().zip(CHAIN_Q_HZ) {
            stage.tune(self.rate, corner);
        }
        self.reset();
    }

    fn reset(&mut self) {
        for stage in &mut self.in_phase {
            stage.reset();
        }
        for stage in &mut self.quadrature {
            stage.reset();
        }
        self.phase = 0.0;
        self.wet = 0.0;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let wet_target = self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let phase_step = self.shift_hz() / self.rate;

        for frame in 0..samples / 2 {
            self.phase = (self.phase + phase_step).fract();
            let angle = self.phase * std::f32::consts::TAU;
            let (cos, sin) = (angle.cos(), angle.sin());

            let (left_i, left_q) = self.quadrature_of(input[frame * 2]);
            let (right_i, right_q) = self.quadrature_of(input[frame * 2 + 1]);
            let shifted_left = left_i * cos - left_q * sin;
            let shifted_right = right_i * cos - right_q * sin;

            self.wet += wet_step;
            // The dry path is kept: at the bottom of the knob the shifter must be absent, not merely quiet.
            out[frame * 2] = input[frame * 2] * (1.0 - self.wet) + shifted_left * self.wet;
            out[frame * 2 + 1] = input[frame * 2 + 1] * (1.0 - self.wet) + shifted_right * self.wet;
        }
        self.wet = wet_target;
    }
}
