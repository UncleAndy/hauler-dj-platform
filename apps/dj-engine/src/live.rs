//! Settings the running engine can follow without being restarted.
//!
//! The file watcher reads the TOML when it changes and stores the live-safe values here. The audio callback reads
//! plain atomics at block boundaries: no lock, no allocation, no file read on the render path.
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use dj_config::{Config, MasterAutoGain, MasterLimiter, MasterSettings};
use dj_mixer::{MasterMaximizerSettings, MasterProcessing};

/// Live values shared by the watcher thread, the loader thread and the render graph.
#[derive(Debug)]
pub struct LiveSettings {
    auto_gain_share: AtomicU32,
    history_min_seconds: AtomicU32,
    recent_window_ms: AtomicU64,
    master_limiter: AtomicU8,
    master_boost_db: AtomicU32,
    master_ceiling_db: AtomicU32,
    master_character: AtomicU32,
    master_true_peak: AtomicBool,
    master_bands: AtomicU8,
    master_auto_gain: AtomicBool,
    master_mono: AtomicBool,
    master_version: AtomicU64,
}

fn limiter_code(limiter: MasterLimiter) -> u8 {
    match limiter {
        MasterLimiter::Peak => 0,
        MasterLimiter::Adaptive => 1,
        MasterLimiter::Off => 2,
    }
}

fn clamped_share(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.9
    }
}

impl LiveSettings {
    /// The initial values are the ones the engine starts with, after command-line overrides.
    #[must_use]
    pub fn new(
        auto_gain_share: f32,
        history_min_seconds: u32,
        played_recently_hours: u32,
        master: &MasterSettings,
    ) -> Self {
        let master = master.clamped();
        Self {
            auto_gain_share: AtomicU32::new(clamped_share(auto_gain_share).to_bits()),
            history_min_seconds: AtomicU32::new(history_min_seconds.clamp(1, 3600)),
            recent_window_ms: AtomicU64::new(
                u64::from(played_recently_hours.clamp(1, 168)) * 3_600_000,
            ),
            master_limiter: AtomicU8::new(limiter_code(master.limiter)),
            master_boost_db: AtomicU32::new(master.boost_db.to_bits()),
            master_ceiling_db: AtomicU32::new(master.ceiling_db.to_bits()),
            master_character: AtomicU32::new(master.character.to_bits()),
            master_true_peak: AtomicBool::new(master.true_peak),
            master_bands: AtomicU8::new(master.bands),
            master_auto_gain: AtomicBool::new(matches!(master.auto_gain, MasterAutoGain::SlowRms)),
            master_mono: AtomicBool::new(master.output_mono),
            master_version: AtomicU64::new(1),
        }
    }

    /// The share of the measured loudness correction the loader applies to the next track.
    #[must_use]
    pub fn auto_gain_share(&self) -> f32 {
        f32::from_bits(self.auto_gain_share.load(Ordering::Relaxed))
    }

    /// Set the share from a new settings file.
    pub fn set_auto_gain_share(&self, value: f32) {
        self.auto_gain_share
            .store(clamped_share(value).to_bits(), Ordering::Relaxed);
    }

    /// Shortest play that counts as played, in seconds.
    #[must_use]
    pub fn history_min_seconds(&self) -> u32 {
        self.history_min_seconds.load(Ordering::Relaxed)
    }

    /// Set the shortest play from a new settings file.
    pub fn set_history_min_seconds(&self, value: u32) {
        self.history_min_seconds
            .store(value.clamp(1, 3600), Ordering::Relaxed);
    }

    /// How long a track stays marked as recently played, in milliseconds.
    #[must_use]
    pub fn recent_window_ms(&self) -> u64 {
        self.recent_window_ms.load(Ordering::Relaxed)
    }

    /// Set the recently-played window from hours.
    pub fn set_played_recently_hours(&self, hours: u32) {
        self.recent_window_ms.store(
            u64::from(hours.clamp(1, 168)) * 3_600_000,
            Ordering::Relaxed,
        );
    }

    /// Version of the master settings; changed only when one of the behaviour values moved.
    #[must_use]
    pub fn master_version(&self) -> u64 {
        self.master_version.load(Ordering::Acquire)
    }

    /// The master processing and slow-level switch as the render graph should apply them.
    #[must_use]
    pub fn master_processing(&self) -> (MasterProcessing, bool) {
        let adaptive = MasterMaximizerSettings {
            boost_db: f32::from_bits(self.master_boost_db.load(Ordering::Relaxed)),
            ceiling_db: f32::from_bits(self.master_ceiling_db.load(Ordering::Relaxed)),
            character: f32::from_bits(self.master_character.load(Ordering::Relaxed)),
            true_peak: self.master_true_peak.load(Ordering::Relaxed),
            bands: self.master_bands.load(Ordering::Relaxed),
        };
        let processing = match self.master_limiter.load(Ordering::Relaxed) {
            1 => MasterProcessing::Adaptive(adaptive),
            2 => MasterProcessing::Off,
            _ => MasterProcessing::Peak,
        };
        (processing, self.master_auto_gain.load(Ordering::Relaxed))
    }

    /// Whether the main output is folded to mono at the final stage before the device.
    #[must_use]
    pub fn master_mono(&self) -> bool {
        self.master_mono.load(Ordering::Relaxed)
    }

    /// Store the master settings from the file and wake the graph when a behaviour value really moved.
    pub fn apply_master(&self, settings: &MasterSettings) {
        let settings = settings.clamped();
        let limiter = limiter_code(settings.limiter);
        let boost = settings.boost_db.to_bits();
        let ceiling = settings.ceiling_db.to_bits();
        let character = settings.character.to_bits();
        let true_peak = settings.true_peak;
        let bands = settings.bands;
        let auto_gain = matches!(settings.auto_gain, MasterAutoGain::SlowRms);
        let mono = settings.output_mono;
        let changed = self.master_limiter.load(Ordering::Relaxed) != limiter
            || self.master_boost_db.load(Ordering::Relaxed) != boost
            || self.master_ceiling_db.load(Ordering::Relaxed) != ceiling
            || self.master_character.load(Ordering::Relaxed) != character
            || self.master_true_peak.load(Ordering::Relaxed) != true_peak
            || self.master_bands.load(Ordering::Relaxed) != bands
            || self.master_auto_gain.load(Ordering::Relaxed) != auto_gain
            || self.master_mono.load(Ordering::Relaxed) != mono;
        if !changed {
            return;
        }
        self.master_limiter.store(limiter, Ordering::Relaxed);
        self.master_boost_db.store(boost, Ordering::Relaxed);
        self.master_ceiling_db.store(ceiling, Ordering::Relaxed);
        self.master_character.store(character, Ordering::Relaxed);
        self.master_true_peak.store(true_peak, Ordering::Relaxed);
        self.master_bands.store(bands, Ordering::Relaxed);
        self.master_auto_gain.store(auto_gain, Ordering::Relaxed);
        self.master_mono.store(mono, Ordering::Relaxed);
        self.master_version.fetch_add(1, Ordering::Release);
    }

    /// Apply all live-safe sections of a freshly read configuration.
    pub fn apply_config(&self, config: &Config) {
        self.set_auto_gain_share(config.analysis.share());
        self.set_history_min_seconds(config.library.history_min_seconds);
        self.set_played_recently_hours(config.library.played_recently_hours);
        self.apply_master(&config.master);
    }
}
