//! The registry: what the server advertises and what it accepts.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use dj_config::McpMode;
use dj_mcp::tools::{read_only_tools, tools_for};
use dj_mcp::validate::validate;

#[test]
fn the_four_minimum_tools_are_offered_sorted() {
    let tools = tools_for(McpMode::ReadOnly);
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "engine.get",
            "library.query_collection",
            "library.query_playlist",
            "state.get",
        ]
    );
    for tool in &tools {
        assert!(tool.read_only, "every minimum-stage tool must be read-only");
        assert!(tool.annotations.get("readOnlyHint").is_some());
    }
}

#[test]
fn read_only_tools_are_identical_in_every_mode() {
    for mode in [McpMode::Off, McpMode::ReadOnly, McpMode::Control] {
        let tools = tools_for(mode);
        assert_eq!(tools.len(), read_only_tools().len());
    }
}

#[test]
fn empty_argument_tools_accept_empty_objects() {
    let tools = tools_for(McpMode::ReadOnly);
    let state = tools.iter().find(|tool| tool.name == "state.get").expect("state.get");
    let engine = tools.iter().find(|tool| tool.name == "engine.get").expect("engine.get");
    assert!(validate(&state.input_schema, &serde_json::json!({})).is_ok());
    assert!(validate(&engine.input_schema, &serde_json::json!({})).is_ok());
}

#[test]
fn state_get_rejects_unexpected_arguments() {
    let tools = tools_for(McpMode::ReadOnly);
    let state = tools.iter().find(|tool| tool.name == "state.get").expect("state.get");
    let error = validate(&state.input_schema, &serde_json::json!({"bogus": true}))
        .expect_err("unexpected arguments must be rejected");
    assert!(error.contains("unknown argument"));
}

#[test]
fn collection_query_accepts_a_full_page() {
    let tools = tools_for(McpMode::ReadOnly);
    let spec = tools
        .iter()
        .find(|tool| tool.name == "library.query_collection")
        .expect("library.query_collection");
    let args = serde_json::json!({
        "search": "run",
        "roots": ["/mnt/music"],
        "genres": ["house"],
        "order": [{"column": "bpm", "ascending": false}, {"column": "artist"}],
        "bpm_min": 110.0,
        "bpm_max": 140.0,
        "keys": ["Am", "E"],
        "offset": 10,
        "limit": 50,
    });
    assert!(validate(&spec.input_schema, &args).is_ok());
}

#[test]
fn collection_query_rejects_unknown_arguments_and_order_columns() {
    let tools = tools_for(McpMode::ReadOnly);
    let spec = tools
        .iter()
        .find(|tool| tool.name == "library.query_collection")
        .expect("library.query_collection");

    let unknown = validate(
        &spec.input_schema,
        &serde_json::json!({"bogus": true}),
    )
    .expect_err("unknown arguments must be rejected");
    assert!(unknown.contains("unknown argument"));

    let bad_column = validate(
        &spec.input_schema,
        &serde_json::json!({"order": [{"column": "volume"}]}),
    )
    .expect_err("unknown order column must be rejected");
    assert!(bad_column.contains("not one of the allowed choices"));
}

#[test]
fn collection_query_rejects_out_of_range_bounds() {
    let tools = tools_for(McpMode::ReadOnly);
    let spec = tools
        .iter()
        .find(|tool| tool.name == "library.query_collection")
        .expect("library.query_collection");

    let negative_offset = validate(&spec.input_schema, &serde_json::json!({"offset": -1}))
        .expect_err("negative offset must be rejected");
    assert!(negative_offset.contains("below minimum"));

    let zero_limit = validate(&spec.input_schema, &serde_json::json!({"limit": 0}))
        .expect_err("zero limit must be rejected");
    assert!(zero_limit.contains("below minimum"));

    let oversized_limit = validate(&spec.input_schema, &serde_json::json!({"limit": 5000}))
        .expect_err("oversized limit must be rejected");
    assert!(oversized_limit.contains("above maximum"));
}

#[test]
fn playlist_requires_a_playlist_id() {
    let tools = tools_for(McpMode::ReadOnly);
    let spec = tools
        .iter()
        .find(|tool| tool.name == "library.query_playlist")
        .expect("library.query_playlist");

    let missing = validate(&spec.input_schema, &serde_json::json!({}))
        .expect_err("playlist is required");
    assert!(missing.contains("playlist"));

    let wrong_type = validate(&spec.input_schema, &serde_json::json!({"playlist": "x"}))
        .expect_err("playlist must be an integer");
    assert!(wrong_type.contains("integer"));
}

#[test]
fn playlist_accepts_a_page_with_search() {
    let tools = tools_for(McpMode::ReadOnly);
    let spec = tools
        .iter()
        .find(|tool| tool.name == "library.query_playlist")
        .expect("library.query_playlist");
    let args = serde_json::json!({"playlist": 3, "search": "run", "offset": 0, "limit": 25});
    assert!(validate(&spec.input_schema, &args).is_ok());
}
