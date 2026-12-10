//! How a loaded track reaches the room, and where it can stop reaching it.
//!
//! The master check found a deck in the stand that calls itself playing while its own level stays at 1e-8 and its
//! position never leaves frame zero. From the window that state has three possible causes — the graph cannot play a
//! loaded track, the source holds nothing, or the swap to the track cache silences the deck — and they are told apart
//! here, in under a second each, instead of by a thirteen-minute run.
//!
//! The file is mono on purpose: the stand's own fixture is a mono sine written by `dj-headless sine`, and a mono source
//! is the one shape a stereo mixer could plausibly drop.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use dj_codec::{CacheConfig, CacheStorage, PcmCache, PcmSampleFormat, PrefetchConfig, Prefetcher};
use dj_deck::{Deck, DeckSource};
use dj_domain::{Ack, AckStatus, BeatGrid, DeckId, DjCommand, ScheduledCommand, TrackMeta};
use dj_engine::{EngineGraph, GraphLoad, StateCells, Submission, prepare_track};
use dj_mixer::{ChannelSettings, CrossAssign, Mixer};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const FRAMES: usize = 48_000;

/// A mono 16-bit sine, written the way the stand's `dj-headless sine` writes one: no metadata beside it.
fn mono_sine(path: &Path) {
    let mut samples = Vec::with_capacity(FRAMES);
    for frame in 0..FRAMES {
        let phase = 440.0 * (frame as f32) / (RATE as f32);
        let value = (phase * std::f32::consts::TAU).sin() * 0.9;
        samples.push((value * f32::from(i16::MAX)) as i16);
    }
    let data_len = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("the fixture is written");
}

fn written_fixture(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join("hauler-dj-master-signal");
    std::fs::create_dir_all(&directory).expect("a place for the fixture");
    let path = directory.join(name);
    mono_sine(&path);
    path
}

fn memory_cache(name: &str) -> PcmCache {
    let directory = std::env::temp_dir()
        .join("hauler-dj-master-signal")
        .join(name);
    PcmCache::new(
        directory,
        CacheConfig {
            enabled: true,
            lossless: true,
            storage: CacheStorage::Memory,
            max_bytes: 64 * 1024 * 1024,
            sample_format: PcmSampleFormat::F32,
        },
    )
    .expect("the cache opens")
}

/// Two empty decks, both channels open and the crossfader at the left: what reaches the room is deck A's.
fn bare_graph() -> (EngineGraph, Sender<Submission>, Sender<GraphLoad>) {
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
    dj_engine::assign_crossfader_sides(&mut mixer, &[DeckId::A, DeckId::B]);
    mixer.set_crossfader(0.0);
    let cells = Arc::new(StateCells::new());
    let (submissions, receiver): (Sender<Submission>, Receiver<Submission>) = channel();
    let (loads, load_receiver): (Sender<GraphLoad>, Receiver<GraphLoad>) = channel();
    // The engine tells every deck what rate it plays at, and that call builds the output stage.
    let mut first = Deck::new(DeckId::A);
    first.set_output_rate(RATE);
    let mut second = Deck::new(DeckId::B);
    second.set_output_rate(RATE);
    let graph = EngineGraph::new(
        vec![first, second],
        mixer,
        receiver,
        cells,
        BLOCK,
        load_receiver,
    );
    (graph, submissions, loads)
}

fn queue(submissions: &Sender<Submission>, id: u64, command: DjCommand) -> Receiver<Ack> {
    let (reply, answers) = channel();
    submissions
        .send(Submission {
            command: ScheduledCommand {
                id,
                effective_sample: 0,
                command,
            },
            reply,
        })
        .expect("the graph is listening");
    answers
}

/// Render `blocks` callbacks at the rate of a real device and return the loudest sample the master carried.
fn render(graph: &mut EngineGraph, blocks: usize) -> f32 {
    let mut master = vec![0.0f32; BLOCK * 2];
    let mut cue = vec![0.0f32; BLOCK * 2];
    let mut loudest = 0.0f32;
    for _ in 0..blocks {
        std::thread::sleep(std::time::Duration::from_millis(6));
        graph.render_pair(&mut master, &mut cue, BLOCK);
        loudest = loudest.max(
            master
                .iter()
                .fold(0.0f32, |held, sample| held.max(sample.abs())),
        );
    }
    loudest
}

/// A deck built the way the stand's own loader builds it, for the tests that do not go through the graph.
fn streamed_deck(path: &Path) -> Deck {
    let prefetcher = Prefetcher::open(
        path,
        PrefetchConfig {
            window_frames: 48_000,
            block_frames: 1_024,
        },
    )
    .unwrap_or_else(|err| panic!("open {}: {err}", path.display()));
    let grid = BeatGrid::single(120.0, 0).expect("a grid of one tempo");
    let mut deck = Deck::new(DeckId::A);
    deck.attach(
        Box::new(prefetcher),
        Some(TrackMeta {
            title: String::from("sine"),
            artist: String::new(),
            duration_frames: Some(FRAMES as u64),
            bpm: Some(120.0),
            first_beat_frame: Some(0),
            grid: Some(grid),
            key: None,
            analysis_lock: false,
        }),
    );
    deck.set_blocking(false);
    deck.set_gain(1.0);
    deck
}

#[test]
fn the_memory_cache_holds_the_music_it_was_given() {
    // What a buffer that was allocated but never written sounds like is 1e-8. Ask the entry itself first, before any
    // deck or mixer is involved.
    let path = written_fixture("mono-sine-cache-read.wav");
    let mut cache = memory_cache("pcm-read");
    let (mut memory, _key) =
        dj_engine::cached_source(&path, &mut cache).expect("the cache takes the file");
    let mut buffer = vec![0.0f32; 512 * 2];
    let read = memory.read(&mut buffer).expect("the memory is read");
    let loudest = buffer
        .iter()
        .fold(0.0f32, |held, sample| held.max(sample.abs()));
    assert!(read > 0, "the memory source produced frames");
    assert!(
        loudest > 0.1,
        "the memory holds the music it was given, not zeros: {loudest}"
    );
}

#[test]
fn a_track_attached_the_way_the_engine_attaches_it_plays_at_once() {
    // The stand's order: attach at a block boundary, then play as soon as the deck says Ready — not after a warm-up
    // nobody performs. This is the case the master check meets and the one a DJ meets on the first load of a set.
    let path = written_fixture("mono-sine-attached.wav");
    let (mut graph, submissions, loads) = bare_graph();
    let mut prepared = prepare_track(&path, RATE, 2.0, 1.0, None).expect("the track is prepared");
    prepared.deck = DeckId::A;
    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .expect("the graph takes the load");
    let _ = render(&mut graph, 1);

    let play = queue(
        &submissions,
        1,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let loudest = render(&mut graph, 24);

    let ack = play.try_recv().expect("the play is answered");
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "deck A plays: {:?}",
        ack.status
    );
    assert!(
        loudest > 0.001,
        "a track played the moment it is attached reaches the master: {loudest}"
    );
}

#[test]
fn a_swap_to_memory_while_playing_keeps_the_sound() {
    // The engine attaches the stream and builds the cache behind it, so the entry arrives in the middle of playback:
    // "the deck swaps sources on a block boundary without a reset".
    let path = written_fixture("mono-sine-swap-live.wav");
    let (mut graph, submissions, loads) = bare_graph();
    let mut prepared = prepare_track(&path, RATE, 2.0, 1.0, None).expect("the track is prepared");
    prepared.deck = DeckId::A;
    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .expect("the graph takes the load");
    let _ = render(&mut graph, 1);
    let play = queue(
        &submissions,
        1,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let before = render(&mut graph, 20);

    let mut cache = memory_cache("pcm-live");
    let (memory, _key) =
        dj_engine::cached_source(&path, &mut cache).expect("the cache takes the file");
    loads
        .send(GraphLoad::CacheReady {
            deck: DeckId::A,
            path: path.clone(),
            source: memory,
        })
        .expect("the graph takes the swap");
    let after = render(&mut graph, 10);

    let ack = play.try_recv().expect("the play is answered");
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "deck A plays: {:?}",
        ack.status
    );
    assert!(before > 0.001, "the deck sounded before the swap: {before}");
    assert!(
        after > 0.001,
        "the deck keeps sounding after the swap to memory: {after}"
    );
}

#[test]
fn a_fresh_source_reports_the_whole_file() {
    // The deck stops itself where `source.frames()` says the material ends, so a source that reports the window it has
    // filled so far would end the track after a few hundred frames with no explanation at all.
    let path = written_fixture("mono-sine-frames.wav");
    let prepared = prepare_track(&path, RATE, 2.0, 1.0, None).expect("the track is prepared");
    let streamed = prepared.source.frames();
    let mut cache = memory_cache("pcm-frames");
    let (memory, _key) =
        dj_engine::cached_source(&path, &mut cache).expect("the cache takes the file");
    let from_memory = memory.frames();
    assert_eq!(
        streamed,
        Some(FRAMES as u64),
        "the streamed source knows the whole file"
    );
    assert_eq!(
        from_memory,
        Some(FRAMES as u64),
        "the memory source knows the whole file"
    );
}

#[test]
fn a_swap_to_memory_at_the_very_start_keeps_the_sound() {
    // The stand's own order: the cache thread answers while the deck is still at frame zero, because the entry was
    // already in memory and the loader asked for it first. A swap that lands on the first block is the case the
    // twenty-block warm-up above never reaches.
    let path = written_fixture("mono-sine-swap-early.wav");
    let (mut graph, submissions, loads) = bare_graph();
    let mut prepared = prepare_track(&path, RATE, 2.0, 1.0, None).expect("the track is prepared");
    prepared.deck = DeckId::A;
    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .expect("the graph takes the load");
    let _ = render(&mut graph, 1);
    let play = queue(
        &submissions,
        1,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    );
    let first = render(&mut graph, 2);

    let mut cache = memory_cache("pcm-early");
    let (memory, _key) =
        dj_engine::cached_source(&path, &mut cache).expect("the cache takes the file");
    loads
        .send(GraphLoad::CacheReady {
            deck: DeckId::A,
            path: path.clone(),
            source: memory,
        })
        .expect("the graph takes the swap");
    let after = render(&mut graph, 12);

    let ack = play.try_recv().expect("the play is answered");
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "deck A plays: {:?}",
        ack.status
    );
    assert!(
        after > 0.001,
        "a deck swapped to memory at the start keeps sounding (first window {first}): {after}"
    );
}
