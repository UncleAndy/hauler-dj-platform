//! Loops asked for by length, moving them (DJP-DECK-005), and jumps by beats (DJP-DECK-006).
//!
//! Both commands are decided by the engine against the deck's grid: the DJ asks for "four beats", not for
//! a pair of frames, and a deck without a grid has no four beats to give. The tests drive the real graph,
//! so what is checked is what a client would get — the ack, the loop in the snapshot, and the play head.

// A failing expectation in a test is a failure message; the workspace forbids them in library code.
#![allow(clippy::expect_used)]

use dj_deck::Deck;
use dj_domain::{
    Ack, AckStatus, CommandId, CueAction, DeckId, DjCommand, RejectReason, ScheduledCommand,
    SourceFrame,
};
use dj_engine::{DeckStatic, EngineGraph, StateCells, Submission};
use dj_mixer::{ChannelSettings, CrossAssign, Mixer};
use std::sync::Arc;
use std::sync::mpsc::Sender;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// 120 BPM at 48 kHz: a beat every 24 000 frames, the first of the track at 4 800.
const BEAT_FRAMES: u64 = 24_000;
const ANCHOR: u64 = 4_800;

/// A silent source: the tests are about the grid and the loop region, not about the sound.
struct Silence {
    position: u64,
}

impl dj_deck::DeckSource for Silence {
    fn sample_rate(&self) -> u32 {
        RATE
    }
    fn frames(&self) -> Option<u64> {
        Some(960_000)
    }
    fn read(&mut self, out: &mut [f32]) -> Result<usize, String> {
        let take = out.len() / 2;
        out[..take * 2].fill(0.0);
        self.position += take as u64;
        Ok(take)
    }
    fn seek(&mut self, frame: u64) -> Result<u64, String> {
        self.position = frame;
        Ok(frame)
    }
}

fn deck_on_grid(with_grid: bool) -> Deck {
    let mut deck = Deck::new(DeckId::A);
    deck.set_output_rate(RATE);
    deck.attach(Box::new(Silence { position: 0 }), None);
    if with_grid {
        deck.set_beat_grid(dj_domain::BeatGrid::single(120.0, ANCHOR).expect("a grid at 120 BPM"));
    }
    deck
}

fn graph_for(deck: Deck) -> (EngineGraph, Arc<StateCells>, Sender<Submission>) {
    let cells = Arc::new(StateCells::new());
    let (submissions, receiver) = std::sync::mpsc::channel();
    let (_loads, load_receiver) = std::sync::mpsc::channel();
    let mut mixer = Mixer::new(2);
    mixer.prepare(RATE, BLOCK);
    for index in 0..2 {
        mixer.set_channel(
            index,
            ChannelSettings {
                trim_db: 0.0,
                fader: 1.0,
                assign: CrossAssign::Thru,
                cue: false,
            },
        );
    }
    let graph = EngineGraph::new(
        vec![deck],
        mixer,
        receiver,
        Arc::clone(&cells),
        BLOCK,
        load_receiver,
    );
    (graph, cells, submissions)
}

/// Send a command and render the block that applies it, then take its ack.
///
/// The ack comes out of the render loop: waiting for it before rendering is waiting for a block nobody
/// renders — the first version of this file did exactly that and hung on a timeout.
fn apply(
    graph: &mut EngineGraph,
    submissions: &Sender<Submission>,
    id: CommandId,
    command: DjCommand,
) -> Ack {
    let (reply, answer) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: ScheduledCommand {
                id,
                effective_sample: 0,
                command,
            },
            reply,
        })
        .expect("the graph takes commands");
    render_one(graph);
    answer
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("an ack from the render loop")
}

fn published(cells: &StateCells) -> dj_domain::Snapshot {
    let statics = [DeckStatic {
        deck: DeckId::A,
        load: dj_domain::DeckLoad::Ready,
        track: None,
        total_frames: Some(960_000),
        waveform: None,
        auto_gain: 1.0,
        auto_gain_db: None,
        auto_gain_correction_db: None,
        analyzing: false,
        analysis_lock: false,
        grid: None,
        source_rate: RATE,
        path: None,
    }];
    cells.read(&statics, RATE, 1, 1)
}

fn deck_state(cells: &StateCells) -> dj_domain::DeckSnapshot {
    published(cells).decks[0].clone()
}

fn render_one(graph: &mut EngineGraph) {
    let mut master = vec![0.0f32; BLOCK * 2];
    let mut cue = vec![0.0f32; BLOCK * 2];
    graph.render_pair(&mut master, &mut cue, BLOCK);
}

#[test]
fn a_nudge_reaches_the_deck_and_the_state_reports_it() {
    // The shell holds a key and expects the sound to move with it: the command is continuous, and the
    // snapshot has to carry the bend so a client that reconnects knows the hand is still on.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let ack = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::Nudge {
            deck: DeckId::A,
            amount: 0.5,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "a nudge is an ordinary deck command, got {:?}",
        ack.status
    );
    render_one(&mut graph);
    let bent = deck_state(&cells).nudge;
    assert!(
        (bent - 0.5).abs() < 1e-6,
        "the state must say the deck is bent, got {bent}"
    );

    let ack = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::Nudge {
            deck: DeckId::A,
            amount: 0.0,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    render_one(&mut graph);
    assert_eq!(
        deck_state(&cells).nudge,
        0.0,
        "letting go is a bend of zero"
    );
}

#[test]
fn slip_and_its_virtual_head_reach_the_state() {
    // A client draws the ghost play head from the state, so the state has to carry it: the flag and the
    // frame, not a promise that the engine knows.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let ack = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetSlip {
            deck: DeckId::A,
            enabled: true,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "slip is an ordinary deck command, got {:?}",
        ack.status
    );
    render_one(&mut graph);
    let state = deck_state(&cells);
    assert!(state.slip, "the state says slip is on");
    assert!(
        state.slip_frame.is_some(),
        "a slip that says nothing about where the head is cannot be drawn"
    );

    let ack = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SetSlip {
            deck: DeckId::A,
            enabled: false,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    render_one(&mut graph);
    let state = deck_state(&cells);
    assert!(!state.slip);
    assert_eq!(
        state.slip_frame, None,
        "nothing is slipping when slip is off"
    );
}

#[test]
fn a_beat_jump_is_decided_against_the_grid() {
    // The play head sits a third of a beat past the fourth: a jump of one beat must land on the fifth
    // beat, not a beat-length past where it stood. The state document is what the shell draws.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(ANCHOR + 3 * BEAT_FRAMES + 7_000),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::BeatJump {
            deck: DeckId::A,
            beats: 1.0,
            quantize: true,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "a grid is there to obey, got {:?}",
        ack.status
    );
    render_one(&mut graph);
    assert_eq!(
        deck_state(&cells).source_frame.0,
        ANCHOR + 4 * BEAT_FRAMES,
        "the jump lands on the beat"
    );
}

#[test]
fn a_beat_jump_without_a_grid_is_refused() {
    // Nothing to land on: a refusal the shell can show beats a jump to nowhere.
    let (mut graph, _cells, submissions) = graph_for(deck_on_grid(false));
    render_one(&mut graph);
    let ack = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::BeatJump {
            deck: DeckId::A,
            beats: 4.0,
            quantize: true,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Rejected(RejectReason::InvalidValue)),
        "a quantized jump needs a grid, got {:?}",
        ack.status
    );
}

#[test]
fn four_beats_is_four_beats_of_this_track() {
    // The client asks for a length, the engine finds the beats: the start snaps to the nearest beat of
    // the grid (frame 4 800, not the play head's frame 0) and the end is four beats later. The play head
    // steps into the loop, because pressing "4" is a request to hear those four beats.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let ack = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 4.0,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "a grid is there to obey, got {:?}",
        ack.status
    );
    render_one(&mut graph);

    let state = deck_state(&cells);
    let region = state.loop_region.expect("the loop is in force");
    assert_eq!(region.start.0, ANCHOR, "the loop starts on a beat");
    assert_eq!(region.len(), 4 * BEAT_FRAMES, "four beats long");
    assert_eq!(state.source_frame.0, ANCHOR, "the play head is in the loop");
    // Every loop is the same loop: the one made of beats arms the mode exactly as a pad's would, and the
    // state document says so — the Loop button has nothing else to draw.
    assert!(state.loop_mode, "a loop put in force arms the mode");
}

#[test]
fn moving_the_loop_takes_the_play_head_with_it() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 2.0,
        },
    );
    let first = deck_state(&cells).loop_region.expect("a loop");
    // Where inside the loop the sound is before the move: the loop takes that place with it, so the
    // groove does not restart at the new beginning (and the head is never left outside the loop, which
    // played the beats between the old and the new region).
    let place = deck_state(&cells)
        .source_frame
        .0
        .saturating_sub(first.start.0);
    let ack = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::LoopMove {
            deck: DeckId::A,
            beats: 1,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    let state = deck_state(&cells);
    let moved = state.loop_region.expect("the loop is still there");
    assert_eq!(moved.start.0, first.start.0 + BEAT_FRAMES, "one beat on");
    assert_eq!(moved.len(), first.len(), "the length is the loop's own");
    assert_eq!(
        state.source_frame.0,
        moved.start.0 + place,
        "the play head came along, at its own place in the loop"
    );
    assert!(
        moved.start.0 <= state.source_frame.0 && state.source_frame.0 < moved.end.0,
        "the head must be inside the moved loop"
    );
}

#[test]
fn a_deck_without_a_grid_refuses_a_loop_of_beats() {
    // No grid, no beats: inventing a length would be a loop of nothing in particular, and the DJ has to
    // know it did not happen — a rejected ack, not a silent no.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(false));
    render_one(&mut graph);
    let ack = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 4.0,
        },
    );
    assert_eq!(
        ack.status,
        AckStatus::Rejected(RejectReason::InvalidValue),
        "a length loop without a grid must be refused"
    );
    render_one(&mut graph);
    assert!(deck_state(&cells).loop_region.is_none());
}

#[test]
fn the_panel_loop_button_is_counted_where_the_window_reads_it() {
    // The window's own Loop button and the panel's are one press: the deck counts it, and the count travels in the
    // snapshot so the shell answers with the function its button runs (owner's request, 25.11).
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    assert_eq!(
        deck_state(&cells).loop_press_seq,
        0,
        "a fresh deck has no press counted"
    );
    let ack = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::LoopPress { deck: DeckId::A },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "a press is accepted like any other command"
    );
    apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::LoopPress { deck: DeckId::A },
    );
    render_one(&mut graph);
    assert_eq!(
        deck_state(&cells).loop_press_seq,
        2,
        "each press is one count"
    );
}

#[test]
fn snap_places_a_hotcue_on_the_nearest_grid_line() {
    // Snap is about where a stored marker lands: off the grid by a quarter beat, it goes to the
    // nearest line (the second beat after the anchor), not to the frame the hand happened to hit.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let ack = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: false,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(ANCHOR + 2 * BEAT_FRAMES + 7_000),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::Cue {
            deck: DeckId::A,
            action: CueAction::Set(0),
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    let stored = deck_state(&cells)
        .hotcues
        .first()
        .copied()
        .flatten()
        .expect("the cue was stored")
        .0;
    assert_eq!(
        stored,
        ANCHOR + 2 * BEAT_FRAMES,
        "Snap must store the cue on the nearest beat-grid line"
    );

    // The control hand: with Snap off, the very same press stores the raw frame.
    let _ = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::SetGridModes {
            snap: false,
            quantize: false,
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        5,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(ANCHOR + 2 * BEAT_FRAMES + 7_000),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        6,
        DjCommand::Cue {
            deck: DeckId::A,
            action: CueAction::Set(1),
        },
    );
    let raw = deck_state(&cells)
        .hotcues
        .get(1)
        .copied()
        .flatten()
        .expect("the raw cue was stored")
        .0;
    assert_eq!(
        raw,
        ANCHOR + 2 * BEAT_FRAMES + 7_000,
        "with Snap off the marker stays where the play head stood"
    );
}

#[test]
fn a_quantized_loop_switch_waits_for_the_next_beat() {
    // Quantize is about when an action happens: pressed a quarter beat after line 2, the switch
    // stays dark until the play head reaches line 3, and lights only then.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES + BEAT_FRAMES / 4;
    let target = ANCHOR + 3 * BEAT_FRAMES;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::SetLoopMode {
            deck: DeckId::A,
            enabled: true,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Accepted),
        "a quantized action is queued, got {:?}",
        ack.status
    );
    assert!(
        !deck_state(&cells).loop_mode,
        "loop mode must stay off until the next grid line"
    );
    let mut lit = false;
    for _ in 0..500 {
        render_one(&mut graph);
        let state = deck_state(&cells);
        if state.source_frame.0 < target && state.loop_mode {
            panic!(
                "loop mode lit at frame {} before the target {target}",
                state.source_frame.0
            );
        }
        if state.loop_mode {
            assert!(
                state.source_frame.0 >= target,
                "loop mode lit at {} before the target {target}",
                state.source_frame.0
            );
            lit = true;
            break;
        }
    }
    assert!(lit, "the quantized loop switch never happened");
}

#[test]
fn a_quantized_loop_of_four_beats_starts_on_the_beat_it_waited_for() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES + BEAT_FRAMES / 3;
    let target = ANCHOR + 3 * BEAT_FRAMES;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 4.0,
        },
    );
    assert!(matches!(ack.status, AckStatus::Accepted));
    assert!(
        deck_state(&cells).loop_region.is_none(),
        "the loop must not exist before the next beat"
    );
    let mut region = None;
    for _ in 0..500 {
        render_one(&mut graph);
        let state = deck_state(&cells);
        if let Some(found) = state.loop_region {
            if state.source_frame.0 < target && found.start.0 < target {
                panic!(
                    "loop appeared at {} before the target {target}",
                    state.source_frame.0
                );
            }
            region = Some(found);
            break;
        }
    }
    let region = region.expect("the quantized loop was made");
    assert_eq!(
        region.start.0, target,
        "the loop starts on the beat it waited for"
    );
    assert_eq!(region.len(), 4 * BEAT_FRAMES, "and keeps its length");
}

#[test]
fn with_quantize_off_the_loop_is_made_at_once() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: false,
            quantize: false,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES + BEAT_FRAMES / 4;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 4.0,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    let region = deck_state(&cells)
        .loop_region
        .expect("the loop is immediate when Quantize is off");
    assert_eq!(region.len(), 4 * BEAT_FRAMES);
}

#[test]
fn a_quantized_beat_jump_waits_for_the_next_beat_and_then_lands_on_the_grid() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES + BEAT_FRAMES / 4;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::BeatJump {
            deck: DeckId::A,
            beats: 1.0,
            quantize: true,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Accepted),
        "a quantized jump is waiting for the beat, got {:?}",
        ack.status
    );
    let mut previous = deck_state(&cells).source_frame.0;
    assert!(
        previous - start < BEAT_FRAMES / 2,
        "the jump must not happen on the press: {start} -> {previous}"
    );
    let mut jumped = None;
    for _ in 0..500 {
        render_one(&mut graph);
        let now = deck_state(&cells).source_frame.0;
        if now.saturating_sub(previous) > BEAT_FRAMES / 2 {
            jumped = Some(now);
            break;
        }
        previous = now;
    }
    let landed = jumped.expect("the deferred jump never happened");
    let beat = (landed as f64 - ANCHOR as f64) / BEAT_FRAMES as f64;
    assert!(
        (beat - beat.round()).abs() * BEAT_FRAMES as f64 <= BLOCK as f64,
        "the deferred jump landed off the grid at frame {landed} ({beat} beats)"
    );
}

#[test]
fn snap_places_both_loop_edges_on_the_grid() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: false,
        },
    );
    let from = ANCHOR + 2 * BEAT_FRAMES + 7_000;
    let to = ANCHOR + 5 * BEAT_FRAMES - 8_000;
    let ack = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(from, to).expect("a loop")),
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    let region = deck_state(&cells)
        .loop_region
        .expect("the loop is in force");
    assert_eq!(region.start.0, ANCHOR + 2 * BEAT_FRAMES);
    assert_eq!(region.end.0, ANCHOR + 5 * BEAT_FRAMES);
}

#[test]
fn a_quantized_loop_closed_around_the_head_wraps_at_the_loop_end() {
    // The closing press of a two-press loop happens during playback with Snap and Quantize on. The
    // loop already holds the play head, so the engine arms it at once; the first wrap is the deck's
    // own wrap at region.end on the decoder, not a deferred seek on the following beat.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES;
    let end = start + 4 * BEAT_FRAMES;
    let press = end - 2_000;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(press),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(start, end).expect("a loop")),
        },
    );
    assert!(
        deck_state(&cells).loop_region.is_some(),
        "the loop must be armed at once while the head is inside it"
    );
    let mut previous = deck_state(&cells).source_frame.0;
    let mut first_wrap = None;
    for block in 0..1000 {
        render_one(&mut graph);
        let now = deck_state(&cells).source_frame.0;
        if now + 1_000 < previous {
            first_wrap = Some((block, previous, now));
            break;
        }
        previous = now;
    }
    let (_, before_wrap, after_wrap) = first_wrap.expect("the loop must wrap");
    assert!(
        before_wrap <= end && end <= before_wrap + BLOCK as u64,
        "the first wrap {before_wrap} missed the loop end {end}"
    );
    assert_eq!(
        after_wrap,
        start + (before_wrap + BLOCK as u64 - end),
        "the first wrap must land at the loop start, not at a deferred beat"
    );
}

#[test]
fn a_size_button_resizes_the_playing_loop_and_returns_to_its_start() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let start = ANCHOR + 2 * BEAT_FRAMES;
    let end = start + 4 * BEAT_FRAMES;
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(start, end).expect("a loop")),
        },
    );
    let inside = start + 3 * BEAT_FRAMES;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(inside),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 2.0,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    render_one(&mut graph);
    let state = deck_state(&cells);
    let region = state.loop_region.expect("the resized loop");
    assert_eq!(region.start.0, start, "the loop keeps its start");
    assert_eq!(region.len(), 2 * BEAT_FRAMES, "the loop takes the new size");
    assert!(
        state.source_frame.0 >= start && state.source_frame.0 < region.end.0,
        "the head outside the shorter loop returns to its start, got {}",
        state.source_frame.0
    );
    assert!(state.loop_mode);
}

#[test]
fn a_beat_jump_outside_the_playing_loop_switches_the_mode_off() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let start = ANCHOR + 2 * BEAT_FRAMES;
    let end = start + 4 * BEAT_FRAMES;
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(start, end).expect("a loop")),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start + 3 * BEAT_FRAMES),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::BeatJump {
            deck: DeckId::A,
            beats: 4.0,
            quantize: false,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    render_one(&mut graph);
    let state = deck_state(&cells);
    assert!(!state.loop_mode, "the loop mode must switch off");
    assert!(
        state.loop_region.is_none(),
        "the unsaved loop must disappear"
    );
    assert!(state.active_loops.is_empty());
    assert!(
        state.source_frame.0 >= end || state.source_frame.0 < start,
        "the jump must land outside the loop, got {}",
        state.source_frame.0
    );

    // The control: a jump that lands inside the loop keeps the mode on.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(start, end).expect("a loop")),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start + BEAT_FRAMES),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::BeatJump {
            deck: DeckId::A,
            beats: 1.0,
            quantize: false,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    render_one(&mut graph);
    let state = deck_state(&cells);
    assert!(state.loop_mode, "an inside jump keeps the loop mode");
    assert_eq!(
        state
            .loop_region
            .map(|region| (region.start.0, region.end.0)),
        Some((start, end))
    );
}

#[test]
fn leaving_loop_mode_discards_the_unsaved_loop_in_the_state() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let region = dj_domain::FrameRange::new(ANCHOR + 2 * BEAT_FRAMES, ANCHOR + 6 * BEAT_FRAMES)
        .expect("a loop");
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(region),
        },
    );
    render_one(&mut graph);
    assert!(deck_state(&cells).loop_region.is_some());

    let ack = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SetLoopMode {
            deck: DeckId::A,
            enabled: false,
        },
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    render_one(&mut graph);
    let state = deck_state(&cells);
    assert!(!state.loop_mode);
    assert!(
        state.loop_region.is_none(),
        "the unsaved loop must disappear"
    );
    assert!(state.active_loops.is_empty());

    // The control: a loop saved on a pad survives leaving the mode.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(region),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SetPadLoop {
            deck: DeckId::A,
            slot: 0,
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::SetLoopMode {
            deck: DeckId::A,
            enabled: false,
        },
    );
    render_one(&mut graph);
    let state = deck_state(&cells);
    assert!(!state.loop_mode);
    assert!(state.loop_region.is_none());
    assert!(state.active_loops.is_empty());
    assert_eq!(
        state
            .pad_loops
            .first()
            .and_then(|slot| slot.as_ref())
            .map(|region| (region.start.0, region.end.0)),
        Some((region.start.0, region.end.0)),
        "the saved pad loop stays in the track"
    );
}

#[test]
fn a_quantized_beat_jump_outside_the_playing_loop_switches_the_mode_off() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES;
    let end = start + 4 * BEAT_FRAMES;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(start, end).expect("a loop")),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start + BEAT_FRAMES / 2),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        5,
        DjCommand::BeatJump {
            deck: DeckId::A,
            beats: 4.0,
            quantize: true,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Accepted),
        "the quantized jump waits for the next beat, got {:?}",
        ack.status
    );
    let mut landed = false;
    for _ in 0..2000 {
        render_one(&mut graph);
        let state = deck_state(&cells);
        if !state.loop_mode {
            assert!(state.loop_region.is_none());
            assert!(state.active_loops.is_empty());
            assert!(
                state.source_frame.0 < start || state.source_frame.0 >= end,
                "the quantized jump landed at {} inside the old loop",
                state.source_frame.0
            );
            landed = true;
            break;
        }
    }
    assert!(landed, "the quantized jump never left the loop");
}

#[test]
fn resizing_a_playing_loop_is_immediate_even_with_quantize_on() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES;
    let end = start + 4 * BEAT_FRAMES;
    let inside = start + BEAT_FRAMES / 2;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(inside),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(start, end).expect("a loop")),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 2.0,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "resizing a playing loop must not wait for the next beat, got {:?}",
        ack.status
    );
    let state = deck_state(&cells);
    let region = state.loop_region.expect("the resized loop");
    assert_eq!(region.start.0, start, "the start is kept");
    assert_eq!(
        region.len(),
        2 * BEAT_FRAMES,
        "the new size is in force at once"
    );
    assert!(state.loop_mode);
}

#[test]
fn moving_a_playing_loop_is_immediate_even_with_quantize_on() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES;
    let end = start + 4 * BEAT_FRAMES;
    let inside = start + BEAT_FRAMES / 2;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(inside),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(dj_domain::FrameRange::new(start, end).expect("a loop")),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::LoopMove {
            deck: DeckId::A,
            beats: 1,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "moving a playing loop must not wait for the next beat, got {:?}",
        ack.status
    );
    let state = deck_state(&cells);
    let moved = state.loop_region.expect("the moved loop");
    assert_eq!(
        moved.start.0,
        start + BEAT_FRAMES,
        "the loop moved by one beat at once"
    );
    assert_eq!(moved.len(), 4 * BEAT_FRAMES, "and kept its length");
    assert!(
        moved.contains(SourceFrame(state.source_frame.0)),
        "the head stays inside the moved loop"
    );
    assert!(state.loop_mode);
}

#[test]
fn a_quantized_beat_jump_lands_on_the_beat_not_at_the_next_block() {
    // The pending action used to be checked only at block starts, so a beat inside a block made the
    // jump happen up to a block (5.3 ms at 48 kHz) after the line. The render is now split at the
    // target frame, so the block containing the beat carries the destination for exactly the frames
    // after it.
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SetGridModes {
            snap: true,
            quantize: true,
        },
    );
    let start = ANCHOR + 2 * BEAT_FRAMES + BEAT_FRAMES / 4;
    let _ = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start),
        },
    );
    let _ = apply(
        &mut graph,
        &submissions,
        3,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        4,
        DjCommand::BeatJump {
            deck: DeckId::A,
            beats: -1.0,
            quantize: true,
        },
    );
    assert_eq!(ack.status, AckStatus::Accepted);
    let next_beat = ANCHOR + 3 * BEAT_FRAMES;
    let landing = ANCHOR + 2 * BEAT_FRAMES;
    let mut previous = deck_state(&cells).source_frame.0;
    let mut jumped = None;
    for _ in 0..120 {
        render_one(&mut graph);
        let now = deck_state(&cells).source_frame.0;
        if now < previous {
            jumped = Some((previous, now));
            break;
        }
        previous = now;
    }
    let (block_start, after) = jumped.expect("the deferred jump happened");
    assert!(
        block_start < next_beat && block_start + BLOCK as u64 >= next_beat,
        "the block must straddle the target beat: start {block_start}, beat {next_beat}"
    );
    let remaining = block_start + BLOCK as u64 - next_beat;
    assert_eq!(
        after,
        landing + remaining,
        "the jump must take effect at the beat frame, not at the next block start"
    );
}

#[test]
fn a_half_beat_loop_size_is_built_on_the_grid() {
    let (mut graph, cells, submissions) = graph_for(deck_on_grid(true));
    render_one(&mut graph);
    let _ = apply(
        &mut graph,
        &submissions,
        1,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(ANCHOR + 2 * BEAT_FRAMES + BEAT_FRAMES / 4),
        },
    );
    let ack = apply(
        &mut graph,
        &submissions,
        2,
        DjCommand::LoopBeats {
            deck: DeckId::A,
            beats: 0.5,
        },
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "a half-beat loop must be accepted, got {:?}",
        ack.status
    );
    let region = deck_state(&cells).loop_region.expect("the loop");
    assert_eq!(region.start.0, ANCHOR + 2 * BEAT_FRAMES);
    assert_eq!(region.len(), BEAT_FRAMES / 2);
}
