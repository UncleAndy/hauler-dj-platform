//! The MIDI clock bridge: outgoing ticks from the beat timeline and an incoming clock as an
//! external tempo source (DJP-SYNC-006, C18).
//!
//! One non-real-time worker owns both MIDI ports: only one direction runs at a time (`master` sends,
//! `slave` follows), and the audio callback only writes and reads atomics. The engine publishes the
//! leader's beat and tempo here every block and asks for the incoming clock as a [`Reading`]; the
//! worker opens the port, keeps the tick grid (24 PPQN) or estimates tempo from incoming ticks, and
//! reports what it sees for the window.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use dj_config::{MidiClockMode, MidiClockSettings};
use dj_sync::midi::{
    ClockOutput, ClockOutputEvent, LeaderSample, MidiClockMessage, MidiClockSnapshot,
    MidiClockTracker,
};
use dj_sync::{COAST_MS, LockState, Phase, Reading};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput};

use crate::{MidiMessage, OutMessage};

/// How often the worker wakes when there is nothing to schedule.
const POLL: Duration = Duration::from_millis(1);
/// How often the input side asks for a message while it still has status to publish.
const INPUT_POLL: Duration = Duration::from_millis(1);
/// How long a failed port open (or a port that vanished) waits before trying again.
const REOPEN_AFTER: Duration = Duration::from_millis(500);
/// How often an open port is compared with the list the system has now: a powered-down device
/// disappears from the MIDI list, and the old connection does not come back with it.
const PRESENCE_POLL: Duration = Duration::from_millis(250);
/// An input clock that is running but silent for this long gets a fresh connection even when the
/// port name is still listed: a quick power cycle can bring the name back at a new address.
const INPUT_STALL_REOPEN_MS: f64 = 1200.0;
/// Time a freshly opened connection is given for its first tick before it counts as stalled: a
/// reopening must not close itself in the millisecond before the first Clock arrives.
const INPUT_FIRST_TICK_GRACE: Duration = Duration::from_millis(500);

const MODE_OFF: u8 = 0;
const MODE_MASTER: u8 = 1;
const MODE_SLAVE: u8 = 2;

const STATE_OFF: u8 = 0;
const STATE_SENDING: u8 = 1;
const STATE_STOPPED: u8 = 2;
const STATE_LOCKED: u8 = 3;
const STATE_COASTING: u8 = 4;
const STATE_LOST: u8 = 5;

fn mode_index(mode: MidiClockMode) -> u8 {
    match mode {
        MidiClockMode::Off => MODE_OFF,
        MidiClockMode::Master => MODE_MASTER,
        MidiClockMode::Slave => MODE_SLAVE,
    }
}

fn mode_from_index(index: u8) -> MidiClockMode {
    match index {
        MODE_MASTER => MidiClockMode::Master,
        MODE_SLAVE => MidiClockMode::Slave,
        _ => MidiClockMode::Off,
    }
}

/// What the window draws in its MIDI block (plain, mapped to the wire by the engine).
#[derive(Debug, Clone, PartialEq)]
pub struct ClockReport {
    /// Whether the feature is enabled in the settings.
    pub enabled: bool,
    /// Effective mode: `off` when disabled.
    pub mode: MidiClockMode,
    /// The clock's state as one word.
    pub state: ClockState,
    /// Master: the leader's tempo; slave: the estimated incoming tempo; zero when none.
    pub bpm: f64,
    /// RMS jitter of incoming ticks, milliseconds.
    pub jitter_ms: f64,
    /// Missing ticks counted by the incoming tracker.
    pub gaps: u32,
    /// Ticks seen by the incoming tracker.
    pub ticks: u64,
    /// The last port error, if any.
    pub error: String,
}

/// The clock bridge's state for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockState {
    /// Disabled or mode `off`.
    Off,
    /// Master mode with a running transport.
    Sending,
    /// Master mode waiting for a leader, or slave mode with the transport stopped.
    Stopped,
    /// Slave mode: ticks are fresh.
    Locked,
    /// Slave mode: ticks are late but still followed.
    Coasting,
    /// Slave mode: the clock is gone.
    Lost,
}

impl ClockState {
    fn code(self) -> u8 {
        match self {
            Self::Off => STATE_OFF,
            Self::Sending => STATE_SENDING,
            Self::Stopped => STATE_STOPPED,
            Self::Locked => STATE_LOCKED,
            Self::Coasting => STATE_COASTING,
            Self::Lost => STATE_LOST,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            STATE_SENDING => Self::Sending,
            STATE_STOPPED => Self::Stopped,
            STATE_LOCKED => Self::Locked,
            STATE_COASTING => Self::Coasting,
            STATE_LOST => Self::Lost,
            _ => Self::Off,
        }
    }
}

/// One coherent reading of the incoming clock, written by the worker and read by the callback.
#[derive(Debug, Clone, Copy)]
struct ExternalView {
    bpm: f64,
    phase: f64,
    measured_ms: f64,
    overdue_ms: f64,
    running: bool,
}

/// The last incoming clock estimate, published with a seqlock so the callback never sees half of
/// one update.
#[derive(Debug, Default)]
struct ExternalCells {
    seq: AtomicU64,
    valid: AtomicBool,
    running: AtomicBool,
    bpm: AtomicU64,
    phase: AtomicU64,
    measured_ms: AtomicU64,
    overdue_ms: AtomicU64,
}

impl ExternalCells {
    fn store(&self, snapshot: &MidiClockSnapshot, measured_ms: f64) {
        let seq = self.seq.load(Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(1), Ordering::SeqCst);
        self.valid.store(snapshot.tempo_known, Ordering::Relaxed);
        self.running.store(snapshot.running, Ordering::Relaxed);
        self.bpm.store(snapshot.bpm.to_bits(), Ordering::Relaxed);
        self.phase
            .store(snapshot.phase.value().to_bits(), Ordering::Relaxed);
        self.measured_ms
            .store(measured_ms.to_bits(), Ordering::Relaxed);
        self.overdue_ms
            .store(snapshot.overdue_ms.to_bits(), Ordering::Relaxed);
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
            let overdue_ms = f64::from_bits(self.overdue_ms.load(Ordering::Relaxed));
            let after = self.seq.load(Ordering::Acquire);
            if before == after {
                return valid.then_some(ExternalView {
                    bpm,
                    phase,
                    measured_ms,
                    overdue_ms,
                    running,
                });
            }
        }
        None
    }
}

/// The bridge shared by the render callback, the settings watcher and the publisher.
pub struct ClockBridge {
    origin: Instant,
    enabled: AtomicBool,
    mode: AtomicU8,
    settings_tx: Sender<MidiClockSettings>,
    stop: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
    // The leader timeline, published by the callback with a seqlock.
    out_seq: AtomicU64,
    out_playing: AtomicBool,
    out_beat: AtomicU64,
    out_bpm: AtomicU64,
    out_host_ms: AtomicU64,
    // Incoming clock estimate, read by the callback.
    external: ExternalCells,
    // Status for the window.
    state: AtomicU8,
    status_bpm: AtomicU64,
    status_jitter: AtomicU64,
    status_gaps: AtomicU32,
    status_ticks: AtomicU64,
    status_error: Mutex<String>,
}

impl ClockBridge {
    /// Starts the worker. It opens no port until the settings enable a mode.
    pub fn start(settings: &MidiClockSettings) -> Result<Arc<Self>, String> {
        let settings = settings.clamped();
        let origin = Instant::now();
        let (settings_tx, settings_rx) = mpsc::channel();
        let bridge = Arc::new(Self {
            origin,
            enabled: AtomicBool::new(settings.enabled),
            mode: AtomicU8::new(mode_index(settings.mode)),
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
            status_jitter: AtomicU64::new(0.0f64.to_bits()),
            status_gaps: AtomicU32::new(0),
            status_ticks: AtomicU64::new(0),
            status_error: Mutex::new(String::new()),
        });
        let worker_bridge = Arc::clone(&bridge);
        let worker_settings = settings;
        let handle = thread::Builder::new()
            .name("midi-clock".to_string())
            .spawn(move || worker(worker_bridge, worker_settings, settings_rx))
            .map_err(|error| format!("cannot start the MIDI clock worker: {error}"))?;
        if let Ok(mut slot) = bridge.thread.lock() {
            *slot = Some(handle);
        }
        Ok(bridge)
    }

    /// Installs a new settings section. Ports reopen on the worker's next poll.
    pub fn apply_settings(&self, settings: &MidiClockSettings) {
        let settings = settings.clamped();
        self.enabled.store(settings.enabled, Ordering::Release);
        self.mode
            .store(mode_index(settings.mode), Ordering::Release);
        let _ = self.settings_tx.send(settings);
    }

    /// Whether the feature is enabled in the settings.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// The mode the bridge runs with: `off` while disabled.
    #[must_use]
    pub fn mode(&self) -> MidiClockMode {
        if !self.enabled() {
            return MidiClockMode::Off;
        }
        mode_from_index(self.mode.load(Ordering::Acquire))
    }

    /// Whether the incoming clock leads the decks right now (slave mode selected).
    #[must_use]
    pub fn follows_external(&self) -> bool {
        self.mode() == MidiClockMode::Slave
    }

    fn now_ms(&self) -> f64 {
        self.origin.elapsed().as_secs_f64() * 1000.0
    }

    /// Publishes the leader's beat and tempo for this block, called from the audio callback.
    ///
    /// Only atomic stores: no allocation, no lock, no clock call of its own beyond the origin's
    /// elapsed time.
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

    fn leader_sample(&self, now_ms: f64) -> LeaderSample {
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
                return LeaderSample {
                    playing: false,
                    beat: 0.0,
                    bpm: 0.0,
                };
            }
            // Extrapolate from where the block left the leader to the instant of this poll.
            let ahead_ms = (now_ms - sample_ms).clamp(0.0, 500.0);
            return LeaderSample {
                playing: true,
                beat: beat + ahead_ms * bpm / 60_000.0,
                bpm,
            };
        }
        LeaderSample {
            playing: false,
            beat: 0.0,
            bpm: 0.0,
        }
    }

    /// The incoming clock as the planner reads it at this instant, when slave mode is selected.
    ///
    /// Called from the audio callback, so it only loads atomics and reads the monotonic clock.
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
            name: "midi clock",
            tempo_bpm: view.bpm,
            phase: Phase::of(view.phase + advance),
            age_ms: view.overdue_ms + dt_ms,
            running: view.running,
        })
    }

    /// What the window draws for the MIDI block.
    #[must_use]
    pub fn report(&self) -> ClockReport {
        let error = self
            .status_error
            .lock()
            .map(|text| text.clone())
            .unwrap_or_default();
        ClockReport {
            enabled: self.enabled(),
            mode: self.mode(),
            state: ClockState::from_code(self.state.load(Ordering::Acquire)),
            bpm: f64::from_bits(self.status_bpm.load(Ordering::Relaxed)),
            jitter_ms: f64::from_bits(self.status_jitter.load(Ordering::Relaxed)),
            gaps: self.status_gaps.load(Ordering::Relaxed),
            ticks: self.status_ticks.load(Ordering::Relaxed),
            error,
        }
    }

    fn set_error(&self, error: impl Into<String>) {
        let error = error.into();
        if let Ok(mut slot) = self.status_error.lock()
            && *slot != error
        {
            if !error.is_empty() {
                eprintln!("dj-midi: {error}");
            }
            *slot = error;
        }
    }

    fn set_status(&self, state: ClockState, bpm: f64, jitter_ms: f64, gaps: u32, ticks: u64) {
        self.state.store(state.code(), Ordering::Release);
        self.status_bpm.store(
            if bpm.is_finite() { bpm } else { 0.0 }.to_bits(),
            Ordering::Relaxed,
        );
        self.status_jitter.store(
            if jitter_ms.is_finite() {
                jitter_ms
            } else {
                0.0
            }
            .to_bits(),
            Ordering::Relaxed,
        );
        self.status_gaps.store(gaps, Ordering::Relaxed);
        self.status_ticks.store(ticks, Ordering::Relaxed);
    }
}

impl Drop for ClockBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut slot) = self.thread.lock()
            && let Some(handle) = slot.take()
        {
            let _ = handle.join();
        }
    }
}

struct OutputPort {
    /// The setting text the port was opened for: changing the setting reopens the port.
    wanted: String,
    output: crate::Output,
    clock: ClockOutput,
}

struct ClockInput {
    #[allow(dead_code)]
    name: String,
    /// The setting text the port was opened for.
    wanted: String,
    receiver: Receiver<(f64, Vec<u8>)>,
    #[allow(dead_code)]
    connection: MidiInputConnection<()>,
}

/// A MIDI client kept for the lifetime of an open port, used only to read the port list: creating
/// a fresh client for every check would announce a new ALSA client to other programs twice a second.
enum PortProbe {
    Input(MidiInput),
    Output(MidiOutput),
}

/// Whether the configured port still exists in the system's current MIDI list.
fn midi_port_present(input: bool, wanted: &str, probe: &mut Option<PortProbe>) -> bool {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return false;
    }
    if input {
        if !matches!(probe, Some(PortProbe::Input(_))) {
            *probe = MidiInput::new("hauler-dj-clock-probe")
                .ok()
                .map(PortProbe::Input);
        }
        let Some(PortProbe::Input(midi)) = probe.as_ref() else {
            return false;
        };
        let ports: Vec<String> = midi
            .ports()
            .iter()
            .filter_map(|port| midi.port_name(port).ok())
            .filter(|name| !crate::is_placeholder_port(name))
            .collect();
        crate::pick_port(&ports, Some(wanted)).is_ok()
    } else {
        if !matches!(probe, Some(PortProbe::Output(_))) {
            *probe = MidiOutput::new("hauler-dj-clock-probe")
                .ok()
                .map(PortProbe::Output);
        }
        let Some(PortProbe::Output(midi)) = probe.as_ref() else {
            return false;
        };
        let ports: Vec<String> = midi
            .ports()
            .iter()
            .filter_map(|port| midi.port_name(port).ok())
            .filter(|name| !crate::is_placeholder_port(name))
            .collect();
        crate::pick_output_port(&ports, Some(wanted)).is_ok()
    }
}

fn open_clock_input(wanted: &str, origin: Instant) -> Result<ClockInput, String> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return Err("no MIDI input port selected for the incoming clock".to_string());
    }
    let wanted_setting = wanted.to_string();
    let mut input = MidiInput::new("hauler-dj-clock")
        .map_err(|error| format!("MIDI is not available: {error}"))?;
    input.ignore(Ignore::None);
    let ports = input.ports();
    let names: Vec<String> = ports
        .iter()
        .filter_map(|port| input.port_name(port).ok())
        .collect();
    let chosen = crate::pick_port(&names, Some(wanted))?;
    let port = ports
        .iter()
        .find(|port| input.port_name(port).ok().as_deref() == Some(chosen.as_str()))
        .ok_or_else(|| {
            format!("the MIDI input port {chosen:?} disappeared before it could be opened")
        })?
        .clone();
    let (sender, receiver) = mpsc::channel();
    let connection = input
        .connect(
            &port,
            "hauler-dj-clock",
            move |_stamp, message, _| {
                let host_ms = origin.elapsed().as_secs_f64() * 1000.0;
                let _ = sender.send((host_ms, message.to_vec()));
            },
            (),
        )
        .map_err(|error| format!("the MIDI input port {chosen:?} could not be opened: {error}"))?;
    Ok(ClockInput {
        name: chosen,
        wanted: wanted_setting,
        receiver,
        connection,
    })
}

fn out_message(event: ClockOutputEvent) -> OutMessage {
    match event {
        ClockOutputEvent::Tick => OutMessage::Clock,
        ClockOutputEvent::Start => OutMessage::Start,
        ClockOutputEvent::Continue => OutMessage::Continue,
        ClockOutputEvent::Stop => OutMessage::Stop,
        ClockOutputEvent::SongPosition(position) => OutMessage::SongPosition { position },
    }
}

fn clock_message(message: MidiMessage, input_clock_only: bool) -> Option<MidiClockMessage> {
    match message {
        MidiMessage::Clock => Some(MidiClockMessage::Tick),
        _ if input_clock_only => None,
        MidiMessage::Start => Some(MidiClockMessage::Start),
        MidiMessage::Continue => Some(MidiClockMessage::Continue),
        MidiMessage::Stop => Some(MidiClockMessage::Stop),
        MidiMessage::SongPosition { position } => Some(MidiClockMessage::SongPosition(position)),
        _ => None,
    }
}

/// Whether an open input looks stalled and should be reopened: a running transport with no ticks,
/// or ticks older than the stall limit. A connection that has not yet had its first tick gets a
/// grace period — assuming running on reconnect must not close the connection before Clock arrives.
fn input_stalled(snapshot: &MidiClockSnapshot, since_open: Duration) -> bool {
    snapshot.running
        && if snapshot.ticks == 0 {
            since_open >= INPUT_FIRST_TICK_GRACE
        } else {
            snapshot.overdue_ms > INPUT_STALL_REOPEN_MS
        }
}

struct Worker {
    bridge: Arc<ClockBridge>,
    config: MidiClockSettings,
    active_mode: MidiClockMode,
    output: Option<OutputPort>,
    input: Option<ClockInput>,
    tracker: MidiClockTracker,
    last_attempt: Option<Instant>,
    /// When the open port was last compared with the system's MIDI list.
    last_probe: Instant,
    /// Client used to read the current MIDI list without announcing a new client every check.
    probe: Option<PortProbe>,
    /// The transport was running when the input port was lost; the reopened connection assumes the
    /// same state because the device does not send Start again for a clock that never stopped.
    resume_running: bool,
    /// `input_clock_only` the open input was made under: changing the switch reopens the input so
    /// the tracker starts in the right transport state.
    input_clock_only_applied: bool,
    /// When the input connection was last opened, for the first-tick grace of the stall watchdog.
    input_opened_at: Instant,
}

impl Worker {
    fn now_ms(&self) -> f64 {
        self.bridge.now_ms()
    }

    fn close_output(&mut self) {
        self.probe = None;
        if let Some(mut port) = self.output.take() {
            let mut events = Vec::new();
            port.clock.finish(&mut events);
            for event in events {
                let _ = port.output.send(out_message(event));
            }
        }
    }

    fn close_input(&mut self) {
        self.probe = None;
        self.input = None;
        self.tracker = MidiClockTracker::new();
        self.bridge.external.clear();
    }

    /// Drops an input that went away (port vanished, connection closed, ticks stalled) and keeps
    /// the transport state it had: the same device may come back while still running its clock.
    fn lose_input(&mut self) {
        self.resume_running = self.resume_running || self.tracker.is_running();
        self.close_input();
    }

    fn reconcile(&mut self) {
        let mode = self.bridge.mode();
        if mode != self.active_mode {
            self.close_output();
            self.close_input();
            self.resume_running = false;
            self.active_mode = mode;
            self.last_attempt = None;
            self.last_probe = Instant::now();
        }
        // Compare with the setting the port was opened for, not with the exact port name:
        // a configured substring opens a longer name and must not look like a changed setting.
        if self
            .output
            .as_ref()
            .is_some_and(|port| port.wanted != self.config.output_port)
        {
            self.close_output();
            self.last_attempt = None;
        }
        if self
            .input
            .as_ref()
            .is_some_and(|input| input.wanted != self.config.input_port)
            || (self.input.is_some()
                && self.input_clock_only_applied != self.config.input_clock_only)
        {
            self.close_input();
            self.resume_running = false;
            self.last_attempt = None;
        }
        self.input_clock_only_applied = self.config.input_clock_only;
        if mode == MidiClockMode::Off {
            self.resume_running = false;
            self.bridge.external.clear();
            self.bridge.set_error(String::new());
        }
    }

    fn can_attempt(&mut self, now: Instant) -> bool {
        match self.last_attempt {
            Some(last) if now.duration_since(last) < REOPEN_AFTER => false,
            _ => {
                self.last_attempt = Some(now);
                true
            }
        }
    }

    fn run(&mut self, settings_rx: &Receiver<MidiClockSettings>) {
        loop {
            if self.bridge.stop.load(Ordering::Acquire) {
                self.close_output();
                return;
            }
            let mut settings_changed = false;
            loop {
                match settings_rx.try_recv() {
                    Ok(next) => {
                        self.config = next.clamped();
                        settings_changed = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.close_output();
                        return;
                    }
                }
            }
            if settings_changed {
                self.last_attempt = None;
            }
            self.reconcile();
            match self.active_mode {
                MidiClockMode::Off => {
                    self.bridge.set_status(ClockState::Off, 0.0, 0.0, 0, 0);
                    thread::sleep(POLL);
                }
                MidiClockMode::Master => self.run_master(),
                MidiClockMode::Slave => self.run_slave(),
            }
        }
    }

    fn run_master(&mut self) {
        let now_instant = Instant::now();
        if self.output.is_none() {
            if self.config.output_port.is_empty() {
                self.bridge
                    .set_error("no MIDI output port selected for the master clock");
                self.bridge.set_status(ClockState::Stopped, 0.0, 0.0, 0, 0);
                thread::sleep(POLL);
                return;
            }
            if !self.can_attempt(now_instant) {
                thread::sleep(POLL);
                return;
            }
            match crate::open_output(Some(&self.config.output_port)) {
                Ok(output) => {
                    let wanted = self.config.output_port.clone();
                    self.output = Some(OutputPort {
                        wanted,
                        output,
                        clock: ClockOutput::new(),
                    });
                    self.last_probe = Instant::now();
                    self.bridge.set_error(String::new());
                }
                Err(error) => {
                    self.bridge.set_error(format!("MIDI clock output: {error}"));
                    self.bridge.set_status(ClockState::Stopped, 0.0, 0.0, 0, 0);
                    thread::sleep(POLL);
                    return;
                }
            }
        }
        // The device can be switched off while the connection stays open in the driver: asking the
        // system for the port list is what notices. A port that vanished is closed and opened again
        // when it comes back, instead of writing clock into a dead destination forever.
        if self.output.is_some() && self.last_probe.elapsed() >= PRESENCE_POLL {
            self.last_probe = Instant::now();
            if !midi_port_present(false, &self.config.output_port, &mut self.probe) {
                self.bridge.set_error(format!(
                    "MIDI clock output: the port {:?} is gone; waiting for it to come back",
                    self.config.output_port
                ));
                self.close_output();
                self.last_attempt = Some(Instant::now());
                self.bridge.set_status(ClockState::Stopped, 0.0, 0.0, 0, 0);
                thread::sleep(POLL);
                return;
            }
        }
        let now_ms = self.now_ms();
        let leader = self.bridge.leader_sample(now_ms);
        let offset_ms = self.config.offset_ms;
        let Some(port) = self.output.as_mut() else {
            thread::sleep(POLL);
            return;
        };
        let (events, deadline) = port.clock.poll(now_ms, Some(leader), offset_ms);
        let mut send_failed = None;
        for event in events {
            if let Err(error) = port.output.send(out_message(event)) {
                send_failed = Some(error);
                break;
            }
        }
        if let Some(error) = send_failed {
            self.bridge.set_error(format!("MIDI clock output: {error}"));
            self.close_output();
            self.last_attempt = Some(Instant::now());
            thread::sleep(POLL);
            return;
        }
        let playing = port.clock.playing();
        let bpm = if playing && leader.bpm.is_finite() {
            leader.bpm
        } else {
            0.0
        };
        self.bridge.set_status(
            if playing {
                ClockState::Sending
            } else {
                ClockState::Stopped
            },
            bpm,
            0.0,
            0,
            0,
        );
        let sleep_ms = deadline
            .map(|at| (at - self.now_ms()).clamp(0.05, 1.0))
            .unwrap_or(1.0);
        thread::sleep(Duration::from_secs_f64(sleep_ms / 1000.0));
    }

    fn run_slave(&mut self) {
        if self.input.is_none() {
            if self.config.input_port.is_empty() {
                self.bridge
                    .set_error("no MIDI input port selected for the incoming clock");
                self.bridge.set_status(ClockState::Lost, 0.0, 0.0, 0, 0);
                thread::sleep(POLL);
                return;
            }
            let now_instant = Instant::now();
            if !self.can_attempt(now_instant) {
                thread::sleep(POLL);
                return;
            }
            match open_clock_input(&self.config.input_port, self.bridge.origin) {
                Ok(input) => {
                    self.input = Some(input);
                    self.input_clock_only_applied = self.config.input_clock_only;
                    self.input_opened_at = Instant::now();
                    self.tracker = MidiClockTracker::new();
                    if std::mem::take(&mut self.resume_running) || self.config.input_clock_only {
                        self.tracker.assume_running();
                    }
                    self.bridge.external.clear();
                    self.last_probe = Instant::now();
                    self.bridge.set_error(String::new());
                }
                Err(error) => {
                    self.bridge.set_error(format!("MIDI clock input: {error}"));
                    self.bridge.set_status(ClockState::Lost, 0.0, 0.0, 0, 0);
                    thread::sleep(POLL);
                    return;
                }
            }
        }
        // The input port can vanish with the device while its connection object remains: the list
        // the system publishes now is the truth, and a missing port is closed so the next attempt
        // opens the port that comes back under the same name.
        if self.input.is_some() && self.last_probe.elapsed() >= PRESENCE_POLL {
            self.last_probe = Instant::now();
            if !midi_port_present(true, &self.config.input_port, &mut self.probe) {
                self.bridge.set_error(format!(
                    "MIDI clock input: the port {:?} is gone; waiting for it to come back",
                    self.config.input_port
                ));
                self.lose_input();
                self.last_attempt = Some(Instant::now());
                self.bridge.set_status(ClockState::Lost, 0.0, 0.0, 0, 0);
                thread::sleep(POLL);
                return;
            }
        }
        let Some(input) = self.input.as_ref() else {
            thread::sleep(POLL);
            return;
        };
        let mut received = false;
        let mut disconnected = false;
        loop {
            match input.receiver.try_recv() {
                Ok((arrival_ms, bytes)) => {
                    received = true;
                    if let Some(message) = crate::parse(&bytes)
                        && let Some(clock) = clock_message(message, self.config.input_clock_only)
                    {
                        self.tracker.handle(clock, arrival_ms);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            self.bridge
                .set_error("the MIDI clock input stopped answering");
            self.lose_input();
            self.last_attempt = Some(Instant::now());
            return;
        }
        if !received && let Some(input) = self.input.as_ref() {
            // Wait a short poll for the next message; the timestamp is the one the driver gave,
            // so a millisecond of waiting does not move the tick on the host timeline.
            match input.receiver.recv_timeout(INPUT_POLL) {
                Ok((arrival_ms, bytes)) => {
                    if let Some(message) = crate::parse(&bytes)
                        && let Some(clock) = clock_message(message, self.config.input_clock_only)
                    {
                        self.tracker.handle(clock, arrival_ms);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.bridge
                        .set_error("the MIDI clock input stopped answering");
                    self.lose_input();
                    self.last_attempt = Some(Instant::now());
                    return;
                }
            }
        }
        let now_ms = self.now_ms();
        let snapshot = self.tracker.snapshot(now_ms, self.config.offset_ms);
        // A driver may preserve the port name across a quick power cycle at a new address: the
        // old connection then hears nothing while the list still shows the port. Silence that
        // outlasts the transport is treated as a vanished connection and opened fresh. A fresh
        // connection gets a grace period for its first tick: with the transport assumed running
        // its empty tracker would otherwise look stalled at once and close before Clock arrives.
        let stalled = input_stalled(&snapshot, self.input_opened_at.elapsed());
        if stalled {
            self.bridge
                .set_error("MIDI clock input: the ticks stopped; reopening the port");
            self.lose_input();
            self.last_attempt = Some(Instant::now());
            self.bridge.set_status(ClockState::Lost, 0.0, 0.0, 0, 0);
            thread::sleep(POLL);
            return;
        }
        self.bridge.external.store(&snapshot, now_ms);
        let state = if !snapshot.tempo_known {
            if snapshot.ticks == 0 {
                ClockState::Lost
            } else {
                ClockState::Coasting
            }
        } else if snapshot.overdue_ms > COAST_MS {
            ClockState::Lost
        } else if !snapshot.running {
            ClockState::Stopped
        } else {
            match LockState::of(snapshot.overdue_ms) {
                LockState::Locked => ClockState::Locked,
                LockState::Coasting => ClockState::Coasting,
                LockState::Lost => ClockState::Lost,
            }
        };
        self.bridge.set_status(
            state,
            snapshot.bpm,
            snapshot.jitter_ms,
            snapshot.gaps,
            snapshot.ticks,
        );
    }
}

fn worker(
    bridge: Arc<ClockBridge>,
    settings: MidiClockSettings,
    settings_rx: Receiver<MidiClockSettings>,
) {
    let active_mode = bridge.mode();
    let input_clock_only = settings.input_clock_only;
    let mut worker = Worker {
        bridge,
        config: settings,
        active_mode,
        output: None,
        input: None,
        tracker: MidiClockTracker::new(),
        last_attempt: None,
        last_probe: Instant::now(),
        probe: None,
        resume_running: false,
        input_clock_only_applied: input_clock_only,
        input_opened_at: Instant::now(),
    };
    worker.run(&settings_rx);
}

/// Unwraps a `Result` without the `expect` the workspace lints reject even in tests.
#[cfg(test)]
fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// Unwraps an `Option` the test has already proved is `Some`.
#[cfg(test)]
fn some<T>(value: Option<T>, what: &str) -> T {
    match value {
        Some(value) => value,
        None => panic!("{what}: nothing there"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_only_input_ignores_transport_messages_and_keeps_plain_input_using_them() {
        assert_eq!(
            clock_message(MidiMessage::Clock, true),
            Some(MidiClockMessage::Tick)
        );
        assert_eq!(clock_message(MidiMessage::Start, true), None);
        assert_eq!(clock_message(MidiMessage::Continue, true), None);
        assert_eq!(clock_message(MidiMessage::Stop, true), None);
        assert_eq!(
            clock_message(MidiMessage::SongPosition { position: 32 }, true),
            None
        );
        assert_eq!(
            clock_message(MidiMessage::Start, false),
            Some(MidiClockMessage::Start)
        );
        assert_eq!(
            clock_message(MidiMessage::Stop, false),
            Some(MidiClockMessage::Stop)
        );
    }

    #[test]
    fn a_fresh_connection_is_not_stalled_before_its_first_tick() {
        let empty = MidiClockSnapshot {
            bpm: 0.0,
            phase: Phase::of(0.0),
            overdue_ms: f64::INFINITY,
            running: true,
            jitter_ms: 0.0,
            gaps: 0,
            ticks: 0,
            tempo_known: false,
        };
        assert!(!input_stalled(&empty, Duration::from_millis(50)));
        assert!(input_stalled(&empty, INPUT_FIRST_TICK_GRACE));
        let ticking = MidiClockSnapshot {
            bpm: 120.0,
            ticks: 24,
            overdue_ms: 100.0,
            ..empty
        };
        assert!(!input_stalled(&ticking, Duration::from_secs(10)));
        let late = MidiClockSnapshot {
            overdue_ms: INPUT_STALL_REOPEN_MS + 1.0,
            ..ticking
        };
        assert!(input_stalled(&late, Duration::from_secs(10)));
    }

    #[test]
    fn a_disabled_bridge_opens_no_port_and_reports_off() {
        let bridge = ok(
            ClockBridge::start(&MidiClockSettings::default()),
            "the bridge starts",
        );
        assert!(!bridge.enabled());
        assert_eq!(bridge.mode(), MidiClockMode::Off);
        assert!(bridge.external_reading().is_none());
        let report = bridge.report();
        assert!(!report.enabled);
        assert_eq!(report.mode, MidiClockMode::Off);
        assert_eq!(report.state, ClockState::Off);
        assert!(report.error.is_empty());
    }

    #[test]
    fn mode_is_off_while_disabled_and_follows_the_settings_when_enabled() {
        let bridge = ok(
            ClockBridge::start(&MidiClockSettings {
                enabled: false,
                mode: MidiClockMode::Slave,
                ..MidiClockSettings::default()
            }),
            "the bridge starts",
        );
        assert_eq!(bridge.mode(), MidiClockMode::Off);
        bridge.apply_settings(&MidiClockSettings {
            enabled: true,
            mode: MidiClockMode::Off,
            ..MidiClockSettings::default()
        });
        assert_eq!(bridge.mode(), MidiClockMode::Off);
        bridge.apply_settings(&MidiClockSettings {
            enabled: true,
            mode: MidiClockMode::Master,
            ..MidiClockSettings::default()
        });
        assert_eq!(bridge.mode(), MidiClockMode::Master);
        assert!(!bridge.follows_external());
        // An unknown or working port never stops the engine: the worker only sets an error.
        let report = bridge.report();
        assert!(report.enabled);
        assert_eq!(report.mode, MidiClockMode::Master);
    }

    #[test]
    fn the_external_reading_is_none_until_slave_mode_and_connects_phase_to_time() {
        let bridge = ok(
            ClockBridge::start(&MidiClockSettings::default()),
            "the bridge starts",
        );
        assert!(bridge.external_reading().is_none());
        // A stored clock view only answers in slave mode.
        let snapshot = MidiClockSnapshot {
            bpm: 120.0,
            phase: Phase::of(0.0),
            overdue_ms: 0.0,
            running: true,
            jitter_ms: 0.0,
            gaps: 0,
            ticks: 24,
            tempo_known: true,
        };
        bridge.external.store(&snapshot, bridge.now_ms());
        assert!(bridge.external_reading().is_none());
        bridge.apply_settings(&MidiClockSettings {
            enabled: true,
            mode: MidiClockMode::Slave,
            ..MidiClockSettings::default()
        });
        let reading = some(bridge.external_reading(), "a reading");
        assert!((reading.tempo_bpm - 120.0).abs() < 1e-9);
        assert!(reading.running);
        // The value is coherent (never NaN) even between updates.
        assert!(reading.phase.value().is_finite());
    }
}

/// Writes from the callback in a seqlock layout; kept here so the helper is tested with the rest.
#[cfg(test)]
mod seqlock_tests {
    use super::*;

    #[test]
    fn the_leader_sample_extrapolates_from_the_block_to_now() {
        let bridge = ok(
            ClockBridge::start(&MidiClockSettings::default()),
            "the bridge starts",
        );
        bridge.publish_leader(true, 4.0, 120.0);
        let at = bridge.now_ms() + 100.0;
        let sample = bridge.leader_sample(at);
        assert!(sample.playing);
        // 100 ms at 120 BPM is 0.2 beat.
        assert!((sample.beat - 4.2).abs() < 0.01, "{}", sample.beat);
        bridge.publish_leader(false, 0.0, 0.0);
        assert!(!bridge.leader_sample(at).playing);
    }
}
