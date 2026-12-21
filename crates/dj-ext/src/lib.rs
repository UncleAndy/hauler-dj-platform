//! The D17 external OSC bridge: non-RT worker, master measurements and timing events.
//!
//! The audio callback only pushes preallocated frames into a lock-free ring and stores two atomics
//! (BPM bits and a beat sequence). This worker drains the ring, filters the three bands, smooths
//! the levels at 30–60 Hz and writes UDP packets. No allocation, lock or socket call ever enters
//! the callback.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod ring;

use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dj_config::{OscDelivery, OscSettings, OscSource};
use ring::Ring;
use rosc::{OscMessage, OscPacket, OscType};

const RING_FRAMES: usize = 48_000 * 2;
const POLL: Duration = Duration::from_millis(2);
const BEAT_PULSE: Duration = Duration::from_millis(20);

/// The worker-facing handle shared by the engine, the settings watcher and the OSC thread.
#[derive(Debug)]
pub struct Bridge {
    ring: Arc<Ring>,
    beat_seq: Arc<AtomicU64>,
    bpm_bits: Arc<AtomicU32>,
    enabled: Arc<AtomicBool>,
    source_pre_master: Arc<AtomicBool>,
    bpm_loudest: Arc<AtomicBool>,
    config_tx: Sender<OscSettings>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Bridge {
    /// Start the worker. It opens no socket until the first enabled configuration arrives.
    pub fn start(settings: &OscSettings, sample_rate: u32) -> Result<Arc<Self>, String> {
        let settings = settings.clamped();
        let ring = Ring::new(RING_FRAMES);
        let beat_seq = Arc::new(AtomicU64::new(0));
        let bpm_bits = Arc::new(AtomicU32::new(0.0f32.to_bits()));
        let enabled = Arc::new(AtomicBool::new(settings.enabled));
        let source_pre_master = Arc::new(AtomicBool::new(matches!(
            settings.source,
            OscSource::PreMaster
        )));
        let bpm_loudest = Arc::new(AtomicBool::new(matches!(
            settings.bpm_source,
            dj_config::OscBpmSource::Loudest
        )));
        let stop = Arc::new(AtomicBool::new(false));
        let (config_tx, config_rx) = channel();

        let worker_ring = Arc::clone(&ring);
        let worker_beats = Arc::clone(&beat_seq);
        let worker_bpm = Arc::clone(&bpm_bits);
        let worker_stop = Arc::clone(&stop);
        let worker_settings = settings.clone();
        let handle = std::thread::Builder::new()
            .name("dj-osc".to_string())
            .spawn(move || {
                worker(
                    worker_ring,
                    worker_beats,
                    worker_bpm,
                    worker_stop,
                    config_rx,
                    worker_settings,
                    sample_rate.max(1),
                );
            })
            .map_err(|error| format!("cannot start the OSC worker: {error}"))?;

        Ok(Arc::new(Self {
            ring,
            beat_seq,
            bpm_bits,
            enabled,
            source_pre_master,
            bpm_loudest,
            config_tx,
            stop,
            thread: Mutex::new(Some(handle)),
        }))
    }

    /// Install a new settings file section. The callback sees the new source immediately; the
    /// worker rebuilds its socket and paths on its next poll (no audio path work).
    pub fn apply_settings(&self, settings: &OscSettings) {
        let settings = settings.clamped();
        self.enabled.store(settings.enabled, Ordering::Relaxed);
        self.source_pre_master.store(
            matches!(settings.source, OscSource::PreMaster),
            Ordering::Relaxed,
        );
        self.bpm_loudest.store(
            matches!(settings.bpm_source, dj_config::OscBpmSource::Loudest),
            Ordering::Relaxed,
        );
        let _ = self.config_tx.send(settings);
    }

    /// Whether the callback should capture anything.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Whether the requested stream is the master bus before its gain and limiter.
    #[must_use]
    pub fn source_pre_master(&self) -> bool {
        self.source_pre_master.load(Ordering::Relaxed)
    }

    /// Whether BPM follows the loudest playing deck instead of the master/leader.
    #[must_use]
    pub fn bpm_loudest(&self) -> bool {
        self.bpm_loudest.load(Ordering::Relaxed)
    }

    /// Hand one rendered stereo block to the worker. Called from the audio callback only when
    /// [`Bridge::enabled`] is true, so it allocates, locks and touches no socket.
    pub fn push_audio(&self, block: &[f32], frames: usize) {
        let frames = frames.min(block.len() / 2);
        for frame in 0..frames {
            let _ = self.ring.push(block[frame * 2], block[frame * 2 + 1]);
        }
    }

    /// Count one beat on the audible timeline. The worker emits `/audio/beat` as a pulse.
    pub fn note_beat(&self) {
        self.beat_seq.fetch_add(1, Ordering::Relaxed);
    }

    /// Store the raw BPM (0 when no deck is playing); the worker sends it at the configured rate.
    pub fn set_bpm(&self, bpm: f64) {
        let value = if bpm.is_finite() && bpm > 0.0 {
            bpm as f32
        } else {
            0.0
        };
        self.bpm_bits.store(value.to_bits(), Ordering::Relaxed);
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut slot) = self.thread.lock()
            && let Some(handle) = slot.take()
        {
            let _ = handle.join();
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn low_pass(rate: f32, cutoff: f32) -> Self {
        let (sin, cos) = (std::f32::consts::TAU * cutoff / rate).sin_cos();
        let alpha = sin / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - cos) * 0.5 / a0,
            b1: (1.0 - cos) / a0,
            b2: (1.0 - cos) * 0.5 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn high_pass(rate: f32, cutoff: f32) -> Self {
        let (sin, cos) = (std::f32::consts::TAU * cutoff / rate).sin_cos();
        let alpha = sin / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cos) * 0.5 / a0,
            b1: -(1.0 + cos) / a0,
            b2: (1.0 + cos) * 0.5 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let out = self.b0 * input + self.z1;
        self.z1 = self.b1 * input - self.a1 * out + self.z2;
        self.z2 = self.b2 * input - self.a2 * out;
        out
    }
}

/// Three bands and the raw energy, with one filter set per channel.
struct Analyzer {
    left_low: Biquad,
    left_mid_hp: Biquad,
    left_mid_lp: Biquad,
    left_high: Biquad,
    right_low: Biquad,
    right_mid_hp: Biquad,
    right_mid_lp: Biquad,
    right_high: Biquad,
    frames: u64,
    low: f64,
    mid: f64,
    high: f64,
    energy: f64,
}

impl Analyzer {
    fn new(rate: u32) -> Self {
        let rate = rate.max(1) as f32;
        // A standard three-way split: bass below 200 Hz, presence above 4 kHz, the rest between.
        let low_cut = 200.0f32.min(rate * 0.45);
        let high_cut = 4_000.0f32.min(rate * 0.45);
        Self {
            left_low: Biquad::low_pass(rate, low_cut),
            left_mid_hp: Biquad::high_pass(rate, low_cut),
            left_mid_lp: Biquad::low_pass(rate, high_cut),
            left_high: Biquad::high_pass(rate, high_cut),
            right_low: Biquad::low_pass(rate, low_cut),
            right_mid_hp: Biquad::high_pass(rate, low_cut),
            right_mid_lp: Biquad::low_pass(rate, high_cut),
            right_high: Biquad::high_pass(rate, high_cut),
            frames: 0,
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            energy: 0.0,
        }
    }

    fn push(&mut self, left: f32, right: f32) {
        if !left.is_finite() || !right.is_finite() {
            return;
        }
        let low_l = self.left_low.process(left);
        let low_r = self.right_low.process(right);
        let mid_l = self.left_mid_lp.process(self.left_mid_hp.process(left));
        let mid_r = self.right_mid_lp.process(self.right_mid_hp.process(right));
        let high_l = self.left_high.process(left);
        let high_r = self.right_high.process(right);
        let sq = |a: f32, b: f32| (f64::from(a) * f64::from(a) + f64::from(b) * f64::from(b)) * 0.5;
        self.low += sq(low_l, low_r);
        self.mid += sq(mid_l, mid_r);
        self.high += sq(high_l, high_r);
        self.energy += sq(left, right);
        self.frames += 1;
    }

    fn take(&mut self) -> (f32, f32, f32, f32) {
        let n = self.frames.max(1) as f64;
        let value = |sum: f64| (sum / n).sqrt().clamp(0.0, 1.0) as f32;
        let answer = (
            value(self.low),
            value(self.mid),
            value(self.high),
            value(self.energy),
        );
        self.frames = 0;
        self.low = 0.0;
        self.mid = 0.0;
        self.high = 0.0;
        self.energy = 0.0;
        answer
    }
}

#[derive(Debug, Default)]
struct Smoothed {
    low: f32,
    mid: f32,
    high: f32,
    energy: f32,
}

impl Smoothed {
    fn step(&mut self, raw: (f32, f32, f32, f32), dt: f32) {
        let attack = (dt / 0.02).min(1.0);
        let release = (dt / 0.15).min(1.0);
        let follow = |current: &mut f32, target: f32| {
            let alpha = if target > *current { attack } else { release };
            *current += (target - *current) * alpha;
        };
        follow(&mut self.low, raw.0);
        follow(&mut self.mid, raw.1);
        follow(&mut self.high, raw.2);
        follow(&mut self.energy, raw.3);
    }
}

fn open_socket(settings: &OscSettings) -> Result<(UdpSocket, SocketAddr), String> {
    let target = (settings.address.as_str(), settings.port)
        .to_socket_addrs()
        .map_err(|error| {
            format!(
                "OSC destination {}/{}: {error}",
                settings.address, settings.port
            )
        })?
        .next()
        .ok_or_else(|| format!("OSC destination {} resolved to nothing", settings.address))?;
    let bind = match target {
        SocketAddr::V4(_) => "0.0.0.0:0",
        SocketAddr::V6(_) => "[::]:0",
    };
    let socket = UdpSocket::bind(bind).map_err(|error| format!("OSC socket bind: {error}"))?;
    if matches!(settings.delivery, OscDelivery::Broadcast) {
        if !matches!(target.ip(), IpAddr::V4(_)) {
            return Err(format!(
                "OSC broadcast needs an IPv4 address, got {}",
                settings.address
            ));
        }
        socket
            .set_broadcast(true)
            .map_err(|error| format!("OSC broadcast option: {error}"))?;
    }
    Ok((socket, target))
}

fn send(socket: &UdpSocket, target: SocketAddr, path: &str, value: OscType) {
    let packet = OscPacket::Message(OscMessage {
        addr: path.to_string(),
        args: vec![value],
    });
    if let Ok(bytes) = rosc::encoder::encode(&packet) {
        let _ = socket.send_to(&bytes, target);
    }
}

fn clear_audio(ring: &Ring) {
    while ring.pop().is_some() {}
}

#[allow(clippy::too_many_arguments)]
fn worker(
    ring: Arc<Ring>,
    beat_seq: Arc<AtomicU64>,
    bpm_bits: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    config_rx: Receiver<OscSettings>,
    mut config: OscSettings,
    sample_rate: u32,
) {
    let mut analyzer = Analyzer::new(sample_rate);
    let mut smoothed = Smoothed::default();
    let mut target_socket: Option<(UdpSocket, SocketAddr)> = None;
    let mut last_beats = beat_seq.load(Ordering::Relaxed);
    let mut pulse_until: Option<Instant> = None;
    let mut pulse_active = false;
    let mut last_socket_error = String::new();

    let mut rebuild = |settings: &OscSettings, slot: &mut Option<(UdpSocket, SocketAddr)>| {
        if settings.enabled {
            match open_socket(settings) {
                Ok(opened) => *slot = Some(opened),
                Err(error) => {
                    *slot = None;
                    if error != last_socket_error {
                        eprintln!("dj-ext: OSC output is off: {error}");
                        last_socket_error = error;
                    }
                }
            }
        } else {
            *slot = None;
        }
    };

    if config.enabled {
        rebuild(&config, &mut target_socket);
    } else {
        target_socket = None;
    }
    let mut next_tick = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        while let Ok(next) = config_rx.try_recv() {
            let was_enabled = config.enabled;
            config = next.clamped();
            if config.enabled {
                rebuild(&config, &mut target_socket);
            } else {
                target_socket = None;
            }
            if !config.enabled {
                clear_audio(&ring);
                analyzer = Analyzer::new(sample_rate);
                smoothed = Smoothed::default();
                last_beats = beat_seq.load(Ordering::Relaxed);
                pulse_until = None;
                pulse_active = false;
            } else if !was_enabled {
                clear_audio(&ring);
                analyzer = Analyzer::new(sample_rate);
                smoothed = Smoothed::default();
                last_beats = beat_seq.load(Ordering::Relaxed);
                next_tick = Instant::now();
            }
        }

        let now = Instant::now();
        if !config.enabled {
            clear_audio(&ring);
            std::thread::sleep(POLL);
            continue;
        }

        while let Some((left, right)) = ring.pop() {
            analyzer.push(left, right);
        }

        let seen = beat_seq.load(Ordering::Relaxed);
        if seen != last_beats {
            let count = seen.wrapping_sub(last_beats).min(8);
            last_beats = seen;
            if let Some((socket, target)) = target_socket.as_ref() {
                for _ in 0..count {
                    send(socket, *target, &config.paths.beat, OscType::Int(1));
                }
            }
            pulse_until = Some(now + BEAT_PULSE);
            pulse_active = true;
        }
        if pulse_active && pulse_until.is_some_and(|until| now >= until) {
            if let Some((socket, target)) = target_socket.as_ref() {
                send(socket, *target, &config.paths.beat, OscType::Int(0));
            }
            pulse_active = false;
            pulse_until = None;
        }

        let period = Duration::from_secs_f64(1.0 / f64::from(config.rate_hz.clamp(30, 60)));
        if now >= next_tick {
            let dt = period.as_secs_f32();
            smoothed.step(analyzer.take(), dt);
            let bpm = f32::from_bits(bpm_bits.load(Ordering::Relaxed));
            if let Some((socket, target)) = target_socket.as_ref() {
                let paths = &config.paths;
                send(socket, *target, &paths.low, OscType::Float(smoothed.low));
                send(socket, *target, &paths.mid, OscType::Float(smoothed.mid));
                send(socket, *target, &paths.high, OscType::Float(smoothed.high));
                send(
                    socket,
                    *target,
                    &paths.energy,
                    OscType::Float(smoothed.energy),
                );
                send(
                    socket,
                    *target,
                    &paths.bpm,
                    OscType::Float(if bpm.is_finite() && bpm > 0.0 {
                        bpm
                    } else {
                        0.0
                    }),
                );
            }
            next_tick += period;
            if next_tick <= now {
                next_tick = now + period;
            }
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::{Analyzer, Biquad};
    use std::f32::consts::TAU;

    #[test]
    fn the_three_bands_separate_low_mid_and_high_tones() {
        let rate = 48_000u32;
        let tone = |hertz: f32| {
            let mut analyzer = Analyzer::new(rate);
            for frame in 0..4_800 {
                let sample = (TAU * hertz * frame as f32 / rate as f32).sin() * 0.8;
                analyzer.push(sample, sample);
            }
            analyzer.take()
        };
        let low = tone(80.0);
        let mid = tone(1_000.0);
        let high = tone(10_000.0);
        assert!(low.0 > low.1 && low.0 > low.2, "80 Hz goes low: {low:?}");
        assert!(mid.1 > mid.0 && mid.1 > mid.2, "1 kHz goes mid: {mid:?}");
        assert!(
            high.2 > high.0 && high.2 > high.1,
            "10 kHz goes high: {high:?}"
        );
    }

    #[test]
    fn a_filter_is_stable_and_quiet_without_input() {
        let mut filter = Biquad::low_pass(48_000.0, 200.0);
        for _ in 0..1_000 {
            assert!(filter.process(0.0).abs() < 1e-6);
        }
    }
}
