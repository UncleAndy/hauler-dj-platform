//! The preview player: heard in the monitor, or in the master when there is no monitor (owner's rule, 02.12).
//!
//! The preview is not a deck: it is one source, a volume, and nothing else. These tests render blocks through
//! the real graph and read the two buses, because the rule that matters is *where* it is heard, and a rule
//! about a bus can be measured nowhere but on the bus.

#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::sync::mpsc::Sender;

use dj_engine::{EngineGraph, GraphLoad, PreviewShared, PreviewTrack, StateCells};
use dj_mixer::{ChannelSettings, CrossAssign, Mixer};

/// A source that gives a quarter of full scale, frame after frame: the level a bus is measured by.
struct Tone {
    left: u64,
}

impl dj_deck::DeckSource for Tone {
    fn sample_rate(&self) -> u32 {
        48_000
    }
    fn frames(&self) -> Option<u64> {
        Some(self.left)
    }
    fn read(&mut self, out: &mut [f32]) -> Result<usize, String> {
        let take = (out.len() / 2).min(usize::try_from(self.left).unwrap_or(usize::MAX));
        out[..take * 2].fill(0.25);
        self.left -= take as u64;
        Ok(take)
    }
    fn seek(&mut self, frame: u64) -> Result<u64, String> {
        Ok(frame)
    }
}

fn mixer_for(rate: u32) -> Mixer {
    let mut mixer = Mixer::new(2);
    mixer.prepare(rate, 256);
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
    mixer
}

/// The graph, the preview state it publishes and the channel a preview is attached through.
fn graph_for(block: usize) -> (EngineGraph, Arc<PreviewShared>, Sender<GraphLoad>) {
    let cells = Arc::new(StateCells::new());
    let (_submissions, receiver) = std::sync::mpsc::channel();
    let (loads, load_receiver) = std::sync::mpsc::channel();
    let preview = Arc::new(PreviewShared::default());
    let graph = EngineGraph::new(
        Vec::new(),
        mixer_for(48_000),
        receiver,
        Arc::clone(&cells),
        block,
        load_receiver,
    )
    .with_preview_shared(Arc::clone(&preview));
    (graph, preview, loads)
}

/// Start a preview the way the engine does: the state first, then the source into the graph.
fn start(
    loads: &Sender<GraphLoad>,
    preview: &Arc<PreviewShared>,
    frames: u64,
    in_monitor: bool,
    gain_db: f32,
) {
    preview.set_gain_db(gain_db);
    preview.start(
        "/music/Track.flac".to_owned(),
        "Track".to_owned(),
        frames,
        in_monitor,
    );
    loads
        .send(GraphLoad::Preview(Box::new(PreviewTrack {
            source: Box::new(Tone { left: frames }),
            duration_frames: frames,
        })))
        .expect("the graph takes the preview");
}

fn peak(buffer: &[f32]) -> f32 {
    buffer
        .iter()
        .fold(0.0f32, |most, sample| most.max(sample.abs()))
}

fn block() -> (Vec<f32>, Vec<f32>) {
    (vec![0.0f32; 256 * 2], vec![0.0f32; 256 * 2])
}

#[test]
fn a_preview_is_heard_in_the_monitor_and_not_in_the_master() {
    let (mut graph, preview, loads) = graph_for(256);
    start(&loads, &preview, 48_000, true, 0.0);
    let (mut master, mut cue) = block();
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(
        peak(&cue) > 0.2,
        "the headphones carry it (peak {})",
        peak(&cue)
    );
    assert_eq!(peak(&master), 0.0, "the room hears nothing of it");
}

#[test]
fn without_a_monitor_the_preview_falls_back_to_the_master() {
    let (mut graph, preview, loads) = graph_for(256);
    start(&loads, &preview, 48_000, false, 0.0);
    let (mut master, mut cue) = block();
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(
        peak(&master) > 0.2,
        "with no monitor the master carries it (peak {})",
        peak(&master)
    );
    assert_eq!(peak(&cue), 0.0, "and the cue bus stays empty");
}

#[test]
fn the_preview_volume_is_the_only_thing_between_the_file_and_the_ear() {
    let (mut graph, preview, loads) = graph_for(256);
    // Six decibels down is half: the source gives 0.25, the headphones get 0.125.
    start(&loads, &preview, 48_000, true, -6.0);
    let (mut master, mut cue) = block();
    graph.render_pair(&mut master, &mut cue, 256);
    let heard = peak(&cue);
    assert!(
        (heard - 0.125).abs() < 0.01,
        "the preview is heard as it is, times the volume (peak {heard})"
    );
}

#[test]
fn stopping_the_preview_silences_it_and_clears_what_the_bar_draws() {
    let (mut graph, preview, loads) = graph_for(256);
    start(&loads, &preview, 48_000, true, 0.0);
    let (mut master, mut cue) = block();
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(preview.state().is_some(), "the bar has something to draw");

    loads
        .send(GraphLoad::PreviewStop)
        .expect("the graph stops it");
    let (mut master, mut cue) = block();
    graph.render_pair(&mut master, &mut cue, 256);
    assert_eq!(peak(&cue), 0.0, "the headphones go quiet");
    assert!(
        preview.state().is_none(),
        "and the bar is told there is nothing to draw"
    );
}

#[test]
fn the_end_of_the_file_stops_the_preview_by_itself() {
    let (mut graph, preview, loads) = graph_for(256);
    // Two blocks of material: the third has nothing to read, and that is the end.
    start(&loads, &preview, 512, true, 0.0);
    for _ in 0..3 {
        let (mut master, mut cue) = block();
        graph.render_pair(&mut master, &mut cue, 256);
    }
    assert!(!preview.is_playing(), "the player stopped itself");
}

#[test]
fn the_playhead_the_window_draws_moves_with_the_blocks() {
    let (mut graph, preview, loads) = graph_for(256);
    start(&loads, &preview, 48_000, true, 0.0);
    let (mut master, mut cue) = block();
    graph.render_pair(&mut master, &mut cue, 256);
    graph.render_pair(&mut master, &mut cue, 256);
    let state = preview.state().expect("the preview is playing");
    assert_eq!(state.position_frames, 512, "two blocks of 256 frames");
    assert_eq!(state.duration_frames, 48_000);
    assert!(state.in_monitor);
}
