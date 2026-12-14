//! Stem sidecar loading and engine routing without invoking the separator model.

// Assertions in this integration test must report failed setup, not ignore it.
#![allow(clippy::expect_used)]

use dj_deck::Deck;
use dj_domain::{AckStatus, DeckId, DjCommand, ScheduledCommand};
use dj_engine::{
    DeckStatic, EngineGraph, GraphLoad, KnownMeta, PreparedTrack, StateCells, Submission, apply,
    prepare_track_with_key, stems,
};
use dj_mixer::Mixer;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{SystemTime, UNIX_EPOCH};

const ORIGINAL_RATE: u32 = 48_000;
const ORIGINAL_FRAMES: usize = 24_000;
const STEM_FRAMES: usize = 22_050;
/// The deck's own cross fade: 10 ms of the output rate.
const RAMP_SAMPLES: usize = ORIGINAL_RATE as usize / 100;

fn temp_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("dj-engine-stems-{name}-{nonce}"));
    std::fs::create_dir_all(&path).expect("create temp directory");
    path
}

fn write_original(dir: &Path) -> PathBuf {
    let path = dir.join("track.wav");
    let samples = vec![0.2; ORIGINAL_FRAMES * 2];
    let file = std::fs::File::create(&path).expect("create original WAV");
    let mut writer = std::io::BufWriter::new(file);
    dj_audio_core::wav::write_pcm16_interleaved(&mut writer, ORIGINAL_RATE, 2, &samples)
        .expect("write original WAV");
    path
}

fn write_sidecars(track: &Path, balances: [f32; 6]) {
    let audio: [Vec<f32>; 6] = std::array::from_fn(|index| {
        (0..STEM_FRAMES * 2)
            .map(|sample| {
                let frame = (sample / 2) as f32;
                0.1 * (index + 1) as f32 * (frame * 0.01).sin()
            })
            .collect()
    });
    stems::write_flac_stems(track, &audio, &balances).expect("write sidecar FLACs");
}

/// A tone rather than a constant: a switch between two constant signals would hide a click that the
/// real material shows, because its own slope is zero.
fn write_sine_original(dir: &Path) -> PathBuf {
    let path = dir.join("track.wav");
    let samples: Vec<f32> = (0..ORIGINAL_FRAMES)
        .flat_map(|frame| {
            let value = 0.1 * (frame as f32 * 0.01).cos();
            [value, value]
        })
        .collect();
    let file = std::fs::File::create(&path).expect("create original WAV");
    let mut writer = std::io::BufWriter::new(file);
    dj_audio_core::wav::write_pcm16_interleaved(&mut writer, ORIGINAL_RATE, 2, &samples)
        .expect("write original WAV");
    path
}

fn prepare(track: &Path) -> PreparedTrack {
    prepare_track_with_key(
        track,
        ORIGINAL_RATE,
        2.0,
        0.7,
        None,
        &KnownMeta::default(),
        false,
    )
    .expect("original track remains loadable")
}

#[test]
fn missing_stems_keep_original_available() {
    let dir = temp_dir("missing");
    let track = write_original(&dir);
    let mut prepared = prepare(&track);

    assert!(prepared.stems.iter().all(Option::is_none));
    let mut block = [0.0; 64];
    assert!(prepared.source.read(&mut block).expect("read original") > 0);
    assert!(block.iter().any(|sample| sample.abs() > 0.01));
}

#[test]
fn partial_stem_set_disables_only_missing_lane() {
    let dir = temp_dir("partial");
    let track = write_original(&dir);
    // Writer order is drums, bass, other, vocals, guitar, piano. Playback order is Vocal, Drum, Bass, Other.
    write_sidecars(&track, [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let prepared = prepare(&track);

    assert_eq!(
        prepared.stems.each_ref().map(Option::is_some),
        [true, false, false, false]
    );
    let vocal = prepared.stems[0].as_ref().expect("vocal lane");
    assert_eq!(vocal.sample_rate(), ORIGINAL_RATE);
    assert_eq!(vocal.frames(), Some(ORIGINAL_FRAMES as u64));
    assert_eq!(
        prepared.stem_paths.each_ref().map(|lane| lane.len()),
        [1, 0, 0, 0]
    );
}

#[test]
fn corrupt_stem_does_not_fail_original_load() {
    let dir = temp_dir("corrupt");
    let track = write_original(&dir);
    let stem_dir = stems::track_stem_directory(&track).expect("stem directory");
    std::fs::create_dir_all(&stem_dir).expect("create stem directory");
    std::fs::write(stem_dir.join("vocals.flac"), b"not a FLAC").expect("write corrupt sidecar");

    let mut prepared = prepare(&track);
    assert!(prepared.stems.iter().all(Option::is_none));
    let mut block = [0.0; 64];
    assert!(prepared.source.read(&mut block).expect("read original") > 0);
}

#[test]
fn stem_selection_routes_and_publishes_state() {
    let dir = temp_dir("selection");
    let track = write_original(&dir);
    write_sidecars(&track, [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let prepared = prepare(&track);
    let mut deck = Deck::new(DeckId::A);
    deck.attach_with_stems(prepared.source, prepared.stems, prepared.track);
    let mut decks = vec![deck];
    let mut mixer = Mixer::new(1);
    let ack = apply(
        &mut decks,
        &mut mixer,
        &ScheduledCommand {
            id: 1,
            effective_sample: 0,
            command: DjCommand::SetStemSelection {
                deck: DeckId::A,
                selection: [true, false, false, false],
            },
        },
        0,
    );

    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    let snapshot = decks[0].snapshot();
    assert_eq!(snapshot.stem_available, [true, false, false, false]);
    assert_eq!(snapshot.stem_selection, [true, false, false, false]);
}

#[test]
fn published_snapshot_contains_available_and_selected_stems() {
    let dir = temp_dir("published-state");
    let track = write_original(&dir);
    write_sidecars(&track, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let prepared = prepare(&track);
    let mut deck = Deck::new(DeckId::A);
    deck.attach_with_stems(prepared.source, prepared.stems, prepared.track);
    let fixed = DeckStatic::from_snapshot(&deck.snapshot());
    let cells = StateCells::new();
    let mixer = Mixer::new(1);
    cells.publish(std::slice::from_ref(&deck), &mixer, 0);
    let published = cells.read(std::slice::from_ref(&fixed), ORIGINAL_RATE, 0, 1);
    assert_eq!(
        published.decks[0].stem_available,
        [true, true, false, false]
    );
    assert_eq!(published.decks[0].stem_selection, [false; 4]);

    assert!(deck.set_stem_selection([true, false, false, false]));
    cells.publish(std::slice::from_ref(&deck), &mixer, 0);
    let published = cells.read(&[fixed], ORIGINAL_RATE, 0, 2);
    assert_eq!(
        published.decks[0].stem_available,
        [true, true, false, false]
    );
    assert_eq!(
        published.decks[0].stem_selection,
        [true, false, false, false]
    );
}

/// The largest step from one sample to the next: a click is exactly a step the material does not have.
fn largest_step(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0f32, f32::max)
}

fn render(deck: &mut Deck, blocks: usize) -> Vec<f32> {
    let mut output = Vec::with_capacity(blocks * 512);
    for _ in 0..blocks {
        let mut block = vec![0.0; 512];
        deck.render(&mut block);
        output.extend_from_slice(&block);
    }
    output
}

/// Going from Original to a lane is a ramp, not a step, measured on the FLAC sidecars this loader
/// reads — resampled from 44.1 kHz onto a 48 kHz deck — rather than on synthetic constants.
///
/// The rule is stated before the numbers: a cross fade cannot step further than twice the steepest
/// step the material itself takes next to it, while a hard switch of a 0.5 amplitude difference would
/// step a hundred times further.
#[test]
fn original_to_stem_ramp_does_not_step_the_output() {
    let dir = temp_dir("ramp");
    let track = write_sine_original(&dir);
    write_sidecars(&track, [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let prepared = prepare(&track);
    let mut deck = Deck::new(DeckId::A);
    deck.set_output_rate(ORIGINAL_RATE);
    deck.set_keylock(false);
    deck.attach_with_stems(prepared.source, prepared.stems, prepared.track);
    deck.play();

    let before = render(&mut deck, 40);
    let steady_before = largest_step(&before[(before.len() / 2)..]);
    let switched_at = deck.position();
    assert!(deck.set_stem_selection([true, false, false, false]));
    let after = render(&mut deck, 16);
    // The ramp is the first 10 ms; the tail of this window is the settled lane material.
    let ramp = &after[..RAMP_SAMPLES * 2];
    let steady_after = largest_step(&after[(after.len() - 1024)..]);
    let step_during_ramp = largest_step(ramp);
    let allowed = steady_before.max(steady_after) * 2.0;
    println!(
        "dj-engine: Original -> Vocal at frame {switched_at} of {ORIGINAL_RATE} Hz: \
         step {step_during_ramp:.5} against {steady_before:.5} before and {steady_after:.5} after \
         (allowed {allowed:.5})"
    );
    assert!(
        step_during_ramp <= allowed,
        "the switch stepped {step_during_ramp} where the material takes {steady_before} and {steady_after}"
    );
    assert!(
        after[(after.len() - 2)..]
            .iter()
            .any(|sample| sample.abs() > 0.05),
        "the selected lane is audible after the switch"
    );
}

/// Other is every lane that is not vocals, drums or bass: a guitar must not fall silent because the
/// deck has no button of its own for it, and a missing piano must not take the guitar with it.
#[test]
fn other_lane_plays_every_lane_that_is_not_vocal_drum_or_bass() {
    let alone = temp_dir("other-alone");
    let alone_track = write_original(&alone);
    // Writer order is drums, bass, other, vocals, guitar, piano.
    write_sidecars(&alone_track, [0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    let with_guitar = temp_dir("other-guitar");
    let with_guitar_track = write_original(&with_guitar);
    write_sidecars(&with_guitar_track, [0.0, 0.0, 1.0, 0.0, 1.0, 0.0]);

    let only_other = prepare(&alone_track);
    assert_eq!(
        only_other.stems.each_ref().map(Option::is_some),
        [false, false, false, true]
    );
    let other_and_guitar = prepare(&with_guitar_track);
    assert_eq!(
        other_and_guitar.stem_paths[3].len(),
        2,
        "other and guitar share the Other lane"
    );

    let peak = |prepared: PreparedTrack| {
        let mut deck = Deck::new(DeckId::A);
        deck.set_output_rate(ORIGINAL_RATE);
        deck.attach_with_stems(prepared.source, prepared.stems, prepared.track);
        assert!(deck.set_stem_selection([false, false, false, true]));
        deck.play();
        let output = render(&mut deck, 24);
        output[(RAMP_SAMPLES + 8) * 2..]
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
    };
    let without = peak(only_other);
    let with = peak(other_and_guitar);
    let ratio = with / without;
    println!(
        "dj-engine: the Other lane peaks {without:.3} alone and {with:.3} with a guitar \
         ({ratio:.2}x)"
    );
    assert!(
        (2.4..2.9).contains(&ratio),
        "the guitar is summed into Other: {with:.3} against {without:.3}"
    );
}

fn graph_with_track(
    track: &Path,
) -> (
    EngineGraph,
    mpsc::Sender<GraphLoad>,
    mpsc::Sender<Submission>,
) {
    let (submissions, submission_rx) = mpsc::channel();
    let (loads, load_rx) = mpsc::channel();
    let mut mixer = Mixer::new(1);
    mixer.prepare(ORIGINAL_RATE, 256);
    let graph = EngineGraph::new(
        vec![Deck::new(DeckId::A)],
        mixer,
        submission_rx,
        Arc::new(StateCells::new()),
        256,
        load_rx,
    );
    loads
        .send(GraphLoad::Attach(Box::new(prepare(track))))
        .expect("attach track");
    (graph, loads, submissions)
}

fn render_block(graph: &mut EngineGraph) {
    let mut master = [0.0f32; 512];
    let mut cue = [0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);
}

fn command(graph: &mut EngineGraph, submissions: &mpsc::Sender<Submission>, command: DjCommand) {
    let (reply, answer) = mpsc::channel();
    submissions
        .send(Submission {
            command: ScheduledCommand {
                id: 7,
                effective_sample: 0,
                command,
            },
            reply,
        })
        .expect("send command");
    render_block(graph);
    assert!(matches!(
        answer.recv().expect("command reply").status,
        AckStatus::Applied { .. }
    ));
}

struct CachedOriginal;
impl dj_deck::DeckSource for CachedOriginal {
    fn sample_rate(&self) -> u32 {
        ORIGINAL_RATE
    }
    fn frames(&self) -> Option<u64> {
        Some(ORIGINAL_FRAMES as u64)
    }
    fn read(&mut self, out: &mut [f32]) -> Result<usize, String> {
        out.fill(0.2);
        Ok(out.len() / 2)
    }
    fn seek(&mut self, frame: u64) -> Result<u64, String> {
        Ok(frame)
    }
    fn seeks_are_immediate(&self) -> bool {
        true
    }
}

#[test]
fn cache_ready_replaces_original_without_dropping_stems() {
    let dir = temp_dir("cache-ready");
    let track = write_original(&dir);
    write_sidecars(&track, [0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let (mut graph, loads, submissions) = graph_with_track(&track);
    render_block(&mut graph);
    command(
        &mut graph,
        &submissions,
        DjCommand::SetStemSelection {
            deck: DeckId::A,
            selection: [true, false, false, false],
        },
    );
    loads
        .send(GraphLoad::CacheReady {
            deck: DeckId::A,
            path: track,
            source: Box::new(CachedOriginal),
        })
        .expect("send cached original");
    render_block(&mut graph);
    assert_eq!(graph.cache_swaps(), 1);
    assert!(graph.decks()[0].reads_from_memory());
    assert_eq!(
        graph.decks()[0].stem_available(),
        [true, false, false, false]
    );
    assert_eq!(
        graph.decks()[0].stem_selection(),
        [true, false, false, false]
    );
}

#[test]
fn reverse_worker_returns_all_stem_lanes_and_rejects_stale_result() {
    let dir = temp_dir("reverse");
    let track = write_original(&dir);
    write_sidecars(&track, [0.0, 1.0, 0.0, 1.0, 0.0, 0.0]);
    let (mut graph, loads, submissions) = graph_with_track(&track);
    let (requests, requested) = mpsc::channel();
    graph = graph.with_reverse_worker(requests);
    render_block(&mut graph);
    command(
        &mut graph,
        &submissions,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: dj_domain::SourceFrame(12_000),
        },
    );
    command(
        &mut graph,
        &submissions,
        DjCommand::SetReverse {
            deck: DeckId::A,
            enabled: true,
        },
    );
    render_block(&mut graph);
    let request = requested.try_recv().expect("reverse window requested");
    assert_eq!(request.sample_rate, ORIGINAL_RATE);
    assert_eq!(
        request.stem_paths.each_ref().map(|lane| lane.len()),
        [1, 0, 1, 0]
    );
    let previous = graph.decks()[0].position();
    loads
        .send(GraphLoad::ReverseWindow {
            deck: DeckId::A,
            path: dir.join("stale.wav"),
            start: 1000,
            material: vec![0.1; 512],
            stems: Box::new(std::array::from_fn(|_| None)),
            stem_paths: Box::new(request.stem_paths.clone()),
        })
        .expect("stale reverse response");
    render_block(&mut graph);
    assert_eq!(graph.decks()[0].position(), previous);
    loads
        .send(GraphLoad::ReverseWindow {
            deck: DeckId::A,
            path: track,
            start: 1000,
            material: vec![0.1; 512],
            stems: Box::new([Some(vec![0.2; 512]), None, Some(vec![0.3; 512]), None]),
            stem_paths: Box::new(request.stem_paths),
        })
        .expect("current reverse response");
    render_block(&mut graph);
    assert!(
        graph.decks()[0].position() < previous,
        "accepted current reverse response"
    );
}
