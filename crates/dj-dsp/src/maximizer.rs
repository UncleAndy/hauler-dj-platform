//! The master maximizer: one gain envelope per band, with a release that follows the programme.
//!
//! The method is deliberate and recorded in `docs/adr/0014-master-processing-patent-chart.md`: a
//! look-ahead peak limiter with a **single** envelope per band whose release time is chosen from
//! features of the material (crest factor, how much of the energy is low, whether the level is rising
//! or settling). What it does **not** do is the method of US9225310B1: no psychoacoustic masking
//! thresholds, no bank of candidate envelopes, no distortion score picking one of them, and no
//! histogram equalisation of the level (US9350312B1). Do not add any of those here.
//!
//! Three bands are available for the case the single band cannot solve: a kick that ducks a vocal.
//! Each band then has its own envelope with a fixed release, because a band does not know what the
//! other bands are doing and a programme-dependent rule per band would fight itself.
//!
//! Everything is allocated in [`Maximizer::new`]: the render path allocates nothing, locks nothing and
//! cannot panic (DJP-NFR-001).
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use crate::biquad::Biquad;

/// How far the gain is moved before a peak arrives, in milliseconds.
///
/// The same look-ahead the peak limiter uses, so a change of type does not move the master relative
/// to the cue bus.
pub const LOOKAHEAD_MS: f32 = 5.0;

/// Largest boost the maximizer accepts, in decibels.
pub const MAX_BOOST_DB: f32 = 12.0;

/// The lowest ceiling the settings may ask for, in decibels.
pub const MIN_CEILING_DB: f32 = -3.0;

/// The highest ceiling the settings may ask for: full scale with a hair of margin.
pub const MAX_CEILING_DB: f32 = -0.1;

/// The top of the character scale: 0 is the quickest release, 10 the slowest.
pub const MAX_CHARACTER: f32 = 10.0;

/// Crossover points of the three-band mode, in hertz.
///
/// The low point sits below a kick's body and above a bassline's fundamental; the high point sits
/// above a vocal's presence range, so a kick landing in the low band cannot duck a voice.
pub const LOW_CROSSOVER_HZ: f64 = 120.0;
pub const HIGH_CROSSOVER_HZ: f64 = 2_500.0;

/// Release time of each band in three-band mode, in milliseconds, at the middle of the character
/// scale: the low band is let go slowly (a bass note is a sustained tone and a quick release distorts
/// it), the top quickly (a cymbal is a transient and holding it down is heard as a hole).
pub const BAND_RELEASE_MS: [f32; 3] = [300.0, 120.0, 60.0];

/// One pole coefficient for a time constant.
fn coefficient(milliseconds: f32, sample_rate: f32) -> f32 {
    if !milliseconds.is_finite() || milliseconds <= 0.0 {
        return 1.0;
    }
    let tau = milliseconds * 0.001 * sample_rate;
    1.0 - (-1.0 / tau).exp()
}

/// What the settings ask for, before clamping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaximizerSettings {
    /// Gain added before the limiter, in decibels: the loudness the maximizer buys.
    pub boost_db: f32,
    /// Highest level the output may reach, in decibels below full scale.
    pub ceiling_db: f32,
    /// 0…10: the whole ballistics of the release, fast to slow.
    pub character: f32,
    /// Whether the detector accounts for inter-sample peaks.
    pub true_peak: bool,
    /// 1 or 3: how many bands the signal is split into.
    pub bands: u8,
}

impl Default for MaximizerSettings {
    fn default() -> Self {
        Self {
            boost_db: 0.0,
            ceiling_db: -0.3,
            character: 5.0,
            true_peak: false,
            bands: 1,
        }
    }
}

impl MaximizerSettings {
    /// The settings a processor may actually run: a settings file cannot ask for more boost than the
    /// design allows, a ceiling above full scale, or a band count the crossover does not have.
    #[must_use]
    pub fn clamped(self) -> Self {
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        Self {
            boost_db: finite(self.boost_db, 0.0).clamp(0.0, MAX_BOOST_DB),
            ceiling_db: finite(self.ceiling_db, -0.3).clamp(MIN_CEILING_DB, MAX_CEILING_DB),
            character: finite(self.character, 5.0).clamp(0.0, MAX_CHARACTER),
            true_peak: self.true_peak,
            bands: if self.bands == 3 { 3 } else { 1 },
        }
    }

    /// The ceiling as a linear amplitude.
    #[must_use]
    pub fn ceiling(&self) -> f32 {
        let clamped = self.clamped();
        10f32.powf(clamped.ceiling_db / 20.0)
    }

    /// The boost as a linear gain.
    #[must_use]
    pub fn boost(&self) -> f32 {
        let clamped = self.clamped();
        10f32.powf(clamped.boost_db / 20.0)
    }

    /// How the character scale stretches the release: 0 → half the nominal time, 10 → twice it.
    fn character_scale(&self) -> f32 {
        let character = self.clamped().character;
        0.5 * 2f32.powf(character / MAX_CHARACTER)
    }
}

/// The smallest value in the last `capacity` frames, kept in a monotonic queue.
///
/// A limiter has to know the peak that is still to come; recomputing a maximum over the look-ahead for
/// every sample would be `frames × lookahead` work in the callback. The queue answers in constant
/// time: a value that is not smaller than the one behind it can never become the minimum, so it is
/// dropped as it arrives.
#[derive(Debug)]
struct MinWindow {
    value: Vec<f32>,
    index: Vec<u64>,
    head: usize,
    len: usize,
}

impl MinWindow {
    fn new(capacity: usize) -> Self {
        let capacity = capacity.max(2);
        Self {
            value: vec![0.0; capacity],
            index: vec![0; capacity],
            head: 0,
            len: 0,
        }
    }

    fn capacity(&self) -> usize {
        self.value.len()
    }

    fn reset(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    fn push(&mut self, at: u64, value: f32) {
        while self.len > 0 {
            let back = (self.head + self.len - 1) % self.capacity();
            if self.value[back] >= value {
                self.len -= 1;
            } else {
                break;
            }
        }
        let slot = (self.head + self.len) % self.capacity();
        self.value[slot] = value;
        self.index[slot] = at;
        self.len += 1;
    }

    fn expire_before(&mut self, at: u64) {
        while self.len > 0 && self.index[self.head] < at {
            self.head = (self.head + 1) % self.capacity();
            self.len -= 1;
        }
    }

    fn smallest(&self) -> f32 {
        if self.len == 0 {
            1.0
        } else {
            self.value[self.head]
        }
    }
}

/// Where a band's release time comes from.
#[derive(Debug, Clone, Copy)]
enum Release {
    /// Three-band mode: a time chosen by the band, stretched by the character.
    Fixed(f32),
    /// One-band mode: a time chosen per frame from the material.
    Program,
}

/// What a band needs to know to run one block: the settled settings, not a lock or a live config.
#[derive(Debug, Clone, Copy)]
struct BandParams {
    ceiling: f32,
    attack: f32,
    release: Release,
    character_scale: f32,
    true_peak: bool,
    sample_rate: f32,
}

/// One band's envelope, delay line and history.
#[derive(Debug)]
struct BandCore {
    /// Interleaved stereo, one look-ahead long: what comes out is what went in a look-ahead ago.
    delay: Vec<f32>,
    position: usize,
    window: MinWindow,
    frame: u64,
    gain: f32,
    release: f32,
    /// Fast and slow envelopes of the detector, for the crest factor.
    fast: f32,
    slow: f32,
    /// A one-pole split for the low share of the energy, and the envelopes that compare it.
    low_state: f32,
    low_env: f32,
    all_env: f32,
    /// Previous samples, per channel and **signed**, for the inter-sample peak estimate.
    ///
    /// Five, not four: the peak that hides between samples sits between the two newest ones, and the
    /// cubic needs one sample after that segment to be drawn. Absolute values would be useless here —
    /// a curve through |x| cannot overshoot, and the whole point is the overshoot.
    history_left: [f32; 5],
    history_right: [f32; 5],
    /// How much energy below the low crossover the material carries, 0…1.
    low_share: f32,
}

impl BandCore {
    fn new(sample_rate: f32, lookahead: usize, delay_frames: usize) -> Self {
        let mut delay = vec![0.0f32; delay_frames.max(1) * 2];
        // The look-ahead line is built from the delay ring: its length is the latency.
        if delay.len() < lookahead.max(1) * 2 {
            delay.resize(lookahead.max(1) * 2, 0.0);
        }
        Self {
            delay,
            position: 0,
            window: MinWindow::new(lookahead + 2),
            frame: 0,
            gain: 1.0,
            release: coefficient(120.0, sample_rate),
            fast: 0.0,
            slow: 0.0,
            low_state: 0.0,
            low_env: 0.0,
            all_env: 0.0,
            history_left: [0.0; 5],
            history_right: [0.0; 5],
            low_share: 0.0,
        }
    }

    fn reset(&mut self) {
        self.delay.fill(0.0);
        self.position = 0;
        self.window.reset();
        self.frame = 0;
        self.gain = 1.0;
        self.fast = 0.0;
        self.slow = 0.0;
        self.low_state = 0.0;
        self.low_env = 0.0;
        self.all_env = 0.0;
        self.history_left = [0.0; 5];
        self.history_right = [0.0; 5];
        self.low_share = 0.0;
    }

    /// The inter-sample peak of one channel, estimated with a Catmull-Rom curve through samples.
    ///
    /// A sample that peaks at 0.64 can hide an analogue peak of 0.9; the detector has to see the
    /// curve, not only the dots. The signal path is not oversampled: only the detection is, so the
    /// latency does not grow. The estimate is two samples behind the input, which the look-ahead of
    /// five milliseconds makes free.
    fn inter_sample_peak(history: &[f32; 5]) -> f32 {
        let (p0, p1, p2, p3) = (history[1], history[2], history[3], history[4]);
        let mut peak = p2.abs().max(p3.abs());
        for step in 1..4 {
            let t = step as f32 * 0.25;
            let t2 = t * t;
            let t3 = t2 * t;
            let value = 0.5
                * (2.0 * p1
                    + (-p0 + p2) * t
                    + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                    + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
            peak = peak.max(value.abs());
        }
        peak
    }

    /// Run one band's block in place. Returns the smallest gain applied.
    fn process(&mut self, block: &mut [f32], frames: usize, params: BandParams) -> f32 {
        let BandParams {
            ceiling,
            attack,
            release,
            character_scale,
            true_peak,
            sample_rate,
        } = params;
        let lookahead = self.window.capacity().saturating_sub(2) as u64;
        let ring = self.delay.len() / 2;
        let mut smallest = 1.0f32;
        if ring == 0 {
            return smallest;
        }
        let fast_attack = coefficient(1.0, sample_rate);
        let fast_release = coefficient(80.0, sample_rate);
        let slow_attack = coefficient(60.0, sample_rate);
        let slow_release = coefficient(600.0, sample_rate);
        let env_attack = coefficient(30.0, sample_rate);
        let env_release = coefficient(150.0, sample_rate);
        let low_split = coefficient(150.0, sample_rate);
        let release_smoothing = coefficient(120.0, sample_rate);

        for frame in 0..frames.min(block.len() / 2) {
            let left = block[frame * 2];
            let right = block[frame * 2 + 1];
            let mono = left.abs().max(right.abs());
            self.history_left = [
                self.history_left[1],
                self.history_left[2],
                self.history_left[3],
                self.history_left[4],
                left,
            ];
            self.history_right = [
                self.history_right[1],
                self.history_right[2],
                self.history_right[3],
                self.history_right[4],
                right,
            ];
            let detector = if true_peak {
                mono.max(Self::inter_sample_peak(&self.history_left))
                    .max(Self::inter_sample_peak(&self.history_right))
            } else {
                mono
            };

            // Features: a crest factor, and how much of the energy sits below the crossover.
            let follow = |state: f32, value: f32, attack: f32, release: f32| {
                if value > state {
                    state + (value - state) * attack
                } else {
                    state + (value - state) * release
                }
            };
            self.fast = follow(self.fast, detector, fast_attack, fast_release);
            self.slow = follow(self.slow, detector, slow_attack, slow_release);
            self.low_state += ((left + right) * 0.5 - self.low_state) * low_split;
            let low_abs = self.low_state.abs();
            self.low_env = follow(self.low_env, low_abs, env_attack, env_release);
            self.all_env = follow(self.all_env, mono, env_attack, env_release);
            let low_share = if self.all_env > 1e-9 {
                (self.low_env / self.all_env).clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.low_share = low_share;

            self.frame += 1;
            // What this frame asks for: the gain that would hold it under the ceiling. The window
            // takes the smallest of those, which is the gain the loudest frame in it needs. Pushing
            // the peak itself and taking a minimum would read a zero crossing as "quiet material" and
            // leave the limiter asleep through every bass note.
            let required = (ceiling / detector.max(1e-9)).min(1.0);
            self.window.push(self.frame, required);
            let output_frame = self.frame.saturating_sub(lookahead);
            self.window.expire_before(output_frame);

            // The sample that is due now, and the one that replaces it for the next look-ahead.
            let slot = self.position % ring;
            let delayed_left = self.delay[slot * 2];
            let delayed_right = self.delay[slot * 2 + 1];
            self.delay[slot * 2] = left;
            self.delay[slot * 2 + 1] = right;
            self.position = (self.position + 1) % ring;

            let target = if output_frame == 0 {
                1.0
            } else {
                self.window.smallest()
            };

            if target < self.gain {
                self.gain += (target - self.gain) * attack;
                // The release time is chosen from the material **while it is being held down**.
                // Re-choosing it from the quiet passage that follows would always answer "a transient,
                // release quickly", and every bass note would be let go like a snare hit.
                let milliseconds = match release {
                    Release::Fixed(milliseconds) => milliseconds * character_scale,
                    Release::Program => {
                        let crest = if self.slow > 1e-9 {
                            20.0 * (self.fast / self.slow).max(1e-9).log10()
                        } else {
                            0.0
                        };
                        let base = 120.0 * character_scale;
                        let factor = if crest > 9.0 {
                            // A transient: let it go quickly, or the next one is squashed.
                            0.6
                        } else if low_share > 0.5 {
                            // A sustained low tone: a quick release modulates it audibly.
                            3.0
                        } else {
                            1.0
                        };
                        (base * factor).clamp(40.0, 900.0)
                    }
                };
                let want = coefficient(milliseconds, sample_rate);
                self.release += (want - self.release) * release_smoothing;
            } else {
                self.gain += (target - self.gain) * self.release;
            }

            // The ceiling is a promise, not a tendency: the smoothing above may still be on its way
            // down when the peak arrives, so the last word is a clamp.
            let peak_out = delayed_left.abs().max(delayed_right.abs());
            let safety = if peak_out > ceiling {
                ceiling / peak_out
            } else {
                1.0
            };
            let applied = self.gain.min(safety).clamp(0.0, 1.0);
            block[frame * 2] = delayed_left * applied;
            block[frame * 2 + 1] = delayed_right * applied;
            smallest = smallest.min(applied);
        }
        smallest
    }
}

/// A fourth-order Linkwitz-Riley split into a low and a high half.
///
/// Two identical Butterworth sections per side: an LR4 lowpass and highpass of the same corner sum to
/// an allpass, so the two halves add back to the signal in magnitude. That is what makes a three-band
/// limiter possible without quietly changing the tone of the master.
#[derive(Debug, Clone, Copy)]
struct Split {
    /// Two sections per side, per channel.
    low: [[Biquad; 2]; 2],
    high: [[Biquad; 2]; 2],
}

impl Split {
    fn new(sample_rate: f64, hertz: f64) -> Self {
        let omega = std::f64::consts::TAU * hertz / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let low = Biquad::from_coefficients(
            (1.0 - cos) * 0.5,
            1.0 - cos,
            (1.0 - cos) * 0.5,
            a0,
            -2.0 * cos,
            1.0 - alpha,
        );
        let high = Biquad::from_coefficients(
            (1.0 + cos) * 0.5,
            -(1.0 + cos),
            (1.0 + cos) * 0.5,
            a0,
            -2.0 * cos,
            1.0 - alpha,
        );
        Self {
            low: [[low; 2]; 2],
            high: [[high; 2]; 2],
        }
    }

    fn split(&mut self, channel: usize, sample: f32) -> (f32, f32) {
        let mut low = sample;
        let mut high = sample;
        for section in 0..2 {
            low = self.low[channel][section].process(low);
            high = self.high[channel][section].process(high);
        }
        (low, high)
    }

    fn reset(&mut self) {
        for channel in 0..2 {
            for section in 0..2 {
                self.low[channel][section].reset();
                self.high[channel][section].reset();
            }
        }
    }
}

/// The master maximizer: one band, or three.
#[derive(Debug)]
pub struct Maximizer {
    sample_rate: f32,
    settings: MaximizerSettings,
    lookahead: usize,
    block_frames: usize,
    bands: Vec<BandCore>,
    /// Crossovers, when three bands are in force: low/rest, then mid/high.
    low_split: Option<Split>,
    high_split: Option<Split>,
    /// One band's signal for each of the three bands, interleaved.
    scratch: Vec<f32>,
    attack: f32,
    character_scale: f32,
}

impl Maximizer {
    /// Build a maximizer for `sample_rate`, able to process blocks of `max_block_frames`.
    #[must_use]
    pub fn new(sample_rate: u32, max_block_frames: usize, settings: MaximizerSettings) -> Self {
        let rate = sample_rate.max(1) as f32;
        let settings = settings.clamped();
        let lookahead = ((rate * LOOKAHEAD_MS / 1000.0).round() as usize).max(1);
        let block_frames = max_block_frames.max(1);
        let band_count = usize::from(settings.bands);
        let mut maximizer = Self {
            sample_rate: rate,
            settings,
            lookahead,
            block_frames,
            bands: (0..band_count)
                .map(|_| BandCore::new(rate, lookahead, lookahead))
                .collect(),
            low_split: None,
            high_split: None,
            scratch: vec![0.0; band_count * block_frames * 2],
            attack: coefficient(0.5, rate),
            character_scale: settings.character_scale(),
        };
        maximizer.rebuild();
        maximizer
    }

    /// Change the settings without allocating: the caller has already allocated for the worst case.
    pub fn set_settings(&mut self, settings: MaximizerSettings) {
        let settings = settings.clamped();
        if settings.bands != self.settings.bands {
            // A change of band count needs buffers of another shape: the engine applies the setting
            // at start, and this keeps a late caller honest rather than silently ignoring it.
            let band_count = usize::from(settings.bands);
            self.bands = (0..band_count)
                .map(|_| BandCore::new(self.sample_rate, self.lookahead, self.lookahead))
                .collect();
            self.scratch = vec![0.0; band_count * self.block_frames * 2];
        }
        self.settings = settings;
        self.character_scale = settings.character_scale();
        self.rebuild();
    }

    fn rebuild(&mut self) {
        if self.settings.bands == 3 {
            self.low_split = Some(Split::new(f64::from(self.sample_rate), LOW_CROSSOVER_HZ));
            self.high_split = Some(Split::new(f64::from(self.sample_rate), HIGH_CROSSOVER_HZ));
        } else {
            self.low_split = None;
            self.high_split = None;
        }
    }

    /// Frames the signal is delayed by: the look-ahead the gain is computed over.
    #[must_use]
    pub fn latency_frames(&self) -> u32 {
        u32::try_from(self.lookahead).unwrap_or(0)
    }

    /// Forget the history: the delay line empties, as after a stop or a device change.
    pub fn reset(&mut self) {
        for band in &mut self.bands {
            band.reset();
        }
        if let Some(split) = self.low_split.as_mut() {
            split.reset();
        }
        if let Some(split) = self.high_split.as_mut() {
            split.reset();
        }
    }

    /// Limit one interleaved block in place; returns the smallest gain applied in it.
    pub fn process(&mut self, interleaved: &mut [f32], frames: usize) -> f32 {
        let frames = frames.min(interleaved.len() / 2).min(self.block_frames);
        if frames == 0 {
            return 1.0;
        }
        let ceiling = self.settings.ceiling();
        let boost = self.settings.boost();
        if self.bands.len() == 1 {
            for sample in &mut interleaved[..frames * 2] {
                *sample *= boost;
            }
            return self.bands[0].process(
                &mut interleaved[..frames * 2],
                frames,
                BandParams {
                    ceiling,
                    attack: self.attack,
                    release: Release::Program,
                    character_scale: self.character_scale,
                    true_peak: self.settings.true_peak,
                    sample_rate: self.sample_rate,
                },
            );
        }

        // Three bands: split the boosted signal, limit each half, add them back.
        let (Some(low_split), Some(high_split)) =
            (self.low_split.as_mut(), self.high_split.as_mut())
        else {
            return 1.0;
        };
        let band_len = frames * 2;
        self.scratch.fill(0.0);
        for frame in 0..frames {
            for channel in 0..2 {
                let index = frame * 2 + channel;
                let sample = interleaved[index] * boost;
                let (low, rest) = low_split.split(channel, sample);
                let (mid, high) = high_split.split(channel, rest);
                self.scratch[index] = low;
                self.scratch[band_len + index] = mid;
                self.scratch[2 * band_len + index] = high;
            }
        }
        let mut smallest = 1.0f32;
        for (band_index, band) in self.bands.iter_mut().enumerate() {
            let from = band_index * band_len;
            let to = from + band_len;
            let release = Release::Fixed(BAND_RELEASE_MS[band_index.min(2)]);
            let gain = band.process(
                &mut self.scratch[from..to],
                frames,
                BandParams {
                    ceiling,
                    attack: self.attack,
                    release,
                    character_scale: self.character_scale,
                    true_peak: self.settings.true_peak,
                    sample_rate: self.sample_rate,
                },
            );
            smallest = smallest.min(gain);
        }
        // The bands are limited independently, so their sum can still cross the ceiling by a
        // fraction of a decibel; this clamp is the promise the meter is read against.
        let (low, rest) = self.scratch.split_at(band_len);
        let (mid, high) = rest.split_at(band_len);
        let summed = low.iter().zip(mid.iter()).zip(high.iter());
        for (target, ((low_sample, mid_sample), high_sample)) in
            interleaved.iter_mut().take(band_len).zip(summed)
        {
            let limited = low_sample + mid_sample + high_sample;
            let clamped = limited.clamp(-ceiling, ceiling);
            if limited.abs() > ceiling {
                smallest = smallest.min(ceiling / limited.abs().max(1e-9));
            }
            *target = clamped;
        }
        smallest.clamp(0.0, 1.0)
    }
}
