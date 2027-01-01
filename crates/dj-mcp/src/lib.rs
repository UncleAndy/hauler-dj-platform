//! MCP server: JSON-RPC 2.0 over Streamable HTTP, driving the engine through `dj-bridge`.
//!
//! The server is a plain process-safe component: `McpServer::start` opens the listener and returns a handle.
//! Dropping the handle stops accepting new connections. The engine reports what it can do through the
//! [`EnginePort`] trait; the server never reaches the audio graph.

pub mod audit;
pub mod auth;
pub mod bridge;
pub mod prompts;
pub mod protocol;
pub mod tls;
pub mod tools;
pub mod transport;
pub mod validate;

pub use bridge::BridgeEngine;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use dj_config::{McpMode, McpSettings};
use serde_json::Value;

/// One readable resource: a URI, a short name, and the metadata MCP needs to offer it.
#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    /// e.g. `hauler://state`.
    pub uri: String,
    pub name: String,
    /// `application/json` for the state resources.
    pub mime_type: Option<String>,
    /// URI template for parameterised resources (the library tracks list).
    pub uri_template: Option<String>,
}

/// One tool: the name the client calls, the description it reads, and its argument schema.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Read-only tools are offered in every mode; mutating tools only in control mode.
    pub read_only: bool,
    /// JSON Schema for the arguments (`additionalProperties: false`).
    pub input_schema: Value,
    /// The config group that must be enabled in `[mcp.destructive]` before this tool runs, if any.
    pub destructive_group: Option<&'static str>,
    /// MCP annotations (readOnlyHint, idempotentHint, destructiveHint).
    pub annotations: Value,
}

/// The engine as seen by the MCP server.
///
/// The server is a client of the engine: it reads state through the trait, never reaches the audio
/// path directly. Implementations live in the engine crate; tests plug in a fake.
pub trait EnginePort: Send + Sync {
    /// The resources offered, sorted by URI.
    fn resources(&self) -> Vec<Resource>;
    /// Read one resource by URI; the URI must be present in [`EnginePort::resources`].
    fn read_resource(&self, uri: &str) -> Result<Value, McpError>;
    /// The tools offered in the given mode, sorted by name.
    fn tools(&self, mode: McpMode) -> Vec<ToolSpec>;
    /// Execute one tool with validated arguments.
    fn call_tool(&self, name: &str, args: Value) -> Result<Value, ToolError>;
    /// A monotonic counter that increases whenever the engine publishes a new snapshot.
    /// `0` means the engine does not track this (subscriptions then cannot deliver updates).
    fn snapshot_generation(&self) -> u64 {
        0
    }
}

/// What a tool call can fail with, from the engine's side of the interface.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolError {
    /// There is no tool with this name in this mode.
    UnknownTool(String),
    /// The arguments do not hold together (separate from JSON Schema rejection, which is answered
    /// before the port is reached).
    Params(String),
    /// The engine refused the command or the engine could not answer it.
    Engine(String),
    /// The tool's destructive group is disabled in `[mcp.destructive]`.
    DestructiveGroup(String),
}

impl ToolError {
    pub fn unknown_tool(name: impl Into<String>) -> Self {
        Self::UnknownTool(name.into())
    }

    pub fn params(message: impl Into<String>) -> Self {
        Self::Params(message.into())
    }

    pub fn engine(message: impl Into<String>) -> Self {
        Self::Engine(message.into())
    }

    pub fn destructive_group(group: impl Into<String>) -> Self {
        Self::DestructiveGroup(group.into())
    }
}

/// Crate-level error: a request cannot be fulfilled, with the reason and an HTTP status.
#[derive(Debug, Clone)]
pub struct McpError {
    /// JSON-RPC error code, or 0 for a transport-level failure.
    pub code: i32,
    pub message: String,
    /// HTTP status for the answer.
    pub http_status: u16,
}

impl McpError {
    pub fn new(code: i32, message: impl Into<String>, http_status: u16) -> Self {
        Self {
            code,
            message: message.into(),
            http_status,
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(protocol::FORBIDDEN, message, 403)
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(protocol::INVALID_REQUEST, message, 400)
    }
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for McpError {}

/// The server: opens a listener and serves requests until the handle is dropped.
pub struct McpServer;

/// The live server. Dropping or calling `shutdown` on it stops accepting new connections.
pub struct McpHandle {
    bound: String,
    scheme: &'static str,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl McpHandle {
    /// The actual bound address and port (the port may differ when the file asked for 0).
    pub fn bound(&self) -> &str {
        &self.bound
    }

    /// `http` or `https` — the scheme the listener speaks.
    pub fn scheme(&self) -> &'static str {
        self.scheme
    }

    /// Stop accepting new connections; in-flight requests are allowed to finish.
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.join_thread();
    }
}

impl McpHandle {
    fn join_thread(&mut self) -> bool {
        let Ok(mut slot) = self.thread.lock() else {
            return false;
        };
        let Some(thread) = slot.take() else {
            return false;
        };
        let _ = thread.join();
        true
    }
}

impl Drop for McpHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.join_thread();
    }
}

impl McpServer {
    /// Start the server. Returns an error when the mode is `off` (the server does not exist) or when the
    /// listener cannot be opened — the caller never runs in half a state.
    pub fn start(
        settings: &McpSettings,
        engine: Arc<dyn EnginePort>,
        build: &str,
        warning: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Result<McpHandle, McpError> {
        if matches!(settings.mode, McpMode::Off) {
            return Err(McpError::forbidden(
                "mcp.mode is off; the server does not start",
            ));
        }
        let tls = if settings.tls {
            Some(tls::resolve(settings, &*warning).map_err(McpError::bad_request)?)
        } else {
            None
        };
        let listener = transport::open_listener(&settings.bind, settings.port, tls)
            .map_err(McpError::bad_request)?;
        let bound = listener.bound();
        let scheme = listener.scheme();
        if !transport::is_loopback(&settings.bind) && !settings.require_token {
            warning(
                "mcp: listening on a non-loopback address with no token; the surface is reachable from the network",
            );
        }
        if !transport::is_loopback(&settings.bind) && !settings.tls {
            warning(
                "mcp: listening on a non-loopback address over plain HTTP; enable mcp.tls to encrypt the surface",
            );
        }
        let stop = Arc::new(AtomicBool::new(false));
        let settings = settings.clone();
        let stop_thread = Arc::clone(&stop);
        let build = build.to_string();
        let thread = std::thread::spawn(move || {
            transport::serve(listener, &settings, &engine, &build, stop_thread);
        });
        Ok(McpHandle {
            bound,
            scheme,
            stop,
            thread: Mutex::new(Some(thread)),
        })
    }
}
