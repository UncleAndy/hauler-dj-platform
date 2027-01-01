//! The tools the server offers in its own namespace.
//!
//! Read-only tools are offered in every mode; mutating tools only in `control`. Every entry carries
//! a JSON Schema for its arguments (`additionalProperties: false`) and, for destructive tools, the
//! config group that must be enabled before the tool runs.

use serde_json::{Value, json};

use crate::ToolSpec;
use dj_config::McpMode;

/// Schema for the tools that take no arguments.
fn empty_schema() -> Value {
    json!({"type": "object", "properties": {}, "required": [], "additionalProperties": false})
}

/// Schema for the library.query_collection tool — every documented field of the collection query.
fn query_collection_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "search": {"type": "string"},
            "roots": {"type": "array", "items": {"type": "string"}},
            "genres": {"type": "array", "items": {"type": "string"}},
            "genres_only": {"type": "boolean"},
            "order": {"type": "array", "items": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "column": {
                        "type": "string",
                        "enum": ["artist", "album", "title", "bpm", "key", "time"]
                    },
                    "ascending": {"type": "boolean"}
                },
                "required": ["column"]
            }},
            "bpm_min": {"type": "number"},
            "bpm_max": {"type": "number"},
            "keys": {"type": "array", "items": {"type": "string"}},
            "lock": {
                "type": "boolean",
                "description": "Restrict to tracks whose beat-grid lock matches: true for locked tracks, false for unlocked. Omit for every track."
            },
            "offset": {"type": "integer", "minimum": 0},
            "limit": {"type": "integer", "minimum": 1, "maximum": 1000}
        },
        "required": []
    })
}

/// Schema for library.query_playlist.
fn query_playlist_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "playlist": {"type": "integer"},
            "search": {"type": "string"},
            "offset": {"type": "integer", "minimum": 0},
            "limit": {"type": "integer", "minimum": 1, "maximum": 1000}
        },
        "required": ["playlist"]
    })
}

fn deck_property() -> Value {
    json!({
        "type": "string",
        "enum": ["a", "b", "c", "d", "A", "B", "C", "D"],
        "description": "Which deck the command targets."
    })
}

fn spec(
    name: &str,
    title: &str,
    description: &str,
    read_only: bool,
    input_schema: Value,
    destructive_group: Option<&'static str>,
    annotations: Value,
) -> ToolSpec {
    ToolSpec {
        name: name.to_owned(),
        title: Some(title.to_owned()),
        description: Some(description.to_owned()),
        read_only,
        input_schema,
        destructive_group,
        annotations,
    }
}

fn read_only_hint() -> Value {
    json!({"readOnlyHint": true})
}

fn mutating_hint(group: Option<&'static str>) -> Value {
    match group {
        Some(_) => json!({"readOnlyHint": false, "destructiveHint": true}),
        None => json!({"readOnlyHint": false}),
    }
}

/// A whole effect patch: which kind, how much of it, whether it is in the path.
fn fx_patch_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "kind": {
                "type": "string",
                "enum": [
                    "filter", "echo", "roll", "flanger", "phaser", "bitcrusher", "noise",
                    "ping_pong", "tape", "filtered_delay", "beat_delay", "stutter_gate",
                    "band_pass", "comb", "tilt", "channel_eq", "isolator", "drive",
                    "sample_rate_reducer", "wavefolder", "compressor", "gate",
                    "channel_limiter", "chorus", "tremolo", "auto_pan", "vibrato",
                    "ring_modulator", "frequency_shifter", "formant", "trance_gate",
                    "beat_slicer", "reverse", "tape_stop", "stutter_jump", "plate",
                    "hall", "room", "pitch_shifter", "octaver",
                ]
            },
            "amount": {"type": "number", "minimum": -1.0, "maximum": 1.0},
            "enabled": {"type": "boolean"},
        },
        "required": ["kind", "amount", "enabled"],
    })
}

/// All the read-only tools, sorted by name. Offered in every mode.
pub fn read_only_tools() -> Vec<ToolSpec> {
    vec![
        spec(
            "engine.get",
            "Engine facts",
            "The engine build, epoch and clock — facts about the process itself.",
            true,
            empty_schema(),
            None,
            read_only_hint(),
        ),
        spec(
            "library.query_collection",
            "Query the collection",
            "A page of the collection: search, roots, genres, genres_only, order (multi-column and direction), bpm_min/bpm_max, keys, lock (true for locked tracks, false for unlocked), offset and limit — the same contract the bridge speaks. Rows whose beat grid is locked carry `analysis_lock: true`; unlocked rows omit it.",
            true,
            query_collection_schema(),
            None,
            read_only_hint(),
        ),
        spec(
            "library.query_playlist",
            "Query a playlist",
            "A page of one playlist, in the order the DJ set it.",
            true,
            query_playlist_schema(),
            None,
            read_only_hint(),
        ),
        spec(
            "state.audit",
            "Tool call journal",
            "The last tool calls and how they ended, oldest first — the audit trail of the surface.",
            true,
            empty_schema(),
            None,
            read_only_hint(),
        ),
        spec(
            "state.get",
            "Application state",
            "The full state snapshot of the application.",
            true,
            empty_schema(),
            None,
            read_only_hint(),
        ),
    ]
}

/// The mutating tools, sorted by name. Offered only in control mode.
pub fn control_tools() -> Vec<ToolSpec> {
    vec![
        spec(
            "deck.play",
            "Play or stop a deck",
            "Start or stop playback of a deck.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "enabled": {"type": "boolean"},
                },
                "required": ["deck", "enabled"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.eject",
            "Eject a deck",
            "Remove the track from a deck and stop it.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "deck": deck_property() },
                "required": ["deck"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.seek",
            "Seek a deck",
            "Move a deck's play head to a source frame.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "frame": {"type": "integer", "minimum": 0},
                },
                "required": ["deck", "frame"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.beat_jump",
            "Beat jump",
            "Move a deck by a musical distance. Negative jumps back.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "beats": {"type": "number"},
                    "quantize": {"type": "boolean"},
                },
                "required": ["deck", "beats"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.loop_beats",
            "Loop by beats",
            "Build a musical loop under the play head: the start snaps to the beat, the end is beats later.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "beats": {"type": "number", "minimum": 0.001},
                },
                "required": ["deck", "beats"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.loop_move",
            "Move a loop",
            "Move the active loop by whole beats, keeping its length. Positive is later in the track.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "beats": {"type": "integer"},
                },
                "required": ["deck", "beats"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.loop_press",
            "Loop press",
            "The panel's Loop button: the same press the window's own button makes.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "deck": deck_property() },
                "required": ["deck"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.reverse",
            "Reverse playback",
            "Play a deck's material backwards.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "enabled": {"type": "boolean"},
                },
                "required": ["deck", "enabled"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.slip",
            "Slip mode",
            "With slip on, a jump or a loop moves the sound but not the virtual play head.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "enabled": {"type": "boolean"},
                },
                "required": ["deck", "enabled"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.metronome",
            "Metronome",
            "A click on every beat of the deck's grid.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "enabled": {"type": "boolean"},
                },
                "required": ["deck", "enabled"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.nudge",
            "Nudge",
            "Bend the rate the way a hand on the platter does. Zero lets go.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "amount": {"type": "number", "minimum": -1, "maximum": 1},
                },
                "required": ["deck", "amount"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.sync",
            "Sync a deck",
            "Follow another deck's tempo or beat, or stop following.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "mode": {"type": "string", "enum": ["off", "tempo", "beat"]},
                },
                "required": ["deck", "mode"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.master",
            "Make a deck the master",
            "The other decks follow this one's beat.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "deck": deck_property() },
                "required": ["deck"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.master_off",
            "Clear the master",
            "No deck leads until a hand names one.",
            false,
            empty_schema(),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.hand",
            "Hand on the platter",
            "Scratch: move the material by a hand. The lease lasts 2 seconds without a heartbeat call.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "engaged": {"type": "boolean"},
                    "speed": {"type": "number"},
                },
                "required": ["deck", "engaged"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.channel_gain",
            "Channel gain",
            "Set the trim of a channel, in linear units (1.0 = unity).",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "linear_gain": {"type": "number", "minimum": 0},
                },
                "required": ["deck", "linear_gain"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.channel_fader",
            "Channel fader",
            "Set a channel fader; 1.0 is unity, 0.0 is silence.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "position": {"type": "number", "minimum": 0, "maximum": 1},
                },
                "required": ["deck", "position"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.channel_eq",
            "Channel equalizer",
            "Set one band of a channel's three-band equaliser, in decibels.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "band": {"type": "string", "enum": ["low", "mid", "high"]},
                    "gain_db": {"type": "number"},
                },
                "required": ["deck", "band", "gain_db"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.channel_cue",
            "Channel cue",
            "Put a channel into the headphones, or take it out.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "on": {"type": "boolean"},
                },
                "required": ["deck", "on"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.channel_send",
            "Channel send",
            "Route a channel into a global effect section.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "section": {"type": "integer", "minimum": 0, "maximum": 1},
                    "level": {"type": "number", "minimum": 0, "maximum": 1},
                },
                "required": ["deck", "section", "level"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.crossfader",
            "Crossfader",
            "Set the crossfader position, 0.0 = A, 1.0 = B.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "position": {"type": "number", "minimum": 0, "maximum": 1},
                },
                "required": ["position"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.crossfader_curve",
            "Crossfader law",
            "Choose the crossfader law (linear, constant_power, smooth, sharp, cut[:n]).",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "curve": {"type": "string"},
                },
                "required": ["curve"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.hamster",
            "Crossfader reversed",
            "Flip the crossfader round.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "on": {"type": "boolean"} },
                "required": ["on"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.master_gain",
            "Master gain",
            "Set the master output gain, in linear units (1.0 = unity).",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "linear_gain": {"type": "number", "minimum": 0},
                },
                "required": ["linear_gain"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.cue_gain",
            "Headphone volume",
            "Set the headphones volume, in linear units (1.0 = unity).",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "linear_gain": {"type": "number", "minimum": 0},
                },
                "required": ["linear_gain"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.cue_mix",
            "Headphone mix",
            "How much of the headphones is monitoring against the main mix.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "mix": {"type": "number", "minimum": 0, "maximum": 1},
                },
                "required": ["mix"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "library.playlists",
            "Playlist edit",
            "Create, rename, move, add, reorder or delete playlists — destructive operations are gated by the playlists group.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "op": {
                        "type": "string",
                        "enum": [
                            "create", "rename", "delete", "move", "add_tracks", "remove_rows",
                            "reorder", "remove_duplicates", "folder_create", "folder_rename",
                            "folder_delete"
                        ],
                    },
                    "playlist": {"type": "integer"},
                    "name": {"type": "string"},
                    "folder": {"type": "string"},
                    "path": {"type": "string"},
                    "from": {"type": "string"},
                    "to": {"type": "string"},
                    "positions": {"type": "array", "items": {"type": "integer", "minimum": 0}},
                    "from_row": {"type": "integer", "minimum": 0},
                    "to_row": {"type": "integer", "minimum": 0},
                    "fingerprint": {"type": "string"},
                },
                "required": ["op"],
            }),
            None,
            mutating_hint(None),
        ),
        // --- destructive tools; the individual operations below are still gated by the
        // destructive-mode check at dispatch time, because the same tool carries both kinds.
        spec(
            "deck.cue_meta",
            "Hotcue metadata",
            "Name and colour a hotcue — written into track metadata.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "slot": {"type": "integer", "minimum": 0, "maximum": 7},
                    "label": {"type": "string"},
                    "color": {"type": "string"},
                },
                "required": ["deck", "slot"],
            }),
            Some("deck_metadata"),
            mutating_hint(Some("deck_metadata")),
        ),
        spec(
            "deck.range_point",
            "Range point",
            "Set, delete or jump the track's start/stop point — written into metadata.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "point": {"type": "string", "enum": ["start", "stop"]},
                    "action": {"type": "string", "enum": ["set", "delete", "jump"]},
                    "frame": {"type": "integer", "minimum": 0},
                },
                "required": ["deck", "point", "action"],
            }),
            Some("deck_metadata"),
            mutating_hint(Some("deck_metadata")),
        ),
        spec(
            "deck.pad_loop",
            "Pad loop",
            "Store the active loop on a pad — written into metadata.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "slot": {"type": "integer", "minimum": 0, "maximum": 7},
                },
                "required": ["deck", "slot"],
            }),
            Some("deck_metadata"),
            mutating_hint(Some("deck_metadata")),
        ),
        spec(
            "library.import",
            "Import files",
            "Add files and folders to the collection.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "root": {"type": "string"},
                    "parallel": {"type": "boolean"},
                },
                "required": ["paths", "root"],
            }),
            Some("import"),
            mutating_hint(Some("import")),
        ),
        spec(
            "library.rescan",
            "Rescan the collection",
            "Read the collection again from the files.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "roots": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                },
                "required": ["roots"],
            }),
            Some("import"),
            mutating_hint(Some("import")),
        ),
        spec(
            "library.import_answer",
            "Answer a duplicate question",
            "Answer the duplicate question the engine is waiting on.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "answer": {"type": "string", "enum": ["skip", "replace", "add", "add_marked"]},
                },
                "required": ["answer"],
            }),
            Some("import"),
            mutating_hint(Some("import")),
        ),
        spec(
            "library.analyze_track",
            "Analyze one track",
            "Measure tempo and key of one file.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "path": {"type": "string"} },
                "required": ["path"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.analyze_tracks",
            "Analyze several tracks",
            "Measure tempo and key of several files, with progress published like an import.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "parallel": {"type": "boolean"},
                },
                "required": ["paths"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.analyze_detailed",
            "Analyze detailed",
            "Measure the detailed features of several files.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                },
                "required": ["paths"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.analyze_tempo",
            "Re-measure tempo",
            "Measure a deck's tempo again and replace the stored grid.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "path": {"type": "string"},
                },
                "required": ["deck", "path"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.set_analysis_lock",
            "Set the analysis lock",
            "Lock or unlock the beat grid of the track in a deck.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "path": {"type": "string"},
                    "enabled": {"type": "boolean"},
                },
                "required": ["deck", "path", "enabled"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.edit_grid",
            "Edit the grid",
            "Edit the beat grid of the track in a deck.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "path": {"type": "string"},
                    "edit": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "shift_frames": {"type": "integer"},
                            "tempo_bpm": {"type": "number"},
                            "double": {"type": "boolean"},
                            "half": {"type": "boolean"},
                        },
                        "required": ["shift_frames"],
                    },
                },
                "required": ["deck", "path", "edit"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.create_stems",
            "Create stems",
            "Create model stems for selected tracks.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                },
                "required": ["paths"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.auto_cues",
            "Auto-cue",
            "Suggest hotcues for selected tracks that carry the full deep analysis.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                },
                "required": ["paths"],
            }),
            Some("analysis"),
            mutating_hint(Some("analysis")),
        ),
        spec(
            "library.model",
            "External model",
            "Download, install or delete the beat model.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "op": {
                        "type": "string",
                        "enum": ["download", "delete", "download_asset", "install_runtime", "delete_runtime"],
                    },
                    "variant": {"type": "string"},
                    "id": {"type": "string"},
                },
                "required": ["op"],
            }),
            Some("models"),
            mutating_hint(Some("models")),
        ),
        spec(
            "deck.cue",
            "Hotcue set, delete or jump",
            "Store, delete or jump to a hotcue slot.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "action": {"type": "string", "enum": ["set", "delete", "jump"]},
                    "slot": {"type": "integer", "minimum": 0, "maximum": 7},
                },
                "required": ["deck", "action", "slot"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.loop",
            "Set the active loop",
            "Set the loop region (start and end, in source frames), or clear the loop when neither is given.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "start": {"type": "integer", "minimum": 0},
                    "end": {"type": "integer", "minimum": 1},
                },
                "required": ["deck"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.loop_mode",
            "Loop mode",
            "Loop every saved loop, or repeat none.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "enabled": {"type": "boolean"},
                },
                "required": ["deck", "enabled"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "deck.tempo_ratio",
            "Tempo ratio",
            "Playback rate multiplier; 1.0 is the source tempo.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "ratio": {"type": "number", "minimum": 0.1, "maximum": 4.0},
                },
                "required": ["deck", "ratio"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "library.load",
            "Load a file into a deck",
            "Prepare a file into a deck; the deck is playable once the state reports Ready.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "path": {"type": "string", "minLength": 1},
                },
                "required": ["deck", "path"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "library.import_cancel",
            "Stop an import",
            "Stop the running import between files; the file in hand is finished.",
            false,
            empty_schema(),
            None,
            mutating_hint(None),
        ),
        spec(
            "library.analyze_cancel",
            "Stop an analysis",
            "Stop the running analysis between files; the file in hand is finished.",
            false,
            empty_schema(),
            None,
            mutating_hint(None),
        ),
        spec(
            "library.stem_selection",
            "Stem selection",
            "Which playable lanes replace the original mix (vocals, drums, bass, other); an empty mask returns to Original.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "selection": {"type": "array", "items": {"type": "boolean"}},
                },
                "required": ["deck", "selection"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "library.plan_playlist",
            "Plan a playlist preview",
            "Build a non-persistent playlist preview from Detailed analysis, under the given constraints.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "genres": {"type": "array", "items": {"type": "string"}},
                    "duration_min_seconds": {"type": "number", "minimum": 0},
                    "duration_max_seconds": {"type": "number", "minimum": 0},
                    "energy_segments": {"type": "array", "items": {"type": "object", "additionalProperties": false, "properties": {"duration_seconds": {"type": "number", "minimum": 0}, "energy": {"type": "number", "minimum": 0, "maximum": 1}}, "required": ["duration_seconds", "energy"]}},
                    "start_fingerprint": {"type": "string"},
                },
                "required": ["duration_min_seconds", "duration_max_seconds"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "library.automix",
            "Playlist auto-mix",
            "Start, stop or advance the playlist player.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "op": {"type": "string", "enum": ["start", "stop", "next"]},
                    "playlist": {"type": "integer"},
                    "from": {"type": "integer", "minimum": 0},
                    "fade_seconds": {"type": "number", "minimum": 0},
                    "beat_match": {"type": "boolean"},
                    "beat_match_percent": {"type": "number", "minimum": 0},
                },
                "required": ["op"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "preview.play",
            "Preview a file",
            "Start, seek or stop the standalone preview, or set its volume.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "op": {
                        "type": "string",
                        "enum": ["start", "start_cursor", "play", "stop", "seek", "gain"]
                    },
                    "path": {"type": "string", "minLength": 1},
                    "position_frames": {"type": "integer", "minimum": 0},
                    "gain_db": {"type": "number"},
                },
                "required": ["op"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.record_toggle",
            "Record toggle",
            "Start or stop writing the master to a file.",
            false,
            empty_schema(),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.deck_fx",
            "Deck effect",
            "Set a deck's effect: kind, amount and enabled; the patch travels whole.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "deck": deck_property(),
                    "patch": fx_patch_schema(),
                },
                "required": ["deck", "patch"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "mixer.section_slot",
            "Section slot",
            "Set one slot of a global effect section; the patch travels whole.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "section": {"type": "integer", "minimum": 0, "maximum": 1},
                    "slot": {"type": "integer", "minimum": 0, "maximum": 3},
                    "patch": fx_patch_schema(),
                },
                "required": ["section", "slot", "patch"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.action",
            "Named action",
            "A press named by the shared vocabulary: deck_a.play, deck_a.hotcue_1, browser_step and so on.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "name": {"type": "string", "minLength": 1},
                    "cursor": {"type": "string"},
                    "browser_open": {"type": "boolean"},
                },
                "required": ["name"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.browser_show",
            "Show the browser",
            "Put the browser on screen, or fold it away.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "open": {"type": "boolean"} },
                "required": ["open"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.browser_toggle",
            "Toggle the browser",
            "Fold the browser away if it is on screen, show it if it is not.",
            false,
            empty_schema(),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.panel_present",
            "Panel present",
            "Say whether a controller's panel service is connected and driving.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "present": {"type": "boolean"} },
                "required": ["present"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.panel_deck",
            "Panel driving",
            "Tell the engine which deck a side of the panel drives.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "side": {"type": "string", "enum": ["left", "right"]},
                    "deck": deck_property(),
                },
                "required": ["side", "deck"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.browser_place_step",
            "Move the left block",
            "Move the browser's own left block a row down (positive) or up.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "delta": {"type": "integer"} },
                "required": ["delta"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.browser_place_toggle",
            "Toggle the left block",
            "Open or close the level the left block's cursor is on.",
            false,
            empty_schema(),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.browser_cursor",
            "Browser cursor",
            "Tell the engine where the browser's cursor stands.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "path": {"type": "string"} },
                "required": ["path"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.browser_step",
            "Move the cursor",
            "Move the browser's cursor a row down (positive) or up.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "delta": {"type": "integer"} },
                "required": ["delta"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "ui.grid_modes",
            "Grid modes",
            "Place stored markers on grid lines, and run performance actions on the grid line.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "snap": {"type": "boolean"},
                    "quantize": {"type": "boolean"},
                },
                "required": ["snap", "quantize"],
            }),
            None,
            mutating_hint(None),
        ),
        // --- scripts: the runtime the engine holds, loaded and driven by the MCP client.
        spec(
            "script.load",
            "Load a script",
            "Load (or replace) a declarative trigger schedule. Each event has `at` and one or both of `do` (legacy discrete action names) and `commands` (serialized engine `DjCommand` values, the same command protocol used by MCP control tools). Use `commands` for controls with values, e.g. `[{\"SetChannelFader\":{\"deck\":\"A\",\"position\":0.35}},{\"SetCrossfader\":{\"position\":0.7}}]`. All MCP-backed engine commands are supported; read-only query commands and nested `Script` commands are refused. Commands that target a deck are rebased to the global/linked script's anchor deck. JSON shape: {\"id\",\"name\",\"kind\"?,\"binding\"?,\"deck\"?,\"events\":[{\"at\":{...},\"do\":[...]?,\"commands\":[...]?}]}. Three kinds: \"global\" (no deck, no binding — fires on the deck the start names); \"linked\" (requires \"binding\":{\"fingerprint\":\"<content fingerprint of the track>\",\"path\"?:\"<path>\"} — no deck); absent kind = v1 deck-bound (requires \"deck\":\"a\"|\"b\"|\"c\"|\"d\"). Triggers: now, at_frame (frame), beat (beat), bar (bar), cue (slot 1-8), loop_start, loop_end, range_start, range_stop. id: 1-64 chars, letters/digits/./-/_, no leading dot. At most 256 events and 64 KB of JSON. Every destructive permission group used by an event must be enabled before load. The script survives engine restarts: it is restored as Loaded, not Running.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "json": {"type": "string"},
                },
                "required": ["json"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "script.start",
            "Start a script",
            "Start a loaded script: its events fire as the deck's play head reaches them. For a global or a linked script the \"deck\" argument is required and fixes the anchor deck the events fire on: every deck_a.… action is rebased to that deck, and a linked script is refused unless the deck holds the bound track. A v1 deck-bound script takes no deck argument; if one is given it must match the script's own deck.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "id": {"type": "string"},
                    "deck": {
                        "type": "string",
                        "enum": ["a", "b", "c", "d", "A", "B", "C", "D"],
                        "description": "Deck a global or linked script fires on."
                    }
                },
                "required": ["id"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "script.stop",
            "Stop a script",
            "Stop a running script: events not yet fired never fire.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "id": {"type": "string"} },
                "required": ["id"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "script.remove",
            "Remove a script",
            "Remove a script entirely: the engine forgets it and the file written at load is deleted.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "id": {"type": "string"} },
                "required": ["id"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "script.get",
            "Read back a script",
            "Read the stored definition of a script: the exact JSON it was loaded with (id, kind, binding, events). The same answer after a restart, so the agent can see what it created.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "id": {"type": "string"} },
                "required": ["id"],
            }),
            None,
            mutating_hint(None),
        ),
        spec(
            "script.reset",
            "Reset a script",
            "Reset a script to Loaded, ready to start again from the first event. The definition is kept; the counters are cleared. Works on any script in any phase.",
            false,
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": { "id": {"type": "string"} },
                "required": ["id"],
            }),
            None,
            mutating_hint(None),
        ),
    ]
}

/// The tools offered in the given mode, sorted by name.
pub fn tools_for(mode: McpMode) -> Vec<ToolSpec> {
    let mut tools = read_only_tools();
    if matches!(mode, McpMode::Control) {
        tools.extend(control_tools());
    }
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools
}
