//! Background loop preparation: the decoder reads the loop and its pre-roll, and the seam is baked.

#![allow(clippy::expect_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use dj_deck::{Deck, LoopConfig};
use dj_domain::{CueAction, DeckId, DjCommand, FrameRange, ScheduledCommand, SourceFrame};
use dj_engine::{
    EngineGraph, GraphLoad, KnownMeta, LoopPrepRequest, StateCells, prepare_loop_audio,
    prepare_track_with_key,
};
use dj_mixer::Mixer;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav")
}

#[test]
fn the_loop_preparer_reads_the_region_and_bakes_the_pre_roll() {
    let path = fixture();
    let start = 48_000u64;
    let frames = 24_000u64;
    let request = LoopPrepRequest {
        deck: DeckId::A,
        path: path.clone(),
        start,
        frames,
        sample_rate: 48_000,
        config: LoopConfig::default(),
        stem_paths: std::array::from_fn(|_| Vec::new()),
    };
    let prepared = prepare_loop_audio(&request).expect("the fixture loop prepares");
    assert_eq!(prepared.material.len(), frames as usize * 2);
    assert!(prepared.stems.iter().all(Option::is_none));

    // The baked tail finishes on the sample immediately before the loop start.
    let mut decoder = dj_codec::StreamDecoder::open(&path).expect("the fixture opens");
    let landed = decoder.seek(start - 1).expect("seek the pre-roll");
    assert_eq!(landed, start - 1);
    let mut one = [0.0f32; 2];
    let got = decoder.read_frames(&mut one).expect("read the pre-roll");
    assert_eq!(got, 1);
    let last = &prepared.material[prepared.material.len() - 2..];
    assert!(
        (last[0] - one[0]).abs() < 1e-6 && (last[1] - one[1]).abs() < 1e-6,
        "the loop tail must land on the frame before its start: {last:?} against {one:?}"
    );
}

fn send_command(sender: &Sender<dj_engine::Submission>, id: u64, command: DjCommand) {
    let (reply, _answers) = std::sync::mpsc::channel();
    sender
        .send(dj_engine::Submission {
            command: ScheduledCommand {
                id,
                effective_sample: 0,
                command,
            },
            reply,
        })
        .expect("send command");
}

#[test]
fn the_graph_installs_a_prepared_loop_and_keeps_its_exact_period() {
    let path = fixture();
    let start = 48_000u64;
    let frames = 24_000u64;
    let mut prepared =
        prepare_track_with_key(&path, 48_000, 2.0, 1.0, None, &KnownMeta::default(), false)
            .unwrap_or_else(|error| panic!("{error}"));
    prepared.deck = DeckId::A;

    let mut deck = Deck::new(DeckId::A);
    deck.set_output_rate(48_000);
    deck.set_blocking(false);
    let cells = Arc::new(StateCells::new());
    let (submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel::<GraphLoad>();
    let (loop_requests, loop_work) = std::sync::mpsc::channel::<LoopPrepRequest>();
    let (notify, notified) = std::sync::mpsc::channel::<()>();
    {
        let load_sender = loads.clone();
        std::thread::spawn(move || {
            while let Ok(request) = loop_work.recv() {
                let Ok(audio) = prepare_loop_audio(&request) else {
                    continue;
                };
                let _ = load_sender.send(GraphLoad::PreparedLoop {
                    deck: request.deck,
                    path: request.path.clone(),
                    start: request.start,
                    frames: request.frames,
                    sample_rate: request.sample_rate,
                    config: request.config,
                    material: audio.material,
                    stems: Box::new(audio.stems),
                    stem_paths: Box::new(request.stem_paths.clone()),
                });
                let _ = notify.send(());
            }
        });
    }
    let mut mixer = Mixer::new(1);
    mixer.prepare(48_000, 256);
    let mut graph = EngineGraph::new(vec![deck], mixer, submission_rx, cells, 256, load_rx)
        .with_loop_worker(loop_requests);

    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .expect("attach");
    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    graph.render_pair(&mut master, &mut cue, 256);
    assert_eq!(graph.loads_applied(), 1);

    let region = FrameRange::new(start, start + frames).expect("region");
    send_command(
        &submissions,
        1,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start),
        },
    );
    send_command(
        &submissions,
        2,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(region),
        },
    );
    send_command(
        &submissions,
        3,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    // Apply the commands, then one more block sends the prepare request.
    graph.render_pair(&mut master, &mut cue, 256);
    graph.render_pair(&mut master, &mut cue, 256);
    notified
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the loop preparer answered");
    // The answer is taken at the next block boundary.
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(
        graph.decks()[0].loop_is_prepared(),
        "the graph must install the prepared loop after its worker answers"
    );

    // Run to the first wrap, then measure three more exact periods.
    let mut guard = 0;
    while graph.decks()[0].stats().loop_wraps == 0 && guard < 200 {
        graph.render_pair(&mut master, &mut cue, 256);
        guard += 1;
    }
    assert!(
        graph.decks()[0].stats().loop_wraps > 0,
        "the loop must reach its first wrap"
    );
    let before = graph.decks()[0].position();
    let wraps_before = graph.decks()[0].stats().loop_wraps;
    let mut left = frames as usize * 3;
    while left > 0 {
        let take = left.min(256);
        graph.render_pair(&mut master, &mut cue, take);
        left -= take;
    }
    assert_eq!(
        graph.decks()[0].position(),
        before,
        "three exact periods must land on the same place in the loop"
    );
    assert_eq!(
        graph.decks()[0].stats().loop_wraps,
        wraps_before + 3,
        "the prepared period is exactly the loop length"
    );
}

#[test]
fn the_graph_prepares_a_saved_pad_loop_and_uses_it_when_the_pad_is_pressed() {
    let path = fixture();
    let start = 48_000u64;
    let frames = 24_000u64;
    let mut prepared =
        prepare_track_with_key(&path, 48_000, 2.0, 1.0, None, &KnownMeta::default(), false)
            .unwrap_or_else(|error| panic!("{error}"));
    prepared.deck = DeckId::A;

    let mut deck = Deck::new(DeckId::A);
    deck.set_output_rate(48_000);
    deck.set_blocking(false);
    let cells = Arc::new(StateCells::new());
    let (submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel::<GraphLoad>();
    let (loop_requests, loop_work) = std::sync::mpsc::channel::<LoopPrepRequest>();
    let (notify, notified) = std::sync::mpsc::channel::<()>();
    {
        let load_sender = loads.clone();
        std::thread::spawn(move || {
            while let Ok(request) = loop_work.recv() {
                let Ok(audio) = prepare_loop_audio(&request) else {
                    continue;
                };
                let _ = load_sender.send(GraphLoad::PreparedLoop {
                    deck: request.deck,
                    path: request.path.clone(),
                    start: request.start,
                    frames: request.frames,
                    sample_rate: request.sample_rate,
                    config: request.config,
                    material: audio.material,
                    stems: Box::new(audio.stems),
                    stem_paths: Box::new(request.stem_paths.clone()),
                });
                let _ = notify.send(());
            }
        });
    }
    let mut mixer = Mixer::new(1);
    mixer.prepare(48_000, 256);
    let mut graph = EngineGraph::new(vec![deck], mixer, submission_rx, cells, 256, load_rx)
        .with_loop_worker(loop_requests);

    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .expect("attach");
    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    graph.render_pair(&mut master, &mut cue, 256);

    let region = FrameRange::new(start, start + frames).expect("region");
    send_command(
        &submissions,
        1,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(start),
        },
    );
    send_command(
        &submissions,
        2,
        DjCommand::SetLoop {
            deck: DeckId::A,
            region: Some(region),
        },
    );
    send_command(
        &submissions,
        3,
        DjCommand::SetPadLoop {
            deck: DeckId::A,
            slot: 0,
        },
    );
    // Applying the commands moves the loop to the pad; the next block asks the preparer for it.
    graph.render_pair(&mut master, &mut cue, 256);
    graph.render_pair(&mut master, &mut cue, 256);
    notified
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the pad loop was prepared in the background");
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(
        graph.decks()[0].loop_is_prepared(),
        "a loop saved on a pad must receive and install its prepared copy"
    );

    send_command(
        &submissions,
        4,
        DjCommand::Cue {
            deck: DeckId::A,
            action: CueAction::Jump(0),
        },
    );
    send_command(
        &submissions,
        5,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(
        graph.decks()[0].loop_is_prepared(),
        "pressing the pad keeps the prepared copy it owns"
    );
    let mut guard = 0;
    while graph.decks()[0].stats().loop_wraps == 0 && guard < 400 {
        graph.render_pair(&mut master, &mut cue, 256);
        guard += 1;
    }
    assert!(
        graph.decks()[0].stats().loop_wraps > 0,
        "the pad loop must repeat from its prepared copy"
    );
}
