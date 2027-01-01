#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

//! The wire format, pinned byte for byte.
//!
//! `command-v1`/`state-v1` are consumed by a separate process (ADR-003), so field names, the
//! externally-tagged enum shape and the units are a contract, not an implementation detail.
//! These tests fail the moment serde's output changes shape — renaming a field then requires
//! bumping the protocol version, which is exactly the conversation we want to force.

use dj_domain::{
    Ack, CommandId, CrossfaderCurve, DeckId, DeckLoad, DeckSnapshot, DjCommand, EqBand, EqGains,
    FrameRange, Levels, ModelStatus, RejectReason, STATE_PROTOCOL, ScheduledCommand, Snapshot,
    SourceFrame, TrackMeta,
};

fn play() -> DjCommand {
    DjCommand::Play {
        deck: DeckId::A,
        enabled: true,
    }
}

#[test]
fn a_transport_command_is_tagged_with_its_variant_name() {
    assert_eq!(
        serde_json::to_string(&play()).unwrap_or_default(),
        r#"{"Play":{"deck":"A","enabled":true}}"#
    );
}

#[test]
fn a_clicking_deck_says_so_and_a_quiet_one_says_nothing() {
    // The metronome travels as a flag and a count. A field that never reaches the wire would be a
    // feature that exists only inside the engine, and the shell could not draw its button.
    let command = DjCommand::Metronome {
        deck: DeckId::B,
        enabled: true,
    };
    assert_eq!(
        serde_json::to_string(&command).unwrap_or_default(),
        r#"{"Metronome":{"deck":"B","enabled":true}}"#
    );
    assert!(command.is_critical(), "a click is a decision, not a stream");
}

#[test]
fn a_continuous_control_names_its_deck_and_units() {
    let gain = DjCommand::SetChannelGain {
        deck: DeckId::B,
        linear_gain: 0.5,
    };
    assert_eq!(
        serde_json::to_string(&gain).unwrap_or_default(),
        r#"{"SetChannelGain":{"deck":"B","linear_gain":0.5}}"#
    );
}

#[test]
fn a_fader_is_a_position_and_not_a_gain() {
    let command = DjCommand::SetChannelFader {
        deck: DeckId::C,
        position: 0.5,
    };
    assert_eq!(
        serde_json::to_string(&command).unwrap_or_default(),
        r#"{"SetChannelFader":{"deck":"C","position":0.5}}"#
    );
}

#[test]
fn an_eq_knob_names_its_band_and_the_deck_it_belongs_to() {
    let command = DjCommand::SetChannelEq {
        deck: DeckId::B,
        band: EqBand::Mid,
        gain_db: -4.5,
    };
    assert_eq!(
        serde_json::to_string(&command).unwrap_or_default(),
        r#"{"SetChannelEq":{"deck":"B","band":"mid","gain_db":-4.5}}"#
    );
}

#[test]
fn a_re_measurement_names_its_deck_and_its_file_and_is_never_dropped() {
    // The button sends this: the engine has no way to guess which file the deck holds, and a lost
    // request would leave the DJ clicking a button that does nothing.
    let command = DjCommand::AnalyzeTempo {
        deck: DeckId::A,
        path: String::from("/music/track.wav"),
    };
    let json = serde_json::to_value(&command).unwrap_or_default();
    assert_eq!(
        json,
        serde_json::json!({
            "AnalyzeTempo": { "deck": "A", "path": "/music/track.wav" }
        })
    );
    assert!(command.is_critical(), "a person asked for it by hand");
}

#[test]
fn a_snapshot_from_before_the_eq_still_reads_as_flat() {
    // A client of the previous build must keep working: the field is defaulted, and three bands at
    // unity is what a channel without an EQ is doing.
    let json = r#"{"deck":"A","load":"Empty","playing":false,"source_frame":0,
        "remaining_frames":null,"position_ratio":null,"track":null,"loop_region":null,
        "hotcues":[null,null,null,null,null,null,null,null],
        "levels":{"peak_left":0.0,"peak_right":0.0},"linear_gain":1.0,"tempo_ratio":1.0}"#;
    let deck: DeckSnapshot = serde_json::from_str(json).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(deck.eq, EqGains::FLAT);
    assert!(deck.eq.is_flat());
}

#[test]
fn stem_selection_command_is_serializable_and_critical() {
    let wire = r#"{"SetStemSelection":{"deck":"B","selection":[true,false,true,false]}}"#;
    let command: DjCommand = serde_json::from_str(wire).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(serde_json::to_string(&command).unwrap_or_default(), wire);
    assert!(
        command.is_critical(),
        "a stem selection is a discrete deck decision"
    );
}

#[test]
fn legacy_deck_snapshot_defaults_stem_masks() {
    let json = r#"{"deck":"A","load":"Empty","playing":false,"source_frame":0,
        "remaining_frames":null,"position_ratio":null,"track":null,"loop_region":null,
        "hotcues":[null,null,null,null,null,null,null,null],
        "levels":{"peak_left":0.0,"peak_right":0.0},"linear_gain":1.0,"tempo_ratio":1.0}"#;
    let deck: DeckSnapshot = serde_json::from_str(json).unwrap_or_else(|err| panic!("{err}"));
    let debug = format!("{deck:?}");
    assert!(
        debug.contains("stem_available: [false, false, false, false]"),
        "{debug}"
    );
    assert!(
        debug.contains("stem_selection: [false, false, false, false]"),
        "{debug}"
    );
}

#[test]
fn stem_masks_round_trip() {
    let json = r#"{"deck":"A","load":"Empty","playing":false,"source_frame":0,
        "remaining_frames":null,"position_ratio":null,"track":null,"loop_region":null,
        "hotcues":[null,null,null,null,null,null,null,null],
        "levels":{"peak_left":0.0,"peak_right":0.0},"linear_gain":1.0,"tempo_ratio":1.0,
        "stem_available":[true,false,true,false],"stem_selection":[false,true,false,true]}"#;
    let deck: DeckSnapshot = serde_json::from_str(json).unwrap_or_else(|err| panic!("{err}"));
    let encoded = serde_json::to_value(deck).unwrap_or(serde_json::Value::Null);
    assert_eq!(
        encoded["stem_available"],
        serde_json::json!([true, false, true, false])
    );
    assert_eq!(
        encoded["stem_selection"],
        serde_json::json!([false, true, false, true])
    );
}

#[test]
fn default_deck_snapshot_wire_shape_is_unchanged() {
    let json = r#"{"deck":"A","load":"Empty","playing":false,"source_frame":0,
        "remaining_frames":null,"position_ratio":null,"track":null,"loop_region":null,
        "hotcues":[null,null,null,null,null,null,null,null],
        "levels":{"peak_left":0.0,"peak_right":0.0},"linear_gain":1.0,"tempo_ratio":1.0}"#;
    let deck: DeckSnapshot = serde_json::from_str(json).unwrap_or_else(|err| panic!("{err}"));
    let encoded = serde_json::to_value(deck).unwrap_or(serde_json::Value::Null);
    assert!(encoded.get("stem_available").is_none(), "{encoded}");
    assert!(encoded.get("stem_selection").is_none(), "{encoded}");
}

#[test]
fn a_loop_region_is_a_pair_of_source_frames() {
    let command = DjCommand::SetLoop {
        deck: DeckId::A,
        region: FrameRange::new(1_000, 2_000),
    };
    assert_eq!(
        serde_json::to_string(&command).unwrap_or_default(),
        r#"{"SetLoop":{"deck":"A","region":{"start":1000,"end":2000}}}"#
    );
}

#[test]
fn a_scheduled_command_carries_id_sample_and_command() {
    let scheduled = ScheduledCommand {
        id: 7,
        effective_sample: 5_333,
        command: play(),
    };
    assert_eq!(
        serde_json::to_string(&scheduled).unwrap_or_default(),
        r#"{"id":7,"effective_sample":5333,"command":{"Play":{"deck":"A","enabled":true}}}"#
    );
}

#[test]
fn acks_report_applied_sample_and_rejection_reason() {
    assert_eq!(
        serde_json::to_string(&Ack::applied(7, 5_333)).unwrap_or_default(),
        r#"{"command_id":7,"status":{"Applied":{"at_sample":5333}}}"#
    );
    assert_eq!(
        serde_json::to_string(&Ack::rejected(8, RejectReason::QueueFull)).unwrap_or_default(),
        r#"{"command_id":8,"status":{"Rejected":"QueueFull"}}"#
    );
}

#[test]
fn a_snapshot_is_self_describing_enough_to_be_refused() {
    let snapshot = Snapshot {
        midi_clock: None,
        link: None,
        fx_sections: Vec::new(),
        fx_catalogue: Vec::new(),
        scripts: Vec::new(),
        script_definition: None,
        panel: dj_domain::PanelDecks::default(),
        browser: dj_domain::BrowserState::default(),
        model: Default::default(),
        playlists: None,
        playlist_page: None,
        playlist_plan: None,
        automix: None,
        import: None,
        analysis: None,
        collection: None,
        genres: Vec::new(),
        protocol: STATE_PROTOCOL.to_string(),
        revision: 3,
        plays: Vec::new(),
        recent_window_ms: 0,
        frame_hz: 0,
        library_revision: 0,
        rows_changed: Vec::new(),
        preview: None,
        key_reference: None,
        epoch: 1,
        audio_clock_samples: 4_800,
        sample_rate: 48_000,
        crossfader: 0.25,
        crossfader_curve: CrossfaderCurve::Smooth,
        hamster: false,
        master: dj_domain::Levels::default(),
        master_gain: 1.0,
        master_latency_frames: 240,
        master_gain_reduction_db: 0.0,
        recording: None,
        // Nothing is cued and the headphone knobs are at their defaults, so neither reaches the wire.
        cue: dj_domain::Levels::default(),
        headphones: dj_domain::HeadphoneLevels::default(),
        cache_budget_bytes: 0,
        decks: vec![DeckSnapshot {
            stem_available: [false; 4],
            stem_selection: [false; 4],
            end_warning: false,
            auto_gain_correction_db: None,
            fx: dj_domain::FxPatch::default(),
            sends: [0.0; 2],
            underruns: 0,
            waveform: None,
            deck: DeckId::A,
            cue: false,
            hardware_fader: None,
            fader_attached: true,
            load: DeckLoad::Ready,
            playing: true,
            analyzing: false,
            analysis_lock: false,
            // The click on the grid: off in this record, so the document says nothing about it, and the
            // format stays the one an older client reads.
            metronome: false,
            clicks: 0,
            beat: None,
            local_bpm: None,
            source_rate: 44_100,
            // The deck names its file: a client that reconnects has nothing else to go by.
            path: Some("/music/track.wav".to_string()),
            source_frame: SourceFrame(4_800),
            remaining_frames: Some(120_000),
            position_ratio: Some(0.0384),
            track: Some(TrackMeta {
                title: "Track".to_string(),
                artist: "Artist".to_string(),
                duration_frames: Some(124_800),
                bpm: Some(128.0),
                first_beat_frame: None,
                grid: None,
                key: Some("8A".to_string()),
                analysis_lock: false,
            }),
            loop_region: None,
            loop_mode: false,
            loop_press_seq: 0,
            active_loops: Vec::new(),
            hotcues: vec![
                Some(SourceFrame(1_000)),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            start_point: None,
            stop_point: None,
            // A named and coloured pad, and a loop on another pad: the wire format covers the whole
            // record, not only the frames.
            pad_loops: vec![
                None,
                Some(dj_domain::FrameRange {
                    start: SourceFrame(4_800),
                    end: SourceFrame(9_600),
                }),
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            cue_labels: vec![
                Some("drop".to_string()),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            cue_colors: vec![
                Some("#5fb85f".to_string()),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ],
            levels: Levels {
                peak_left: 0.5,
                peak_right: 0.25,
                held_left: 0.4,
                held_right: 0.2,
            },
            linear_gain: 1.0,
            auto_gain: 1.0,
            auto_gain_db: Some(-3.5),
            tempo_ratio: 1.0,
            nudge: 0.0,
            slip: false,
            slip_frame: None,
            // Reverse is off in this record, so the document says nothing about it either: an older
            // client reads the same bytes it always did.
            reverse: false,
            // Nothing is cached in this record either: a streamed deck says nothing about memory.
            cached: false,
            cached_bytes: 0,
            fader: 0.85,
            eq: EqGains {
                low_db: 3.0,
                mid_db: -4.5,
                high_db: 0.0,
            },
            // Nothing about sync is claimed in the frozen document: the fields are defaulted and left
            // off the wire, which is what keeps an older client reading it.
            master: false,
            sync: dj_domain::SyncMode::Off,
            phase_error_ms: None,
            bar_error_beats: None,
        }],
    };
    // The sync fields are optional on the wire: absent by default, and named when a deck leads or
    // follows. A client from before sync reads the same document and simply sees neither.
    let mut synced = snapshot.clone();
    synced.decks[0].master = true;
    synced.decks[0].sync = dj_domain::SyncMode::Tempo;
    synced.decks[0].phase_error_ms = Some(-12.5);
    let wire = serde_json::to_string(&synced).unwrap_or_default();
    assert!(wire.contains("\"master\":true"), "{wire}");
    assert!(wire.contains("\"sync\":\"tempo\""), "{wire}");
    assert!(wire.contains("\"phase_error_ms\":-12.5"), "{wire}");
    assert!(
        !serde_json::to_string(&snapshot)
            .unwrap_or_default()
            .contains("phase_error_ms"),
        "a deck that follows nothing claims no phase"
    );

    assert_eq!(
        serde_json::to_string(&snapshot).unwrap_or_default(),
        concat!(
            r#"{"protocol":"state-v1","revision":3,"epoch":1,"audio_clock_samples":4800,"#,
            r#""sample_rate":48000,"crossfader":0.25,"crossfader_curve":"smooth","#,
            r#""master":{"peak_left":0.0,"peak_right":0.0,"held_left":0.0,"held_right":0.0},"#,
            r#""master_gain":1.0,"master_latency_frames":240,"#,
            r#""decks":[{"deck":"A","#,
            r#""load":"Ready","playing":true,"source_frame":4800,"remaining_frames":120000,"#,
            r#""position_ratio":0.0384,"track":{"title":"Track","artist":"Artist","#,
            r#""duration_frames":124800,"bpm":128.0,"key":"8A"},"#,
            // The deck's effect sits right after the track: published whole, so the shell draws the engine's state.
            r#""fx":{"kind":"filter","amount":0.0,"enabled":false},"loop_region":null,"#,
            r#""hotcues":[1000,null,null,null,null,null,null,null],"#,
            r##""pad_loops":[null,{"start":4800,"end":9600},null,null,null,null,null,null],"##,
            r#""active_loops":[],"#,
            r#""cue_labels":["drop",null,null,null,null,null,null,null],"#,
            r##""cue_colors":["#5fb85f",null,null,null,null,null,null,null],"##,
            // A measurement under way is published so the deck can say so; defaulted, so a snapshot
            // from a build without the button still reads.
            r#""analyzing":false,"#,
            r#""source_rate":44100,"#,
            // Which file the deck holds: a client that reconnected has nothing else to go by.
            r#""path":"/music/track.wav","#,
            r#""levels":{"peak_left":0.5,"peak_right":0.25,"held_left":0.4,"held_right":0.2},"#,
            r#""linear_gain":1.0,"#,
            r#""auto_gain":1.0,"auto_gain_db":-3.5,"tempo_ratio":1.0,"fader":0.85,"#,
            r#""eq":{"low_db":3.0,"mid_db":-4.5,"high_db":0.0}}]}"#
        )
    );
}

#[test]
fn the_pinned_strings_parse_back_into_the_same_values() {
    let json = r#"{"id":9,"effective_sample":256,"command":{"Play":{"deck":"C","enabled":false}}}"#;
    let scheduled: ScheduledCommand =
        serde_json::from_str(json).unwrap_or_else(|err| panic!("parse: {err}"));
    assert_eq!(scheduled.id as CommandId, 9);
    assert_eq!(scheduled.effective_sample, 256);
    assert_eq!(
        scheduled.command,
        DjCommand::Play {
            deck: DeckId::C,
            enabled: false
        }
    );
}

#[test]
fn an_unknown_variant_is_rejected_instead_of_ignored() {
    let json = r#"{"Play":true}"#;
    assert!(
        serde_json::from_str::<DjCommand>(json).is_err(),
        "a malformed command must not silently deserialise"
    );
}

#[test]
fn a_measured_grid_travels_with_the_track() {
    // B02: the deck draws beat lines from these two numbers, so they are part of the state contract.
    // A file without a measured grid omits the field instead of sending a zero, because a grid at
    // frame zero and no grid at all are different statements.
    let measured = TrackMeta {
        title: "Track".to_string(),
        artist: String::new(),
        duration_frames: Some(124_800),
        bpm: Some(128.0),
        first_beat_frame: Some(4_800),
        grid: dj_domain::BeatGrid::single(128.0, 4_800),
        key: None,
        analysis_lock: false,
    };
    let json = serde_json::to_string(&measured).unwrap_or_default();
    assert!(
        json.contains(r#""bpm":128.0"#) && json.contains(r#""first_beat_frame":4800"#),
        "{json}"
    );

    let unmeasured = TrackMeta {
        first_beat_frame: None,
        bpm: None,
        ..measured
    };
    let json = serde_json::to_string(&unmeasured).unwrap_or_default();
    assert!(!json.contains("first_beat_frame"), "{json}");
}

#[test]
fn a_unit_command_is_a_bare_name() {
    // `{"ImportCancel": {}}` is a struct variant the protocol does not have: serde rejects the whole
    // message and the engine drops it silently — the DJ presses Cancel and nothing happens.
    // `unwrap_or(Value::Null)` rather than `expect`: the lint that bans a panicking call is on for tests
    // too, and a comparison against `null` fails just as loudly.
    assert_eq!(
        serde_json::to_value(dj_domain::DjCommand::ImportCancel).unwrap_or(serde_json::Value::Null),
        serde_json::json!("ImportCancel")
    );
    assert_eq!(
        serde_json::to_value(dj_domain::DjCommand::AnalyzeCancel)
            .unwrap_or(serde_json::Value::Null),
        serde_json::json!("AnalyzeCancel")
    );
    // And the wrapped form is refused, so a client cannot slip it in unnoticed.
    assert!(
        serde_json::from_value::<dj_domain::DjCommand>(serde_json::json!({ "ImportCancel": {} }))
            .is_err()
    );
}

#[test]
fn an_empty_model_status_stays_off_the_wire() {
    let text =
        serde_json::to_string(&ModelStatus::default()).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(text, "{}", "an empty model says nothing");
}

#[test]
fn an_installed_model_status_carries_its_licence() {
    let status = ModelStatus {
        // The GPU runtime is a second thing the panel shows; this fixture is about the model fields.
        runtime: false,
        variant: "small".to_string(),
        license: "MIT".to_string(),
        device: "cuda".to_string(),
        busy: false,
        error: String::new(),
        assets: Vec::new(),
    };
    let text = serde_json::to_string(&status).unwrap_or_else(|error| panic!("{error}"));
    assert!(text.contains("\"variant\":\"small\""), "{text}");
    assert!(text.contains("\"license\":\"MIT\""), "{text}");
    assert!(
        text.contains("\"device\":\"cuda\""),
        "the provider is carried: {text}"
    );
    assert!(!text.contains("busy"), "rest is not written: {text}");
}

#[test]
fn the_shells_model_command_reads_as_the_protocol_spells_it() {
    // The shape the shell builds by hand in `BridgeClient::downloadModel` / `removeModel`.
    let download: DjCommand =
        serde_json::from_str(r#"{"Model":{"op":{"Download":{"variant":"small"}}}}"#)
            .unwrap_or_else(|error| panic!("download: {error}"));
    assert_eq!(
        download,
        DjCommand::Model {
            op: dj_domain::ModelOp::Download {
                variant: "small".to_string()
            }
        }
    );
    let remove: DjCommand =
        serde_json::from_str(r#"{"Model":{"op":{"Delete":{"variant":"full"}}}}"#)
            .unwrap_or_else(|error| panic!("delete: {error}"));
    assert_eq!(
        remove,
        DjCommand::Model {
            op: dj_domain::ModelOp::Delete {
                variant: "full".to_string()
            }
        }
    );
}

/// The bytes the shell puts on the wire for an add. The engine answered one of them with `NotSupported`,
/// which is what a command the engine does not recognise looks like — so the shape is checked here, where
/// a disagreement is a failing test instead of a silent refusal (owner's report, 03.12).
#[test]
fn the_payload_of_an_add_is_a_command_the_engine_knows() {
    let payload = r#"{"Playlists":{"op":{"AddTracks":{"playlist":1,"tracks":[{"fingerprint":"4844:h3:t3","path":"/tmp/playlistacross/collection/Across 3.wav"}]}}}}"#;
    let command: DjCommand =
        serde_json::from_str(payload).unwrap_or_else(|error| panic!("add: {error}"));
    match command {
        DjCommand::Playlists { op } => match op {
            dj_domain::PlaylistOp::AddTracks { playlist, tracks } => {
                assert_eq!(playlist, 1);
                assert_eq!(tracks.len(), 1);
                assert_eq!(tracks[0].fingerprint, "4844:h3:t3");
            }
            other => panic!("expected AddTracks, got {other:?}"),
        },
        other => panic!("expected Playlists, got {other:?}"),
    }
    let create = r#"{"Playlists":{"op":{"Create":{"name":"Across runs","folder":""}}}}"#;
    let command: DjCommand =
        serde_json::from_str(create).unwrap_or_else(|error| panic!("create: {error}"));
    assert!(
        matches!(command, DjCommand::Playlists { .. }),
        "create: {command:?}"
    );
}

/// The playlist player as the shell will spell it. A command the engine does not recognise looks exactly like
/// `NotSupported` at the far end, so the shape is checked here (the lesson of 03.12: a whole afternoon on a
/// message that was never parsed).
#[test]
fn the_payload_of_an_auto_mix_is_a_command_the_engine_knows() {
    let start = r#"{"AutoMix":{"op":{"Start":{"playlist":3,"from":1,"fade_seconds":4.0}}}}"#;
    let command: DjCommand =
        serde_json::from_str(start).unwrap_or_else(|error| panic!("start: {error}"));
    match command {
        DjCommand::AutoMix {
            op:
                dj_domain::AutoMixOp::Start {
                    playlist,
                    from,
                    fade_seconds,
                    beat_match,
                    beat_match_percent,
                },
        } => {
            assert_eq!(playlist, 3);
            assert_eq!(from, 1);
            assert_eq!(fade_seconds, 4.0);
            assert!(
                beat_match,
                "a start that names no switch asks for the beat to be matched"
            );
            assert_eq!(
                beat_match_percent, 10.0,
                "a start that names no limit asks for the ten the engine was built with"
            );
        }
        other => panic!("expected a start, got {other:?}"),
    }
    let strict: DjCommand = serde_json::from_str(
        r#"{"AutoMix":{"op":{"Start":{"playlist":3,"fade_seconds":4.0,"beat_match":true,
            "beat_match_percent":2.5}}}}"#,
    )
    .expect("a start with a limit of its own");
    assert!(matches!(
        strict,
        DjCommand::AutoMix {
            op: dj_domain::AutoMixOp::Start {
                beat_match_percent: 2.5,
                ..
            }
        }
    ));
    let free: DjCommand = serde_json::from_str(
        r#"{"AutoMix":{"op":{"Start":{"playlist":3,"fade_seconds":4.0,"beat_match":false}}}}"#,
    )
    .expect("a start that turns the match off");
    assert!(matches!(
        free,
        DjCommand::AutoMix {
            op: dj_domain::AutoMixOp::Start {
                beat_match: false,
                ..
            }
        }
    ));
    let stop: DjCommand =
        serde_json::from_str(r#"{"AutoMix":{"op":"Stop"}}"#).expect("stop is one word");
    assert!(matches!(
        stop,
        DjCommand::AutoMix {
            op: dj_domain::AutoMixOp::Stop
        }
    ));
    let next: DjCommand = serde_json::from_str(r#"{"AutoMix":{"op":"Next"}}"#).expect("next");
    assert!(matches!(
        next,
        DjCommand::AutoMix {
            op: dj_domain::AutoMixOp::Next
        }
    ));
    // A start that names no row begins at the top.
    let plain: DjCommand =
        serde_json::from_str(r#"{"AutoMix":{"op":{"Start":{"playlist":2,"fade_seconds":2.5}}}}"#)
            .expect("a start without a row");
    assert!(matches!(
        plain,
        DjCommand::AutoMix {
            op: dj_domain::AutoMixOp::Start { from: 0, .. }
        }
    ));
}

/// A snapshot from a build without the player still reads, and a deck's fader is the hand's by default.
#[test]
fn a_snapshot_without_the_player_still_reads() {
    let mut snapshot = Snapshot {
        midi_clock: None,
        link: None,
        fx_sections: Vec::new(),
        fx_catalogue: Vec::new(),
        scripts: Vec::new(),
        script_definition: None,
        panel: dj_domain::PanelDecks::default(),
        browser: dj_domain::BrowserState::default(),
        model: Default::default(),
        playlists: None,
        playlist_page: None,
        playlist_plan: None,
        automix: None,
        import: None,
        analysis: None,
        collection: None,
        genres: Vec::new(),
        plays: Vec::new(),
        recent_window_ms: 0,
        frame_hz: 0,
        library_revision: 0,
        rows_changed: Vec::new(),
        preview: None,
        key_reference: None,
        crossfader: 0.5,
        crossfader_curve: dj_domain::CrossfaderCurve::default(),
        hamster: false,
        master: dj_domain::Levels::default(),
        master_gain: 1.0,
        cue: dj_domain::Levels::default(),
        headphones: dj_domain::HeadphoneLevels::default(),
        master_latency_frames: 0,
        master_gain_reduction_db: 0.0,
        recording: None,
        cache_budget_bytes: 0,
        decks: Vec::new(),
        protocol: dj_domain::STATE_PROTOCOL.to_string(),
        revision: 1,
        epoch: 1,
        audio_clock_samples: 0,
        sample_rate: 48_000,
    };
    let text = serde_json::to_string(&snapshot).expect("a snapshot without the player");
    assert!(
        !text.contains("automix"),
        "nothing plays itself, so nothing is said about it"
    );
    snapshot.automix = Some(dj_domain::AutoMixState {
        playlist: 3,
        position: 1,
        of: 4,
        current_path: "/music/b.wav".to_string(),
        next_path: "/music/c.wav".to_string(),
        fade_seconds: 4.0,
        beat_matched: false,
        phase: "playing".to_string(),
    });
    let text = serde_json::to_string(&snapshot).expect("a snapshot with the player");
    assert!(text.contains("\"automix\""));
    let back: Snapshot = serde_json::from_str(&text).expect("read back");
    assert_eq!(back.automix.expect("the player").phase, "playing");
}
