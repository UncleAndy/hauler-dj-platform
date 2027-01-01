//! Protocol tests: the server answers correctly over HTTP for a fake engine.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use dj_config::{McpMode, McpSettings};
use dj_mcp::{McpServer, Resource, ToolSpec};

#[derive(Clone)]
struct FakeEngine {
    resources: Vec<Resource>,
    tools: Vec<ToolSpec>,
    generation: Arc<AtomicU64>,
}

impl FakeEngine {
    fn new() -> Self {
        Self::seeded(Arc::new(AtomicU64::new(0)))
    }

    fn with_generation(generation: Arc<AtomicU64>) -> Self {
        Self::seeded(generation)
    }

    fn seeded(generation: Arc<AtomicU64>) -> Self {
        let read_only = ToolSpec {
            name: "hauler.state.get".to_owned(),
            title: Some("Application state".to_owned()),
            description: Some("Current state".to_owned()),
            read_only: true,
            destructive_group: None,
            input_schema: serde_json::json!({ "type": "object" }),
            annotations: serde_json::json!({ "readOnlyHint": true }),
        };
        let query = ToolSpec {
            name: "hauler.collection.query".to_owned(),
            title: None,
            description: None,
            read_only: true,
            destructive_group: None,
            input_schema: serde_json::json!({
                "type": "object",
                "properties": { "offset": { "type": "integer" } },
                "additionalProperties": false,
            }),
            annotations: serde_json::json!({ "readOnlyHint": true }),
        };
        let mutating = ToolSpec {
            name: "hauler.deck.enter_sync".to_owned(),
            title: Some("Enter sync".to_owned()),
            description: Some("Set the deck's sync point".to_owned()),
            read_only: false,
            destructive_group: None,
            input_schema: serde_json::json!({ "type": "object" }),
            annotations: serde_json::json!({ "destructiveHint": true }),
        };
        Self {
            generation,
            resources: vec![
                Resource {
                    uri: "hauler://state".to_owned(),
                    name: "State".to_owned(),
                    mime_type: Some("application/json".to_owned()),
                    uri_template: None,
                },
                Resource {
                    uri: "hauler://mixer".to_owned(),
                    name: "Mixer".to_owned(),
                    mime_type: Some("application/json".to_owned()),
                    uri_template: None,
                },
            ],
            tools: vec![read_only, query, mutating],
        }
    }
}

impl dj_mcp::EnginePort for FakeEngine {
    fn snapshot_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn resources(&self) -> Vec<Resource> {
        let mut resources = self.resources.clone();
        resources.sort_by(|a, b| a.uri.cmp(&b.uri));
        resources
    }

    fn tools(&self, mode: McpMode) -> Vec<ToolSpec> {
        let mut tools: Vec<ToolSpec> = self
            .tools
            .iter()
            .filter(|tool| tool.read_only || matches!(mode, McpMode::Control))
            .cloned()
            .collect();
        tools.sort_by(|a, b| a.name.cmp(&b.name));
        tools
    }

    fn read_resource(&self, uri: &str) -> Result<serde_json::Value, dj_mcp::McpError> {
        match uri {
            "hauler://state" => Ok(serde_json::json!({ "is_playing": true, "bpm": 127.5 })),
            "hauler://mixer" => Ok(serde_json::json!({ "gain": 0.8 })),
            _ => Err(dj_mcp::McpError::bad_request(format!(
                "unknown resource '{uri}'"
            ))),
        }
    }

    fn call_tool(
        &self,
        name: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, dj_mcp::ToolError> {
        let _ = args;
        match name {
            "hauler.state.get" => Ok(serde_json::json!({ "is_playing": true })),
            "hauler.deck.enter_sync" => Ok(serde_json::json!({ "synced": true })),
            _ => Err(dj_mcp::ToolError::unknown_tool(name)),
        }
    }
}

fn settings(mode: McpMode) -> McpSettings {
    McpSettings {
        mode,
        bind: "127.0.0.1".to_owned(),
        port: 0,
        ..McpSettings::default()
    }
}

fn start(mode: McpMode) -> (dj_mcp::McpHandle, u16) {
    let engine = Arc::new(FakeEngine::new());
    let handle = McpServer::start(&settings(mode), engine, "test", Arc::new(|_| {}))
        .unwrap_or_else(|error| panic!("server failed to start: {error}"));
    let bound = handle.bound().to_owned();
    let port: u16 = bound
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok())
        .unwrap_or_else(|| panic!("bound {bound} has no port"));
    (handle, port)
}

fn post(port: u16, body: &str, headers: &[(&str, &str)]) -> (u16, serde_json::Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let mut request = String::from(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\n",
    );
    for (key, value) in headers {
        request.push_str(&format!("{key}: {value}\r\n"));
    }
    request.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    request.push_str(body);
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

fn request_json(method: &str, params: serde_json::Value) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string()
}

#[test]
fn discover_lists_capabilities() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json("server/discover", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 200);
    let result = json.get("result").expect("result");
    assert_eq!(result["serverInfo"]["name"], "hauler-mcp");
    assert_eq!(result["supportedVersions"][0], "2026-07-28");
    assert_eq!(result["capabilities"]["prompts"]["listChanged"], false);
    // The 2026-07-28 envelope is mandatory on server/discover.
    assert_eq!(result["cacheScope"], "private");
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["ttlMs"], 0);
}

#[test]
fn prompts_list_exposes_the_script_workflow_prompt_with_required_envelope() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json("prompts/list", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 200);
    let result = json.get("result").expect("result");
    let prompts = result["prompts"].as_array().expect("prompts");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["name"], "hauler_scripts_workflow");
    assert_eq!(prompts[0]["title"], "Hauler DJ script workflow");
    assert_eq!(result["cacheScope"], "private");
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["ttlMs"], 0);
}

#[test]
fn prompts_get_returns_the_detailed_script_workflow_guide() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json(
            "prompts/get",
            serde_json::json!({ "name": "hauler_scripts_workflow" }),
        ),
        &[],
    );
    assert_eq!(status, 200);
    let result = json.get("result").expect("result");
    assert_eq!(result["resultType"], "complete");
    let messages = result["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["content"]["type"], "text");
    let guide = messages[0]["content"]["text"].as_str().expect("guide text");
    for section in [
        "script.load",
        "script.start",
        "script.stop",
        "script.reset",
        "script.remove",
        "linked",
        "fingerprint",
        "hauler://scripts",
        "fired",
        "skipped",
        "failed",
        "not the action names inside `events[].do`",
        "beatjump_forward",
        "channel_fader_*",
        "library.analyze_track",
        "scheduler clears browser context",
    ] {
        assert!(guide.contains(section), "prompt is missing {section:?}");
    }
    assert!(guide.is_ascii(), "prompt should be written in English");
}

#[test]
fn prompts_get_rejects_an_unknown_prompt_name() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json("prompts/get", serde_json::json!({ "name": "missing" })),
        &[],
    );
    assert_eq!(status, 200);
    assert_eq!(json["error"]["code"], -32602);
}

#[test]
fn unknown_method_is_not_found() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json("bogus/method", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 200);
    assert_eq!(json["error"]["code"], -32601);
}

#[test]
fn notification_gets_202_no_body() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "tools/call",
        "params": { "name": "hauler.state.get" },
    })
    .to_string();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let mut request = String::from(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\n",
    );
    request.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    request.push_str(&body);
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    assert!(response.contains("202"), "expected 202, got: {response}");
    assert!(response.contains(""));
}

#[test]
fn bad_json_gets_400() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(port, "not json at all", &[]);
    assert_eq!(status, 400);
    assert_eq!(json["error"]["code"], -32700);
}

#[test]
fn non_post_is_refused() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .write_all(b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    assert!(response.contains(" 405"), "expected 405, got: {response}");
}

#[test]
fn wrong_origin_is_rejected_when_check_is_on() {
    let engine = Arc::new(FakeEngine::new());
    let mut config = settings(McpMode::ReadOnly);
    config.check_origin = true;
    config.allowed_origins = vec!["http://localhost:4319".to_owned()];
    let handle = McpServer::start(&config, engine, "test", Arc::new(|_| {})).unwrap();
    let bound = handle.bound().to_owned();
    let port: u16 = bound.rsplit(':').next().unwrap().parse().unwrap();
    let (status, json) = post(
        port,
        &request_json("server/discover", serde_json::json!({})),
        &[("Origin", "http://evil.example")],
    );
    assert_eq!(status, 403);
    assert_eq!(json["error"]["code"], -32002);
}

#[test]
fn missing_token_is_rejected_when_required() {
    let engine = Arc::new(FakeEngine::new());
    let mut config = settings(McpMode::ReadOnly);
    config.require_token = true;
    config.token = "s3cr3t-token-value".to_owned();
    let handle = McpServer::start(&config, engine, "test", Arc::new(|_| {})).unwrap();
    let bound = handle.bound().to_owned();
    let port: u16 = bound.rsplit(':').next().unwrap().parse().unwrap();
    let (status, json) = post(
        port,
        &request_json("server/discover", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 401);
    assert_eq!(json["error"]["code"], -32001);
}

#[test]
fn wrong_header_version_is_rejected() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, _json) = post(
        port,
        &request_json(
            "server/discover",
            serde_json::json!({ "_meta": { "protocolVersion": "2026-07-28" } }),
        ),
        &[("MCP-Protocol-Version", "2026-01-01")],
    );
    assert_eq!(status, 400);
}

#[test]
fn meta_beats_absent_header() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, _json) = post(
        port,
        &request_json(
            "server/discover",
            serde_json::json!({ "_meta": { "protocolVersion": "2026-01-01" } }),
        ),
        &[],
    );
    assert_eq!(status, 400);
}

#[test]
fn tools_list_in_readonly_mode_hides_mutating_tools() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json("tools/list", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 200);
    let tools = json["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"hauler.state.get"));
    assert!(!names.contains(&"hauler.deck.enter_sync"));
    // The 2026-07-28 envelope is mandatory on tools/list.
    assert_eq!(json["result"]["cacheScope"], "private");
    assert_eq!(json["result"]["resultType"], "complete");
    assert_eq!(json["result"]["ttlMs"], 0);
}

#[test]
fn tools_list_in_control_mode_offers_mutating_tools() {
    let (_handle, port) = start(McpMode::Control);
    let (_status, json) = post(
        port,
        &request_json("tools/list", serde_json::json!({})),
        &[],
    );
    let tools = json["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"hauler.deck.enter_sync"));
}

#[test]
fn resources_list_is_sorted() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json("resources/list", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 200);
    let resources = json["result"]["resources"].as_array().expect("resources");
    let uris: Vec<&str> = resources
        .iter()
        .map(|res| res["uri"].as_str().unwrap())
        .collect();
    assert_eq!(uris, vec!["hauler://mixer", "hauler://state"]);
    assert_eq!(json["result"]["cacheScope"], "private");
    assert_eq!(json["result"]["resultType"], "complete");
    assert_eq!(json["result"]["ttlMs"], 0);
}

#[test]
fn resource_read_round_trips() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json(
            "resources/read",
            serde_json::json!({ "uri": "hauler://state" }),
        ),
        &[],
    );
    assert_eq!(status, 200);
    let text = json["result"]["contents"][0]["text"].as_str().unwrap();
    let parsed: serde_json::Value = serde_json::from_str(text).expect("resource text is JSON");
    assert_eq!(parsed["is_playing"], true);
}

#[test]
fn resource_read_unknown_uri_is_rejected() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json(
            "resources/read",
            serde_json::json!({ "uri": "hauler://nope" }),
        ),
        &[],
    );
    assert_eq!(status, 400);
    assert_eq!(json["error"]["code"], -32600);
}

#[test]
fn tools_call_runs_a_mutating_tool_in_control_mode() {
    let (_handle, port) = start(McpMode::Control);
    let (status, json) = post(
        port,
        &request_json(
            "tools/call",
            serde_json::json!({ "name": "hauler.deck.enter_sync", "arguments": {} }),
        ),
        &[],
    );
    assert_eq!(status, 200);
    assert_eq!(json["result"]["isError"], false);
    assert_eq!(json["result"]["content"][0]["type"], "text");
    // 2026-07-28 envelope: every tools/call result carries the same three fields.
    assert_eq!(json["result"]["resultType"], "complete");
    assert_eq!(json["result"]["cacheScope"], "private");
    assert_eq!(json["result"]["ttlMs"], 0);
}

#[test]
fn tools_call_refuses_a_mutating_tool_in_readonly_mode() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let (status, json) = post(
        port,
        &request_json(
            "tools/call",
            serde_json::json!({ "name": "hauler.deck.enter_sync", "arguments": {} }),
        ),
        &[],
    );
    assert_eq!(status, 400);
    assert_eq!(json["error"]["code"], -32602);
}

#[test]
fn tools_call_refuses_an_unknown_tool() {
    let (_handle, port) = start(McpMode::Control);
    let (status, json) = post(
        port,
        &request_json(
            "tools/call",
            serde_json::json!({ "name": "hauler.does.not.exist", "arguments": {} }),
        ),
        &[],
    );
    assert_eq!(status, 400);
    assert_eq!(json["error"]["code"], -32602);
}

#[test]
fn off_mode_refuses_to_start() {
    let engine = Arc::new(FakeEngine::new());
    let mut config = settings(McpMode::Off);
    config.port = 0;
    let result = McpServer::start(&config, engine, "test", Arc::new(|_| {}));
    let error = match result {
        Ok(_) => panic!("server must not start in off mode"),
        Err(error) => error,
    };
    assert_eq!(error.http_status, 403);
}

#[test]
fn tools_list_respects_cursor() {
    let (_handle, port) = start(McpMode::Control);
    let (_status, json) = post(
        port,
        &request_json("tools/list", serde_json::json!({ "limit": 1 })),
        &[],
    );
    let tools = json["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 1);
    let next = json["result"]["nextCursor"].as_str().unwrap().to_owned();
    assert_eq!(next, "1");
}

/// Read the SSE stream until `needle` appears in the raw body or the timeout passes. Returns the
/// accumulated raw text (headers + chunked framing included — needles never straddle chunks).
fn sse_wait_for(stream: &mut TcpStream, needle: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    let mut raw = String::new();
    while Instant::now() < deadline {
        let mut chunk = [0u8; 1024];
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                raw.push_str(&String::from_utf8_lossy(&chunk[..n]));
                if raw.contains(needle) {
                    return raw;
                }
            }
            Err(_) => {
                if raw.contains(needle) {
                    return raw;
                }
                continue;
            }
        }
    }
    raw
}

#[test]
fn subscriptions_listen_acknowledges_then_streams_updates() {
    let generation = Arc::new(AtomicU64::new(0));
    let engine = Arc::new(FakeEngine::with_generation(generation.clone()));
    let handle = McpServer::start(
        &settings(McpMode::ReadOnly),
        engine,
        "test",
        Arc::new(|_| {}),
    )
    .unwrap_or_else(|error| panic!("server failed to start: {error}"));
    let bound = handle.bound().to_owned();
    let port: u16 = bound.rsplit_once(':').unwrap().1.parse().unwrap();

    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "subscriptions/listen",
        "params": {
            "notifications": {
                "resourceSubscriptions": ["hauler://state", "hauler://mixer", "hauler://unknown"]
            }
        }
    })
    .to_string();
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(request.as_bytes()).expect("write");

    let ack = sse_wait_for(
        &mut stream,
        "notifications/subscriptions/acknowledged",
        Duration::from_secs(5),
    );
    assert!(
        ack.contains("subscriptionId\":7"),
        "acknowledgment echoes the JSON-RPC id as the subscription id: {ack}"
    );
    assert!(
        ack.contains("hauler://state"),
        "honors hauler://state: {ack}"
    );
    assert!(
        ack.contains("hauler://mixer"),
        "honors hauler://mixer: {ack}"
    );
    assert!(
        !ack.contains("hauler://unknown"),
        "drops URIs the engine does not serve: {ack}"
    );

    generation.fetch_add(1, Ordering::SeqCst);
    let updates = sse_wait_for(
        &mut stream,
        "notifications/resources/updated",
        Duration::from_secs(5),
    );
    assert!(
        updates.contains("\"uri\":\"hauler://state\""),
        "updated event carries hauler://state: {updates}"
    );
    assert!(
        updates.contains("\"uri\":\"hauler://mixer\""),
        "updated event carries hauler://mixer: {updates}"
    );

    // On shutdown the stream ends gracefully with a completion result.
    drop(handle);
    let closure = sse_wait_for(&mut stream, "resultType", Duration::from_secs(5));
    assert!(
        closure.contains("resultType"),
        "graceful closure carries a completion result: {closure}"
    );
}

#[test]
fn subscriptions_listen_without_notifications_filter_is_rejected() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "subscriptions/listen",
        "params": {}
    })
    .to_string();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    assert!(response.contains(" 400"), "expected 400, got: {response}");
    assert!(
        response.contains("notifications"),
        "the error names the missing filter: {response}"
    );
}

#[test]
fn subscriptions_listen_rejects_a_malformed_subscriptions_array() {
    let (_handle, port) = start(McpMode::ReadOnly);
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "subscriptions/listen",
        "params": { "notifications": { "resourceSubscriptions": "hauler://state" } }
    })
    .to_string();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    assert!(response.contains(" 400"), "expected 400, got: {response}");
}
