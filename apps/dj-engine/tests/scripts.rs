//! The script scheduler's wake, null-sink: a running script with a due event fires through the ordinary
//! submission path, the registry records the fire, a stop cancels the rest, an unreachable target is
//! skipped honestly, and a script whose anchor deck is gone fails instead of waiting forever.
//!
//! No audio is recorded here — the wake is exercised directly, against the cells a publish would fill.
//! That is exactly what the engine's scheduler thread does, minus the thread and the device.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;
use std::sync::mpsc::channel;

use dj_automation::parse;
use dj_deck::{Deck, DeckSource};
use dj_domain::Script;
use dj_domain::{DeckId, TrackMeta};
use dj_engine::{ScriptRegistry, StateCells, Submission, scheduler_wake};
use dj_mixer::Mixer;

const RATE: u32 = 48_000;

struct Tone {
    rate: u32,
}

impl DeckSource for Tone {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn frames(&self) -> Option<u64> {
        Some(960_000)
    }
    fn read(&mut self, out: &mut [f32]) -> Result<usize, String> {
        let take = out.len() / 2;
        out[..take * 2].fill(0.25);
        Ok(take)
    }
    fn seek(&mut self, frame: u64) -> Result<u64, String> {
        Ok(frame)
    }
}

fn deck(id: DeckId, rate: u32) -> Deck {
    let mut deck = Deck::new(id);
    deck.attach(
        Box::new(Tone { rate }),
        Some(TrackMeta {
            title: String::from("Tone"),
            artist: String::new(),
            duration_frames: Some(960_000),
            bpm: None,
            first_beat_frame: None,
            grid: None,
            key: None,
            analysis_lock: false,
        }),
    );
    deck.set_blocking(false);
    deck.set_gain(1.0);
    deck
}

fn mixer(ids: usize) -> Mixer {
    let mut mixer = Mixer::new(ids);
    mixer.prepare(RATE, 256);
    mixer
}

fn script(json: &str) -> Script {
    parse(json).expect("a script that validates")
}

/// One wake. The registry, the cells and the submission channel are shared exactly as the engine's
/// scheduler thread sees them.
fn wake(
    registry: &Arc<std::sync::Mutex<ScriptRegistry>>,
    cells: &Arc<StateCells>,
    submissions: &std::sync::mpsc::Sender<Submission>,
) {
    let grids = Arc::new(std::sync::Mutex::new(vec![None, None]));
    let rates = Arc::new(std::sync::Mutex::new(vec![RATE, RATE]));
    let _ = scheduler_wake(
        registry,
        cells,
        &grids,
        &rates,
        submissions,
        RATE,
        &mut String::new(),
    );
}

fn playing_cells(id: DeckId) -> Arc<StateCells> {
    let mut deck = deck(id, RATE);
    assert!(deck.play(), "a deck with a source plays");
    let mixer = mixer(2);
    let cells = Arc::new(StateCells::new());
    cells.publish(&[deck], &mixer, 0);
    cells
}

#[test]
fn a_due_event_fires_through_the_submission_path() {
    let cells = playing_cells(DeckId::A);
    let mut registry = ScriptRegistry::default();
    registry.load(script(
        r#"{"id":"now-one","name":"Now one","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#,
    ));
    registry
        .start("now-one", None)
        .expect("the now-one script loaded");

    let registry = Arc::new(std::sync::Mutex::new(registry));
    let (submissions, received) = channel();

    wake(&registry, &cells, &submissions);

    let command = received.try_recv();
    assert!(
        command.is_ok(),
        "the now-one event fired through the submission path"
    );
    let registry = registry.lock().unwrap();
    let state = registry.states().pop().expect("one script");
    assert_eq!(state.fired, 1, "one event fired");
    assert_eq!(
        state.phase,
        dj_domain::ScriptPhase::Done,
        "the only event fired"
    );
}

#[test]
fn a_stop_cancels_the_rest() {
    let cells = playing_cells(DeckId::A);
    let mut registry = ScriptRegistry::default();
    registry.load(script(
        r#"{"id":"two-events","name":"Two events","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]},{"at":{"type":"at_frame","frame":100000},"do":["deck_a.play"]}]}"#,
    ));
    registry
        .start("two-events", None)
        .expect("the two-events script loaded");

    let registry = Arc::new(std::sync::Mutex::new(registry));
    let (submissions, received) = channel();

    wake(&registry, &cells, &submissions);
    assert!(received.try_recv().is_ok(), "the first event fired");
    assert!(
        received.try_recv().is_err(),
        "the second event did not fire"
    );

    let stopped = {
        let mut registry = registry.lock().unwrap();
        registry.stop("two-events")
    };
    assert!(stopped, "the script was running");

    wake(&registry, &cells, &submissions);
    assert!(received.try_recv().is_err(), "stopped scripts never fire");

    let registry = registry.lock().unwrap();
    let state = registry.states().pop().expect("one script");
    assert_eq!(state.fired, 1, "only the first fired");
    assert_eq!(state.phase, dj_domain::ScriptPhase::Stopped);
}

#[test]
fn an_unreachable_target_is_skipped_not_failed() {
    let cells = playing_cells(DeckId::A);
    let mut registry = ScriptRegistry::default();
    registry.load(script(
        r#"{"id":"cue-miss","name":"Cue miss","deck":"A","events":[{"at":{"type":"cue","slot":1},"do":["deck_a.play"]}]}"#,
    ));
    registry
        .start("cue-miss", None)
        .expect("the cue-miss script loaded");

    let registry = Arc::new(std::sync::Mutex::new(registry));
    let (submissions, received) = channel();

    wake(&registry, &cells, &submissions);

    assert!(received.try_recv().is_err(), "no event fired");
    let registry = registry.lock().unwrap();
    let state = registry.states().pop().expect("one script");
    assert_eq!(state.fired, 0, "nothing fired");
    assert_eq!(state.skipped, 1, "the unreachable target is skipped");
    assert_eq!(state.phase, dj_domain::ScriptPhase::Done);
}

#[test]
fn a_script_whose_anchor_is_gone_fails_instead_of_waiting() {
    let mixer = mixer(2);
    let cells = Arc::new(StateCells::new());
    cells.publish(&[], &mixer, 0); // no deck in the engine

    let mut registry = ScriptRegistry::default();
    registry.load(script(
        r#"{"id":"gone","name":"Gone","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#,
    ));
    registry
        .start("gone", None)
        .expect("the gone script loaded");

    let registry = Arc::new(std::sync::Mutex::new(registry));
    let (submissions, received) = channel();

    wake(&registry, &cells, &submissions);

    assert!(received.try_recv().is_err(), "no event fired");
    let registry = registry.lock().unwrap();
    let state = registry.states().pop().expect("one script");
    assert_eq!(state.phase, dj_domain::ScriptPhase::Failed);
    assert!(state.failure.is_some(), "the reason is recorded");
}

#[test]
fn a_removed_script_never_fires_again() {
    let cells = playing_cells(DeckId::A);
    let mut registry = ScriptRegistry::default();
    registry.load(script(
        r#"{"id":"gone-quiet","name":"Gone quiet","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#,
    ));
    registry
        .start("gone-quiet", None)
        .expect("the script loaded");

    let registry = Arc::new(std::sync::Mutex::new(registry));
    let (submissions, received) = channel();

    wake(&registry, &cells, &submissions);
    assert!(
        received.try_recv().is_ok(),
        "the now event fired before the remove"
    );

    let removed = {
        let mut registry = registry.lock().unwrap();
        registry.remove("gone-quiet")
    };
    assert!(removed, "the script existed");

    wake(&registry, &cells, &submissions);
    assert!(received.try_recv().is_err(), "a removed script never fires");
    let registry = registry.lock().unwrap();
    assert!(registry.states().is_empty(), "the state is gone");
}

#[test]
fn the_snapshot_carries_the_script_states() {
    let cells = playing_cells(DeckId::A);
    let mut registry = ScriptRegistry::default();
    registry.load(script(
        r#"{"id":"snap","name":"Snap","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#,
    ));
    registry.start("snap", None).expect("the script loaded");

    let registry = Arc::new(std::sync::Mutex::new(registry));
    let (submissions, _received) = channel();

    // The publish the scheduler would do: the same one-shot hand-off the engine makes.
    let _ = scheduler_wake(
        &registry,
        &cells,
        &std::sync::Arc::new(std::sync::Mutex::new(vec![None, None])),
        &std::sync::Arc::new(std::sync::Mutex::new(vec![RATE, RATE])),
        &submissions,
        RATE,
        &mut String::new(),
    );

    let statics = [dj_engine::DeckStatic {
        deck: DeckId::A,
        load: dj_domain::DeckLoad::Ready,
        track: None,
        total_frames: Some(960_000),
        waveform: None,
        auto_gain: 1.0,
        auto_gain_db: None,
        auto_gain_correction_db: None,
        analyzing: false,
        grid: None,
        source_rate: RATE,
        path: None,
        analysis_lock: false,
    }];
    let snapshot = cells.read(&statics, RATE, 1, 1);
    let state = snapshot
        .scripts
        .iter()
        .find(|state| state.id == "snap")
        .expect("the snapshot carries the script");
    assert_eq!(
        state.phase,
        dj_domain::ScriptPhase::Done,
        "the only event fired, so the script is done"
    );
    assert_eq!(state.fired, 1);
}
