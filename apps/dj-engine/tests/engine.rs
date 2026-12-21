//! The engine's rules, tested without spawning a process.
//!
//! An earlier version of this file started the binary and talked to it over a socket. It hung the
//! gate: a spawned server inherits the harness pipes, and a missing message has no deadline. The
//! socket path is covered by `dj-bridge`'s own tests; what belongs here is what a command *does*.

// A failing expectation in a test is a failure message; the workspace forbids them in library code.
#![allow(clippy::expect_used)]

use dj_deck::Deck;
use dj_domain::{
    AckStatus, CueAction, DeckId, DeckLoad, DjCommand, EqBand, PointAction, RangePoint,
    RejectReason, ScheduledCommand, SourceFrame,
};
use dj_engine::Routed;
use dj_engine::{
    DeckStatic, EngineGraph, GraphLoad, LiveSettings, StateCells, Submission, apply,
    assign_crossfader_sides, prepare_track, route, snapshot,
};
use dj_mixer::{ChannelSettings, CrossAssign, CrossfaderCurve, Mixer};
use std::sync::Arc;
use std::sync::mpsc::Sender;

// The allocation counter only counts in a binary that installs it: without this line the two
// `does_not_allocate` tests below passed on a counter that never saw an allocation.
#[global_allocator]
static ALLOCATOR: dj_testkit::rt::CountingAllocator = dj_testkit::rt::CountingAllocator;

/// A deck whose material claims its own rate, which is what a 44.1 kHz file does in a 48 kHz engine.
fn deck_with_tone_at(id: DeckId, source_rate: u32) -> Deck {
    struct Tone(u32);
    impl dj_deck::DeckSource for Tone {
        fn sample_rate(&self) -> u32 {
            self.0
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
    let mut deck = Deck::new(id);
    // The grid travels with the track's metadata on the wire, so a deck that is to publish beats needs
    // a track; the title and the artist are not what this test is about.
    deck.attach(
        Box::new(Tone(source_rate)),
        Some(dj_domain::TrackMeta {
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

fn deck_with_tone(id: DeckId, rate: u32) -> Deck {
    struct Tone;
    impl dj_deck::DeckSource for Tone {
        fn sample_rate(&self) -> u32 {
            48_000
        }
        fn frames(&self) -> Option<u64> {
            Some(480_000)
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
    let mut deck = Deck::new(id);
    deck.attach(Box::new(Tone), None);
    deck.set_blocking(false);
    deck.set_gain(1.0);
    let _ = rate;
    deck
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

fn command(id: u64, command: DjCommand) -> ScheduledCommand {
    ScheduledCommand {
        id,
        effective_sample: 0,
        command,
    }
}

#[test]
fn play_is_applied_at_a_device_sample_and_visible_in_the_state() {
    let mut decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let mut mixer = mixer_for(48_000);

    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(
            1,
            DjCommand::Play {
                deck: DeckId::A,
                enabled: true,
            },
        ),
        4_096,
    );
    assert_eq!(ack.command_id, 1);
    assert!(
        matches!(ack.status, AckStatus::Applied { at_sample } if at_sample >= 4_096),
        "a command is acknowledged as applied, not merely queued: {:?}",
        ack.status
    );

    let state = snapshot(&decks, &mixer, 1, 4_096, 48_000, 7);
    let deck_a = state
        .decks
        .iter()
        .find(|deck| deck.deck == DeckId::A)
        .unwrap_or_else(|| panic!("deck A must be in the snapshot"));
    assert!(deck_a.playing, "the state must reflect the ack");
    assert_eq!(state.protocol, dj_domain::STATE_PROTOCOL);
    assert_eq!(state.audio_clock_samples, 4_096);
}

#[test]
fn stop_is_applied_too() {
    let mut decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let mut mixer = mixer_for(48_000);
    apply(
        &mut decks,
        &mut mixer,
        &command(
            1,
            DjCommand::Play {
                deck: DeckId::A,
                enabled: true,
            },
        ),
        0,
    );
    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(
            2,
            DjCommand::Play {
                deck: DeckId::A,
                enabled: false,
            },
        ),
        512,
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    let state = snapshot(&decks, &mixer, 2, 512, 48_000, 7);
    let deck_a = state
        .decks
        .iter()
        .find(|deck| deck.deck == DeckId::A)
        .unwrap_or_else(|| panic!("deck A"));
    assert!(!deck_a.playing);
}

#[test]
fn tempo_reaches_the_deck_and_the_deck_resamples() {
    let mut decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let mut mixer = mixer_for(48_000);
    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(
            3,
            DjCommand::SetTempoRatio {
                deck: DeckId::A,
                ratio: 1.05,
            },
        ),
        0,
    );
    assert!(
        matches!(ack.status, AckStatus::Applied { .. }),
        "the engine refused a valid tempo, got {:?}",
        ack.status
    );
    assert!(
        (decks[0].tempo_ratio() - 1.05).abs() < 1e-9,
        "the deck plays at {}",
        decks[0].tempo_ratio()
    );
    assert_eq!(
        decks[1].tempo_ratio(),
        1.0,
        "the command touched the wrong deck"
    );
}

#[test]
fn a_tempo_outside_the_range_is_refused_and_changes_nothing() {
    let mut decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let mut mixer = mixer_for(48_000);
    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(
            4,
            DjCommand::SetTempoRatio {
                deck: DeckId::A,
                ratio: 9.0,
            },
        ),
        0,
    );
    assert!(matches!(
        ack.status,
        AckStatus::Rejected(RejectReason::InvalidValue)
    ));
    assert_eq!(decks[0].tempo_ratio(), 1.0);
}

#[test]
fn a_command_for_a_deck_that_does_not_exist_is_invalid_not_silent() {
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(
            4,
            DjCommand::Play {
                deck: DeckId::C,
                enabled: true,
            },
        ),
        0,
    );
    assert!(matches!(
        ack.status,
        AckStatus::Rejected(RejectReason::InvalidValue)
    ));
}

#[test]
fn a_past_deadline_is_clamped_to_now_rather_than_dropped() {
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let mut late = command(
        5,
        DjCommand::SeekFrames {
            deck: DeckId::A,
            frame: SourceFrame(1_000),
        },
    );
    late.effective_sample = 10; // long past, the clock is already at 5 000
    let ack = apply(&mut decks, &mut mixer, &late, 5_000);
    match ack.status {
        AckStatus::Applied { at_sample } => assert_eq!(
            at_sample, 5_000,
            "a command that asked for the past is applied now, not silently discarded"
        ),
        other => panic!("expected the command to be applied, got {other:?}"),
    }
}

#[test]
fn hotcues_round_trip_through_the_command_path() {
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);

    let stored = apply(
        &mut decks,
        &mut mixer,
        &command(
            6,
            DjCommand::Cue {
                deck: DeckId::A,
                action: CueAction::Set(3),
            },
        ),
        0,
    );
    assert!(matches!(stored.status, AckStatus::Applied { .. }));

    let state = snapshot(&decks, &mixer, 1, 0, 48_000, 7);
    assert!(
        state.decks[0].hotcues[3].is_some(),
        "the stored hotcue must appear in the state"
    );

    let jumped = apply(
        &mut decks,
        &mut mixer,
        &command(
            7,
            DjCommand::Cue {
                deck: DeckId::A,
                action: CueAction::Jump(3),
            },
        ),
        0,
    );
    assert!(matches!(jumped.status, AckStatus::Applied { .. }));

    let empty = apply(
        &mut decks,
        &mut mixer,
        &command(
            8,
            DjCommand::Cue {
                deck: DeckId::A,
                action: CueAction::Jump(5),
            },
        ),
        0,
    );
    assert!(
        matches!(
            empty.status,
            AckStatus::Rejected(RejectReason::InvalidValue)
        ),
        "jumping to an empty slot is refused, not ignored"
    );
}

#[test]
fn publishing_a_block_does_not_allocate() {
    // The whole point of the cells: the audio path stores numbers, it does not build a snapshot.
    // A regression here would show up as a click, not as a failed assertion, so it is checked.
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let cells = StateCells::new();
    cells.publish(&decks, &mixer, 0); // warm: first touch of the atomics is not measured

    dj_testkit::rt::reset();
    {
        let _scope = dj_testkit::rt::RtScope::enter();
        for clock in 1..=64 {
            cells.publish(&decks, &mixer, clock * 256);
        }
    }
    assert_eq!(
        dj_testkit::rt::allocations_in_rt(),
        0,
        "publish must not allocate inside the render path"
    );
    let _ = (&mut decks, &mut mixer);
}

#[test]
fn the_published_tempo_and_beat_follow_the_play_head() {
    // A cut mid-track: 120 BPM for the first eight beats, 128 after. The wire carries the tempo under
    // the play head, not one number for the whole file, and the beat count keeps running across the
    // cut — the second stretch is beats 8 onward, not a grid of its own starting at zero.
    let mut deck = deck_with_tone_at(DeckId::A, 48_000);
    let grid = dj_domain::BeatGrid::from_segments(vec![
        dj_domain::BeatSegment {
            frame: 0,
            beat: 0,
            bpm: 120.0,
        },
        dj_domain::BeatSegment {
            frame: 192_000,
            beat: 8,
            bpm: 128.0,
        },
    ])
    .expect("a grid");
    deck.set_beat_grid(grid);
    let decks = vec![deck];
    let mixer = mixer_for(48_000);
    let statics = vec![DeckStatic::from_snapshot(&decks[0].snapshot())];
    let cells = StateCells::new();

    cells.publish(&decks, &mixer, 0);
    let start = cells.read(&statics, 48_000, 0, 1).decks[0].clone();
    assert_eq!(start.local_bpm, Some(120.0), "the first stretch");
    assert_eq!(
        start.track.as_ref().and_then(|track| track.bpm),
        Some(120.0)
    );

    // Eight beats of 120 BPM and one of 128: 192 000 + 22 500 frames.
    let decks = {
        let mut deck = decks.into_iter().next().expect("a deck");
        deck.seek(192_000 + 22_500);
        vec![deck]
    };
    cells.publish(&decks, &mixer, 0);
    let after = cells.read(&statics, 48_000, 0, 2).decks[0].clone();
    assert_eq!(after.local_bpm, Some(128.0), "the stretch after the cut");
    let beat = after.beat.expect("a beat");
    assert!(
        (beat - 9.0).abs() < 1e-6,
        "the beat count runs on: {beat} instead of 9"
    );
}

#[test]
fn a_grid_is_read_in_the_track_own_rate_not_the_engine_one() {
    // A 44.1 kHz file in a 48 kHz engine: the grid is in the file's frames, so a beat is 22 050 frames
    // of it, not 24 000. Reading it at the engine's rate would put the play head a beat out by the
    // middle of the track, and nothing else in the program would notice.
    let mut deck = deck_with_tone_at(DeckId::A, 44_100);
    deck.set_beat_grid(dj_domain::BeatGrid::single(120.0, 0).expect("a grid"));
    let decks = vec![deck];
    let mixer = mixer_for(48_000);
    let statics = vec![DeckStatic::from_snapshot(&decks[0].snapshot())];
    let cells = StateCells::new();
    let decks = {
        let mut deck = decks.into_iter().next().expect("a deck");
        deck.seek(44_100); // one second in: two beats at 120
        vec![deck]
    };
    cells.publish(&decks, &mixer, 0);
    let deck = cells.read(&statics, 48_000, 0, 1).decks[0].clone();
    assert_eq!(deck.source_rate, 44_100);
    let beat = deck.beat.expect("a beat");
    assert!(
        (beat - 2.0).abs() < 1e-6,
        "one second of 44.1 kHz material is two beats: {beat}"
    );
}

#[test]
fn a_snapshot_read_back_carries_what_was_published() {
    let mut decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let mut mixer = mixer_for(48_000);
    let cells = StateCells::new();
    let statics = vec![
        DeckStatic::from_snapshot(&decks[0].snapshot()),
        DeckStatic::from_snapshot(&decks[1].snapshot()),
    ];

    apply(
        &mut decks,
        &mut mixer,
        &command(
            11,
            DjCommand::Play {
                deck: DeckId::A,
                enabled: true,
            },
        ),
        0,
    );
    apply(
        &mut decks,
        &mut mixer,
        &command(
            12,
            DjCommand::Cue {
                deck: DeckId::A,
                action: CueAction::Set(2),
            },
        ),
        0,
    );
    apply(
        &mut decks,
        &mut mixer,
        &command(
            13,
            DjCommand::SetLoop {
                deck: DeckId::A,
                region: Some(dj_domain::FrameRange {
                    start: SourceFrame(1_000),
                    end: SourceFrame(2_000),
                }),
            },
        ),
        0,
    );
    cells.publish(&decks, &mixer, 12_345);

    let state = cells.read(&statics, 48_000, 7, 3);
    assert_eq!(state.revision, 3);
    assert_eq!(state.epoch, 7);
    assert_eq!(state.audio_clock_samples, 12_345);
    assert_eq!(state.decks.len(), 2, "both decks are published");
    let read_back = &state.decks[0];
    assert_eq!(read_back.deck, DeckId::A);
    assert!(read_back.playing, "playing survives the atomic round trip");
    assert!(read_back.hotcues[2].is_some(), "the hotcue is in the state");
    let region = read_back
        .loop_region
        .unwrap_or_else(|| panic!("the loop is in the state, not only in the deck"));
    assert_eq!(region.start, SourceFrame(1_000));
    assert_eq!(region.end, SourceFrame(2_000));
    assert!(
        read_back.position_ratio.is_some(),
        "a deck with a known duration reports its position"
    );
    assert_eq!(read_back.deck, DeckId::A);
}

fn graph_for(block: usize) -> (EngineGraph, Arc<StateCells>, Sender<Submission>) {
    let decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let cells = Arc::new(StateCells::new());
    let (submissions, receiver) = std::sync::mpsc::channel();
    let (_loads, load_receiver) = std::sync::mpsc::channel();
    let graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        receiver,
        Arc::clone(&cells),
        block,
        load_receiver,
    );
    (graph, cells, submissions)
}

#[test]
fn a_block_through_the_graph_is_audible_acked_and_published() {
    // This is the device path minus the device: the callback's own work, called directly.
    let (mut graph, cells, submissions) = graph_for(256);
    let (reply, answers) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: command(
                1,
                DjCommand::Play {
                    deck: DeckId::A,
                    enabled: true,
                },
            ),
            reply,
        })
        .unwrap_or_else(|err| panic!("{err}"));

    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    // A key-locked deck runs the time-stretch stage from its first block, and that stage spends its delay
    // before it has a sample to give: sixty milliseconds of analysis, twenty blocks of 256 frames.
    for _ in 0..20 {
        graph.render_pair(&mut master, &mut cue, 256);
    }
    graph.render_pair(&mut master, &mut cue, 256);

    assert!(
        master.iter().any(|sample| sample.abs() > 0.01),
        "a playing deck must reach the master bus"
    );
    assert!(
        cue.iter().all(|sample| sample.abs() < 1e-9),
        "a deck that is not cued must stay out of the headphone bus"
    );
    let ack = answers
        .try_recv()
        .unwrap_or_else(|err| panic!("a command must be acknowledged inside the block: {err}"));
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    assert_eq!(
        graph.clock(),
        256 * 21,
        "the clock advances by the rendered frames"
    );

    let statics = vec![
        DeckStatic::from_snapshot(&graph.decks()[0].snapshot()),
        DeckStatic::from_snapshot(&graph.decks()[1].snapshot()),
    ];
    let state = cells.read(&statics, 48_000, 1, 1);
    assert!(
        state.decks[0].playing,
        "the graph publishes what it rendered"
    );
    assert_eq!(state.audio_clock_samples, 256 * 21);
}

#[test]
fn a_block_larger_than_prepared_is_played_in_full() {
    // The device decides the callback size, and it is not the block the graph was prepared for: WASAPI on the owner's
    // machine delivers 1124 frames for a block of 256. Stopping at the block boundary left the rest of the callback
    // silent — the deck advanced a quarter of real time and the sound was a quarter of the music (owner's machine,
    // Windows, 2026-11-19). The callback is rendered in as many pieces as it takes, without allocating.
    let (mut graph, _, _) = graph_for(128);
    let mut master = vec![0.0f32; 512 * 2];
    let mut cue = vec![0.0f32; 512 * 2];
    graph.render_pair(&mut master, &mut cue, 512);
    assert_eq!(
        graph.clock(),
        512,
        "the whole callback is played, in pieces of the prepared block"
    );
}

/// A deck whose two channels differ, so a fold to mono is visible in the output.
fn deck_with_stereo_tone(left: f32, right: f32) -> Deck {
    struct Stereo(f32, f32);
    impl dj_deck::DeckSource for Stereo {
        fn sample_rate(&self) -> u32 {
            48_000
        }
        fn frames(&self) -> Option<u64> {
            Some(480_000)
        }
        fn read(&mut self, out: &mut [f32]) -> Result<usize, String> {
            let take = out.len() / 2;
            for frame in 0..take {
                out[frame * 2] = self.0;
                out[frame * 2 + 1] = self.1;
            }
            Ok(take)
        }
        fn seek(&mut self, frame: u64) -> Result<u64, String> {
            Ok(frame)
        }
    }
    let mut deck = Deck::new(DeckId::A);
    deck.attach(Box::new(Stereo(left, right)), None);
    deck.set_blocking(false);
    deck.set_gain(1.0);
    deck
}

#[test]
fn output_to_mono_sums_the_master_and_leaves_the_cue_stereo() {
    let decks = vec![
        deck_with_stereo_tone(0.2, 0.6),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let mut mixer = mixer_for(48_000);
    mixer.set_channel(
        0,
        ChannelSettings {
            trim_db: 0.0,
            fader: 1.0,
            assign: CrossAssign::Thru,
            cue: true,
        },
    );
    let cells = Arc::new(StateCells::new());
    let (submissions, receiver) = std::sync::mpsc::channel();
    let (_loads, load_receiver) = std::sync::mpsc::channel();
    let live = Arc::new(LiveSettings::new(
        1.0,
        30,
        4,
        &dj_config::MasterSettings::default(),
    ));
    let mut graph = EngineGraph::new(
        decks,
        mixer,
        receiver,
        Arc::clone(&cells),
        256,
        load_receiver,
    )
    .with_live_settings(Arc::clone(&live));
    let (reply, _answers) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: command(
                1,
                DjCommand::Play {
                    deck: DeckId::A,
                    enabled: true,
                },
            ),
            reply,
        })
        .unwrap_or_else(|err| panic!("{err}"));
    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    // The peak limiter looks 240 frames ahead (five blocks): let the constant tone settle.
    for _ in 0..24 {
        graph.render_pair(&mut master, &mut cue, 256);
    }
    let last_master = &master[256 * 2 - 16..];
    let left = last_master[0];
    let right = last_master[1];
    assert!(
        (left - 0.2).abs() < 0.02 && (right - 0.6).abs() < 0.02,
        "stereo output before the switch: {left} / {right}"
    );
    let last_cue = &cue[256 * 2 - 16..];
    assert!(
        (last_cue[0] - 0.2).abs() < 0.02 && (last_cue[1] - 0.6).abs() < 0.02,
        "headphones are stereo before the switch: {} / {}",
        last_cue[0],
        last_cue[1]
    );

    live.apply_master(&dj_config::MasterSettings {
        output_mono: true,
        ..dj_config::MasterSettings::default()
    });
    graph.render_pair(&mut master, &mut cue, 256);
    let last_master = &master[256 * 2 - 16..];
    let mono = last_master[0];
    assert!(
        (mono - 0.4).abs() < 0.02,
        "mono sum should be (0.2 + 0.6) / 2 = 0.4, got {mono}"
    );
    assert!(
        (last_master[1] - mono).abs() < 1e-6,
        "both main output channels carry the same mono signal"
    );
    let last_cue = &cue[256 * 2 - 16..];
    assert!(
        (last_cue[0] - 0.2).abs() < 0.02 && (last_cue[1] - 0.6).abs() < 0.02,
        "headphones stay stereo with output to mono: {} / {}",
        last_cue[0],
        last_cue[1]
    );

    live.apply_master(&dj_config::MasterSettings::default());
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(
        (master[256 * 2 - 16] - 0.2).abs() < 0.02 && (master[256 * 2 - 15] - 0.6).abs() < 0.02,
        "switching output to mono off restores the stereo main output"
    );
    drop(submissions);
}

#[test]
fn the_osc_bridge_reports_master_levels_bpm_beat_and_live_pre_master() {
    let receiver = std::net::UdpSocket::bind("127.0.0.1:0").expect("a local OSC receiver");
    receiver
        .set_nonblocking(true)
        .expect("nonblocking OSC receiver");
    let port = receiver.local_addr().expect("an address").port();
    let mut settings = dj_config::OscSettings {
        enabled: true,
        port,
        rate_hz: 60,
        ..dj_config::OscSettings::default()
    };
    let bridge = dj_ext::Bridge::start(&settings, 48_000).expect("the OSC bridge starts");

    let mut deck = deck_with_tone(DeckId::A, 48_000);
    deck.set_beat_grid(
        dj_domain::BeatGrid::single(120.0, 0)
            .expect("a grid")
            .with_beats_per_bar(4),
    );
    let decks = vec![deck, deck_with_tone(DeckId::B, 48_000)];
    let cells = Arc::new(StateCells::new());
    let (submissions, submissions_rx) = std::sync::mpsc::channel();
    let (_loads, load_receiver) = std::sync::mpsc::channel();
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submissions_rx,
        Arc::clone(&cells),
        256,
        load_receiver,
    )
    .with_osc(Some(Arc::clone(&bridge)));
    let (reply, _answers) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: command(
                1,
                DjCommand::Play {
                    deck: DeckId::A,
                    enabled: true,
                },
            ),
            reply,
        })
        .expect("play A");
    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    // The deck has no keylock pre-roll here: three blocks are enough to reach the tone, and 120
    // blocks cross the 24 000-frame beat once at 120 BPM.
    for _ in 0..120 {
        graph.render_pair(&mut master, &mut cue, 256);
    }
    std::thread::sleep(std::time::Duration::from_millis(120));

    let mut buffer = [0u8; 2048];
    let mut messages = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    while std::time::Instant::now() < deadline {
        match receiver.recv_from(&mut buffer) {
            Ok((length, _)) => {
                if let Ok((_, rosc::OscPacket::Message(message))) =
                    rosc::decoder::decode_udp(&buffer[..length])
                {
                    messages.push((message.addr, message.args));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(_) => break,
        }
    }
    let energy = messages
        .iter()
        .filter(|(path, _)| path == "/audio/energy")
        .filter_map(|(_, args)| match args.first() {
            Some(rosc::OscType::Float(value)) => Some(*value),
            _ => None,
        })
        .fold(0.0f32, f32::max);
    assert!(energy > 0.05, "master energy reached OSC: {energy}");
    let bpm = messages
        .iter()
        .filter(|(path, _)| path == "/audio/bpm")
        .filter_map(|(_, args)| match args.first() {
            Some(rosc::OscType::Float(value)) => Some(*value),
            _ => None,
        })
        .fold(0.0f32, f32::max);
    assert!((bpm - 120.0).abs() < 0.5, "master BPM reached OSC: {bpm}");
    assert!(
        messages
            .iter()
            .any(|(path, args)| path == "/audio/beat" && args == &[rosc::OscType::Int(1)]),
        "a beat pulse reached OSC: {messages:?}"
    );
    for path in ["/audio/low", "/audio/mid", "/audio/high", "/audio/energy"] {
        assert!(
            messages.iter().any(|(seen, _)| seen == path),
            "OSC path {path} is sent"
        );
    }

    // The same render path with the bridge active stays free of allocations on the callback thread.
    std::thread::sleep(std::time::Duration::from_millis(40));
    dj_testkit::rt::reset();
    {
        let _scope = dj_testkit::rt::RtScope::enter();
        for _ in 0..8 {
            graph.render_pair(&mut master, &mut cue, 256);
        }
    }
    assert_eq!(
        dj_testkit::rt::allocations_in_rt(),
        0,
        "the OSC audio tap must not allocate in the callback"
    );

    // Switching the source live to the pre-master bus keeps the bridge alive and measuring.
    settings.source = dj_config::OscSource::PreMaster;
    bridge.apply_settings(&settings);
    std::thread::sleep(std::time::Duration::from_millis(50));
    for _ in 0..60 {
        graph.render_pair(&mut master, &mut cue, 256);
    }
    std::thread::sleep(std::time::Duration::from_millis(80));
    let mut count = 0usize;
    while let Ok((length, _)) = receiver.recv_from(&mut buffer) {
        if let Ok((_, rosc::OscPacket::Message(message))) =
            rosc::decoder::decode_udp(&buffer[..length])
            && message.addr == "/audio/energy"
        {
            count += 1;
        }
    }
    assert!(
        count > 0,
        "pre-master energy keeps flowing after the live switch"
    );
    drop(submissions);
}

#[test]
fn a_live_master_change_does_not_allocate_in_the_render_path() {
    let decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let cells = Arc::new(StateCells::new());
    let (submissions, receiver) = std::sync::mpsc::channel::<Submission>();
    let (_loads, load_receiver) = std::sync::mpsc::channel::<GraphLoad>();
    let live = Arc::new(LiveSettings::new(
        1.0,
        30,
        4,
        &dj_config::MasterSettings::default(),
    ));
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        receiver,
        Arc::clone(&cells),
        256,
        load_receiver,
    )
    .with_live_settings(Arc::clone(&live));
    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    graph.render_pair(&mut master, &mut cue, 256); // warm-up

    let changed = dj_config::MasterSettings {
        limiter: dj_config::MasterLimiter::Adaptive,
        boost_db: 6.0,
        bands: 3,
        output_mono: true,
        ..dj_config::MasterSettings::default()
    };
    live.apply_master(&changed);
    dj_testkit::rt::reset();
    {
        let _scope = dj_testkit::rt::RtScope::enter();
        for _ in 0..16 {
            graph.render_pair(&mut master, &mut cue, 256);
        }
    }
    assert_eq!(
        dj_testkit::rt::allocations_in_rt(),
        0,
        "switching the live master processing allocated inside the render path"
    );
    drop(submissions);
}

#[test]
fn the_callback_path_does_not_allocate() {
    let (mut graph, _, _) = graph_for(256);
    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    graph.render_pair(&mut master, &mut cue, 256); // warm-up: decoders and buffers

    dj_testkit::rt::reset();
    {
        let _scope = dj_testkit::rt::RtScope::enter();
        for _ in 0..16 {
            graph.render_pair(&mut master, &mut cue, 256);
        }
    }
    assert_eq!(
        dj_testkit::rt::allocations_in_rt(),
        0,
        "the block path of the engine must not allocate"
    );
}

fn graph_with_loads(
    block: usize,
) -> (
    EngineGraph,
    std::sync::mpsc::Sender<GraphLoad>,
    Sender<Submission>,
) {
    let decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let cells = Arc::new(StateCells::new());
    let (submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel();
    let graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submission_rx,
        Arc::clone(&cells),
        block,
        load_rx,
    );
    (graph, loads, submissions)
}

fn tone_wav(dir: &std::path::Path, name: &str, seconds: f32) -> std::path::PathBuf {
    let path = dir.join(format!("{name}.wav"));
    let rate = 48_000u32;
    let frames = (rate as f32 * seconds) as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let phase = frame as f32 / rate as f32 * 440.0 * std::f32::consts::TAU;
        let value = phase.sin() * 0.5;
        samples.push(value);
        samples.push(value);
    }
    let file = std::fs::File::create(&path).unwrap_or_else(|err| panic!("create: {err}"));
    let mut writer = std::io::BufWriter::new(file);
    dj_audio_core::wav::write_pcm16_interleaved(&mut writer, rate, 2, &samples)
        .unwrap_or_else(|err| panic!("write: {err}"));
    path
}

#[test]
fn a_load_is_routed_away_from_the_audio_callback() {
    let load = command(
        21,
        DjCommand::Load {
            deck: DeckId::B,
            path: "/music/track.flac".to_string(),
        },
    );
    match route(&load) {
        Routed::Load(request) => {
            assert_eq!(request.deck, DeckId::B);
            assert_eq!(request.path, "/music/track.flac");
            assert_eq!(request.command_id, 21);
        }
        _ => panic!("a load must go to the loader, never to the render loop"),
    }
    match route(&command(22, DjCommand::Eject { deck: DeckId::A })) {
        Routed::Eject { deck } => assert_eq!(deck, DeckId::A),
        _ => panic!("an eject must go to the graph, not be applied blindly"),
    }
    match route(&command(
        23,
        DjCommand::Play {
            deck: DeckId::A,
            enabled: true,
        },
    )) {
        Routed::Render => {}
        _ => panic!("transport commands stay in the render loop"),
    }
}

#[test]
fn a_stray_load_reaching_the_render_loop_is_refused_rather_than_pretended() {
    // The router is supposed to keep loads out of the callback. If one slips through, an ack that
    // says "applied" would send the UI to a deck that never got a track.
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(
            24,
            DjCommand::Load {
                deck: DeckId::A,
                path: "/music/track.flac".to_string(),
            },
        ),
        0,
    );
    assert!(matches!(
        ack.status,
        AckStatus::Rejected(RejectReason::NotSupported)
    ));
}

#[test]
fn a_prepared_track_is_attached_at_a_block_boundary_and_plays() {
    let dir = std::env::temp_dir().join(format!("dj-engine-load-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|err| panic!("{err}"));
    let path = tone_wav(&dir, "tone", 2.0);

    let prepared =
        prepare_track(&path, 48_000, 2.0, 1.0, None).unwrap_or_else(|err| panic!("{err}"));
    assert!(prepared.track.is_some(), "the loader describes the track");
    assert_eq!(
        prepared.static_info.load,
        dj_domain::DeckLoad::Ready,
        "a prepared track is ready by construction"
    );
    assert!(
        prepared.static_info.total_frames.unwrap_or(0) > 90_000,
        "two seconds at 48 kHz"
    );

    let (mut graph, loads, _submissions) = graph_with_loads(256);
    loads
        .send(GraphLoad::Attach(Box::new(dj_engine::PreparedTrack {
            deck: DeckId::B,
            ..prepared
        })))
        .unwrap_or_else(|err| panic!("{err}"));

    let mut master = vec![0.0f32; 256 * 2];
    let mut cue = vec![0.0f32; 256 * 2];
    graph.render_pair(&mut master, &mut cue, 256);
    assert_eq!(
        graph.loads_applied(),
        1,
        "the attach happened inside the block"
    );

    let deck_b = graph
        .decks()
        .iter()
        .find(|deck| deck.id() == DeckId::B)
        .unwrap_or_else(|| panic!("deck B"));
    assert_eq!(deck_b.snapshot().load, dj_domain::DeckLoad::Ready);
    assert!(
        deck_b.snapshot().track.is_some(),
        "the deck knows which track it holds"
    );

    // Then play it: the audio must come from the file, not from the old tone.
    let (reply, _answers) = std::sync::mpsc::channel();
    _submissions
        .send(Submission {
            command: command(
                25,
                DjCommand::Play {
                    deck: DeckId::B,
                    enabled: true,
                },
            ),
            reply,
        })
        .unwrap_or_else(|err| panic!("{err}"));
    for _ in 0..21 {
        graph.render_pair(&mut master, &mut cue, 256);
    }
    assert!(
        master.iter().any(|sample| sample.abs() > 0.01),
        "a loaded and playing deck must reach the master bus"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_eject_clears_the_deck_inside_the_block() {
    let (mut graph, loads, _submissions) = graph_with_loads(64);
    loads
        .send(GraphLoad::Clear { deck: DeckId::A })
        .unwrap_or_else(|err| panic!("{err}"));
    let mut master = vec![0.0f32; 64 * 2];
    let mut cue = vec![0.0f32; 64 * 2];
    graph.render_pair(&mut master, &mut cue, 64);
    let deck_a = graph
        .decks()
        .iter()
        .find(|deck| deck.id() == DeckId::A)
        .unwrap_or_else(|| panic!("deck A"));
    assert_eq!(deck_a.snapshot().load, dj_domain::DeckLoad::Empty);
    assert!(deck_a.snapshot().track.is_none());
}

#[test]
fn an_ejected_deck_reports_itself_empty() {
    // The snapshot took the load state from the static section captured at attach, so an ejected deck
    // kept saying "Ready" and the shell kept a track on screen that was gone. The state now travels
    // through the cells, which is where a thing that changes belongs.
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let statics: Vec<DeckStatic> = decks
        .iter()
        .map(|deck| DeckStatic::from_snapshot(&deck.snapshot()))
        .collect();
    let cells = StateCells::new();
    cells.publish(&decks, &mixer, 0);
    assert_eq!(
        cells.read(&statics, 48_000, 1, 1).decks[0].load,
        DeckLoad::Ready
    );

    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(13, DjCommand::Eject { deck: DeckId::A }),
        0,
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    cells.publish(&decks, &mixer, 0);
    let published = cells.read(&statics, 48_000, 1, 2);
    assert_eq!(published.decks[0].load, DeckLoad::Empty);
    assert!(
        published.decks[0].track.is_none(),
        "an empty deck has no track"
    );
}

#[test]
fn a_master_gain_command_lands_in_the_published_gain() {
    // The knob reads `master_gain` from the snapshot; a command that writes the mixer but publishes
    // nothing makes the knob spring back, which is the same defect the channel gain had.
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let ack = apply(
        &mut decks,
        &mut mixer,
        &command(11, DjCommand::SetMasterGain { linear_gain: 0.5 }),
        0,
    );
    assert!(matches!(ack.status, AckStatus::Applied { .. }));
    assert!((mixer.master_gain() - 0.5).abs() < 1e-6);

    let cells = StateCells::new();
    cells.publish(&decks, &mixer, 0);
    let statics: Vec<DeckStatic> = decks
        .iter()
        .map(|deck| DeckStatic::from_snapshot(&deck.snapshot()))
        .collect();
    let published = cells.read(&statics, 48_000, 1, 1);
    assert!((published.master_gain - 0.5).abs() < 1e-6);
}

#[test]
fn a_curve_command_changes_the_law_and_the_snapshot_says_which() {
    // The law is a choice a person makes, so it has to travel: the engine applies it and the snapshot
    // reports it back. Without the second half the selector in the shell could only guess.
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);

    for law in CrossfaderCurve::ALL {
        let ack = apply(
            &mut decks,
            &mut mixer,
            &command(9, DjCommand::SetCrossfaderCurve { curve: law }),
            0,
        );
        assert!(matches!(ack.status, AckStatus::Applied { .. }), "{law:?}");
        assert_eq!(mixer.curve(), law);
        let published = snapshot(&decks, &mixer, 1, 0, 48_000, 1);
        assert_eq!(published.crossfader_curve, law);
    }
}

#[test]
fn the_published_state_carries_the_law_without_allocating() {
    let decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    mixer.set_curve(CrossfaderCurve::Sharp);
    let cells = StateCells::new();
    cells.publish(&decks, &mixer, 0);
    let statics: Vec<DeckStatic> = decks
        .iter()
        .map(|deck| DeckStatic::from_snapshot(&deck.snapshot()))
        .collect();
    let published = cells.read(&statics, 48_000, 1, 1);
    assert_eq!(published.crossfader_curve, CrossfaderCurve::Sharp);
}

#[test]
fn a_gain_command_moves_the_deck_it_names_and_no_other() {
    // Every deck but A used to move mixer channel 1, so a knob on C changed B; and the deck's own
    // gain, which is what the snapshot reports, was never touched, so the control sprang back.
    let mut decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
        deck_with_tone(DeckId::C, 48_000),
        deck_with_tone(DeckId::D, 48_000),
    ];
    let mut mixer = mixer_for(48_000);

    for deck in [DeckId::B, DeckId::C, DeckId::D] {
        let ack = apply(
            &mut decks,
            &mut mixer,
            &command(
                7,
                DjCommand::SetChannelGain {
                    deck,
                    linear_gain: 0.25,
                },
            ),
            0,
        );
        assert!(
            matches!(ack.status, AckStatus::Applied { .. }),
            "{deck:?} must be accepted, got {:?}",
            ack.status
        );
    }

    let state = snapshot(&decks, &mixer, 1, 0, 48_000, 0);
    for deck in state.decks {
        let wanted = if deck.deck == DeckId::A { 1.0 } else { 0.25 };
        assert!(
            (deck.linear_gain - wanted).abs() < 1e-6,
            "{:?} has gain {}, wanted {wanted}",
            deck.deck,
            deck.linear_gain
        );
    }
}

#[test]
fn the_crossfader_moves_the_sides_it_is_meant_to_move() {
    // The handle moved and nothing happened, because every channel was `Thru` — off the crossfader by
    // design. This walks the mixer the way the engine sets it up: A and C left, B and D right.
    let mut mixer = Mixer::new(4);
    // The master comes out of the limiter's lookahead, so a four-frame block never reaches the
    // output: the block has to be longer than the delay to see anything at all.
    mixer.prepare(48_000, 256);
    for index in 0..4 {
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
    assign_crossfader_sides(&mut mixer, &[DeckId::A, DeckId::B, DeckId::C, DeckId::D]);

    let block = [0.25_f32; 256 * 2];

    let mut level = |position: f32, index: usize| {
        mixer.set_crossfader(position);
        // The master is the delay line's output, and the crossfader rides to its new value across a block so
        // a move is not a click: one block fills the lookahead, the next carries the ride, and the third is
        // the material mixed under this position alone.
        let mut loudest = 0.0f32;
        for _ in 0..3 {
            mixer.begin_block(256);
            mixer.mix_channel(index, &block);
            mixer.finish_block();
            loudest = mixer
                .master()
                .iter()
                .map(|sample| sample.abs())
                .sum::<f32>();
        }
        loudest
    };

    // 0.0 is the left stop: A and C are open, B and D are shut.
    assert!(
        level(0.0, 0) > 0.5,
        "deck A must be audible at the left stop"
    );
    assert_eq!(level(0.0, 1), 0.0, "deck B must be silent at the left stop");
    assert!(
        level(0.0, 2) > 0.5,
        "deck C must be audible at the left stop"
    );
    assert_eq!(level(0.0, 3), 0.0, "deck D must be silent at the left stop");

    // 1.0 is the right stop: the other way round.
    assert_eq!(
        level(1.0, 0),
        0.0,
        "deck A must be silent at the right stop"
    );
    assert!(
        level(1.0, 1) > 0.5,
        "deck B must be audible at the right stop"
    );
    assert_eq!(
        level(1.0, 2),
        0.0,
        "deck C must be silent at the right stop"
    );
    assert!(
        level(1.0, 3) > 0.5,
        "deck D must be audible at the right stop"
    );

    // And the middle is not a hole: both sides stay open, a little quieter.
    let left = level(0.5, 0);
    let right = level(0.5, 1);
    assert!(
        left > 0.2 && right > 0.2,
        "the middle must not mute both sides"
    );
}

/// A prepared track with a tone source: what the loader would hand over, built by hand.
fn prepared_with(
    id: DeckId,
    cues: Vec<(u8, u64)>,
    loop_region: Option<(u64, u64)>,
) -> dj_engine::PreparedTrack {
    struct Tone;
    impl dj_deck::DeckSource for Tone {
        fn sample_rate(&self) -> u32 {
            48_000
        }
        fn frames(&self) -> Option<u64> {
            Some(480_000)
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
    dj_engine::PreparedTrack {
        start: None,
        stop: None,
        deck: id,
        source: Box::new(Tone),
        stems: std::array::from_fn(|_| None),
        stem_paths: std::array::from_fn(|_| Vec::new()),
        track: None,
        static_info: DeckStatic {
            deck: id,
            load: DeckLoad::Ready,
            track: None,
            total_frames: Some(480_000),
            waveform: None,
            auto_gain: 1.0,
            auto_gain_db: None,
            auto_gain_correction_db: None,
            analyzing: false,
            grid: None,
            source_rate: 48_000,
            path: Some("/tmp/dj-engine-cue-test.wav".to_string()),

            analysis_lock: false,
        },
        path: Some(std::path::PathBuf::from("/tmp/dj-engine-cue-test.wav")),
        // Built by hand from a tone: it never went through the cache.
        cache_key: None,
        cues,
        // Built by hand: the track has no measured grid, and the pads carry no names or colours here.
        grid: None,
        cue_meta: Vec::new(),
        pad_loops: Vec::new(),
        loop_region: loop_region.map(|(start, end)| dj_domain::FrameRange {
            start: SourceFrame(start),
            end: SourceFrame(end),
        }),
        // Built by hand, so no file was measured: the deck opens at unity and says nothing.
        auto_gain: 1.0,
        auto_gain_db: None,
        auto_gain_correction_db: None,
    }
}

#[test]
fn a_load_puts_the_saved_cues_back_on_the_deck() {
    // Reload looks like reload: the cues and the loop the file carried come back with it.
    let decks = vec![Deck::new(DeckId::A)];
    let (_submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel();
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submission_rx,
        Arc::new(StateCells::new()),
        256,
        load_rx,
    );
    let mut prepared = prepared_with(DeckId::A, vec![(0, 1_000), (3, 44_100)], Some((10, 20)));
    prepared.static_info.deck = DeckId::A;
    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .expect("send");
    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);

    let deck = &graph.decks()[0];
    let cues = deck.hotcues();
    assert_eq!(cues[0], Some(1_000));
    assert_eq!(cues[3], Some(44_100));
    assert_eq!(cues[1], None);
    let region = deck.loop_region().expect("the loop came back");
    assert_eq!((region.start.0, region.end.0), (10, 20));
}

#[test]
fn generated_cues_update_every_loaded_copy_and_keep_manual_slots() {
    let decks = vec![Deck::new(DeckId::A), Deck::new(DeckId::B)];
    let (_submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel();
    let cells = Arc::new(StateCells::new());
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submission_rx,
        Arc::clone(&cells),
        256,
        load_rx,
    );
    let mut statics = Vec::new();
    for deck in [DeckId::A, DeckId::B] {
        let mut prepared = prepared_with(deck, vec![(0, 1_000)], None);
        prepared.cue_meta = vec![(0, Some("Manual".to_owned()), Some("#123456".to_owned()))];
        statics.push(prepared.static_info.clone());
        loads
            .send(GraphLoad::Attach(Box::new(prepared)))
            .expect("attach");
    }
    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);

    loads
        .send(GraphLoad::AutoCues {
            path: std::path::PathBuf::from("/tmp/dj-engine-cue-test.wav"),
            cues: vec![dj_library::Cue {
                slot: 1,
                frame: 24_000,
                label: Some("Intro end".to_owned()),
                color: None,
            }],
        })
        .expect("auto cues");
    graph.render_pair(&mut master, &mut cue, 256);

    for deck in graph.decks() {
        assert_eq!(
            deck.hotcues()[0],
            Some(1_000),
            "manual cue position survives"
        );
        assert_eq!(deck.hotcues()[1], Some(24_000));
        assert_eq!(deck.cue_labels()[0].as_deref(), Some("Manual"));
        assert_eq!(deck.cue_labels()[1].as_deref(), Some("Intro end"));
    }
    let snapshot = cells.read(&statics, 48_000, 0, 0);
    assert_eq!(snapshot.decks.len(), 2);
    assert!(
        snapshot
            .decks
            .iter()
            .all(|deck| deck.cue_labels[1].as_deref() == Some("Intro end"))
    );
}

#[test]
fn generated_cues_do_not_follow_a_deck_that_has_changed_tracks() {
    let decks = vec![Deck::new(DeckId::A)];
    let (_submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel();
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submission_rx,
        Arc::new(StateCells::new()),
        256,
        load_rx,
    );
    let mut original = prepared_with(DeckId::A, Vec::new(), None);
    original.path = Some(std::path::PathBuf::from("/tmp/old-track.wav"));
    loads
        .send(GraphLoad::Attach(Box::new(original)))
        .expect("attach original");
    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);

    let mut replacement = prepared_with(DeckId::A, Vec::new(), None);
    replacement.path = Some(std::path::PathBuf::from("/tmp/new-track.wav"));
    loads
        .send(GraphLoad::Attach(Box::new(replacement)))
        .expect("attach replacement");
    loads
        .send(GraphLoad::AutoCues {
            path: std::path::PathBuf::from("/tmp/old-track.wav"),
            cues: vec![dj_library::Cue {
                slot: 0,
                frame: 24_000,
                label: Some("Intro end".to_owned()),
                color: None,
            }],
        })
        .expect("stale auto cues");
    graph.render_pair(&mut master, &mut cue, 256);
    assert_eq!(graph.decks()[0].hotcues()[0], None);
}

#[test]
fn a_pad_name_and_colour_reach_the_state_and_the_writer() {
    let decks = vec![Deck::new(DeckId::A)];
    let (submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel();
    let (edits, edit_rx) = std::sync::mpsc::channel();
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submission_rx,
        Arc::new(StateCells::new()),
        256,
        load_rx,
    )
    .with_meta_sink(edits);
    loads
        .send(GraphLoad::Attach(Box::new(prepared_with(
            DeckId::A,
            vec![(2, 4800)],
            None,
        ))))
        .expect("send");
    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);
    while edit_rx.try_recv().is_ok() {}

    let (reply, _answer) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: command(
                1,
                DjCommand::SetCueMeta {
                    deck: DeckId::A,
                    slot: 2,
                    label: Some("Drop".to_string()),
                    color: Some("#5fb85f".to_string()),
                },
            ),
            reply,
        })
        .expect("send");
    graph.render_pair(&mut master, &mut cue, 256);

    let deck = &graph.decks()[0];
    assert_eq!(deck.cue_labels()[2].as_deref(), Some("Drop"));
    assert_eq!(deck.cue_colors()[2].as_deref(), Some("#5fb85f"));

    // And the file hears about it: a name is part of what a track remembers.
    let edit = edit_rx.try_recv().expect("an edit for the writer");
    let asked = edit
        .cue_meta
        .iter()
        .find(|(slot, _, _)| *slot == 2)
        .expect("the pad in the edit");
    assert_eq!(asked.1.as_deref(), Some("Drop"));
    assert_eq!(asked.2.as_deref(), Some("#5fb85f"));
}

#[test]
fn moving_a_cue_asks_the_writer_to_save_it() {
    let decks = vec![Deck::new(DeckId::A)];
    let (submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel();
    let (edits, edit_rx) = std::sync::mpsc::channel();
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submission_rx,
        Arc::new(StateCells::new()),
        256,
        load_rx,
    )
    .with_meta_sink(edits);
    loads
        .send(GraphLoad::Attach(Box::new(prepared_with(
            DeckId::A,
            Vec::new(),
            None,
        ))))
        .expect("send");

    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);
    assert!(edit_rx.try_recv().is_err(), "attaching is not an edit");

    let (reply, _answer) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: command(
                1,
                DjCommand::Cue {
                    deck: DeckId::A,
                    action: CueAction::Set(2),
                },
            ),
            reply,
        })
        .expect("send");
    graph.render_pair(&mut master, &mut cue, 256);

    let edit = edit_rx.try_recv().expect("an edit must follow the command");
    assert_eq!(edit.cues, vec![(2, 0)], "the cue sits at the playhead");
    assert_eq!(edit.loop_region, None);
}

#[test]
fn an_edit_survives_a_restart() {
    // What the writer stores is what a fresh process reads back: this is the acceptance line of A13.
    let dir = std::env::temp_dir().join(format!("dj-engine-meta-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let track = dir.join("song.wav");
    std::fs::write(&track, vec![7u8; 4096]).expect("write a track");
    let store = dj_library::Store::new(dir.join("mirror"));

    let edit = dj_engine::MetaEdit {
        start: None,
        stop: None,
        path: track.clone(),
        cues: vec![(0, 4_800), (5, 96_000)],
        cue_meta: vec![(0, Some("Intro".to_string()), Some("#4a86c8".to_string()))],
        pad_loops: vec![(0, 12_000, 24_000)],
        loop_region: None,
    };
    dj_engine::meta::write_edit(&store, "vol", &dir, &edit).expect("write");

    // A new "process": nothing in memory, only the file.
    let mut prepared = prepared_with(DeckId::A, Vec::new(), None);
    prepared.path = Some(track.clone());
    let problem = dj_engine::meta::restore(&mut prepared, &store, "vol", &dir);
    assert!(problem.is_none(), "unexpected problem: {problem:?}");
    assert_eq!(prepared.cues, vec![(0, 4_800), (5, 96_000)]);
    assert_eq!(
        prepared.cue_meta,
        vec![
            (0, Some("Intro".to_string()), Some("#4a86c8".to_string())),
            (5, None, None)
        ],
        "a pad's name and colour travel with the file"
    );
    assert_eq!(
        prepared.pad_loops,
        vec![(0, 12_000, 24_000)],
        "a loop comes back on its pad"
    );

    // And a second edit keeps the fields it does not touch, because it starts from the file.
    let second = dj_engine::MetaEdit {
        start: None,
        stop: None,
        path: track.clone(),
        cues: vec![(0, 4_800)],
        // No name asked for this time: the one on disk must survive the rewrite.
        cue_meta: Vec::new(),
        pad_loops: vec![(3, 1_000, 2_000)],
        loop_region: None,
    };
    dj_engine::meta::write_edit(&store, "vol", &dir, &second).expect("second write");
    let loaded = store.load("vol", &dir, &track).expect("load");
    assert_eq!(loaded.meta.revision, 2, "each edit is a revision");
    assert_eq!(loaded.meta.cues.len(), 1);
    // The pads carry the loops: the second edit asked for one on pad 3, and the first edit's loop on
    // pad 0 is not there any more because the edit is the whole set, not an addition.
    assert_eq!(loaded.meta.loops.len(), 1, "one stored loop, on pad 3");
    assert_eq!(loaded.meta.loops[0].slot, 3);
    assert_eq!(
        (loaded.meta.loops[0].start, loaded.meta.loops[0].end),
        (1_000, 2_000)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_eq_knob_reaches_only_its_own_band_and_its_own_deck() {
    let mut decks = vec![
        deck_with_tone(DeckId::A, 48_000),
        deck_with_tone(DeckId::B, 48_000),
    ];
    let mut mixer = mixer_for(48_000);
    let command = ScheduledCommand {
        id: 12,
        effective_sample: 0,
        command: DjCommand::SetChannelEq {
            deck: DeckId::B,
            band: EqBand::Mid,
            gain_db: -6.0,
        },
    };
    let ack = apply(&mut decks, &mut mixer, &command, 0);
    assert_eq!(ack.status, AckStatus::Applied { at_sample: 0 });

    assert_eq!(decks[1].eq_gains().mid_db, -6.0);
    assert_eq!(
        decks[1].eq_gains().low_db,
        0.0,
        "the mid knob moved the low band"
    );
    assert!(decks[0].eq_gains().is_flat(), "the knob on B moved A");

    // What the strip draws comes from the published snapshot, so it has to agree with the deck.
    let published = snapshot(&decks, &mixer, 1, 0, 48_000, 1);
    assert_eq!(published.decks[1].eq.mid_db, -6.0);
    assert!(published.decks[0].eq.is_flat());
}

#[test]
fn an_eq_knob_outside_the_range_is_clamped_not_refused() {
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let command = ScheduledCommand {
        id: 1,
        effective_sample: 0,
        command: DjCommand::SetChannelEq {
            deck: DeckId::A,
            band: EqBand::Low,
            gain_db: 99.0,
        },
    };
    let ack = apply(&mut decks, &mut mixer, &command, 0);
    assert_eq!(ack.status, AckStatus::Applied { at_sample: 0 });
    assert_eq!(decks[0].eq_gains().low_db, dj_domain::EQ_BOOST_DB);
}

#[test]
fn moving_an_eq_knob_does_not_allocate_in_the_render_path() {
    // The coefficients of every knob position are built with the deck, so a move is a lookup and a
    // copy. If a `powf` or a `sin_cos` creeps back into this path, this counter is what notices —
    // and no listening test would have.
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let mut block = vec![0.0f32; 256 * 2];
    let _ = decks[0].play();
    decks[0].render(&mut block); // warm: the first render touches the atomics and the table
    dj_testkit::rt::reset();
    {
        let _scope = dj_testkit::rt::RtScope::enter();
        for step in 0..16u64 {
            let command = ScheduledCommand {
                id: step,
                effective_sample: step,
                command: DjCommand::SetChannelEq {
                    deck: DeckId::A,
                    band: EqBand::High,
                    gain_db: step as f32 * 0.5 - 4.0,
                },
            };
            let _ = apply(&mut decks, &mut mixer, &command, step);
            decks[0].render(&mut block);
        }
    }
    assert_eq!(
        dj_testkit::rt::allocations_in_rt(),
        0,
        "an EQ knob allocated inside the render path"
    );
}

#[test]
fn a_fader_moves_the_channel_and_leaves_the_gain_alone() {
    // Gain is set once per track, the fader is ridden all set: if one command wrote both fields, a
    // trim correction would throw the fader and a fader move would undo the trim.
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let fader = ScheduledCommand {
        id: 21,
        effective_sample: 0,
        command: DjCommand::SetChannelFader {
            deck: DeckId::A,
            position: 0.4,
        },
    };
    assert_eq!(
        apply(&mut decks, &mut mixer, &fader, 0).status,
        AckStatus::Applied { at_sample: 0 }
    );
    assert_eq!(decks[0].gain(), 1.0, "the fader moved the deck's gain");
    assert_eq!(mixer.channel(0).map(|settings| settings.fader), Some(0.4));

    let gain = ScheduledCommand {
        id: 22,
        effective_sample: 0,
        command: DjCommand::SetChannelGain {
            deck: DeckId::A,
            linear_gain: 2.0,
        },
    };
    assert_eq!(
        apply(&mut decks, &mut mixer, &gain, 0).status,
        AckStatus::Applied { at_sample: 0 }
    );
    assert_eq!(decks[0].gain(), 2.0);
    assert_eq!(
        mixer.channel(0).map(|settings| settings.fader),
        Some(0.4),
        "the trim undid the fader"
    );

    // And the fader is in the audio path, not just a published number: half a fader is half a peak.
    let _ = decks[0].play();
    let quiet = |decks: &mut Vec<Deck>, mixer: &mut Mixer| {
        let mut block = [0.0f32; 512];
        decks[0].render(&mut block);
        mixer.begin_block(256);
        mixer.mix_channel(0, &block);
        mixer.finish_block();
        mixer
            .master()
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
    };
    // The first blocks only fill the stretcher's delay, so the measurement starts once it has material.
    for _ in 0..20 {
        let _ = quiet(&mut decks, &mut mixer);
    }
    let with_fader = quiet(&mut decks, &mut mixer);
    let full = ScheduledCommand {
        id: 23,
        effective_sample: 0,
        command: DjCommand::SetChannelFader {
            deck: DeckId::A,
            position: 1.0,
        },
    };
    let _ = apply(&mut decks, &mut mixer, &full, 0);
    // The fader rides the block it was moved in (owner's request, 03.12: a fade is a slope, not a step), so
    // the first block after the move is still on its way up; the measurement belongs to the one after it.
    let _ = quiet(&mut decks, &mut mixer);
    let without_fader = quiet(&mut decks, &mut mixer);
    assert!(without_fader > 0.0, "the channel is silent at full fader");
    assert!(
        (with_fader / without_fader - 0.4).abs() < 0.02,
        "fader 0.4 gave {with_fader} against {without_fader} at unity"
    );
}

#[test]
fn a_fader_that_is_not_a_number_is_refused() {
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);
    let command = ScheduledCommand {
        id: 31,
        effective_sample: 0,
        command: DjCommand::SetChannelFader {
            deck: DeckId::A,
            position: f32::NAN,
        },
    };
    assert_eq!(
        apply(&mut decks, &mut mixer, &command, 0).status,
        AckStatus::Rejected(RejectReason::InvalidValue)
    );
    assert_eq!(mixer.channel(0).map(|settings| settings.fader), Some(1.0));
}

#[test]
fn the_correction_is_whole_and_the_level_is_taken_down() {
    // The owner's report: with the whole correction in force the meters sat in the red on material whose
    // RMS said it should not. His fix, and the right one: match the files to one level completely, then
    // take that one level down — not a share of each correction, which would leave the loud files loud.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav");
    let full = match prepare_track(&path, 48_000, 2.0, 1.0, None) {
        Ok(track) => track,
        Err(message) => panic!("the fixture did not prepare: {message}"),
    };
    let lowered = match prepare_track(&path, 48_000, 2.0, 0.9, None) {
        Ok(track) => track,
        Err(message) => panic!("the fixture did not prepare: {message}"),
    };
    let full_db = full.auto_gain_db.expect("the loader measured nothing");
    let lowered_db = lowered.auto_gain_db.expect("the loader measured nothing");
    assert!(full_db > 5.0, "the drum loop asks for {full_db} dB");
    // Nine tenths of the level is 0,92 dB, taken off the matched level — not a tenth of the correction,
    // which would have moved every file by a different amount.
    assert!(
        (lowered_db - (full_db - 0.915)).abs() < 0.02,
        "the lowered level is {lowered_db} dB against {full_db} dB"
    );
    // And the gain the samples see is the same number, in linear terms.
    let expected = 10f32.powf(lowered_db / 20.0);
    assert!(
        (lowered.auto_gain - expected).abs() < 0.02,
        "the deck runs at {} and the published correction says {expected}",
        lowered.auto_gain
    );
    assert!(
        (lowered.auto_gain / full.auto_gain - 0.9).abs() < 0.01,
        "the level factor did not survive as a factor: {} against {}",
        lowered.auto_gain,
        full.auto_gain
    );
}

#[test]
fn a_track_opens_at_the_level_the_loader_measured() {
    // Auto-gain, end to end: the number the loader computed has to reach the deck's own gain at attach,
    // because that is what the GAIN knob and the snapshot report.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav");
    let mut prepared = match prepare_track(&path, 48_000, 2.0, 1.0, None) {
        Ok(track) => track,
        Err(message) => panic!("the fixture did not prepare: {message}"),
    };
    let measured = prepared.auto_gain;
    assert!(
        measured > 0.0 && (measured - 1.0).abs() > 0.01,
        "the loader measured unity for a drum loop ({measured})"
    );
    prepared.deck = DeckId::A;

    let decks = vec![Deck::new(DeckId::A), Deck::new(DeckId::B)];
    let mixer = mixer_for(48_000);
    let cells = Arc::new(StateCells::new());
    let (submissions, submission_rx) = std::sync::mpsc::channel::<Submission>();
    let (loads, load_rx) = std::sync::mpsc::channel::<GraphLoad>();
    let mut graph = EngineGraph::new(decks, mixer, submission_rx, cells, 256, load_rx);
    drop(submissions);
    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .unwrap_or_else(|err| panic!("{err}"));
    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);

    assert_eq!(
        graph.decks()[0].gain(),
        1.0,
        "the measured correction must not move the user's trim"
    );
    assert_eq!(
        graph.decks()[0].auto_gain(),
        measured,
        "the deck did not take the measured correction"
    );
    // The correction in decibels has to reach the *snapshot*: the shell has nothing else to draw, and a
    // snapshot that says 1.0 about a trimmed track hides the only place the number could be seen.
    let published = graph.decks()[0].snapshot();
    let correction = published
        .auto_gain_db
        .unwrap_or_else(|| panic!("the snapshot carries no measured correction"));
    let expected = 20.0 * measured.log10();
    assert!(
        (correction - expected).abs() < 0.05,
        "the snapshot says {correction} dB where the loader measured {expected} dB"
    );
}

#[test]
fn a_forty_four_one_file_plays_for_its_recorded_length() {
    // The report from the booth: mp3 files played a little faster than they should. A 44.1 kHz file read
    // as if it were 48 kHz lasts 0.919 of its length, and every track sounds hurried. One second of
    // device time must consume one second of the file.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/dj-codec/tests/fixtures/audio/tone-1s-44100-cbr.mp3");
    let mut prepared = match prepare_track(&path, 48_000, 2.0, 1.0, None) {
        Ok(track) => track,
        Err(message) => panic!("the fixture did not prepare: {message}"),
    };
    prepared.deck = DeckId::A;
    let decks = vec![Deck::new(DeckId::A), Deck::new(DeckId::B)];
    let mixer = mixer_for(48_000);
    let cells = Arc::new(StateCells::new());
    let (submissions, submission_rx) = std::sync::mpsc::channel::<Submission>();
    let (loads, load_rx) = std::sync::mpsc::channel::<GraphLoad>();
    let mut graph = EngineGraph::new(decks, mixer, submission_rx, cells, 256, load_rx);
    loads
        .send(GraphLoad::Attach(Box::new(prepared)))
        .unwrap_or_else(|err| panic!("{err}"));
    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);
    // Transport through the command path, the way the shell does it.
    let (reply, _answer) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: command(
                1,
                DjCommand::Play {
                    deck: DeckId::A,
                    enabled: true,
                },
            ),
            reply,
        })
        .expect("send");

    // One second of device time, in blocks of 256 frames. The material read is what this measures, so the
    // stretcher's delay is not taken off (the clock pays it back; the file's frames are real).
    for _ in 0..188 {
        graph.render_pair(&mut master, &mut cue, 256);
    }
    let consumed = graph.decks()[0].read_position();
    // One second of the file is 44100 frames; playing it at the file's own speed means the device's second
    // eats 44100 of them. Reading the file as if it were 48 kHz would have eaten all 44100 in 0.919 of a
    // second and the deck would sit at the end of a one-second file before the second was over.
    assert!(
        (43_500..=44_500).contains(&consumed),
        "a second of device time consumed {consumed} source frames of a 44.1 kHz file"
    );
}

#[test]
fn the_browser_keeps_its_place_in_the_snapshot() {
    // The panel and the window share no channel of their own: the browser's place — on screen or folded away, the row the
    // cursor stands on, the last nudge — travels in every snapshot.
    let cells = StateCells::new();
    cells.set_browser_open(false);
    cells.note_browser_step(1);
    cells.note_browser_step(-1);
    cells.note_browser_step(3);
    cells.set_browser_cursor(Some("/music/a.flac".to_string()));
    let snapshot = cells.read(&[], 48_000, 1, 1);
    assert!(!snapshot.browser.open, "folded away");
    assert_eq!(snapshot.browser.step_seq, 3, "every turn is counted");
    assert_eq!(
        snapshot.browser.step, 3,
        "the sum of the nudges not yet applied is what a reader applies"
    );
    assert_eq!(snapshot.browser.cursor.as_deref(), Some("/music/a.flac"));
    // A second read must not apply the same rows again: the cell starts from zero once it has been handed over.
    let again = cells.read(&[], 48_000, 1, 2);
    assert_eq!(again.browser.step, 0, "the nudges were handed over once");
    assert_eq!(again.browser.step_seq, 3, "the count stays");
}

#[test]
fn the_range_points_round_trip_through_the_command_path() {
    let mut decks = vec![deck_with_tone(DeckId::A, 48_000)];
    let mut mixer = mixer_for(48_000);

    // The point is not a hotcue: it is stored where the deck stands, and the state has to show it.
    apply(
        &mut decks,
        &mut mixer,
        &command(
            41,
            DjCommand::SeekFrames {
                deck: DeckId::A,
                frame: SourceFrame(4_800),
            },
        ),
        0,
    );
    let stored = apply(
        &mut decks,
        &mut mixer,
        &command(
            42,
            DjCommand::SetRangePoint {
                deck: DeckId::A,
                point: RangePoint::Start,
                action: PointAction::Set,
                frame: None,
            },
        ),
        0,
    );
    assert!(
        matches!(stored.status, AckStatus::Applied { .. }),
        "setting a Start point must be applied, not refused"
    );
    let state = snapshot(&decks, &mixer, 1, 0, 48_000, 7);
    assert_eq!(
        state.decks[0].start_point,
        Some(SourceFrame(4_800)),
        "the point the DJ set must be in the state the window reads"
    );

    // A point with a frame comes back from the track's record, not from where the deck happens to stand.
    apply(
        &mut decks,
        &mut mixer,
        &command(
            43,
            DjCommand::SetRangePoint {
                deck: DeckId::A,
                point: RangePoint::Stop,
                action: PointAction::Set,
                frame: Some(SourceFrame(96_000)),
            },
        ),
        0,
    );
    let state = snapshot(&decks, &mixer, 1, 0, 48_000, 7);
    assert_eq!(state.decks[0].stop_point, Some(SourceFrame(96_000)));

    // Jumping to Start moves the playhead; clearing takes the point out of the state.
    apply(
        &mut decks,
        &mut mixer,
        &command(
            44,
            DjCommand::SetRangePoint {
                deck: DeckId::A,
                point: RangePoint::Start,
                action: PointAction::Jump,
                frame: None,
            },
        ),
        0,
    );
    assert_eq!(decks[0].position(), 4_800, "a jump goes where the point is");

    apply(
        &mut decks,
        &mut mixer,
        &command(
            45,
            DjCommand::SetRangePoint {
                deck: DeckId::A,
                point: RangePoint::Start,
                action: PointAction::Delete,
                frame: None,
            },
        ),
        0,
    );
    let state = snapshot(&decks, &mixer, 1, 0, 48_000, 7);
    assert_eq!(state.decks[0].start_point, None, "a cleared point is gone");
}

#[test]
fn a_range_point_asks_the_writer_to_save_it() {
    let decks = vec![Deck::new(DeckId::A)];
    let (submissions, submission_rx) = std::sync::mpsc::channel();
    let (loads, load_rx) = std::sync::mpsc::channel();
    let (edits, edit_rx) = std::sync::mpsc::channel();
    let mut graph = EngineGraph::new(
        decks,
        mixer_for(48_000),
        submission_rx,
        Arc::new(StateCells::new()),
        256,
        load_rx,
    )
    .with_meta_sink(edits);
    loads
        .send(GraphLoad::Attach(Box::new(prepared_with(
            DeckId::A,
            Vec::new(),
            None,
        ))))
        .expect("send");
    let mut master = vec![0.0f32; 512];
    let mut cue = vec![0.0f32; 512];
    graph.render_pair(&mut master, &mut cue, 256);
    while edit_rx.try_recv().is_ok() {}

    let (reply, _answer) = std::sync::mpsc::channel();
    submissions
        .send(Submission {
            command: command(
                1,
                DjCommand::SetRangePoint {
                    deck: DeckId::A,
                    point: RangePoint::Start,
                    action: PointAction::Set,
                    frame: Some(SourceFrame(4_800)),
                },
            ),
            reply,
        })
        .expect("send");
    graph.render_pair(&mut master, &mut cue, 256);

    // The point must reach the file: without this the deck holds it and the next load of the same track finds
    // nothing, which is exactly the report the owner made.
    let edit = edit_rx.try_recv().expect("an edit for the writer");
    assert_eq!(
        edit.start,
        Some(4_800),
        "the Start point is what the writer is asked to save"
    );
    assert_eq!(edit.stop, None, "a Stop point nobody set is not invented");
}
