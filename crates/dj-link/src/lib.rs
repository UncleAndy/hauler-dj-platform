//! Ableton Link as an external tempo source and sink (D15, DJP-SYNC-007).
//!
//! One Link instance per process lives in a non-real-time worker: it captures and commits the Link
//! session state and publishes an atomic `Reading` for the audio callback. The SDK is compiled only
//! with the `native` feature from the licensed checkout (`LINK_SDK_DIR`, `ASIO_INCLUDE_DIR`); the
//! default build is a stub that reports the missing feature and never touches the network.

#![cfg_attr(not(test), deny(clippy::unwrap_used))]
// The stub build has no native worker that reads the leader or stores an incoming beat.
#![cfg_attr(not(feature = "native"), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dj_config::{LinkMode, LinkSettings};
use dj_sync::{Phase, Reading};

const POLL: Duration = Duration::from_millis(2);
const COMMIT_EVERY_MS: f64 = 5.0;

const MODE_OFF: u8 = 0;
const MODE_MASTER: u8 = 1;
const MODE_SYNC: u8 = 2;

const STATE_OFF: u8 = 0;
const STATE_SENDING: u8 = 1;
const STATE_STOPPED: u8 = 2;
const STATE_LOCKED: u8 = 3;
const STATE_LOST: u8 = 4;

fn mode_index(mode: LinkMode) -> u8 {
    match mode {
        LinkMode::Off => MODE_OFF,
        LinkMode::Master => MODE_MASTER,
        LinkMode::Sync => MODE_SYNC,
    }
}

fn mode_from_index(index: u8) -> LinkMode {
    match index {
        MODE_MASTER => LinkMode::Master,
        MODE_SYNC => LinkMode::Sync,
        _ => LinkMode::Off,
    }
}

/// What the Ableton Link block in the window draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    /// Disabled or mode `off`.
    Off,
    /// Master mode with the leader playing.
    Sending,
    /// Master waiting for a leader, or sync mode with Link's transport stopped (start/stop sync on).
    Stopped,
    /// Sync mode: a Link session is found.
    Locked,
    /// Sync mode: no peers or no usable tempo.
    Lost,
}

impl LinkState {
    fn code(self) -> u8 {
        match self {
            Self::Off => STATE_OFF,
            Self::Sending => STATE_SENDING,
            Self::Stopped => STATE_STOPPED,
            Self::Locked => STATE_LOCKED,
            Self::Lost => STATE_LOST,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            STATE_SENDING => Self::Sending,
            STATE_STOPPED => Self::Stopped,
            STATE_LOCKED => Self::Locked,
            STATE_LOST => Self::Lost,
            _ => Self::Off,
        }
    }
}

/// The bridge state for the settings window and the top strip.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkReport {
    /// Whether the feature is enabled in the settings.
    pub enabled: bool,
    /// Effective mode: `off` while disabled.
    pub mode: LinkMode,
    /// What the bridge sees now.
    pub state: LinkState,
    /// Tempo: leader in master mode, session tempo in sync mode; zero when none.
    pub bpm: f64,
    /// Peers in the Link session.
    pub peers: u64,
    /// Last error (missing native feature, SDK failure), empty when clean.
    pub error: String,
}

#[derive(Debug, Clone, Copy)]
struct ExternalView {
    bpm: f64,
    phase: f64,
    measured_ms: f64,
    running: bool,
}

/// Incoming Link beat, published with a seqlock so the callback reads one coherent sample.
#[derive(Debug, Default)]
struct ExternalCells {
    seq: AtomicU64,
    valid: AtomicBool,
    running: AtomicBool,
    bpm: AtomicU64,
    phase: AtomicU64,
    measured_ms: AtomicU64,
}

impl ExternalCells {
    fn store(&self, bpm: f64, beat: f64, measured_ms: f64, running: bool) {
        let seq = self.seq.load(Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(1), Ordering::SeqCst);
        self.valid.store(true, Ordering::Relaxed);
        self.running.store(running, Ordering::Relaxed);
        self.bpm.store(bpm.to_bits(), Ordering::Relaxed);
        self.phase
            .store(Phase::of(beat).value().to_bits(), Ordering::Relaxed);
        self.measured_ms
            .store(measured_ms.to_bits(), Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(2), Ordering::Release);
    }

    fn clear(&self) {
        let seq = self.seq.load(Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(1), Ordering::SeqCst);
        self.valid.store(false, Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(2), Ordering::Release);
    }

    fn load(&self) -> Option<ExternalView> {
        for _ in 0..8 {
            let before = self.seq.load(Ordering::Acquire);
            if before & 1 != 0 {
                continue;
            }
            let valid = self.valid.load(Ordering::Relaxed);
            let running = self.running.load(Ordering::Relaxed);
            let bpm = f64::from_bits(self.bpm.load(Ordering::Relaxed));
            let phase = f64::from_bits(self.phase.load(Ordering::Relaxed));
            let measured_ms = f64::from_bits(self.measured_ms.load(Ordering::Relaxed));
            let after = self.seq.load(Ordering::Acquire);
            if before == after {
                return valid.then_some(ExternalView {
                    bpm,
                    phase,
                    measured_ms,
                    running,
                });
            }
        }
        None
    }
}

/// The shared bridge between the engine and the Link worker.
pub struct LinkBridge {
    origin: std::time::Instant,
    enabled: AtomicBool,
    mode: AtomicU8,
    start_stop_sync: AtomicBool,
    quantum_bits: AtomicU64,
    settings_tx: Sender<LinkSettings>,
    stop: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
    out_seq: AtomicU64,
    out_playing: AtomicBool,
    out_beat: AtomicU64,
    out_bpm: AtomicU64,
    out_host_ms: AtomicU64,
    external: ExternalCells,
    state: AtomicU8,
    status_bpm: AtomicU64,
    status_peers: AtomicU64,
    status_error: Mutex<String>,
}

impl LinkBridge {
    /// Starts the worker. Without the `native` feature it still answers, with an error in the
    /// status; no socket or SDK call is made.
    pub fn start(settings: &LinkSettings) -> Result<Arc<Self>, String> {
        let settings = settings.clamped();
        let (settings_tx, settings_rx) = mpsc::channel();
        let bridge = Arc::new(Self {
            origin: std::time::Instant::now(),
            enabled: AtomicBool::new(settings.enabled),
            mode: AtomicU8::new(mode_index(settings.mode)),
            start_stop_sync: AtomicBool::new(settings.start_stop_sync),
            quantum_bits: AtomicU64::new(settings.quantum.to_bits()),
            settings_tx,
            stop: AtomicBool::new(false),
            thread: Mutex::new(None),
            out_seq: AtomicU64::new(0),
            out_playing: AtomicBool::new(false),
            out_beat: AtomicU64::new(0.0f64.to_bits()),
            out_bpm: AtomicU64::new(0.0f64.to_bits()),
            out_host_ms: AtomicU64::new(0.0f64.to_bits()),
            external: ExternalCells::default(),
            state: AtomicU8::new(STATE_OFF),
            status_bpm: AtomicU64::new(0.0f64.to_bits()),
            status_peers: AtomicU64::new(0),
            status_error: Mutex::new(String::new()),
        });
        let worker_bridge = Arc::clone(&bridge);
        let worker_settings = settings;
        let handle = thread::Builder::new()
            .name("ableton-link".to_string())
            .spawn(move || worker_loop(worker_bridge, worker_settings, settings_rx))
            .map_err(|error| format!("cannot start the Ableton Link worker: {error}"))?;
        if let Ok(mut slot) = bridge.thread.lock() {
            *slot = Some(handle);
        }
        Ok(bridge)
    }

    /// Installs a new settings section; the worker applies it on its next poll.
    pub fn apply_settings(&self, settings: &LinkSettings) {
        let settings = settings.clamped();
        self.enabled.store(settings.enabled, Ordering::Release);
        self.mode
            .store(mode_index(settings.mode), Ordering::Release);
        self.start_stop_sync
            .store(settings.start_stop_sync, Ordering::Release);
        self.quantum_bits
            .store(settings.quantum.to_bits(), Ordering::Release);
        let _ = self.settings_tx.send(settings);
    }

    /// Whether the feature is enabled in the settings.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// The effective mode: `off` while disabled.
    #[must_use]
    pub fn mode(&self) -> LinkMode {
        if !self.enabled() {
            return LinkMode::Off;
        }
        mode_from_index(self.mode.load(Ordering::Acquire))
    }

    /// Whether the incoming Link session leads the decks right now.
    #[must_use]
    pub fn follows_external(&self) -> bool {
        self.mode() == LinkMode::Sync
    }

    fn now_ms(&self) -> f64 {
        self.origin.elapsed().as_secs_f64() * 1000.0
    }

    /// Publishes the leader's beat and tempo for this block, called from the audio callback.
    pub fn publish_leader(&self, playing: bool, beat: f64, bpm: f64) {
        let host_ms = self.now_ms();
        let seq = self.out_seq.load(Ordering::Relaxed);
        self.out_seq.store(seq.wrapping_add(1), Ordering::SeqCst);
        self.out_playing.store(playing, Ordering::Relaxed);
        self.out_beat.store(
            if beat.is_finite() { beat } else { 0.0 }.to_bits(),
            Ordering::Relaxed,
        );
        self.out_bpm.store(
            if bpm.is_finite() { bpm } else { 0.0 }.to_bits(),
            Ordering::Relaxed,
        );
        self.out_host_ms.store(host_ms.to_bits(), Ordering::Relaxed);
        self.out_seq.store(seq.wrapping_add(2), Ordering::Release);
    }

    /// The leader as the worker reads it at `now_ms`; extrapolated from the last block.
    fn leader_sample(&self, now_ms: f64) -> LeaderView {
        for _ in 0..8 {
            let before = self.out_seq.load(Ordering::Acquire);
            if before & 1 != 0 {
                continue;
            }
            let playing = self.out_playing.load(Ordering::Relaxed);
            let beat = f64::from_bits(self.out_beat.load(Ordering::Relaxed));
            let bpm = f64::from_bits(self.out_bpm.load(Ordering::Relaxed));
            let sample_ms = f64::from_bits(self.out_host_ms.load(Ordering::Relaxed));
            let after = self.out_seq.load(Ordering::Acquire);
            if before != after {
                continue;
            }
            if !playing || !bpm.is_finite() || bpm <= 0.0 {
                return LeaderView {
                    playing: false,
                    beat: 0.0,
                    bpm: 0.0,
                };
            }
            let ahead_ms = (now_ms - sample_ms).clamp(0.0, 500.0);
            return LeaderView {
                playing: true,
                beat: beat + ahead_ms * bpm / 60_000.0,
                bpm,
            };
        }
        LeaderView {
            playing: false,
            beat: 0.0,
            bpm: 0.0,
        }
    }

    /// The Link session as the planner sees it, when sync mode is selected.
    #[must_use]
    pub fn external_reading(&self) -> Option<Reading> {
        if !self.follows_external() {
            return None;
        }
        let view = self.external.load()?;
        if !view.bpm.is_finite() || view.bpm <= 0.0 {
            return None;
        }
        let now_ms = self.now_ms();
        let dt_ms = (now_ms - view.measured_ms).max(0.0);
        let advance = if view.running {
            dt_ms * view.bpm / 60_000.0
        } else {
            0.0
        };
        Some(Reading {
            name: "ableton link",
            tempo_bpm: view.bpm,
            phase: Phase::of(view.phase + advance),
            age_ms: dt_ms,
            running: view.running,
        })
    }

    /// What the window draws for the Ableton Link block.
    #[must_use]
    pub fn report(&self) -> LinkReport {
        LinkReport {
            enabled: self.enabled(),
            mode: self.mode(),
            state: LinkState::from_code(self.state.load(Ordering::Acquire)),
            bpm: f64::from_bits(self.status_bpm.load(Ordering::Relaxed)),
            peers: self.status_peers.load(Ordering::Relaxed),
            error: self
                .status_error
                .lock()
                .map(|text| text.clone())
                .unwrap_or_default(),
        }
    }

    fn set_error(&self, error: impl Into<String>) {
        let error = error.into();
        if let Ok(mut slot) = self.status_error.lock()
            && *slot != error
        {
            if !error.is_empty() {
                eprintln!("dj-link: {error}");
            }
            *slot = error;
        }
    }

    fn set_status(&self, state: LinkState, bpm: f64, peers: u64) {
        self.state.store(state.code(), Ordering::Release);
        self.status_bpm.store(
            if bpm.is_finite() { bpm } else { 0.0 }.to_bits(),
            Ordering::Relaxed,
        );
        self.status_peers.store(peers, Ordering::Relaxed);
    }
}

impl Drop for LinkBridge {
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
struct LeaderView {
    playing: bool,
    beat: f64,
    bpm: f64,
}

fn drain_settings(rx: &Receiver<LinkSettings>, settings: &mut LinkSettings) -> bool {
    let mut changed = false;
    loop {
        match rx.try_recv() {
            Ok(next) => {
                *settings = next.clamped();
                changed = true;
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => return changed,
        }
    }
    changed
}

#[cfg(not(feature = "native"))]
fn worker_loop(bridge: Arc<LinkBridge>, initial: LinkSettings, rx: Receiver<LinkSettings>) {
    let mut settings = initial;
    while !bridge.stop.load(Ordering::Acquire) {
        drain_settings(&rx, &mut settings);
        bridge.external.clear();
        bridge.set_error(
            "Ableton Link is not built into this binary (build with the `link` feature and the SDK)",
        );
        bridge.set_status(LinkState::Off, 0.0, 0);
        thread::sleep(POLL);
    }
}

#[cfg(feature = "native")]
mod ffi {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct AblLink {
        pub imp: *mut c_void,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct AblSessionState {
        pub imp: *mut c_void,
    }

    unsafe extern "C" {
        pub fn abl_link_create(bpm: f64) -> AblLink;
        pub fn abl_link_destroy(link: AblLink);
        pub fn abl_link_enable(link: AblLink, enable: bool);
        pub fn abl_link_enable_start_stop_sync(link: AblLink, enabled: bool);
        pub fn abl_link_num_peers(link: AblLink) -> u64;
        pub fn abl_link_clock_micros(link: AblLink) -> i64;
        pub fn abl_link_create_session_state() -> AblSessionState;
        pub fn abl_link_destroy_session_state(state: AblSessionState);
        pub fn abl_link_capture_app_session_state(link: AblLink, state: AblSessionState);
        pub fn abl_link_commit_app_session_state(link: AblLink, state: AblSessionState);
        pub fn abl_link_tempo(state: AblSessionState) -> f64;
        pub fn abl_link_set_tempo(state: AblSessionState, bpm: f64, at_time: i64);
        pub fn abl_link_beat_at_time(state: AblSessionState, time: i64, quantum: f64) -> f64;
        pub fn abl_link_force_beat_at_time(
            state: AblSessionState,
            beat: f64,
            time: i64,
            quantum: f64,
        );
        pub fn abl_link_set_is_playing(state: AblSessionState, is_playing: bool, time: i64);
        pub fn abl_link_is_playing(state: AblSessionState) -> bool;
    }

    /// Owns the native Link object and the session state used on this worker thread.
    pub struct NativeLink {
        pub link: AblLink,
        pub state: AblSessionState,
    }

    impl NativeLink {
        pub fn new() -> Result<Self, String> {
            // SAFETY: no pointers cross into Link beyond the handles returned by the SDK; the
            // instance and the session state are created and destroyed on the same worker thread.
            let link = unsafe { abl_link_create(120.0) };
            if link.imp.is_null() {
                return Err("Ableton Link could not be created".to_string());
            }
            let state = unsafe { abl_link_create_session_state() };
            if state.imp.is_null() {
                unsafe { abl_link_destroy(link) };
                return Err("Ableton Link session state could not be created".to_string());
            }
            Ok(Self { link, state })
        }

        pub fn enable(&self, enabled: bool) {
            // SAFETY: `link` is a live handle owned by this value.
            unsafe { abl_link_enable(self.link, enabled) };
        }

        pub fn enable_start_stop_sync(&self, enabled: bool) {
            // SAFETY: `link` is a live handle owned by this value.
            unsafe { abl_link_enable_start_stop_sync(self.link, enabled) };
        }

        pub fn peers(&self) -> u64 {
            // SAFETY: `link` is a live handle owned by this value.
            unsafe { abl_link_num_peers(self.link) }
        }

        pub fn clock_micros(&self) -> i64 {
            // SAFETY: `link` is a live handle owned by this value.
            unsafe { abl_link_clock_micros(self.link) }
        }

        pub fn capture(&self) {
            // SAFETY: the session state belongs to this thread, as the SDK requires for app capture.
            unsafe { abl_link_capture_app_session_state(self.link, self.state) };
        }

        pub fn commit(&self) {
            // SAFETY: the session state belongs to this thread.
            unsafe { abl_link_commit_app_session_state(self.link, self.state) };
        }

        pub fn tempo(&self) -> f64 {
            // SAFETY: `state` is a live session-state handle.
            unsafe { abl_link_tempo(self.state) }
        }

        pub fn set_tempo(&self, bpm: f64, at_time: i64) {
            // SAFETY: `state` is a live session-state handle.
            unsafe { abl_link_set_tempo(self.state, bpm, at_time) };
        }

        pub fn beat_at(&self, time: i64, quantum: f64) -> f64 {
            // SAFETY: `state` is a live session-state handle.
            unsafe { abl_link_beat_at_time(self.state, time, quantum) }
        }

        pub fn force_beat_at(&self, beat: f64, time: i64, quantum: f64) {
            // SAFETY: `state` is a live session-state handle.
            unsafe { abl_link_force_beat_at_time(self.state, beat, time, quantum) };
        }

        pub fn set_playing(&self, playing: bool, time: i64) {
            // SAFETY: `state` is a live session-state handle.
            unsafe { abl_link_set_is_playing(self.state, playing, time) };
        }

        pub fn is_playing(&self) -> bool {
            // SAFETY: `state` is a live session-state handle.
            unsafe { abl_link_is_playing(self.state) }
        }
    }

    impl Drop for NativeLink {
        fn drop(&mut self) {
            // SAFETY: both handles were created together and are destroyed exactly once here.
            unsafe {
                abl_link_destroy_session_state(self.state);
                abl_link_destroy(self.link);
            }
        }
    }
}

#[cfg(feature = "native")]
fn worker_loop(bridge: Arc<LinkBridge>, initial: LinkSettings, rx: Receiver<LinkSettings>) {
    use ffi::NativeLink;

    let native = match NativeLink::new() {
        Ok(native) => native,
        Err(error) => {
            bridge.set_error(error);
            bridge.set_status(LinkState::Lost, 0.0, 0);
            while !bridge.stop.load(Ordering::Acquire) {
                thread::sleep(POLL);
            }
            return;
        }
    };
    let mut settings = initial;
    let mut linked = false;
    let mut last_commit_ms = -1.0e9_f64;
    while !bridge.stop.load(Ordering::Acquire) {
        if drain_settings(&rx, &mut settings) {
            bridge.set_error(String::new());
        }
        let active = settings.enabled && settings.mode != LinkMode::Off;
        if active != linked {
            native.enable(active);
            linked = active;
        }
        if !active {
            if settings.start_stop_sync {
                native.enable_start_stop_sync(false);
            }
            bridge.external.clear();
            bridge.set_status(LinkState::Off, 0.0, 0);
            thread::sleep(POLL);
            continue;
        }
        native.enable_start_stop_sync(settings.start_stop_sync);
        let now_ms = bridge.now_ms();
        let quantum = settings.quantum.max(0.25);
        match settings.mode {
            LinkMode::Off => {}
            LinkMode::Master => {
                if now_ms - last_commit_ms >= COMMIT_EVERY_MS {
                    last_commit_ms = now_ms;
                    native.capture();
                    let link_now = native.clock_micros();
                    let leader = bridge.leader_sample(now_ms);
                    if leader.playing && leader.bpm.is_finite() && leader.bpm > 0.0 {
                        native.set_tempo(leader.bpm, link_now);
                        native.force_beat_at(leader.beat, link_now, quantum);
                        if settings.start_stop_sync {
                            native.set_playing(true, link_now);
                        }
                    } else if settings.start_stop_sync {
                        native.set_playing(false, link_now);
                    }
                    native.commit();
                }
                let leader = bridge.leader_sample(now_ms);
                let peers = native.peers();
                bridge.external.clear();
                bridge.set_status(
                    if leader.playing {
                        LinkState::Sending
                    } else {
                        LinkState::Stopped
                    },
                    if leader.playing { leader.bpm } else { 0.0 },
                    peers,
                );
            }
            LinkMode::Sync => {
                native.capture();
                let link_now = native.clock_micros();
                let tempo = native.tempo();
                let beat = native.beat_at(link_now, quantum);
                let running = if settings.start_stop_sync {
                    native.is_playing()
                } else {
                    true
                };
                let peers = native.peers();
                let valid = peers > 0 && tempo.is_finite() && tempo > 0.0 && beat.is_finite();
                if valid {
                    bridge.external.store(tempo, beat, now_ms, running);
                } else {
                    bridge.external.clear();
                }
                let state = if !valid {
                    LinkState::Lost
                } else if !running {
                    LinkState::Stopped
                } else {
                    LinkState::Locked
                };
                bridge.set_status(state, if valid { tempo } else { 0.0 }, peers);
            }
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unwraps a `Result` without the `expect` the workspace lints reject even in tests.
    fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{what}: {error:?}"),
        }
    }

    #[test]
    fn a_stub_bridge_reports_the_missing_feature_without_leaving_the_process() {
        let bridge = ok(
            LinkBridge::start(&LinkSettings {
                enabled: true,
                mode: LinkMode::Master,
                ..LinkSettings::default()
            }),
            "the stub worker starts",
        );
        // Let the worker take its first turn.
        thread::sleep(Duration::from_millis(10));
        let report = bridge.report();
        assert!(report.enabled);
        assert_eq!(report.mode, LinkMode::Master);
        #[cfg(not(feature = "native"))]
        assert!(
            report.error.contains("not built"),
            "stub error: {}",
            report.error
        );
        assert!(bridge.external_reading().is_none());
    }

    #[test]
    fn the_leader_sample_extrapolates_from_the_block_to_now() {
        let bridge = ok(LinkBridge::start(&LinkSettings::default()), "starts");
        bridge.publish_leader(true, 4.0, 120.0);
        let at = bridge.now_ms() + 100.0;
        let sample = bridge.leader_sample(at);
        assert!(sample.playing);
        assert!((sample.beat - 4.2).abs() < 0.02, "{}", sample.beat);
        bridge.publish_leader(false, 0.0, 0.0);
        assert!(!bridge.leader_sample(at).playing);
    }

    #[cfg(feature = "native")]
    #[test]
    fn the_native_sdk_advances_the_beat_at_the_session_tempo() {
        let native = ok(ffi::NativeLink::new(), "native Link creates");
        native.capture();
        let now = native.clock_micros();
        let a = native.beat_at(now, 4.0);
        let b = native.beat_at(now + 500_000, 4.0);
        assert!((b - a - 1.0).abs() < 0.01, "beat step {a} -> {b}");
    }
}
