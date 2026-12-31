//! MCP integration: the engine serves its state over the new surface, and does not open the port
//! at all when the mode is off.

#![allow(clippy::expect_used)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn engine_bin() -> PathBuf {
    PathBuf::from(std::env::var("CARGO_BIN_EXE_dj-engine").expect("binary path"))
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dj-mcp-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn write_config(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("config.toml");
    std::fs::write(&path, text).expect("write config");
    path
}

// One port per test; the tests run in parallel and must not share a listener.
const PORT_READ_ONLY: u16 = 18901;
const PORT_LIST: u16 = 18902;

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

/// Keeps the engine process alive for the test and kills it if the test panics.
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

fn mcp_body(method: &str, params: serde_json::Value) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string()
}

#[test]
fn the_server_is_not_started_when_the_mode_is_off() {
    let dir = temp_dir().join("off");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let socket = dir.join("engine.sock");
    let config = write_config(
        &dir,
        "[mcp]\nmode = \"off\"\nbind = \"127.0.0.1\"\nport = 18903\n",
    );
    let _ = std::fs::remove_file(&socket);
    let child = spawn(&config, &socket);
    let guard = EngineGuard::new(child, socket);
    // The bridge socket appears once the engine is up; the MCP port must not open.
    wait_for("the engine to open its socket", || guard.socket.exists());
    assert!(
        TcpStream::connect(("127.0.0.1", 18903)).is_err(),
        "an off-mode engine must not open the MCP port"
    );
    drop(guard);
}

#[test]
fn a_read_only_server_answers_and_hides_the_token() {
    let dir = temp_dir().join("readonly");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let port = PORT_READ_ONLY;
    let config = write_config(
        &dir,
        &format!(
            "[mcp]\nmode = \"read_only\"\nbind = \"127.0.0.1\"\nport = {port}\nrequire_token = true\ntoken = \"test-token-12345678\"\n"
        ),
    );
    let socket = dir.join("engine.sock");
    let _ = std::fs::remove_file(&socket);
    let child = spawn(&config, &socket);
    let guard = EngineGuard::new(child, socket);
    wait_port(port);

    let (status, json) = post(
        port,
        &mcp_body("server/discover", serde_json::json!({})),
        &[("Authorization", "Bearer test-token-12345678")],
    );
    assert_eq!(status, 200, "discover: {json}");
    assert_eq!(json["result"]["serverInfo"]["name"], "hauler-mcp");
    assert_eq!(json["result"]["supportedVersions"][0], "2026-07-28");

    // The settings resource must not carry the token, and the state resource must answer.
    let (status, json) = post(
        port,
        &mcp_body(
            "resources/read",
            serde_json::json!({ "uri": "hauler://settings" }),
        ),
        &[("Authorization", "Bearer test-token-12345678")],
    );
    assert_eq!(status, 200, "settings: {json}");
    let text = json["result"]["contents"][0]["text"].as_str().unwrap_or("");
    assert!(
        !text.contains("test-token-12345678"),
        "the token must never reach the wire"
    );
    assert!(
        text.contains("***"),
        "the secret must be redacted, got: {text}"
    );
    assert!(
        text.contains("\"mcp\""),
        "the settings must keep the mcp section, got: {text}"
    );

    // A snapshot may lag the port opening; give the state resource a moment.
    let mut state_ok = false;
    for _ in 0..30 {
        let (status, json) = post(
            port,
            &mcp_body(
                "resources/read",
                serde_json::json!({ "uri": "hauler://state" }),
            ),
            &[("Authorization", "Bearer test-token-12345678")],
        );
        if status == 200 && json["result"]["contents"][0]["text"].as_str().is_some() {
            state_ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        state_ok,
        "hauler://state must answer once the engine has published a snapshot"
    );

    // The same request without the token is refused.
    let (status, _json) = post(
        port,
        &mcp_body("server/discover", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 401, "a missing token must be refused");

    drop(guard);
}

#[test]
fn resources_list_is_served_and_sorted() {
    let dir = temp_dir().join("list");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let port = PORT_LIST;
    let config = write_config(
        &dir,
        &format!("[mcp]\nmode = \"read_only\"\nbind = \"127.0.0.1\"\nport = {port}\n"),
    );
    let socket = dir.join("engine.sock");
    let _ = std::fs::remove_file(&socket);
    let child = spawn(&config, &socket);
    let guard = EngineGuard::new(child, socket);
    wait_port(port);

    let (status, json) = post(
        port,
        &mcp_body("resources/list", serde_json::json!({})),
        &[],
    );
    assert_eq!(status, 200, "resources/list: {json}");
    let uris: Vec<&str> = json["result"]["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|res| res["uri"].as_str().expect("uri"))
        .collect();
    assert!(uris.contains(&"hauler://state"));
    assert!(uris.contains(&"hauler://settings"));
    let mut sorted = uris.clone();
    sorted.sort();
    assert_eq!(uris, sorted, "resources must be sorted");

    drop(guard);
}
