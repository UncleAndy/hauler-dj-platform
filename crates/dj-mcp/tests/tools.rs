//! The registry: what the server advertises and what it accepts.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use dj_config::McpMode;
use dj_mcp::tools::tools_for;
use dj_mcp::validate::validate;

#[test]
fn the_five_read_only_tools_are_offered_sorted() {
    let tools = tools_for(McpMode::ReadOnly);
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "engine.get",
            "library.query_collection",
            "library.query_playlist",
            "state.audit",
            "state.get",
        ]
    );
    for tool in &tools {
        assert!(
            tool.read_only,
            "every read-only tool must be marked read-only"
        );
        assert!(tool.annotations.get("readOnlyHint").is_some());
        assert!(tool.destructive_group.is_none());
    }
}

#[test]
fn read_only_mode_offers_only_read_only_tools() {
    for mode in [McpMode::Off, McpMode::ReadOnly] {
        let tools = tools_for(mode);
        assert!(tools.iter().all(|tool| tool.read_only));
    }
}

#[test]
fn control_mode_offers_read_only_plus_control_tools() {
    let control = tools_for(McpMode::Control);
    let read_only = tools_for(McpMode::ReadOnly);
    let control_names: Vec<&str> = control.iter().map(|tool| tool.name.as_str()).collect();
    for tool in &read_only {
        assert!(control_names.contains(&tool.name.as_str()));
    }
    let control_count = control.len() - read_only.len();
    assert!(control_count > 30, "the control surface is large");
    // Every mutating tool is offered, and nothing read-only is duplicated.
    for tool in &control {
        assert!(
            !tool.read_only || read_only.iter().any(|r| r.name == tool.name),
            "read-only tool {} must not be listed twice",
            tool.name
        );
    }
}

#[test]
fn control_tools_match_the_destructive_group_table() {
    let control = tools_for(McpMode::Control);
    let grouped: Vec<(&str, &str)> = control
        .iter()
        .filter_map(|tool| {
            let group = tool.destructive_group?;
            Some((tool.name.as_str(), group))
        })
        .collect();
    let groups = ["import", "analysis", "deck_metadata", "models"];
    for group in groups {
        assert!(
            grouped.iter().any(|(_, name)| *name == group),
            "group {group} must have tools"
        );
    }
    // Safe tools carry no group.
    for tool in &control {
        if tool.name.starts_with("mixer.") || tool.name == "deck.play" {
            assert!(tool.destructive_group.is_none(), "{} is safe", tool.name);
        }
    }
}

#[test]
fn empty_argument_tools_accept_empty_objects() {
    let tools = tools_for(McpMode::ReadOnly);
    let state = tools
        .iter()
        .find(|tool| tool.name == "state.get")
        .expect("state.get");
    let engine = tools
        .iter()
        .find(|tool| tool.name == "engine.get")
        .expect("engine.get");
    assert!(validate(&state.input_schema, &serde_json::json!({})).is_ok());
    assert!(validate(&engine.input_schema, &serde_json::json!({})).is_ok());
}

#[test]
fn state_get_rejects_unexpected_arguments() {
    let tools = tools_for(McpMode::ReadOnly);
    let state = tools
        .iter()
        .find(|tool| tool.name == "state.get")
        .expect("state.get");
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

    let unknown = validate(&spec.input_schema, &serde_json::json!({"bogus": true}))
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

    let missing =
        validate(&spec.input_schema, &serde_json::json!({})).expect_err("playlist is required");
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

#[test]
fn new_deck_and_ui_tools_validate() {
    let tools = tools_for(McpMode::Control);

    let cue = tools
        .iter()
        .find(|tool| tool.name == "deck.cue")
        .expect("deck.cue");
    assert!(
        validate(
            &cue.input_schema,
            &serde_json::json!({"deck": "a", "action": "jump", "slot": 7})
        )
        .is_ok()
    );
    let out_of_range = validate(
        &cue.input_schema,
        &serde_json::json!({"deck": "a", "action": "jump", "slot": 8}),
    )
    .expect_err("a slot past the hotcue grid must be rejected");
    assert!(out_of_range.contains("above maximum"));

    let loop_ = tools
        .iter()
        .find(|tool| tool.name == "deck.loop")
        .expect("deck.loop");
    assert!(validate(&loop_.input_schema, &serde_json::json!({"deck": "b"})).is_ok());
    assert!(
        validate(
            &loop_.input_schema,
            &serde_json::json!({"deck": "b", "start": 0, "end": 100})
        )
        .is_ok()
    );
    let unknown_arg = validate(
        &loop_.input_schema,
        &serde_json::json!({"deck": "b", "bogus": true}),
    )
    .expect_err("unknown arguments must be rejected");
    assert!(unknown_arg.contains("unknown argument"));

    let tempo = tools
        .iter()
        .find(|tool| tool.name == "deck.tempo_ratio")
        .expect("deck.tempo_ratio");
    assert!(
        validate(
            &tempo.input_schema,
            &serde_json::json!({"deck": "a", "ratio": 1.5})
        )
        .is_ok()
    );
    let below_min = validate(
        &tempo.input_schema,
        &serde_json::json!({"deck": "a", "ratio": 0.01}),
    )
    .expect_err("a tempo ratio below the minimum must be rejected");
    assert!(below_min.contains("below minimum"));

    let grid = tools
        .iter()
        .find(|tool| tool.name == "ui.grid_modes")
        .expect("ui.grid_modes");
    assert!(
        validate(
            &grid.input_schema,
            &serde_json::json!({"snap": true, "quantize": true})
        )
        .is_ok()
    );
    let missing_one = validate(&grid.input_schema, &serde_json::json!({"snap": true}))
        .expect_err("both flags are required");
    assert!(missing_one.contains("quantize"));

    let action = tools
        .iter()
        .find(|tool| tool.name == "ui.action")
        .expect("ui.action");
    assert!(
        validate(
            &action.input_schema,
            &serde_json::json!({"name": "deck_a.play"})
        )
        .is_ok()
    );
    let no_name =
        validate(&action.input_schema, &serde_json::json!({})).expect_err("name is required");
    assert!(no_name.contains("name"));
}

#[test]
fn new_effect_tools_validate() {
    let tools = tools_for(McpMode::Control);

    let fx = tools
        .iter()
        .find(|tool| tool.name == "mixer.deck_fx")
        .expect("mixer.deck_fx");
    let good = serde_json::json!({
        "deck": "a",
        "patch": { "kind": "filter", "amount": 0.5, "enabled": true }
    });
    assert!(validate(&fx.input_schema, &good).is_ok());

    let bad_kind = validate(
        &fx.input_schema,
        &serde_json::json!({
            "deck": "a",
            "patch": { "kind": "nonsense", "amount": 0.5, "enabled": true }
        }),
    )
    .expect_err("an unknown effect kind must be rejected");
    assert!(bad_kind.contains("not one of the allowed choices"));

    let missing_enabled = validate(
        &fx.input_schema,
        &serde_json::json!({
            "deck": "a",
            "patch": { "kind": "filter", "amount": 0.5 }
        }),
    )
    .expect_err("enabled is required");
    assert!(missing_enabled.contains("enabled"));

    let slot = tools
        .iter()
        .find(|tool| tool.name == "mixer.section_slot")
        .expect("mixer.section_slot");
    let bad_section = validate(
        &slot.input_schema,
        &serde_json::json!({
            "section": 2,
            "slot": 0,
            "patch": { "kind": "echo", "amount": 0.0, "enabled": false }
        }),
    )
    .expect_err("section 2 does not exist");
    assert!(bad_section.contains("above maximum"));
}

#[test]
fn new_library_tools_validate() {
    let tools = tools_for(McpMode::Control);

    let load = tools
        .iter()
        .find(|tool| tool.name == "library.load")
        .expect("library.load");
    assert!(
        validate(
            &load.input_schema,
            &serde_json::json!({"deck": "c", "path": "/tmp/x"})
        )
        .is_ok()
    );
    let empty_path = validate(
        &load.input_schema,
        &serde_json::json!({"deck": "c", "path": ""}),
    )
    .expect_err("an empty path is refused");
    assert!(empty_path.contains("at least"));

    let stems = tools
        .iter()
        .find(|tool| tool.name == "library.stem_selection")
        .expect("library.stem_selection");
    assert!(
        validate(
            &stems.input_schema,
            &serde_json::json!({
                "deck": "a",
                "selection": [true, false, false, false]
            })
        )
        .is_ok()
    );

    let plan = tools
        .iter()
        .find(|tool| tool.name == "library.plan_playlist")
        .expect("library.plan_playlist");
    let good = serde_json::json!({
        "duration_min_seconds": 120.0,
        "duration_max_seconds": 600.0,
        "genres": ["house"],
        "energy_segments": [{ "duration_seconds": 180.0, "energy": 0.6 }],
        "start_fingerprint": "abc"
    });
    assert!(validate(&plan.input_schema, &good).is_ok());

    let bad_energy = validate(
        &plan.input_schema,
        &serde_json::json!({
            "duration_min_seconds": 60.0,
            "duration_max_seconds": 600.0,
            "energy_segments": [{ "duration_seconds": 180.0, "energy": 1.5 }]
        }),
    )
    .expect_err("energy above 1.0 must be rejected");
    assert!(bad_energy.contains("above maximum"));

    let automix = tools
        .iter()
        .find(|tool| tool.name == "library.automix")
        .expect("library.automix");
    assert!(validate(&automix.input_schema, &serde_json::json!({"op": "stop"})).is_ok());
    assert!(validate(&automix.input_schema, &serde_json::json!({
        "op": "start", "playlist": 1, "from": 0, "fade_seconds": 4.0, "beat_match": true, "beat_match_percent": 12.0
    })).is_ok());
    let bad_op = validate(&automix.input_schema, &serde_json::json!({"op": "rewind"}))
        .expect_err("an unknown op must be rejected");
    assert!(bad_op.contains("not one of the allowed choices"));

    let preview = tools
        .iter()
        .find(|tool| tool.name == "preview.play")
        .expect("preview.play");
    assert!(validate(&preview.input_schema, &serde_json::json!({"op": "stop"})).is_ok());
    assert!(
        validate(
            &preview.input_schema,
            &serde_json::json!({"op": "gain", "gain_db": -3.0})
        )
        .is_ok()
    );
}

#[test]
fn new_mutating_tools_carry_safe_annotations() {
    let tools = tools_for(McpMode::Control);
    for tool in &tools {
        if tool.name.starts_with("ui.")
            || tool.name.starts_with("preview.")
            || tool.name == "deck.cue"
        {
            assert!(!tool.read_only, "{} must not be read-only", tool.name);
            assert_eq!(
                tool.destructive_group, None,
                "{} must not be destructive",
                tool.name
            );
            assert_eq!(
                tool.annotations
                    .get("readOnlyHint")
                    .and_then(|value| value.as_bool()),
                Some(false),
                "{} must carry a false readOnlyHint",
                tool.name
            );
        }
    }
}
