//! JSON-RPC 2.0 envelope and the error vocabulary of the protocol.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The only protocol version this server speaks (2026-07-28).
pub const PROTOCOL_VERSION: &str = "2026-07-28";

/// Largest request body the server accepts (1 MiB). Larger asks are refused before allocation.
pub const MAX_BODY_BYTES: usize = 1 << 20;

/// -32700: the body is not JSON-RPC.
pub const PARSE_ERROR: i32 = -32700;
/// -32600: JSON but not a well-formed JSON-RPC request.
pub const INVALID_REQUEST: i32 = -32600;
/// -32601: the method is not defined by this server.
pub const METHOD_NOT_FOUND: i32 = -32601;
/// -32602: the parameters are wrong or missing.
pub const INVALID_PARAMS: i32 = -32602;
/// -32001: the request is not authenticated (401).
pub const UNAUTHORIZED: i32 = -32001;
/// -32002: the request is not allowed (403).
pub const FORBIDDEN: i32 = -32002;
/// -32003: wrong or unsupported protocol version (400).
pub const INVALID_PROTOCOL_VERSION: i32 = -32003;
/// -32603: the server failed (500).
pub const INTERNAL: i32 = -32603;

/// One JSON-RPC request or notification. `id` absent means a notification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    /// JSON-RPC version; must be "2.0".
    pub jsonrpc: String,
    /// The client's marker; absent for a notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl RpcRequest {
    pub fn is_notification(&self) -> bool {
        self.id.is_none()
    }

    /// The protocol-version the client claims, from `_meta.protocolVersion`.
    pub fn meta_protocol_version(&self) -> Option<&str> {
        let meta = self
            .params
            .as_ref()
            .and_then(|params| params.get("_meta"))?;
        meta.get("protocolVersion").and_then(Value::as_str)
    }
}

/// One JSON-RPC error.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// One JSON-RPC result or error answer. The id is echoed back; a parse failure answers `id: null`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcResponse {
    pub jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id: Some(id),
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Option<Value>, error: RpcError) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// Parse and validate the envelope. The protocol-version mismatch is the caller's job.
pub fn parse_request(text: &str) -> Result<RpcRequest, RpcError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| RpcError::new(PARSE_ERROR, format!("not JSON: {error}")))?;
    if !value.is_object() {
        return Err(RpcError::new(PARSE_ERROR, "request must be a JSON object"));
    }
    let request: RpcRequest = serde_json::from_value(value.clone()).map_err(|error| {
        RpcError::new(PARSE_ERROR, format!("not a JSON-RPC 2.0 request: {error}"))
    })?;
    if request.jsonrpc != "2.0" {
        return Err(RpcError::new(INVALID_REQUEST, "jsonrpc must be \"2.0\""));
    }
    if request.method.trim().is_empty() {
        return Err(RpcError::new(INVALID_REQUEST, "method is required"));
    }
    Ok(request)
}

/// The discover payload (2026-07-28): what this server can do, so a client knows.
pub fn discover(build: &str) -> Value {
    json!({
        "serverInfo": {
            "name": "hauler-mcp",
            "version": build,
            "title": "Hauler DJ Platform",
        },
        "supportedVersions": [PROTOCOL_VERSION],
        "capabilities": {
            "tools": {},
            "resources": {},
            "prompts": { "listChanged": false },
        },
        "instructions": "Hauler DJ Platform: read the whole state, then act on it. Resources describe the world, tools change it. mutating tools are offered only in control mode and are filtered by their destructive group.",
        // 2026-07-28 envelope: server/discover requires cacheScope, resultType and ttlMs.
        "cacheScope": "private",
        "resultType": "complete",
        "ttlMs": 0,
    })
}
