//! MCP integration: control mode — tools/call runs mutating commands and the destructive gate applies.

#![allow(clippy::expect_used)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn engine_bin() -> PathBuf {
    PathBuf::from(std::env::var("CARGO_BIN_EXE_dj-engine").expect("binary path"))
}

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("dj-mcp-control-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_config(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("config.toml");
    std::fs::write(&path, text).expect("write config");
    path
}

const PORT_BASE: u16 = 18911;

fn spawn(config: &Path, socket: &Path) -> Child {
    Command::new(engine_bin())
        .arg("--null-sink")
        .arg("--socket")
        .arg(socket)
        .arg("--config")
        .arg(config)
        .env("HAULER_IDLE_EXIT_MS", "0")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("engine spawned")
}

struct EngineGuard {
    child: Option<Child>,
    socket: PathBuf,
}

impl EngineGuard {
    fn new(child: Child, socket: PathBuf) -> Self {
        Self {
            child: Some(child),
            socket,
        }
    }
}

impl Drop for EngineGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = Command::new(engine_bin())
                .arg("--socket")
                .arg(&self.socket)
                .arg("--stop")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .output();
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn wait_for(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if condition() {
            return;
        }
        if Instant::now() > deadline {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_port(port: u16) {
    wait_for(&format!("the MCP port {port} to open"), || {
        TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
}

/// Decode the body of an HTTP response. tiny_http chunk-encodes bodies over the 32 KiB default
/// threshold, so a hand-rolled client that treats the framing bytes as JSON sees garbage.
fn decode_body(response: &str) -> String {
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or(("", ""));
    let chunked = head.lines().any(|line| {
        line.to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
    });
    if !chunked {
        return body.to_owned();
    }
    let mut text = Vec::new();
    let mut rest = body.as_bytes();
    while let Some(relative) = rest.windows(2).position(|window| window == b"\r\n") {
        let size_line = &rest[..relative];
        let size = std::str::from_utf8(size_line)
            .ok()
            .and_then(|line| usize::from_str_radix(line.trim(), 16).ok())
            .unwrap_or(0);
        rest = &rest[relative + 2..];
        if size == 0 {
            break;
        }
        if rest.len() < size + 2 {
            break;
        }
        text.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
    String::from_utf8_lossy(&text).into_owned()
}

fn post(port: u16, body: &str) -> (u16, serde_json::Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    let status: u16 = response
        .split_whitespace()
        .nth(1)
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    let body_text = decode_body(&response);
    let json = serde_json::from_str(&body_text)
        .unwrap_or_else(|error| panic!("response is not JSON: {error}; body: {body_text}"));
    (status, json)
}

fn mcp_body(method: &str, params: serde_json::Value) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string()
}

fn start_control_server(test: &str, port: u16, extra_config: &str) -> (EngineGuard, u16) {
    let dir = temp_dir(test);
    let config = write_config(
        &dir,
        &format!("[mcp]\nmode = \"control\"\nbind = \"127.0.0.1\"\nport = {port}\n{extra_config}"),
    );
    let socket = dir.join("engine.sock");
    let _ = std::fs::remove_file(&socket);
    let child = spawn(&config, &socket);
    let guard = EngineGuard::new(child, socket);
    wait_port(port);
    (guard, port)
}

#[test]
fn control_mode_lists_mutating_and_destructive_tools() {
    let (_guard, port) = start_control_server("list", PORT_BASE, "");

    let (status, json) = post(port, &mcp_body("tools/list", serde_json::json!({})));
    assert_eq!(status, 200, "tools/list: {json}");
    let names: Vec<&str> = json["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();

    assert!(
        names.contains(&"deck.play"),
        "control tools must be listed: {names:?}"
    );
    assert!(names.contains(&"mixer.channel_gain"));
    assert!(names.contains(&"deck.cue_meta"));
    assert!(names.contains(&"state.audit"));

    // Every tool carries a schema and the read-only ones advertise readOnlyHint.
    let state = json["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "state.get")
        .expect("state.get");
    assert_eq!(state["annotations"]["readOnlyHint"], true);
}

#[test]
fn a_mutating_tool_runs_and_is_audited() {
    let (_guard, port) = start_control_server("run", PORT_BASE + 1, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "mixer.crossfader", "arguments": { "position": 0.5 } }),
        ),
    );
    assert_eq!(status, 200, "tools/call: {json}");
    assert_eq!(json["result"]["isError"], false, "crossfader: {json}");
    let command_id = json["result"]["content"][0]["text"]
        .as_str()
        .expect("text")
        .to_owned();
    assert!(
        command_id.contains("command_id"),
        "the result names the command: {json}"
    );

    // The call must be in the journal.
    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://audit" }),
        ),
    );
    assert_eq!(status, 200);
    let text = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(
        text.contains("mixer.crossfader"),
        "the journal must carry the call: {text}"
    );
}

#[test]
fn a_destructive_tool_is_refused_by_default_and_audited() {
    let (_guard, port) = start_control_server("refusal", PORT_BASE + 2, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "deck.cue_meta",
                "arguments": { "deck": "a", "slot": 0, "label": "intro" }
            }),
        ),
    );
    assert_eq!(
        status, 400,
        "a disabled destructive group must refuse: {json}"
    );
    let message = json["error"]["message"].as_str().expect("message");
    assert!(
        message.contains("deck_metadata"),
        "the error names the group: {message}"
    );

    // The refusal is written into the journal.
    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://audit" }),
        ),
    );
    assert_eq!(status, 200);
    let text = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(
        text.contains("deck_metadata"),
        "the journal must carry the refusal: {text}"
    );
}

#[test]
fn an_enabled_destructive_group_runs_the_tool() {
    let (_guard, port) = start_control_server(
        "enabled",
        PORT_BASE + 3,
        "[mcp.destructive]\ndeck_metadata = true\n",
    );

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "deck.cue_meta",
                "arguments": { "deck": "a", "slot": 0, "label": "intro" }
            }),
        ),
    );
    assert_eq!(status, 200, "an enabled group must run the tool: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "the tool must not error: {json}"
    );
}

// --- The destructive groups, one per group: refusal by default, then enablement and isolation.
//
// The gate is the whole point: a disabled group must refuse its tool before anything reaches the
// engine (and the journal must carry the refusal), and an enabled group must let its own tool run
// without opening another group. The enabled calls run against a private data folder
// (XDG_DATA_HOME = temp), so nothing touches the user's index, mirror or model store.

/// Spawn the control server with the engine seeing a private data folder.
fn start_control_server_in_temp_store(
    test: &str,
    port: u16,
    extra_config: &str,
) -> (EngineGuard, u16) {
    let dir = temp_dir(test);
    let store = dir.join("store");
    std::fs::create_dir_all(&store).expect("store dir");
    let config = write_config(
        &dir,
        &format!("[mcp]\nmode = \"control\"\nbind = \"127.0.0.1\"\nport = {port}\n{extra_config}"),
    );
    let socket = dir.join("engine.sock");
    let _ = std::fs::remove_file(&socket);
    let child = Command::new(engine_bin())
        .arg("--null-sink")
        .arg("--socket")
        .arg(&socket)
        .arg("--config")
        .arg(&config)
        .env("HAULER_IDLE_EXIT_MS", "0")
        .env("XDG_DATA_HOME", &store)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("engine spawned");
    let guard = EngineGuard::new(child, socket);
    wait_port(port);
    (guard, port)
}

fn call_tool(port: u16, name: &str, args: serde_json::Value) -> (u16, serde_json::Value) {
    post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": name, "arguments": args }),
        ),
    )
}

/// Assert that a tool from a disabled group is refused before anything reaches the engine: a 400
/// whose message names the group, and a journal entry that carries the same refusal.
fn assert_refused_by_group(
    port: u16,
    name: &str,
    args: serde_json::Value,
    group: &str,
) -> (u16, serde_json::Value) {
    let (status, json) = call_tool(port, name, args);
    assert_eq!(status, 400, "a disabled group must refuse: {json}");
    let message = json["error"]["message"].as_str().expect("message");
    assert!(
        message.contains(group),
        "the error must name the group: {message}"
    );
    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://audit" }),
        ),
    );
    assert_eq!(status, 200);
    let text = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(
        text.contains(group),
        "the journal must carry the refusal: {text}"
    );
    (status, json)
}

#[test]
fn the_import_group_is_refused_by_default() {
    let (_guard, port) = start_control_server("ref-import", PORT_BASE + 30, "");
    assert_refused_by_group(
        port,
        "library.rescan",
        serde_json::json!({ "roots": ["/tmp"] }),
        "import",
    );
}

#[test]
fn the_analysis_group_is_refused_by_default() {
    let (_guard, port) = start_control_server("ref-analysis", PORT_BASE + 31, "");
    assert_refused_by_group(
        port,
        "library.edit_grid",
        serde_json::json!({ "deck": "a", "path": "/tmp/none.wav", "edit": { "shift_frames": 0 } }),
        "analysis",
    );
}

#[test]
fn the_playlists_group_is_refused_by_default() {
    let (_guard, port) = start_control_server("ref-playlists", PORT_BASE + 32, "");
    assert_refused_by_group(
        port,
        "library.playlists",
        serde_json::json!({ "op": "delete", "playlist": 999 }),
        "playlists",
    );
}

#[test]
fn the_models_group_is_refused_by_default() {
    let (_guard, port) = start_control_server("ref-models", PORT_BASE + 33, "");
    assert_refused_by_group(
        port,
        "library.model",
        serde_json::json!({ "op": "delete", "variant": "small" }),
        "models",
    );
}

#[test]
fn an_enabled_import_group_runs_without_opening_another_one() {
    let (_guard, port) = start_control_server_in_temp_store(
        "on-import",
        PORT_BASE + 34,
        "[mcp.destructive]\nimport = true\n",
    );
    // A private, empty root: the walk finds nothing and touches nothing outside the temp store.
    let music = temp_dir("on-import").join("music");
    std::fs::create_dir_all(&music).expect("music root");
    let (status, json) = call_tool(
        port,
        "library.rescan",
        serde_json::json!({ "roots": [music] }),
    );
    assert_eq!(status, 200, "an enabled group must run: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "the tool must not error: {json}"
    );
    // Enablement is per group: another destructive tool stays refused.
    let (status, json) = call_tool(
        port,
        "library.model",
        serde_json::json!({ "op": "delete", "variant": "small" }),
    );
    assert_eq!(status, 400, "another group must stay refused: {json}");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("models"),
        "the refusal must name the models group: {json}"
    );
}

#[test]
fn an_enabled_analysis_group_runs_without_opening_another_one() {
    let (_guard, port) = start_control_server_in_temp_store(
        "on-analysis",
        PORT_BASE + 35,
        "[mcp.destructive]\nanalysis = true\n",
    );
    let (status, json) = call_tool(
        port,
        "library.edit_grid",
        serde_json::json!({ "deck": "a", "path": "/tmp/none.wav", "edit": { "shift_frames": 0 } }),
    );
    assert_eq!(status, 200, "an enabled group must run: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "the tool must not error: {json}"
    );
    // Enablement is per group: another destructive tool stays refused.
    let (status, json) = call_tool(
        port,
        "library.rescan",
        serde_json::json!({ "roots": ["/tmp"] }),
    );
    assert_eq!(status, 400, "another group must stay refused: {json}");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("import"),
        "the refusal must name the import group: {json}"
    );
}

#[test]
fn an_enabled_playlists_group_runs_without_opening_another_one() {
    let (_guard, port) = start_control_server_in_temp_store(
        "on-playlists",
        PORT_BASE + 36,
        "[mcp.destructive]\nplaylists = true\n",
    );
    // A playlist that cannot exist in a fresh private store: the delete is a safe no-op.
    let (status, json) = call_tool(
        port,
        "library.playlists",
        serde_json::json!({ "op": "delete", "playlist": 999 }),
    );
    assert_eq!(status, 200, "an enabled group must run: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "the tool must not error: {json}"
    );
    // Enablement is per group: another destructive tool stays refused.
    let (status, json) = call_tool(
        port,
        "deck.cue_meta",
        serde_json::json!({ "deck": "a", "slot": 0, "label": "intro" }),
    );
    assert_eq!(status, 400, "another group must stay refused: {json}");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("deck_metadata"),
        "the refusal must name the deck_metadata group: {json}"
    );
}

#[test]
fn an_enabled_models_group_runs_without_opening_another_one() {
    let (_guard, port) = start_control_server_in_temp_store(
        "on-models",
        PORT_BASE + 37,
        "[mcp.destructive]\nmodels = true\n",
    );
    // The engine acknowledges the model command at once; the async removal touches only the
    // private store. The gate is what this test asserts.
    let (status, json) = call_tool(
        port,
        "library.model",
        serde_json::json!({ "op": "delete", "variant": "small" }),
    );
    assert_eq!(status, 200, "an enabled group must run: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "the tool must not error: {json}"
    );
    // Enablement is per group: another destructive tool stays refused.
    let (status, json) = call_tool(
        port,
        "library.rescan",
        serde_json::json!({ "roots": ["/tmp"] }),
    );
    assert_eq!(status, 400, "another group must stay refused: {json}");
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("import"),
        "the refusal must name the import group: {json}"
    );
}

#[test]
fn invalid_arguments_are_refused_before_the_command_is_sent() {
    let (_guard, port) = start_control_server("invalid", PORT_BASE + 4, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "deck.play",
                "arguments": { "deck": "a", "enabled": "yes" }
            }),
        ),
    );
    assert_eq!(status, 400);
    assert_eq!(json["error"]["code"], -32602);
}

#[test]
fn ui_grid_modes_runs_and_is_audited() {
    let (_guard, port) = start_control_server("grid-modes", PORT_BASE + 5, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "ui.grid_modes",
                "arguments": { "snap": true, "quantize": false }
            }),
        ),
    );
    assert_eq!(status, 200, "tools/call: {json}");
    assert_eq!(json["result"]["isError"], false, "grid modes: {json}");

    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://audit" }),
        ),
    );
    assert_eq!(status, 200);
    let text = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(
        text.contains("ui.grid_modes"),
        "the journal must carry the call: {text}"
    );
}

#[test]
fn a_safe_deck_tool_runs() {
    let (_guard, port) = start_control_server("deck-loop", PORT_BASE + 6, "");

    // An empty object clears the loop: no frame bounds needed.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "deck.loop", "arguments": { "deck": "a" } }),
        ),
    );
    assert_eq!(status, 200, "tools/call: {json}");
    let is_error = json["result"]["isError"].as_bool().unwrap_or(true);
    assert!(!is_error, "clearing the loop must not error: {json}");
}

#[test]
fn the_library_tracks_resource_answers() {
    let (_guard, port) = start_control_server("tracks", PORT_BASE + 7, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://library/tracks" }),
        ),
    );
    assert_eq!(status, 200, "resources/read: {json}");
    let text = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(
        text.contains("rows"),
        "the resource must answer a page: {text}"
    );
}

#[test]
fn the_library_genres_resource_answers() {
    let (_guard, port) = start_control_server("genres", PORT_BASE + 8, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://library/genres" }),
        ),
    );
    assert_eq!(status, 200, "resources/read: {json}");
    let text = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(
        text.contains("genres"),
        "the resource must answer a histogram: {text}"
    );
}

#[test]
fn the_playlist_tree_resource_answers() {
    let (_guard, port) = start_control_server("tree", PORT_BASE + 9, "");

    // A snapshot may lag the port opening; give the tree a moment.
    let mut json = serde_json::Value::Null;
    for _ in 0..30 {
        let (status, response) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://library/playlists" }),
            ),
        );
        if status == 200 {
            json = response;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        json["result"]["contents"][0]["text"]
            .as_str()
            .map(|s| !s.is_empty()),
        Some(true),
        "resources/read: {json}"
    );
    let text = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("folders"), "the tree must answer: {text}");
}

#[test]
fn a_library_automix_stop_runs() {
    let (_guard, port) = start_control_server("automix-stop", PORT_BASE + 10, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "library.automix", "arguments": { "op": "stop" } }),
        ),
    );
    assert_eq!(status, 200, "tools/call: {json}");
    assert_eq!(json["result"]["isError"], false, "automix stop: {json}");
}

// --- Scripts: the engine-side scheduler, driven through the MCP surface.

const FIXTURE: &str = "../../crates/dj-codec/tests/fixtures/audio/drums-8s-48000.wav";

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE)
}

/// Read one script (or the list); `None` when the resource is not answerable yet.
fn scripts_text(port: u16, id: Option<&str>) -> Option<String> {
    let uri = match id {
        Some(id) => format!("hauler://scripts/{id}"),
        None => "hauler://scripts".to_owned(),
    };
    let (status, json) = post(
        port,
        &mcp_body("resources/read", serde_json::json!({ "uri": uri })),
    );
    if status != 200 {
        eprintln!("resources/read {uri}: {json}");
        return None;
    }
    json["result"]["contents"][0]["text"]
        .as_str()
        .map(|text| text.to_owned())
}

fn script_state(port: u16, id: &str) -> Option<(String, usize, String)> {
    let text = scripts_text(port, Some(id))?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let script = &json["script"];
    let phase = script["phase"].as_str().unwrap_or("?").to_owned();
    let fired = script["fired"].as_u64().unwrap_or(u64::MAX) as usize;
    Some((
        script["id"].as_str().unwrap_or("?").to_owned(),
        fired,
        phase,
    ))
}

#[test]
fn scripts_load_and_start_fire_through_the_mcp_surface() {
    let (_guard, port) = start_control_server_in_temp_store("scripts-flow", PORT_BASE + 20, "");

    // Load a real track into deck A; the script fires against a live, attached deck.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "library.load",
                "arguments": { "deck": "a", "path": fixture_path().display().to_string() }
            }),
        ),
    );
    assert_eq!(status, 200, "library.load: {json}");
    assert_eq!(json["result"]["isError"], false, "library.load: {json}");

    // Wait for the deck to report Ready.
    wait_for("deck a to become Ready", || {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://decks/a" }),
            ),
        );
        status == 200
            && json["result"]["contents"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Ready"))
    });

    // Start the deck: the script fires through the ordinary submission path.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "deck.play", "arguments": { "deck": "a", "enabled": true } }),
        ),
    );
    assert_eq!(status, 200, "deck.play: {json}");

    // Load the script: a now event firing the deck's play press.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"intro","name":"Intro","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "script.load: {json}");
    assert_eq!(json["result"]["isError"], false, "script.load: {json}");

    // Start it.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "script.start", "arguments": { "id": "intro" } }),
        ),
    );
    assert_eq!(status, 200, "script.start: {json}");
    assert_eq!(json["result"]["isError"], false, "script.start: {json}");

    // The now event fires on the first scheduler wake: the script is Done with one fired event.
    wait_for("the script to fire", || {
        script_state(port, "intro").is_some_and(|(_id, fired, phase)| fired == 1 && phase == "done")
    });

    // The whole script state is visible at the list resource too.
    let list = scripts_text(port, None).expect("the scripts resource answers");
    assert!(
        list.contains("\"intro\""),
        "the list carries the script: {list}"
    );

    // The journal carries the calls.
    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://audit" }),
        ),
    );
    assert_eq!(status, 200);
    let audit = json["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert!(
        audit.contains("script.load"),
        "the journal carries script.load: {audit}"
    );
    assert!(
        audit.contains("script.start"),
        "the journal carries script.start: {audit}"
    );
}

#[test]
fn a_script_with_multiple_destructive_command_groups_requires_every_group() {
    let (_guard, port) = start_control_server_in_temp_store(
        "scripts-multiple-gates",
        PORT_BASE + 38,
        "[mcp.destructive]\ndeck_metadata = true\n",
    );

    let (status, json) = call_tool(
        port,
        "script.load",
        serde_json::json!({
            "json": r#"{"id":"multiple-gates","name":"Multiple Gates","deck":"A","events":[{"at":{"type":"now"},"commands":[{"SetPadLoop":{"deck":"A","slot":1}},{"Playlists":{"op":{"Delete":{"playlist":9}}}}]}]}"#
        }),
    );
    assert_eq!(
        status, 400,
        "the closed playlists group must refuse the script: {json}"
    );
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("playlists"),
        "all command groups must be checked, not just the first: {json}"
    );
}

#[test]
fn a_script_with_a_destructive_action_is_refused_by_default() {
    let (_guard, port) = start_control_server_in_temp_store("scripts-gate", PORT_BASE + 21, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"danger","name":"Danger","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.pad_loop_1"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 400, "a destructive script must be refused: {json}");
    let message = json["error"]["message"].as_str().expect("message");
    assert!(
        message.contains("deck_metadata"),
        "the refusal names the group: {message}"
    );

    // A non-destructive script loads fine.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"safe","name":"Safe","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "a safe script must load: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "a safe script must load: {json}"
    );
}

#[test]
fn script_commands_use_the_same_router_as_direct_mcp_calls() {
    let (_guard, port) =
        start_control_server_in_temp_store("scripts-route-commands", PORT_BASE + 39, "");

    let (status, json) = call_tool(
        port,
        "library.load",
        serde_json::json!({ "deck": "a", "path": fixture_path().display().to_string() }),
    );
    assert_eq!(status, 200, "library.load: {json}");
    wait_for("deck a to become Ready", || {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://decks/a" }),
            ),
        );
        status == 200
            && json["result"]["contents"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Ready"))
    });

    let (status, json) = call_tool(
        port,
        "script.load",
        serde_json::json!({
            "json": r#"{"id":"route-check","name":"Route check","deck":"A","events":[{"at":{"type":"now"},"commands":[{"BrowserShow":{"open":false}},{"SetCrossfader":{"position":0.75}}]}]}"#
        }),
    );
    assert_eq!(status, 200, "script.load: {json}");
    let (status, json) = call_tool(
        port,
        "script.start",
        serde_json::json!({ "id": "route-check" }),
    );
    assert_eq!(status, 200, "script.start: {json}");

    wait_for("script commands to reach their normal routes", || {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://state" }),
            ),
        );
        let Some(text) = json["result"]["contents"][0]["text"].as_str() else {
            return false;
        };
        let Ok(snapshot) = serde_json::from_str::<serde_json::Value>(text) else {
            return false;
        };
        status == 200 && snapshot["browser"]["open"] == false && snapshot["crossfader"] == 0.75
    });
}

#[test]
fn scripts_stop_cancels_the_rest() {
    let (_guard, port) = start_control_server_in_temp_store("scripts-stop", PORT_BASE + 22, "");

    // Load a real track into deck A and play it; the script fires against a live deck.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "library.load",
                "arguments": { "deck": "a", "path": fixture_path().display().to_string() }
            }),
        ),
    );
    assert_eq!(status, 200, "library.load: {json}");
    wait_for("deck a to become Ready", || {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://decks/a" }),
            ),
        );
        status == 200
            && json["result"]["contents"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Ready"))
    });
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "deck.play", "arguments": { "deck": "a", "enabled": true } }),
        ),
    );
    assert_eq!(status, 200, "deck.play: {json}");

    // A script with two events; the second is far in the future and must not fire.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"two","name":"Two","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]},{"at":{"type":"at_frame","frame":1000000},"do":["deck_a.play"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "script.load: {json}");
    assert_eq!(json["result"]["isError"], false, "script.load: {json}");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "script.start", "arguments": { "id": "two" } }),
        ),
    );
    assert_eq!(status, 200, "script.start: {json}");
    assert_eq!(json["result"]["isError"], false, "script.start: {json}");

    // Stop it: the state is visible as stopped.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "script.stop", "arguments": { "id": "two" } }),
        ),
    );
    assert_eq!(status, 200, "script.stop: {json}");

    // The final state is stopped; the second event never fired.
    wait_for("the stopped state to be visible", || {
        script_state(port, "two").is_some_and(|(_id, _fired, phase)| phase == "stopped")
    });
}

#[test]
fn a_full_script_registry_refuses_the_new_script() {
    // The engine holds a handful of script tables, not a program: once it is full, a new load is a
    // refusal that names the cap, not a silent overwrite of the oldest script.
    let (_guard, port) = start_control_server_in_temp_store("scripts-full", PORT_BASE + 23, "");

    for index in 0..32 {
        let (status, json) = post(
            port,
            &mcp_body(
                "tools/call",
                serde_json::json!({
                    "name": "script.load",
                    "arguments": {
                        "json": format!(
                            r#"{{"id":"s{index}","name":"S{index}","deck":"A","events":[{{"at":{{"type":"now"}},"do":["deck_a.play"]}}]}}"#
                        )
                    }
                }),
            ),
        );
        assert_eq!(status, 200, "script load {index}: {json}");
        assert_eq!(
            json["result"]["isError"], false,
            "script load {index}: {json}"
        );
    }

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"over","name":"Over","deck":"A","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "the over-limit load is answered: {json}");
    let is_error = json["result"]["isError"].as_bool().unwrap_or(false);
    assert!(is_error, "the over-limit load must be refused: {json}");

    // The 32 scripts are still there and the refused one is not. The snapshot lags the loads
    // by one publication, so wait for the list to catch up.
    wait_for("the snapshot to carry the 32 scripts", || {
        scripts_text(port, None).is_some_and(|text| text.matches("\"id\":").count() == 32)
    });
    let text = scripts_text(port, None).expect("the scripts resource answers");
    assert!(
        !text.contains("\"over\""),
        "the refused script is not listed: {text}"
    );
}

// --- Persistence: scripts survive a restart (temp store).

/// The store the scripts live in, inside the private data folder.
fn store_dir(test: &str) -> PathBuf {
    temp_dir(test)
        .join("store")
        .join("hauler-dj")
        .join("scripts")
}

/// Like `start_control_server_in_temp_store`, but the caller owns the directory: the restart
/// test spawns a second engine against the same store.
fn start_engine_in_store(
    _test: &str,
    port: u16,
    dir: &Path,
    store: &Path,
    extra_config: &str,
) -> (EngineGuard, u16) {
    let config = write_config(
        dir,
        &format!("[mcp]\nmode = \"control\"\nbind = \"127.0.0.1\"\nport = {port}\n{extra_config}"),
    );
    let socket = dir.join("engine.sock");
    let _ = std::fs::remove_file(&socket);
    let child = Command::new(engine_bin())
        .arg("--null-sink")
        .arg("--socket")
        .arg(&socket)
        .arg("--config")
        .arg(&config)
        .env("HAULER_IDLE_EXIT_MS", "0")
        .env("XDG_DATA_HOME", store)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("engine spawned");
    let guard = EngineGuard::new(child, socket);
    wait_port(port);
    (guard, port)
}

#[test]
fn a_script_persists_and_leaves_the_store_on_remove() {
    let dir = temp_dir("persist-remove");
    let store = dir.join("store");
    let (_guard, port) = start_engine_in_store("persist-remove", PORT_BASE + 25, &dir, &store, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"persist","name":"Persist","kind":"global","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "script.load: {json}");
    assert_eq!(json["result"]["isError"], false, "script.load: {json}");

    let file = store_dir("persist-remove").join("persist.json");
    assert!(file.exists(), "the load must leave a file: {file:?}");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.remove",
                "arguments": { "id": "persist" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.remove: {json}");
    assert_eq!(json["result"]["isError"], false, "script.remove: {json}");
    assert!(
        !file.exists(),
        "the remove must take the file with it: {file:?}"
    );
}

#[test]
fn a_script_survives_a_restart() {
    let dir = temp_dir("restart");
    let store = dir.join("store");

    // First engine: load the script, then let go of the store.
    {
        let (guard, port) = start_engine_in_store("restart", PORT_BASE + 26, &dir, &store, "");
        let (status, json) = post(
            port,
            &mcp_body(
                "tools/call",
                serde_json::json!({
                    "name": "script.load",
                    "arguments": {
                        "json": r#"{"id":"reborn","name":"Reborn","kind":"global","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#
                    }
                }),
            ),
        );
        assert_eq!(status, 200, "script.load: {json}");
        assert_eq!(json["result"]["isError"], false, "script.load: {json}");
        drop(guard);
    }

    // Second engine, same store: the script comes back as Loaded — the owner still has to start it.
    let (_guard, port) = start_engine_in_store("restart-2", PORT_BASE + 27, &dir, &store, "");
    wait_for("the script to be listed after the restart", || {
        script_state(port, "reborn").is_some_and(|(_id, _fired, phase)| phase == "loaded")
    });

    // The agent can read the definition it created back — without keeping the JSON in its own head.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.get",
                "arguments": { "id": "reborn" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.get after restart: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "script.get after restart: {json}"
    );
    let text = json["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    let envelope: serde_json::Value =
        serde_json::from_str(text).expect("the script.get answer is JSON");
    assert_eq!(
        envelope["script"]["id"], "reborn",
        "script.get after restart: {json}"
    );
    assert_eq!(
        envelope["script"]["kind"], "global",
        "script.get after restart: {json}"
    );
}

// --- The two kinds of scripts: global (any composition) and linked (one composition).

fn fixture_fingerprint() -> String {
    let path = fixture_path();
    let fp = dj_library::fingerprint::of_path(&path).expect("fingerprint of the fixture");
    fp.key()
}

#[test]
fn a_global_script_needs_a_deck_and_fires_on_the_deck_it_is_started_with() {
    let (_guard, port) = start_control_server_in_temp_store("global-script", PORT_BASE + 28, "");

    // Load the fixture into deck A and start the deck.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "library.load",
                "arguments": { "deck": "a", "path": fixture_path().display().to_string() }
            }),
        ),
    );
    assert_eq!(status, 200, "library.load: {json}");
    assert_eq!(json["result"]["isError"], false, "library.load: {json}");
    wait_for("deck a to become Ready", || {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://decks/a" }),
            ),
        );
        status == 200
            && json["result"]["contents"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Ready"))
    });

    // A global script carries no deck of its own.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"global","name":"Global","kind":"global","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "script.load: {json}");
    assert_eq!(json["result"]["isError"], false, "script.load: {json}");

    // Without a deck the start is refused.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({ "name": "script.start", "arguments": { "id": "global" } }),
        ),
    );
    assert_eq!(status, 200, "script.start: {json}");
    assert_eq!(
        json["result"]["isError"], true,
        "a global script without a deck must be refused: {json}"
    );

    // With a deck the script fires on it.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.start",
                "arguments": { "id": "global", "deck": "a" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.start: {json}");
    assert_eq!(json["result"]["isError"], false, "script.start: {json}");
    wait_for("the global script to fire", || {
        script_state(port, "global")
            .is_some_and(|(_id, fired, phase)| fired == 1 && phase == "done")
    });
}

#[test]
fn a_linked_script_starts_only_on_the_deck_holding_its_track() {
    let (_guard, port) = start_control_server_in_temp_store("linked-script", PORT_BASE + 29, "");

    // Load the fixture into deck A.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "library.load",
                "arguments": { "deck": "a", "path": fixture_path().display().to_string() }
            }),
        ),
    );
    assert_eq!(status, 200, "library.load: {json}");
    wait_for("deck a to become Ready", || {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://decks/a" }),
            ),
        );
        status == 200
            && json["result"]["contents"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Ready"))
    });

    // The linked script binds to the fixture's fingerprint.
    let key = fixture_fingerprint();
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": format!(
                        r#"{{"id":"linked","name":"Linked","kind":"linked","binding":{{"fingerprint":"{key}"}},"events":[{{"at":{{"type":"now"}},"do":["deck_a.play"]}}]}}"#
                    )
                }
            }),
        ),
    );
    assert_eq!(status, 200, "script.load: {json}");
    assert_eq!(json["result"]["isError"], false, "script.load: {json}");

    // Deck B holds nothing bound to the fixture: the start is refused.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.start",
                "arguments": { "id": "linked", "deck": "b" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.start on deck b: {json}");
    assert_eq!(
        json["result"]["isError"], true,
        "a deck that does not hold the track must refuse the start: {json}"
    );

    // Deck A holds the track: the start is accepted.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.start",
                "arguments": { "id": "linked", "deck": "a" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.start on deck a: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "script.start on deck a: {json}"
    );
    wait_for("the linked script to fire", || {
        script_state(port, "linked")
            .is_some_and(|(_id, fired, phase)| fired == 1 && phase == "done")
    });
}

// --- Full control: read back the definition, then re-run a finished script.

#[test]
fn a_script_definition_can_be_read_back() {
    let (_guard, port) = start_control_server_in_temp_store("script-get", PORT_BASE + 30, "");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"read-back","name":"Read Back","kind":"global","events":[{"at":{"type":"now"},"commands":[{"SetChannelFader":{"deck":"A","position":0.25}},{"SetCrossfader":{"position":0.75}}]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "script.load: {json}");
    assert_eq!(json["result"]["isError"], false, "script.load: {json}");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.get",
                "arguments": { "id": "read-back" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.get: {json}");
    assert_eq!(json["result"]["isError"], false, "script.get: {json}");
    let text = json["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    let envelope: serde_json::Value =
        serde_json::from_str(text).expect("the script.get answer is JSON");
    let definition = &envelope["script"];
    assert_eq!(definition["id"], "read-back", "script.get: {json}");
    assert_eq!(definition["kind"], "global", "script.get: {json}");
    assert_eq!(
        definition["events"][0]["at"]["type"], "now",
        "script.get: {json}"
    );
    assert_eq!(
        definition["events"][0]["commands"],
        serde_json::json!([
            {"SetChannelFader": {"deck": "A", "position": 0.25}},
            {"SetCrossfader": {"position": 0.75}}
        ]),
        "script.get must preserve scheduled fader commands: {json}"
    );

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.get",
                "arguments": { "id": "no-such-script" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.get on an unknown id: {json}");
    assert_eq!(
        json["result"]["isError"], true,
        "an unknown id must be refused: {json}"
    );
}

#[test]
fn a_finished_script_can_be_reset_and_run_again() {
    let (_guard, port) = start_control_server_in_temp_store("script-reset", PORT_BASE + 31, "");

    // A real track into deck A, same as the ordinary flow.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "library.load",
                "arguments": { "deck": "a", "path": fixture_path().display().to_string() }
            }),
        ),
    );
    assert_eq!(status, 200, "library.load: {json}");
    assert_eq!(json["result"]["isError"], false, "library.load: {json}");
    wait_for("deck a to become Ready", || {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://decks/a" }),
            ),
        );
        status == 200
            && json["result"]["contents"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Ready"))
    });

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.load",
                "arguments": {
                    "json": r#"{"id":"rerun","name":"Rerun","kind":"global","events":[{"at":{"type":"now"},"do":["deck_a.play"]}]}"#
                }
            }),
        ),
    );
    assert_eq!(status, 200, "script.load: {json}");

    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.start",
                "arguments": { "id": "rerun", "deck": "a" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.start: {json}");
    assert_eq!(json["result"]["isError"], false, "script.start: {json}");
    wait_for("the script to finish", || {
        script_state(port, "rerun").is_some_and(|(_id, _fired, phase)| phase == "done")
    });

    // Reset: the script returns to Loaded with the counters cleared.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.reset",
                "arguments": { "id": "rerun" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.reset: {json}");
    assert_eq!(json["result"]["isError"], false, "script.reset: {json}");
    wait_for("the reset to show up in the state", || {
        script_state(port, "rerun")
            .is_some_and(|(_id, fired, phase)| fired == 0 && phase == "loaded")
    });

    // The same script runs again: same id, same definition, fresh counters.
    let (status, json) = post(
        port,
        &mcp_body(
            "tools/call",
            serde_json::json!({
                "name": "script.start",
                "arguments": { "id": "rerun", "deck": "a" }
            }),
        ),
    );
    assert_eq!(status, 200, "script.start after reset: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "script.start after reset: {json}"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut inner = 0;
    loop {
        let state = script_state(port, "rerun");
        inner += 1;
        if inner % 10 == 0 {
            eprintln!("poll {inner}: {state:?}");
        }
        if state
            .as_ref()
            .is_some_and(|(_id, fired, phase)| *fired == 1 && phase == "done")
        {
            break;
        }
        if std::time::Instant::now() > deadline {
            eprintln!("gave up: last poll {state:?}");
            panic!("timed out waiting for the script to fire again");
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[test]
fn the_collection_query_can_be_narrowed_to_locked_tracks() {
    let (_guard, port) = start_control_server_in_temp_store(
        "lock-query",
        PORT_BASE + 41,
        "[mcp.destructive]\nanalysis = true\n",
    );

    // A private copy: the lock writes beside the file, so the track must not live in the repo.
    let music = temp_dir("lock-query").join("music");
    std::fs::create_dir_all(&music).expect("music root");
    let track = music.join("drums-8s-48000.wav");
    std::fs::copy(fixture_path(), &track).expect("fixture copied");

    let (status, json) = call_tool(
        port,
        "library.set_analysis_lock",
        serde_json::json!({
            "deck": "a",
            "path": track.display().to_string(),
            "enabled": true
        }),
    );
    assert_eq!(status, 200, "set_analysis_lock: {json}");
    assert_eq!(
        json["result"]["isError"], false,
        "set_analysis_lock: {json}"
    );

    let (status, json) = call_tool(
        port,
        "library.query_collection",
        serde_json::json!({ "lock": true, "limit": 10 }),
    );
    assert_eq!(status, 200, "query lock=true: {json}");
    let text = json["result"]["content"][0]["text"]
        .as_str()
        .expect("query text");
    let answer: serde_json::Value = serde_json::from_str(text).expect("query answer json");
    let rows = answer["rows"].as_array().expect("rows array");
    assert!(
        rows.iter().any(|row| row["analysis_lock"] == true),
        "the locked track must come back: {text}"
    );

    let (status, json) = call_tool(
        port,
        "library.query_collection",
        serde_json::json!({ "lock": false, "limit": 10 }),
    );
    assert_eq!(status, 200, "query lock=false: {json}");
    let text = json["result"]["content"][0]["text"]
        .as_str()
        .expect("query text");
    let answer: serde_json::Value = serde_json::from_str(text).expect("query answer json");
    assert_eq!(
        answer["total"].as_u64(),
        Some(0),
        "nothing is unlocked: {text}"
    );
}
