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
    let body_text = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or("");
    let json = serde_json::from_str(body_text)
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
