//! MIDI clock: estimate the tempo and the beat phase from incoming ticks, and schedule outgoing
//! ticks from a beat timeline (DJP-SYNC-006).
//!
//! Nothing here touches a MIDI port or a clock: the tracker takes messages with host timestamps and
//! answers what the external clock says, the output turns a leader's beat and tempo into the messages
//! a slave expects. The bridge in `dj-midi` does the I/O and the engine owns the audio timeline.

use std::collections::VecDeque;

use crate::clock::Reading;
use crate::phase::Phase;

/// MIDI clocks per quarter note, as the specification fixes them.
pub const PPQN: f64 = 24.0;

/// How many ticks the tempo estimate keeps: two quarter notes.
pub const TICK_WINDOW: usize = 48;

/// Fewest ticks before the tracker claims a tempo: half a quarter note.
pub const MIN_TICKS: usize = 12;

/// One system message the tracker understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiClockMessage {
    /// A clock tick, 24 per quarter note.
    Tick,
    /// Start: the song position is zero.
    Start,
    /// Continue from where the transport stood.
    Continue,
    /// Stop the transport.
    Stop,
    /// Song position in sixteenth notes (`0..=16383`).
    SongPosition(u16),
}

/// What the tracker says at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiClockSnapshot {
    /// Tempo from the tick window, beats per minute; zero until enough ticks have arrived.
    pub bpm: f64,
    /// Beat phase inside the quarter note, `0..1`.
    pub phase: Phase,
    /// How late the next tick is, in milliseconds: zero while ticks arrive on time.
    pub overdue_ms: f64,
    /// Whether Start/Continue has the transport running and no Stop came after.
    pub running: bool,
    /// RMS of tick arrival times about the fitted line, in milliseconds.
    pub jitter_ms: f64,
    /// Ticks that were clearly missing from the stream (an interval near a multiple of the period).
    pub gaps: u32,
    /// Ticks seen since the tracker was created.
    pub ticks: u64,
    /// Whether the window is long enough to claim a tempo.
    pub tempo_known: bool,
}

/// Tempo and phase from an incoming MIDI clock.
///
/// The tempo is the slope of a least-squares line over the arrival times of the last [`TICK_WINDOW`]
/// ticks, so USB jitter is averaged out instead of becoming a wandering tempo. A gap near a whole
/// multiple of the period is counted as missing ticks and the beat position advances through it — a
/// dropped USB packet must not put the deck a tick behind for the rest of the evening.
#[derive(Debug, Clone)]
pub struct MidiClockTracker {
    /// `(tick index, arrival in host ms)` over the window.
    window: VecDeque<(f64, f64)>,
    last_index: Option<f64>,
    last_arrival_ms: Option<f64>,
    /// Set by Start/Continue/SongPosition: the next tick may follow a silence and then the old
    /// arrival times do not describe a continuous clock.
    ignore_gap: bool,
    period_ms: f64,
    jitter_ms: f64,
    tempo_known: bool,
    /// Beat position in ticks (24 per beat) at the last processed clock or transport message.
    position_ticks: f64,
    /// Host time the position belongs to.
    clock_time_ms: f64,
    running: bool,
    ticks: u64,
    gaps: u32,
}

impl Default for MidiClockTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiClockTracker {
    /// A tracker that has heard nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self {
            window: VecDeque::with_capacity(TICK_WINDOW),
            last_index: None,
            last_arrival_ms: None,
            ignore_gap: false,
            period_ms: 0.0,
            jitter_ms: 0.0,
            tempo_known: false,
            position_ticks: 0.0,
            clock_time_ms: 0.0,
            running: false,
            ticks: 0,
            gaps: 0,
        }
    }

    /// Whether Start/Continue has the transport running and no Stop came after.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Continues as a running transport after a connection is restored: a device that was already
    /// sending clock keeps doing so without repeating Start, and the reconnect must not read that
    /// silence as Stop.
    pub fn assume_running(&mut self) {
        self.running = true;
    }

    /// Feeds one message with the host time it arrived at.
    pub fn handle(&mut self, message: MidiClockMessage, now_ms: f64) {
        if !now_ms.is_finite() {
            return;
        }
        match message {
            MidiClockMessage::Tick => self.tick(now_ms),
            MidiClockMessage::Start => {
                self.running = true;
                self.position_ticks = 0.0;
                self.clock_time_ms = now_ms;
                self.ignore_gap = true;
            }
            MidiClockMessage::Continue => {
                self.running = true;
                self.clock_time_ms = now_ms;
                self.ignore_gap = true;
            }
            MidiClockMessage::Stop => {
                self.running = false;
            }
            MidiClockMessage::SongPosition(position) => {
                self.position_ticks = f64::from(position.min(0x3fff)) * 6.0;
                self.clock_time_ms = now_ms;
                self.ignore_gap = true;
            }
        }
    }

    fn tick(&mut self, now_ms: f64) {
        let interval = self.last_arrival_ms.map(|last| now_ms - last);
        if self.ignore_gap {
            // The first tick after a transport message may come after a silence. If it does, the
            // old arrivals cannot be part of one line any more and the window starts over (the
            // sample rate of the tempo is then rebuilt from the next ticks).
            self.ignore_gap = false;
            if interval.is_some_and(|gap| {
                self.tempo_known && self.period_ms > 0.0 && gap > 1.5 * self.period_ms
            }) {
                self.window.clear();
                self.last_index = None;
                self.tempo_known = false;
                self.period_ms = 0.0;
                self.jitter_ms = 0.0;
            }
        }
        let mut missing = 0.0_f64;
        // A gap near a multiple of the period is missing ticks; a tiny negative interval is a
        // clock-domain hiccup and is not worth resetting the window over.
        if let Some(interval) = interval
            && interval > 0.0
            && self.tempo_known
            && self.period_ms > 0.0
        {
            let ratio = interval / self.period_ms;
            if ratio > 1.5 {
                let count = (ratio.round() as i64 - 1).clamp(1, 16);
                missing = count as f64;
                self.gaps = self.gaps.saturating_add(count as u32);
            }
        }
        let index = self.last_index.map_or(0.0, |last| last + 1.0 + missing);
        self.last_index = Some(index);
        self.last_arrival_ms = Some(now_ms);
        self.ticks = self.ticks.saturating_add(1);
        self.window.push_back((index, now_ms));
        while self.window.len() > TICK_WINDOW {
            self.window.pop_front();
        }
        if self.running {
            self.position_ticks += 1.0 + missing;
        }
        self.refit();
        if self.running && self.period_ms > 0.0 {
            // The fitted time of this tick: smoother than the raw arrival.
            if let Some((fit_ms, known)) = self.period_known() {
                self.tempo_known = known;
                self.clock_time_ms = fit_ms;
            }
        }
    }

    /// Fits `arrival = intercept + period * tick index` over the window.
    fn refit(&mut self) {
        if self.window.len() < 2 {
            return;
        }
        let Some(&(first_index, _)) = self.window.front() else {
            return;
        };
        let n = self.window.len() as f64;
        let (mut sx, mut sy, mut sxx, mut sxy) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        for &(index, arrival) in &self.window {
            let x = index - first_index;
            sx += x;
            sy += arrival;
            sxx += x * x;
            sxy += x * arrival;
        }
        let denominator = n * sxx - sx * sx;
        if denominator <= 0.0 {
            return;
        }
        let slope = (n * sxy - sx * sy) / denominator;
        let intercept = (sy - slope * sx) / n;
        // A tick period outside 0.5 ms .. 5 s is not a clock anybody plays.
        if !slope.is_finite() || !(0.5..=5000.0).contains(&slope) {
            return;
        }
        self.period_ms = slope;
        let mut squares = 0.0_f64;
        for &(index, arrival) in &self.window {
            let x = index - first_index;
            let residual = arrival - (intercept + slope * x);
            squares += residual * residual;
        }
        self.jitter_ms = (squares / n).sqrt();
        self.tempo_known = self.window.len() >= MIN_TICKS;
    }

    /// `(fitted time of the last tick, tempo known)` for the current window.
    fn period_known(&self) -> Option<(f64, bool)> {
        if self.window.len() < 2 {
            return None;
        }
        let (&(first_index, _), &(last_index, _)) = (self.window.front()?, self.window.back()?);
        let n = self.window.len() as f64;
        let (mut sx, mut sy, mut sxx, mut sxy) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        for &(index, arrival) in &self.window {
            let x = index - first_index;
            sx += x;
            sy += arrival;
            sxx += x * x;
            sxy += x * arrival;
        }
        let denominator = n * sxx - sx * sx;
        if denominator <= 0.0 {
            return None;
        }
        let slope = (n * sxy - sx * sy) / denominator;
        let intercept = (sy - slope * sx) / n;
        let x = last_index - first_index;
        Some((intercept + slope * x, self.window.len() >= MIN_TICKS))
    }

    /// What the clock says at `now_ms`, with the manual phase offset applied.
    ///
    /// Positive `offset_ms` makes the joined beat later: the reading is the clock evaluated that many
    /// milliseconds earlier.
    #[must_use]
    pub fn snapshot(&self, now_ms: f64, offset_ms: f64) -> MidiClockSnapshot {
        let offset = if offset_ms.is_finite() {
            offset_ms.clamp(-100.0, 100.0)
        } else {
            0.0
        };
        let bpm = if self.tempo_known && self.period_ms > 0.0 {
            60_000.0 / (self.period_ms * PPQN)
        } else {
            0.0
        };
        let phase_ticks = if self.running && self.tempo_known && self.period_ms > 0.0 {
            self.position_ticks + (now_ms - self.clock_time_ms) / self.period_ms
        } else {
            self.position_ticks
        };
        let offset_ticks = offset * bpm / 60_000.0 * PPQN;
        let phase = Phase::of(phase_ticks / PPQN - offset_ticks / PPQN);
        let overdue_ms = match self.last_arrival_ms {
            Some(last) => {
                let expected = if self.tempo_known && self.period_ms > 0.0 {
                    self.period_ms
                } else {
                    0.0
                };
                (now_ms - last - expected).max(0.0)
            }
            None => f64::INFINITY,
        };
        MidiClockSnapshot {
            bpm,
            phase,
            overdue_ms,
            running: self.running,
            jitter_ms: self.jitter_ms,
            gaps: self.gaps,
            ticks: self.ticks,
            tempo_known: self.tempo_known,
        }
    }

    /// The clock as the planner sees it, or `None` while the tempo is unknown.
    #[must_use]
    pub fn reading(&self, now_ms: f64, offset_ms: f64) -> Option<Reading> {
        let snapshot = self.snapshot(now_ms, offset_ms);
        if !snapshot.tempo_known || !snapshot.bpm.is_finite() || snapshot.bpm <= 0.0 {
            return None;
        }
        Some(Reading {
            name: "midi clock",
            tempo_bpm: snapshot.bpm,
            phase: snapshot.phase,
            age_ms: snapshot.overdue_ms,
            running: snapshot.running,
        })
    }
}

/// The leader's beat and tempo at one instant, as the engine publishes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeaderSample {
    /// Whether a deck that leads is playing.
    pub playing: bool,
    /// Beat position of that deck at the sample time (may be negative before its first beat).
    pub beat: f64,
    /// Heard tempo of that deck, in beats per minute.
    pub bpm: f64,
}

/// One message the MIDI output of a master clock sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockOutputEvent {
    /// A clock tick.
    Tick,
    /// Start at position zero.
    Start,
    /// Continue from the position the slave was given.
    Continue,
    /// Stop.
    Stop,
    /// Song position in sixteenth notes.
    SongPosition(u16),
}

/// A beat jump larger than this starts the transport again: a seek, a loop wrap or a new leader
/// cannot be described by pacing ticks alone, the slave needs a new song position.
pub const JUMP_BEATS: f64 = 0.05;

/// The master side: turns the leader's beat timeline into MIDI clock messages at 24 PPQN.
///
/// `poll` is called often (the bridge wakes every millisecond or two) and answers what to send now
/// and when to wake next. The tick boundaries are absolute positions `k / 24` of the leader's beat,
/// so a tempo change moves the spacing without losing the grid.
#[derive(Debug, Clone)]
pub struct ClockOutput {
    playing: bool,
    next_tick: f64,
    last_beat: f64,
    last_bpm: f64,
    last_ms: f64,
}

impl Default for ClockOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockOutput {
    /// A transport that has sent nothing yet.
    #[must_use]
    pub fn new() -> Self {
        Self {
            playing: false,
            next_tick: 1.0,
            last_beat: 0.0,
            last_bpm: 0.0,
            last_ms: 0.0,
        }
    }

    /// Whether the transport is running from the slave's point of view.
    #[must_use]
    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Sends the closing Stop if the transport was running (mode change, disable, shutdown).
    pub fn finish(&mut self, events: &mut Vec<ClockOutputEvent>) {
        if self.playing {
            self.playing = false;
            events.push(ClockOutputEvent::Stop);
        }
    }

    /// The events due at `now_ms` for this leader sample, and the next wake-up time.
    ///
    /// A `None` leader or a stopped leader sends `Stop` once and sleeps until the leader returns.
    /// `offset_ms` shifts the tick grid: positive makes every tick later.
    pub fn poll(
        &mut self,
        now_ms: f64,
        leader: Option<LeaderSample>,
        offset_ms: f64,
    ) -> (Vec<ClockOutputEvent>, Option<f64>) {
        let mut events = Vec::new();
        let offset = if offset_ms.is_finite() {
            offset_ms.clamp(-100.0, 100.0)
        } else {
            0.0
        };
        let Some(leader) = leader else {
            if self.playing {
                self.playing = false;
                events.push(ClockOutputEvent::Stop);
            }
            return (events, None);
        };
        if !leader.playing
            || !leader.beat.is_finite()
            || !leader.bpm.is_finite()
            || leader.bpm <= 0.0
            || leader.bpm > 1000.0
        {
            if self.playing {
                self.playing = false;
                events.push(ClockOutputEvent::Stop);
            }
            return (events, None);
        }
        // The tick grid in leader-beat units with the manual offset applied.
        let delay_beats = offset * leader.bpm / 60_000.0;
        let beat_at_output = leader.beat - delay_beats;
        if !self.playing {
            self.playing = true;
            if leader.beat < 0.0 {
                // Before the first grid beat: start the slave at zero and hold clocks until the grid
                // reaches beat 0.
                events.push(ClockOutputEvent::Start);
                self.next_tick = 0.0;
            } else if leader.beat < 1.0 / PPQN {
                events.push(ClockOutputEvent::Start);
                self.next_tick = 1.0;
            } else {
                events.push(ClockOutputEvent::SongPosition(song_position(leader.beat)));
                events.push(ClockOutputEvent::Continue);
                self.next_tick = (beat_at_output * PPQN).floor() + 1.0;
            }
            self.last_beat = leader.beat;
            self.last_bpm = leader.bpm;
            self.last_ms = now_ms;
        } else {
            let predicted = self.last_beat + (now_ms - self.last_ms) / 60_000.0 * self.last_bpm;
            if (leader.beat - predicted).abs() > JUMP_BEATS {
                events.push(ClockOutputEvent::Stop);
                if leader.beat < 0.0 {
                    events.push(ClockOutputEvent::Start);
                    self.next_tick = 0.0;
                } else if leader.beat < 1.0 / PPQN {
                    events.push(ClockOutputEvent::Start);
                    self.next_tick = 1.0;
                } else {
                    events.push(ClockOutputEvent::SongPosition(song_position(leader.beat)));
                    events.push(ClockOutputEvent::Continue);
                    self.next_tick = (beat_at_output * PPQN).floor() + 1.0;
                }
            }
            self.last_beat = leader.beat;
            self.last_bpm = leader.bpm;
            self.last_ms = now_ms;
        }
        let mut guard = 0;
        while beat_at_output >= self.next_tick / PPQN && guard < 8 {
            events.push(ClockOutputEvent::Tick);
            self.next_tick += 1.0;
            guard += 1;
        }
        if guard == 8 {
            // Stalled long enough to fall behind: restart the grid at the next boundary instead of
            // sending a burst of ticks that no receiver can follow.
            self.next_tick = (beat_at_output * PPQN).floor() + 1.0;
        }
        let deadline = {
            let delta_ms = (self.next_tick / PPQN - beat_at_output) * 60_000.0 / leader.bpm;
            now_ms + delta_ms
        };
        (events, Some(deadline))
    }
}

/// Song position in sixteenth notes for a beat position.
#[must_use]
pub fn song_position(beat: f64) -> u16 {
    if !beat.is_finite() || beat <= 0.0 {
        return 0;
    }
    (beat * 4.0).floor().min(16_383.0) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unwraps an `Option` the test has already proved is `Some`, without the `expect` the
    /// workspace lints reject even in tests.
    fn some<T>(value: Option<T>, what: &str) -> T {
        match value {
            Some(value) => value,
            None => panic!("{what}: nothing there"),
        }
    }
    use crate::clock::BeatClock;

    fn feed(
        tracker: &mut MidiClockTracker,
        start_ms: f64,
        bpm: f64,
        count: usize,
        jitter: &[f64],
    ) -> f64 {
        let period_ms = 60_000.0 / (bpm * PPQN);
        let mut at;
        for index in 0..count {
            at = start_ms + index as f64 * period_ms + jitter.get(index).copied().unwrap_or(0.0);
            tracker.handle(MidiClockMessage::Tick, at);
        }
        start_ms + count as f64 * period_ms
    }

    #[test]
    fn a_steady_clock_is_read_as_its_tempo_and_phase() {
        let mut tracker = MidiClockTracker::new();
        tracker.handle(MidiClockMessage::Start, 0.0);
        let next = feed(&mut tracker, 0.0, 120.0, 48, &[]);
        let snapshot = tracker.snapshot(next - 10.0, 0.0);
        assert!(snapshot.tempo_known);
        assert!((snapshot.bpm - 120.0).abs() < 0.05, "bpm {}", snapshot.bpm);
        assert!(snapshot.running);
        assert_eq!(snapshot.gaps, 0);
        assert!(snapshot.jitter_ms < 0.01, "jitter {}", snapshot.jitter_ms);
        // 48 ticks after Start is two beats; a little later the phase is inside the next tick.
        let period_ms = 60_000.0 / (120.0 * PPQN);
        // 48 ticks stood at the last clock; ten milliseconds before the next one another
        // (period - 10 ms) of ticks has passed.
        let counted = 48.0 + (period_ms - 10.0) / period_ms;
        let expected = (counted / PPQN).rem_euclid(1.0);
        let reading = some(tracker.reading(next - 10.0, 0.0), "a reading");
        assert!(
            (reading.phase.value() - expected).abs() < 0.002,
            "{:?} vs {}",
            reading.phase,
            expected
        );
        assert!(reading.running);
        assert!(reading.age_ms <= 0.0, "age {}", reading.age_ms);
    }

    #[test]
    fn a_jittery_usb_clock_is_smoothed_by_the_window() {
        let jitter: Vec<f64> = (0..48)
            .map(|index| {
                let x = (index as f64 * 12.9898 + 4.1414).sin() * 43758.5453;
                ((x - x.floor()) * 2.0 - 1.0) * 2.0
            })
            .collect();
        let mut tracker = MidiClockTracker::new();
        tracker.handle(MidiClockMessage::Start, 0.0);
        let next = feed(&mut tracker, 0.0, 128.0, 48, &jitter);
        let snapshot = tracker.snapshot(next, 0.0);
        assert_eq!(snapshot.gaps, 0);
        assert!(snapshot.tempo_known);
        assert!(
            (snapshot.bpm - 128.0).abs() < 0.8,
            "bpm {} with +/-2 ms jitter",
            snapshot.bpm
        );
        assert!(
            snapshot.jitter_ms > 0.3 && snapshot.jitter_ms < 3.0,
            "jitter {}",
            snapshot.jitter_ms
        );
        // The same smoothing keeps a single late tick from throwing the tempo about.
        let before = snapshot.bpm;
        tracker.handle(MidiClockMessage::Tick, next + 5.0);
        let after = tracker.snapshot(next + 5.0, 0.0).bpm;
        assert!((after - before).abs() < 1.0, "{before} -> {after}");
    }

    #[test]
    fn a_missing_tick_is_counted_and_the_position_steps_through_it() {
        let mut tracker = MidiClockTracker::new();
        tracker.handle(MidiClockMessage::Start, 0.0);
        let period_ms = 60_000.0 / (120.0 * PPQN);
        let mut at = 0.0;
        for index in 0..24 {
            // Skip tick 20: the interval doubles.
            let step = if index == 20 {
                2.0 * period_ms
            } else {
                period_ms
            };
            at += step;
            tracker.handle(MidiClockMessage::Tick, at);
        }
        let snapshot = tracker.snapshot(at + period_ms, 0.0);
        assert_eq!(snapshot.gaps, 1);
        assert!(snapshot.tempo_known);
        assert!((snapshot.bpm - 120.0).abs() < 0.3, "bpm {}", snapshot.bpm);
        // 25 ticks of time have passed (24 seen + 1 missing).
        let beat = 25.0 / PPQN + 1.0 / PPQN;
        let expected = beat.rem_euclid(1.0);
        assert!(
            (snapshot.phase.value() - expected).abs() < 0.004,
            "{:?} vs {}",
            snapshot.phase,
            expected
        );
    }

    #[test]
    fn a_reconnected_clock_can_assume_the_running_transport() {
        // The device was playing, the connection was reopened, and the device sends Clock ticks
        // without repeating Start. The running state kept from before the loss makes that a lock.
        let mut tracker = MidiClockTracker::new();
        tracker.assume_running();
        let next = feed(&mut tracker, 0.0, 120.0, 48, &[]);
        let snapshot = tracker.snapshot(next - 10.0, 0.0);
        assert!(snapshot.tempo_known);
        assert!(snapshot.running);
        assert!((snapshot.bpm - 120.0).abs() < 0.1, "bpm {}", snapshot.bpm);
        let reading = some(tracker.reading(next - 10.0, 0.0), "a reading");
        assert!(reading.running);
        // A later Stop still stops it as usual.
        tracker.handle(MidiClockMessage::Stop, next);
        assert!(!tracker.snapshot(next + 10.0, 0.0).running);
    }

    #[test]
    fn stop_holds_the_position_and_continue_resumes_it() {
        let mut tracker = MidiClockTracker::new();
        tracker.handle(MidiClockMessage::Start, 0.0);
        let mut at = feed(&mut tracker, 0.0, 120.0, 24, &[]);
        tracker.handle(MidiClockMessage::Stop, at);
        let held = tracker.snapshot(at + 1000.0, 0.0);
        assert!(!held.running);
        let short = some(tracker.reading(at + 1000.0, 0.0), "tempo known");
        assert!(!short.running);
        // Clocks may keep arriving while stopped (many devices keep the clock alive).
        for _ in 0..24 {
            at += 60_000.0 / (120.0 * PPQN);
            tracker.handle(MidiClockMessage::Tick, at);
        }
        let still = tracker.snapshot(at + 10.0, 0.0);
        assert!((still.phase.value() - held.phase.value()).abs() < 1e-9);
        tracker.handle(MidiClockMessage::Continue, at + 20.0);
        let resumed = tracker.snapshot(at + 20.0, 0.0);
        assert!(resumed.running);
        assert!((resumed.phase.value() - held.phase.value()).abs() < 0.001);
    }

    #[test]
    fn song_position_and_start_place_the_beat() {
        let mut tracker = MidiClockTracker::new();
        tracker.handle(MidiClockMessage::Start, 0.0);
        let at = feed(&mut tracker, 0.0, 120.0, 24, &[]);
        tracker.handle(MidiClockMessage::Stop, at);
        // Song position 32 sixteenths = beat 8.
        tracker.handle(MidiClockMessage::SongPosition(32), at + 50.0);
        tracker.handle(MidiClockMessage::Continue, at + 60.0);
        let reading = some(tracker.reading(at + 60.0, 0.0), "a reading");
        assert_eq!(reading.phase.value(), 0.0);
        // After 6 clocks the position is 8 + 6/24 beats.
        let period_ms = 60_000.0 / (120.0 * PPQN);
        for index in 0..6 {
            tracker.handle(
                MidiClockMessage::Tick,
                at + 60.0 + (index + 1) as f64 * period_ms,
            );
        }
        let moved = tracker.snapshot(at + 60.0 + 6.0 * period_ms + 0.01, 0.0);
        assert!(
            (moved.phase.value() - 0.25).abs() < 0.01,
            "{:?}",
            moved.phase
        );
    }

    #[test]
    fn a_stale_clock_ages_into_lost_and_the_offset_moves_phase() {
        let mut tracker = MidiClockTracker::new();
        tracker.handle(MidiClockMessage::Start, 0.0);
        let next = feed(&mut tracker, 0.0, 120.0, 24, &[]);
        let on_time = some(tracker.reading(next, 0.0), "a reading");
        assert_eq!(on_time.lock(), crate::LockState::Locked);
        let late = some(tracker.reading(next + 400.0, 0.0), "a reading");
        assert_eq!(late.lock(), crate::LockState::Lost);
        let early = some(tracker.reading(next - 10.0, 0.0), "a reading");
        let shifted = some(tracker.reading(next - 10.0, 12.5), "a reading");
        // Positive offset makes the joined beat later: phase moves back by half a tick minus...
        let moved = early.phase.value() - shifted.phase.value();
        let expected = 12.5 * 120.0 / 60_000.0;
        assert!(
            (moved.rem_euclid(1.0) - expected).abs() < 0.005,
            "{moved} vs {expected}"
        );
    }

    fn poll_to(
        output: &mut ClockOutput,
        from_ms: f64,
        to_ms: f64,
        leader_at: impl Fn(f64) -> LeaderSample,
        offset_ms: f64,
        events: &mut Vec<(f64, ClockOutputEvent)>,
    ) {
        let mut at = from_ms;
        while at <= to_ms {
            let (due, _) = output.poll(at, Some(leader_at(at)), offset_ms);
            for event in due {
                events.push((at, event));
            }
            at += 0.25;
        }
    }

    fn leader_120(at_ms: f64) -> LeaderSample {
        LeaderSample {
            playing: true,
            beat: at_ms / 500.0,
            bpm: 120.0,
        }
    }

    #[test]
    fn the_master_starts_from_zero_and_ticks_at_twenty_four_per_beat() {
        let mut output = ClockOutput::new();
        let mut events = Vec::new();
        poll_to(&mut output, 0.0, 1000.0, leader_120, 0.0, &mut events);
        assert_eq!(events[0].1, ClockOutputEvent::Start);
        let ticks: Vec<f64> = events
            .iter()
            .filter(|(_, event)| *event == ClockOutputEvent::Tick)
            .map(|(at, _)| *at)
            .collect();
        assert_eq!(
            ticks.len(),
            48,
            "ticks in one second at 120 BPM: {}",
            ticks.len()
        );
        let period = 60_000.0 / (120.0 * PPQN);
        for pair in ticks.windows(2) {
            assert!(
                (pair[1] - pair[0] - period).abs() < 0.5,
                "interval {}",
                pair[1] - pair[0]
            );
        }
        assert!(
            (ticks[0] - period).abs() < 0.5,
            "first tick at {}",
            ticks[0]
        );
    }

    #[test]
    fn starting_mid_track_sends_song_position_then_continue() {
        let mut output = ClockOutput::new();
        let mut events = Vec::new();
        let start_beat = 16.3;
        let leader = |at_ms: f64| LeaderSample {
            playing: true,
            beat: start_beat + (at_ms - 100.0) / 500.0,
            bpm: 120.0,
        };
        poll_to(&mut output, 100.0, 200.0, leader, 0.0, &mut events);
        let sequence: Vec<ClockOutputEvent> = events.iter().map(|(_, event)| *event).collect();
        assert_eq!(sequence[0], ClockOutputEvent::SongPosition(65));
        assert_eq!(sequence[1], ClockOutputEvent::Continue);
        assert_eq!(sequence[2], ClockOutputEvent::Tick);
    }

    #[test]
    fn stopping_and_a_jump_send_stop_and_a_new_position() {
        let mut output = ClockOutput::new();
        let mut events = Vec::new();
        poll_to(&mut output, 0.0, 200.0, leader_120, 0.0, &mut events);
        let stopped = LeaderSample {
            playing: false,
            beat: 0.4,
            bpm: 120.0,
        };
        let (due, deadline) = output.poll(200.0, Some(stopped), 0.0);
        assert_eq!(due, vec![ClockOutputEvent::Stop]);
        assert!(deadline.is_none());
        // Jump to beat 40 while playing: Stop, a new SPP and Continue.
        let mut events = Vec::new();
        let jumped = |at_ms: f64| LeaderSample {
            playing: true,
            beat: if at_ms < 500.0 {
                at_ms / 500.0
            } else {
                40.0 + (at_ms - 500.0) / 500.0
            },
            bpm: 120.0,
        };
        poll_to(&mut output, 300.0, 600.0, jumped, 0.0, &mut events);
        let sequence: Vec<ClockOutputEvent> = events.iter().map(|(_, event)| *event).collect();
        let position = some(
            sequence
                .iter()
                .position(|event| *event == ClockOutputEvent::Stop),
            "a stop at the jump",
        );
        assert_eq!(sequence[position + 1], ClockOutputEvent::SongPosition(160));
        assert_eq!(sequence[position + 2], ClockOutputEvent::Continue);
    }

    #[test]
    fn the_offset_delays_the_tick_grid_without_moving_start() {
        let mut output = ClockOutput::new();
        let mut delayed = Vec::new();
        poll_to(&mut output, 0.0, 500.0, leader_120, 10.0, &mut delayed);
        assert_eq!(delayed[0].1, ClockOutputEvent::Start);
        let first_tick = some(
            delayed
                .iter()
                .find(|(_, event)| *event == ClockOutputEvent::Tick)
                .map(|(at, _)| *at),
            "a tick",
        );
        let period = 60_000.0 / (120.0 * PPQN);
        assert!(
            (first_tick - (period + 10.0)).abs() < 0.6,
            "first tick at {first_tick}"
        );
    }

    #[test]
    fn a_tempo_change_moves_the_spacing_and_keeps_the_grid() {
        let mut output = ClockOutput::new();
        let mut events = Vec::new();
        let leader = |at_ms: f64| {
            if at_ms < 0.0 {
                LeaderSample {
                    playing: true,
                    beat: 0.0,
                    bpm: 120.0,
                }
            } else {
                // 120 BPM until 500 ms, then 140 BPM.
                let beat = if at_ms <= 500.0 {
                    at_ms / 500.0
                } else {
                    1.0 + (at_ms - 500.0) * 140.0 / 60_000.0
                };
                LeaderSample {
                    playing: true,
                    beat,
                    bpm: if at_ms <= 500.0 { 120.0 } else { 140.0 },
                }
            }
        };
        poll_to(&mut output, 0.0, 1000.0, leader, 0.0, &mut events);
        let ticks: Vec<f64> = events
            .iter()
            .filter(|(_, event)| *event == ClockOutputEvent::Tick)
            .map(|(at, _)| *at)
            .collect();
        let early: Vec<f64> = ticks.iter().copied().filter(|at| *at < 500.0).collect();
        let late: Vec<f64> = ticks.iter().copied().filter(|at| *at > 550.0).collect();
        let early_period =
            (early.last().copied().unwrap_or(0.0) - early[0]) / (early.len() - 1) as f64;
        let late_period = (late.last().copied().unwrap_or(0.0) - late[0]) / (late.len() - 1) as f64;
        assert!(
            (early_period - 60_000.0 / (120.0 * PPQN)).abs() < 0.4,
            "early {}",
            early_period
        );
        assert!(
            (late_period - 60_000.0 / (140.0 * PPQN)).abs() < 0.4,
            "late {}",
            late_period
        );
    }
}
