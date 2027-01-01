//! The TLS surface: an encrypted handshake and a JSON-RPC answer over HTTPS, plus the
//! self-signed default end-to-end (generation, persistence, reload).
//!
//! The server-level tests use explicit PEM files in a temp folder so the suite never
//! writes to the real data directory; the self-signed default is exercised through
//! `tls::resolve_with`, which is the same code path `McpServer` calls with an explicit
//! data directory.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;

use dj_config::{McpMode, McpSettings};
use dj_mcp::{EnginePort, McpError, McpServer, Resource, ToolError, ToolSpec, tls};

struct ProbeEngine;

impl EnginePort for ProbeEngine {
    fn snapshot_generation(&self) -> u64 {
        0
    }

    fn resources(&self) -> Vec<Resource> {
        vec![Resource {
            uri: "hauler://state".to_owned(),
            name: "State".to_owned(),
            mime_type: Some("application/json".to_owned()),
            uri_template: None,
        }]
    }

    fn read_resource(&self, uri: &str) -> Result<serde_json::Value, McpError> {
        match uri {
            "hauler://state" => Ok(serde_json::json!({ "is_playing": true })),
            _ => Err(McpError::bad_request(format!("unknown resource '{uri}'"))),
        }
    }

    fn tools(&self, mode: McpMode) -> Vec<ToolSpec> {
        let _ = mode;
        vec![ToolSpec {
            name: "hauler.state.get".to_owned(),
            title: Some("State".to_owned()),
            description: None,
            read_only: true,
            destructive_group: None,
            input_schema: serde_json::json!({ "type": "object" }),
            annotations: serde_json::json!({ "readOnlyHint": true }),
        }]
    }

    fn call_tool(
        &self,
        name: &str,
        _args: serde_json::Value,
    ) -> Result<serde_json::Value, ToolError> {
        match name {
            "hauler.state.get" => Ok(serde_json::json!({ "is_playing": true })),
            _ => Err(ToolError::unknown_tool(name)),
        }
    }
}

fn settings(tls: bool) -> McpSettings {
    McpSettings {
        mode: McpMode::ReadOnly,
        bind: "127.0.0.1".to_owned(),
        port: 0,
        tls,
        ..McpSettings::default()
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hauler-dj-mcp-tls-test-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// The trust anchor: the exact certificate the server serves. Verification is not
/// skipped — the client checks the chain and the SAN against this store.
fn root_store(identity: &tls::TlsIdentity) -> rustls::RootCertStore {
    let mut reader = std::io::Cursor::new(&identity.certificate);
    let mut anchors = rustls::RootCertStore::empty();
    for cert in rustls_pemfile::certs(&mut reader).flatten() {
        anchors.add(cert).expect("trust anchor");
    }
    anchors
}

fn https_post(port: u16, body: &str, root: rustls::RootCertStore) -> (u16, String) {
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(root)
        .with_no_client_auth();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let server_name = rustls::pki_types::ServerName::try_from("127.0.0.1").expect("server name");
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), server_name).expect("connection");
    conn.complete_io(&mut stream).expect("handshake");

    let mut request = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    request.push_str(body);
    conn.writer().write_all(request.as_bytes()).expect("write");
    conn.complete_io(&mut stream).expect("flush");

    // Read the answer, draining the buffered plaintext after each round of I/O until the
    // content that is agreed (Content-Length) has arrived, or until the server closes.
    let mut response = String::new();
    for _ in 0..400 {
        conn.complete_io(&mut stream).expect("read io");
        loop {
            let mut buf = [0u8; 4096];
            match conn.reader().read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    response.push_str(std::str::from_utf8(&buf[..n]).unwrap_or(""));
                }
                Err(_) => break, // no plaintext buffered yet
            }
        }
        if let Some(end) = response.find("\r\n\r\n") {
            let header = &response[..end];
            let content_length = header.lines().find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(str::trim)
                    .and_then(|value| value.parse::<usize>().ok())
            });
            if let Some(length) = content_length {
                let body_start = end + 4;
                if response.len() >= body_start + length {
                    let status: u16 = response
                        .split_whitespace()
                        .nth(1)
                        .and_then(|text| text.parse().ok())
                        .unwrap_or(0);
                    return (status, response[body_start..body_start + length].to_owned());
                }
            }
        }
        if !conn.wants_read() && !conn.wants_write() {
            break;
        }
    }
    let status: u16 = response
        .split_whitespace()
        .nth(1)
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    let body_text = response.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, body_text)
}

#[test]
fn the_self_signed_default_generates_persists_and_reloads() {
    let base = temp_dir("resolve");
    let settings = settings(true);
    let first = tls::resolve_with(&settings, Some(&base), &|_| {}).expect("identity");
    let stored_cert = base.join("hauler-dj").join("mcp-tls").join("cert.pem");
    let stored_key = base.join("hauler-dj").join("mcp-tls").join("key.pem");
    assert!(stored_cert.exists(), "certificate must be persisted");
    assert!(stored_key.exists(), "private key must be persisted");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&stored_key)
            .expect("key metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "the key is owner-only on unix");
    }
    let second = tls::resolve_with(&settings, Some(&base), &|_| {}).expect("identity");
    assert_eq!(
        second.certificate, first.certificate,
        "the second run reuses the identity"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn https_serves_json_rpc_over_an_explicit_identity() {
    let base = temp_dir("explicit");
    let identity = tls::generate("127.0.0.1").expect("identity");
    let cert_path = base.join("cert.pem");
    let key_path = base.join("key.pem");
    std::fs::write(&cert_path, &identity.certificate).expect("write cert");
    std::fs::write(&key_path, &identity.private_key).expect("write key");

    let mut settings = settings(true);
    settings.tls_cert_path = cert_path.to_string_lossy().to_string();
    settings.tls_key_path = key_path.to_string_lossy().to_string();

    let engine = Arc::new(ProbeEngine);
    let mut handle = McpServer::start(&settings, engine, "test", Arc::new(|_| {}))
        .expect("server starts under TLS");
    assert_eq!(handle.scheme(), "https", "the listener speaks HTTPS");

    let bound = handle.bound().to_owned();
    let port: u16 = bound
        .rsplit_once(':')
        .expect("host:port")
        .1
        .parse()
        .expect("port");

    let (status, body) = https_post(
        port,
        r#"{"jsonrpc":"2.0","id":1,"method":"server/discover"}"#,
        root_store(&identity),
    );
    assert_eq!(status, 200, "the server answers over HTTPS: {body}");
    let parsed: serde_json::Value = serde_json::from_str(&body).expect("JSON body");
    assert_eq!(parsed["id"], 1);
    assert!(parsed["result"].is_object(), "discover result: {body}");

    handle.shutdown();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_wrong_root_is_rejected_by_the_handshake() {
    let base = temp_dir("wrong-root");
    let identity = tls::generate("127.0.0.1").expect("identity");
    let cert_path = base.join("cert.pem");
    let key_path = base.join("key.pem");
    std::fs::write(&cert_path, &identity.certificate).expect("write cert");
    std::fs::write(&key_path, &identity.private_key).expect("write key");

    let mut settings = settings(true);
    settings.tls_cert_path = cert_path.to_string_lossy().to_string();
    settings.tls_key_path = key_path.to_string_lossy().to_string();

    let engine = Arc::new(ProbeEngine);
    let mut handle = McpServer::start(&settings, engine, "test", Arc::new(|_| {})).expect("server");
    let bound = handle.bound().to_owned();
    let port: u16 = bound
        .rsplit_once(':')
        .expect("host:port")
        .1
        .parse()
        .expect("port");

    // A different identity, trusted as the anchor: the handshake must refuse.
    let other = tls::generate("127.0.0.1").expect("other identity");
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(root_store(&other))
        .with_no_client_auth();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let server_name = rustls::pki_types::ServerName::try_from("127.0.0.1").expect("server name");
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), server_name).expect("connection");
    let result = conn.complete_io(&mut stream);
    assert!(
        result.is_err(),
        "an untrusted root must not complete the handshake"
    );

    handle.shutdown();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn an_explicit_identity_with_only_the_certificate_is_refused() {
    let base = temp_dir("partial");
    let identity = tls::generate("127.0.0.1").expect("identity");
    let cert_path = base.join("cert.pem");
    std::fs::write(&cert_path, &identity.certificate).expect("write cert");

    let mut settings = settings(true);
    settings.tls_cert_path = cert_path.to_string_lossy().to_string();

    let result = tls::resolve_with(&settings, Some(&base), &|_| {});
    assert!(result.is_err(), "a certificate without its key is refused");
    let _ = std::fs::remove_dir_all(&base);
}
