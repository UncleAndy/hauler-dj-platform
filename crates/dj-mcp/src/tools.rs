//! The tools the server offers in its own namespace.
//!
//! This stage serves read-only tools only; control-mode tools land in a later stage. Each entry is
//! sorted by name and carries a JSON Schema for its arguments (`additionalProperties: false`);
//! the server rejects anything outside the schema before a call is made.

use serde_json::{Value, json};

use crate::ToolSpec;
use dj_config::McpMode;

/// Schema for the tools that take no arguments.
fn empty_schema() -> Value {
    json!({"type": "object", "properties": {}, "required": [], "additionalProperties": false})
}

/// Schema for `library.query_collection` — every documented field of the collection query.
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
            "offset": {"type": "integer", "minimum": 0},
            "limit": {"type": "integer", "minimum": 1, "maximum": 1000}
        },
        "required": []
    })
}

/// Schema for `library.query_playlist`.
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

/// The read-only tools the server offers, sorted by name.
pub fn read_only_tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "engine.get".to_owned(),
            title: Some("Engine facts".to_owned()),
            description: Some("The engine build, epoch and clock — facts about the process itself.".to_owned()),
            read_only: true,
            input_schema: empty_schema(),
            annotations: json!({"readOnlyHint": true}),
        },
        ToolSpec {
            name: "library.query_collection".to_owned(),
            title: Some("Query the collection".to_owned()),
            description: Some(
                "A page of the collection: search, roots, genres, genres_only, order (multi-column and direction), \
                 bpm_min/bpm_max, keys, offset and limit — the same contract the bridge speaks."
                    .to_owned(),
            ),
            read_only: true,
            input_schema: query_collection_schema(),
            annotations: json!({"readOnlyHint": true}),
        },
        ToolSpec {
            name: "library.query_playlist".to_owned(),
            title: Some("Query a playlist".to_owned()),
            description: Some(
                "A page of one playlist, in the order the DJ set it.".to_owned(),
            ),
            read_only: true,
            input_schema: query_playlist_schema(),
            annotations: json!({"readOnlyHint": true}),
        },
        ToolSpec {
            name: "state.get".to_owned(),
            title: Some("Application state".to_owned()),
            description: Some("The full state snapshot of the application.".to_owned()),
            read_only: true,
            input_schema: empty_schema(),
            annotations: json!({"readOnlyHint": true}),
        },
    ]
}

/// The tools offered in the given mode, sorted by name.
///
/// Read-only tools are offered in every mode. Control-mode tools land in a later stage; this stage
/// keeps the discipline machinery (mode-aware listing) in place for them.
pub fn tools_for(mode: McpMode) -> Vec<ToolSpec> {
    let _ = mode;
    let mut tools = read_only_tools();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools
}

