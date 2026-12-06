//! Filtered delay: the repeats come back through a band-pass, so the tail is a colour rather than an echo.
//!
//! The band-pass is the cookbook's constant-skirt form (Robert Bristow-Johnson, *Audio EQ Cookbook*): a biquad whose
//! centre is driven by the knob and whose Q stays modest so the repeats keep a musical width. The delay line itself is
//! plain — the colour is entirely in the feedback path, which is what makes this a different effect from the echo and
//! from the DJ filter.

use crate::FxUnit;
use crate::delay::DelayLine;
use crate::smooth::OnePole;

const BUFFER_SECONDS: f32 = 2.0;
const DEFAULT_BEAT: f32 = 0.5;
const TAP_BEAT_SHARE: f32 = 0.25;
const FEEDBACK_FROM: f32 = 0.30;
const FEEDBACK_TO: f32 = 0.68;
/// The band's centre at the ends of the knob, and the width of the band.
const CENTRE_LOW_HZ: f32 = 350.0;
const CENTRE_HIGH_HZ: f32 = 3_500.0;
const BAND_Q: f32 = 1.6;

/// A biquad band-pass, direct form I.
#[derive(Debug, Clone, Copy, Default)]
struct BandPass {
    b0: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl BandPass {
    /// The cookbook's band-pass with a constant skirt gain: `b0 = Q·alpha`, `b2 = -Q·alpha`, `b1 = 0`.
    fn tune(&mut self, sample_rate: f32, centre_hz: f32, q: f32) {
        let omega = std::f32::consts::TAU * centre_hz.clamp(20.0, sample_rate * 0.45) / sample_rate;
        let alpha = omega.sin() / (2.0 * q.max(0.1));
        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.b2 = -alpha / a0;
        self.a1 = -2.0 * omega.cos() / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    fn process(&mut self, input: f32) -> f32 {
        let out = self.b0 * input + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = input;
        self.y2 = self.y1;
        self.y1 = out;
        // Denormal hygiene: a decaying biquad left alone can drift into the subnormal range and cost more than it
        // sounds (DJP-NFR-001).
        if !out.is_finite() || out.abs() < 1.0e-20 {
            self.reset();
            return 0.0;
        }
        out
    }
}

/// A delay whose repeats pass through a band-pass.
#[derive(Debug, Clone)]
pub struct FilteredDelay {
    rate: f32,
    amount: f32,
    beat: f32,
    delay: DelayLine,
    band: [BandPass; 2],
    centre: OnePole,
    wet: f32,
    feedback: f32,
}

impl Default for FilteredDelay {
    fn default() -> Self {
        Self::new()
    }
}

impl FilteredDelay {
    pub fn new() -> Self {
        Self {
            rate: 48_000.0,
            amount: 0.0,
            beat: DEFAULT_BEAT,
            delay: DelayLine::with_capacity(1),
            band: [BandPass::default(), BandPass::default()],
            centre: OnePole::new(),
            wet: 0.0,
            feedback: FEEDBACK_FROM,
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

    fn tap(&self) -> usize {
        let frames = (self.beat * TAP_BEAT_SHARE * self.rate) as usize;
        frames.clamp(1, self.delay.capacity().saturating_sub(1).max(1))
    }

    /// The band's centre for a knob position: the distance from the centre of the knob sweeps it upward.
    fn centre_hz(&self) -> f32 {
        let t = if self.amount < 0.0 {
            1.0 - self.travel()
        } else {
            self.travel()
        };
        CENTRE_LOW_HZ * (CENTRE_HIGH_HZ / CENTRE_LOW_HZ).powf(t)
    }
}

impl FxUnit for FilteredDelay {
    fn prepare(&mut self, sample_rate: f32, _max_frames: usize) {
        self.rate = sample_rate.max(1.0);
        self.delay.prepare(sample_rate, BUFFER_SECONDS);
        // The centre is smoothed over 30 ms: a hand sweeping the knob must move the band, not step it.
        self.centre.set_time(self.rate, 0.030);
        self.reset();
    }

    fn reset(&mut self) {
        self.delay.clear();
        self.band[0].reset();
        self.band[1].reset();
        self.wet = 0.0;
        self.feedback = FEEDBACK_FROM;
    }

    fn process(&mut self, input: &[f32], out: &mut [f32], frames: usize) {
        let samples = (frames * 2).min(input.len()).min(out.len());
        if samples == 0 {
            return;
        }
        let tap = self.tap();
        let wet_target = self.travel();
        let feedback_target = FEEDBACK_FROM + (FEEDBACK_TO - FEEDBACK_FROM) * self.travel();
        let wet_step = (wet_target - self.wet) / frames as f32;
        let feedback_step = (feedback_target - self.feedback) / frames as f32;

        // One tuning per block: recomputing coefficients per sample costs more than the sweep is worth, and the
        // centre is smoothed anyway.
        let centre = self.centre_hz();
        self.band[0].tune(self.rate, centre, BAND_Q);
        self.band[1].tune(self.rate, centre, BAND_Q);

        for frame in 0..samples / 2 {
            let left = input[frame * 2];
            let right = input[frame * 2 + 1];
            let delayed_left = self.delay.read_back(tap, 0);
            let delayed_right = self.delay.read_back(tap, 1);
            let coloured_left = self.band[0].process(delayed_left);
            let coloured_right = self.band[1].process(delayed_right);
            self.delay.push(
                left + coloured_left * self.feedback,
                right + coloured_right * self.feedback,
            );
            self.wet += wet_step;
            self.feedback += feedback_step;
            // The repeats are heard through the band; the dry signal is untouched.
            out[frame * 2] = left + coloured_left * self.wet * 2.0;
            out[frame * 2 + 1] = right + coloured_right * self.wet * 2.0;
        }
        self.wet = wet_target;
        self.feedback = feedback_target;
    }
}
