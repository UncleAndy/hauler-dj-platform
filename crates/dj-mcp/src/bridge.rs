//! The engine seen by the MCP server over the bridge.
//!
//! `BridgeEngine` connects to the engine's socket as an ordinary client, subscribes to the state
//! publication, and serves the latest snapshot to the MCP layer. It never touches the audio graph:
//! the engine is the only process that owns sound, and the bridge is its only window.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dj_bridge::{ClientMessage, Connection, ServerMessage};
use dj_config::Config;
use dj_domain::{
    Ack, AckStatus, AutoMixOp, CollectionOrder, CollectionQuery, CollectionSort, CrossfaderCurve,
    CueAction, DeckId, DjCommand, DuplicateAnswer, EqBand, FrameRange, FxKind, FxPatch, GridEdit,
    ModelOp, PanelSide, PlaylistAdd, PlaylistEnergySegment, PlaylistOp, PlaylistPlanRequest,
    PlaylistQuery, PointAction, PreviewAction, RangePoint, ScheduledCommand, ScriptOp, Snapshot,
    SourceFrame, SyncMode,
};
use serde_json::{Value, json};

use crate::{EnginePort, McpError, Resource, ToolError, ToolSpec};
use dj_config::McpMode;

/// The MCP-side view of a running engine: a reader thread keeps the latest snapshot, the resources
/// are served from it, and the config is read once (for the settings resource).
pub struct BridgeEngine {
    /// The engine build, as the engine greeted us with.
    pub build: String,
    /// Epoch of the engine this connection belongs to; changes on restart.
    pub epoch: u64,
    /// `state-v1` (or whatever the engine announced).
    pub state_protocol: String,
    config: Config,
    snapshots: Arc<RwLock<Option<Snapshot>>>,
    stop: Arc<AtomicBool>,
    reader: Mutex<Option<JoinHandle<()>>>,
    /// A write-side connection to the engine for tool calls. One per server, serialized by mutex.
    tool_connection: Mutex<Option<Connection>>,
    /// Increased on every snapshot the reader thread stores; the SSE stream polls it.
    generation: Arc<AtomicU64>,
    /// The next command id for tool calls.
    next_command_id: AtomicU64,
    /// The engine socket the tool connection talks to.
    tool_socket: std::path::PathBuf,
    /// The bounded journal of calls.
    audit: crate::audit::AuditLog,
    /// The hand lease, when a tool engaged the record.
    hand_lease: Arc<Mutex<Option<HandLease>>>,
}

/// A hand engagement the server asked for and must release when it goes stale.
struct HandLease {
    deck: DeckId,
    heartbeat_at: Instant,
}

impl BridgeEngine {
    /// Connect to the engine at `socket` and start the reader thread.
    pub fn start(socket: &std::path::Path, config: Config) -> Result<Self, McpError> {
        let (mut connection, welcome) =
            dj_bridge::connect_with_timeout(socket, Some(Duration::from_secs(10))).map_err(
                |error| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        format!(
                            "cannot connect to the engine at {}: {error}",
                            socket.display()
                        ),
                        503,
                    )
                },
            )?;
        let (state_protocol, epoch, build) = match welcome {
            ServerMessage::Welcome {
                protocol,
                state_protocol,
                engine_epoch,
                build,
            } if protocol == dj_bridge::BRIDGE_PROTOCOL => (state_protocol, engine_epoch, build),
            ServerMessage::Welcome { protocol, .. } => {
                return Err(McpError::new(
                    crate::protocol::INTERNAL,
                    format!("unsupported bridge protocol {protocol:?}"),
                    503,
                ));
            }
            other => {
                return Err(McpError::new(
                    crate::protocol::INTERNAL,
                    format!("engine did not send a Welcome: {other:?}"),
                    503,
                ));
            }
        };
        connection
            .send_client(&ClientMessage::Subscribe)
            .map_err(|error| {
                McpError::bad_request(format!("cannot subscribe to the engine: {error}"))
            })?;
        connection
            .set_read_timeout(Duration::from_millis(250))
            .map_err(|error| McpError::bad_request(format!("cannot read the engine: {error}")))?;

        let snapshots = Arc::new(RwLock::new(None::<Snapshot>));
        let generation = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let snapshots_thread = Arc::clone(&snapshots);
        let generation_thread = Arc::clone(&generation);
        let reader = std::thread::spawn(move || {
            loop {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                match connection.recv_server() {
                    Ok(ServerMessage::Snapshot(snapshot)) => {
                        if let Ok(mut slot) = snapshots_thread.write() {
                            *slot = Some((*snapshot).clone());
                        }
                        generation_thread.fetch_add(1, Ordering::SeqCst);
                    }
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        });

        Ok(Self {
            build,
            epoch,
            state_protocol,
            config,
            snapshots,
            stop,
            reader: Mutex::new(Some(reader)),
            tool_connection: Mutex::new(None),
            generation,
            next_command_id: AtomicU64::new(0x1_000_000),
            tool_socket: socket.to_path_buf(),
            audit: crate::audit::AuditLog::new(200),
            hand_lease: Arc::new(Mutex::new(None)),
        })
    }

    /// The latest snapshot, if the engine has published one.
    pub fn snapshot(&self) -> Option<Snapshot> {
        self.snapshots.read().ok().and_then(|slot| slot.clone())
    }

    /// The settings as the engine was told to run: secrets redacted.
    pub fn redacted_settings(&self) -> Value {
        redact(&serde_json::to_value(&self.config).unwrap_or(Value::Null))
    }
}

impl Drop for BridgeEngine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut slot) = self.reader.lock()
            && let Some(thread) = slot.take()
        {
            let _ = thread.join();
        }
    }
}

fn redact(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut out = serde_json::Map::new();
            for (key, child) in object {
                let lower = key.to_lowercase();
                let secret = lower.contains("token")
                    || lower.contains("password")
                    || lower.contains("secret")
                    || lower.contains("api_key")
                    || lower.contains("apikey")
                    || lower.contains("bearer");
                let child = if secret {
                    Value::String("***".to_owned())
                } else {
                    redact(child)
                };
                out.insert(key.clone(), child);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        _ => value.clone(),
    }
}

fn plain(snapshot: &Snapshot, keys: &[&str]) -> Value {
    let mut out = serde_json::Map::new();
    for key in keys {
        if let Some(value) = serde_json::to_value(snapshot)
            .ok()
            .and_then(|value| value.get(key).cloned())
        {
            out.insert(key.to_string(), value);
        }
    }
    Value::Object(out)
}

impl EnginePort for BridgeEngine {
    fn snapshot_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn resources(&self) -> Vec<Resource> {
        let mut resources = vec![
            Resource {
                uri: "hauler://engine".to_owned(),
                name: "Engine".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://state".to_owned(),
                name: "State".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://decks".to_owned(),
                name: "Decks".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://mixer".to_owned(),
                name: "Mixer".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://history".to_owned(),
                name: "History".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://models".to_owned(),
                name: "Models".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://audit".to_owned(),
                name: "Tool call journal".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://settings".to_owned(),
                name: "Settings".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://decks/{id}".to_owned(),
                name: "One deck".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: Some("hauler://decks/{id}".to_owned()),
            },
            Resource {
                uri: "hauler://library/tracks".to_owned(),
                name: "Library tracks".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: Some(
                    "hauler://library/tracks{?search,roots,genres,order,bpm_min,bpm_max,keys,offset,limit,lock}"
                        .to_owned(),
                ),
            },
            Resource {
                uri: "hauler://library/genres".to_owned(),
                name: "Library genres".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: Some("hauler://library/genres{?search,roots,genres}".to_owned()),
            },
            Resource {
                uri: "hauler://library/playlists".to_owned(),
                name: "Playlist tree".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://scripts".to_owned(),
                name: "Scripts".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: None,
            },
            Resource {
                uri: "hauler://scripts/{id}".to_owned(),
                name: "One script".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: Some("hauler://scripts/{id}".to_owned()),
            },
            Resource {
                uri: "hauler://library/playlists/{id}".to_owned(),
                name: "One playlist".to_owned(),
                mime_type: Some("application/json".to_owned()),
                uri_template: Some(
                    "hauler://library/playlists/{id}{?search,offset,limit}".to_owned(),
                ),
            },
        ];
        resources.sort_by(|a, b| a.uri.cmp(&b.uri));
        resources
    }

    fn read_resource(&self, uri: &str) -> Result<Value, McpError> {
        match uri {
            "hauler://engine" => {
                let snapshot = self.snapshot();
                Ok(json!({
                    "name": "hauler-engine",
                    "build": self.build,
                    "epoch": self.epoch,
                    "state_protocol": self.state_protocol,
                    "audio_clock_samples": snapshot.as_ref().map(|s| s.audio_clock_samples).unwrap_or(0),
                    "sample_rate": snapshot.as_ref().map(|s| s.sample_rate).unwrap_or(0),
                }))
            }
            "hauler://state" => {
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                serde_json::to_value(&snapshot).map_err(|error| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        format!("cannot serialize the snapshot: {error}"),
                        500,
                    )
                })
            }
            "hauler://decks" => {
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                Ok(json!({ "decks": snapshot.decks }))
            }
            "hauler://mixer" => {
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                Ok(plain(
                    &snapshot,
                    &[
                        "crossfader",
                        "crossfader_curve",
                        "hamster",
                        "master",
                        "master_gain",
                        "master_latency_frames",
                        "master_gain_reduction_db",
                        "cue",
                        "headphones",
                    ],
                ))
            }
            "hauler://history" => {
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                Ok(
                    json!({ "plays": snapshot.plays, "recent_window_ms": snapshot.recent_window_ms }),
                )
            }
            "hauler://models" => {
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                Ok(json!({ "model": snapshot.model }))
            }
            "hauler://audit" => Ok(self.audit_json()),
            "hauler://scripts" => {
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                Ok(json!({ "scripts": snapshot.scripts }))
            }
            _ if uri.starts_with("hauler://scripts/") => {
                let id = uri.trim_start_matches("hauler://scripts/");
                let id = percent_decode(id);
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                let script = snapshot
                    .scripts
                    .iter()
                    .find(|script| script.id == id)
                    .cloned()
                    .ok_or_else(|| {
                        McpError::new(
                            crate::protocol::INVALID_PARAMS,
                            format!("unknown script {id:?}"),
                            404,
                        )
                    })?;
                Ok(json!({ "script": script }))
            }
            "hauler://settings" => Ok(self.redacted_settings()),
            _ if uri.starts_with("hauler://decks/") => {
                let id = uri
                    .trim_start_matches("hauler://decks/")
                    .to_ascii_lowercase();
                let deck_id = match id.as_str() {
                    "a" => Some(dj_domain::DeckId::A),
                    "b" => Some(dj_domain::DeckId::B),
                    "c" => Some(dj_domain::DeckId::C),
                    "d" => Some(dj_domain::DeckId::D),
                    _ => None,
                }
                .ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INVALID_PARAMS,
                        format!("unknown deck {id:?}; use a, b, c or d"),
                        400,
                    )
                })?;
                let snapshot = self.snapshot().ok_or_else(|| {
                    McpError::new(
                        crate::protocol::INTERNAL,
                        "engine has not published a snapshot yet",
                        503,
                    )
                })?;
                let deck = snapshot
                    .decks
                    .iter()
                    .find(|deck| deck.deck == deck_id)
                    .cloned()
                    .ok_or_else(|| {
                        McpError::new(
                            crate::protocol::INTERNAL,
                            format!("deck {id} is not in the snapshot"),
                            503,
                        )
                    })?;
                Ok(json!({ "deck": deck }))
            }
            "hauler://library/tracks" => self.read_library_tracks(uri),
            "hauler://library/genres" => self.read_library_genres(uri),
            "hauler://library/playlists" => self.read_library_playlists(uri),
            _ if uri.starts_with("hauler://library/tracks?") => self.read_library_tracks(uri),
            _ if uri.starts_with("hauler://library/genres?") => self.read_library_genres(uri),
            _ if uri.starts_with("hauler://library/playlists/") => self.read_library_playlists(uri),
            _ => Err(McpError::new(
                crate::protocol::INTERNAL,
                format!("unknown resource {uri:?}"),
                404,
            )),
        }
    }

    fn tools(&self, mode: McpMode) -> Vec<ToolSpec> {
        crate::tools::tools_for(mode)
    }

    fn call_tool(&self, name: &str, args: Value) -> Result<Value, ToolError> {
        // The destructive gate, checked before anything is sent. A script may carry commands from
        // more than one protected group, so every group must be open before the script is accepted.
        for group in self.destructive_groups_for(name, &args) {
            if !self.config.mcp.destructive.allows(group) {
                let message = format!(
                    "destructive group '{group}' is disabled by config — enable it in [mcp.destructive] and restart the engine"
                );
                self.record_audit(name, &args, format!("refused: {message}"));
                return Err(ToolError::destructive_group(group));
            }
        }

        let result = self.dispatch_tool(name, &args);
        // The journal: every call is recorded, success and refusal alike.
        let outcome = match &result {
            Ok(_) => "applied".to_owned(),
            Err(ToolError::Engine(message)) => format!("error: {message}"),
            Err(ToolError::Params(message)) => format!("error: {message}"),
            Err(ToolError::DestructiveGroup(_)) => unreachable!(),
            Err(ToolError::UnknownTool(_)) => "unknown".to_owned(),
        };
        self.record_audit(name, &args, outcome);
        result
    }
}

/// Protected permission groups required by a script's scheduled commands.
///
/// Parse with the same validator the engine uses, then collect every group. A malformed script is
/// rejected by the engine after this gate; it cannot use an invalid command to request a permission.
fn script_destructive_groups(json: &str) -> Vec<&'static str> {
    let Ok(script) = dj_automation::parse(json) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    for event in &script.events {
        for action in &event.actions {
            if let Some(dj_controller_core::Action::DeckPadLoop { .. }) =
                dj_controller_core::Action::parse(action)
            {
                push_group(&mut groups, "deck_metadata");
            }
        }
        for command in &event.commands {
            match command {
                DjCommand::Action { name, .. }
                    if matches!(
                        dj_controller_core::Action::parse(name),
                        Some(dj_controller_core::Action::DeckPadLoop { .. })
                    ) =>
                {
                    push_group(&mut groups, "deck_metadata")
                }
                DjCommand::SetPadLoop { .. }
                | DjCommand::SetCueMeta { .. }
                | DjCommand::SetRangePoint { .. } => push_group(&mut groups, "deck_metadata"),
                DjCommand::Import { .. }
                | DjCommand::Rescan { .. }
                | DjCommand::ImportAnswer { .. } => push_group(&mut groups, "import"),
                DjCommand::AnalyzeTempo { .. }
                | DjCommand::SetAnalysisLock { .. }
                | DjCommand::EditGrid { .. }
                | DjCommand::AnalyzeTrack { .. }
                | DjCommand::AnalyzeTracks { .. }
                | DjCommand::AnalyzeDetailed { .. }
                | DjCommand::CreateStems { .. }
                | DjCommand::AutoCues { .. } => push_group(&mut groups, "analysis"),
                DjCommand::Playlists {
                    op:
                        dj_domain::PlaylistOp::Delete { .. }
                        | dj_domain::PlaylistOp::RemoveRows { .. }
                        | dj_domain::PlaylistOp::RemoveDuplicates { .. }
                        | dj_domain::PlaylistOp::FolderDelete { .. },
                } => push_group(&mut groups, "playlists"),
                DjCommand::Model { .. } => push_group(&mut groups, "models"),
                _ => {}
            }
        }
    }
    groups
}

fn push_group(groups: &mut Vec<&'static str>, group: &'static str) {
    if !groups.contains(&group) {
        groups.push(group);
    }
}

impl BridgeEngine {
    /// Dispatch one tool, after the destructive gate has been checked.
    fn dispatch_tool(&self, name: &str, args: &Value) -> Result<Value, ToolError> {
        match name {
            "engine.get" => Ok(self.engine_facts()),
            "state.get" => {
                let snapshot = self
                    .snapshot()
                    .ok_or_else(|| ToolError::engine("engine has not published a snapshot yet"))?;
                Ok(json!({ "snapshot": snapshot }))
            }
            "state.audit" => Ok(self.audit_json()),
            "library.query_collection" => self.query_collection(args),
            "library.query_playlist" => self.query_playlist(args),
            "script.get" => self.get_script(args),
            _ => self.dispatch_command(name, args),
        }
    }

    /// The audit journal, most recent first.
    fn audit_json(&self) -> Value {
        let latest = self.audit.latest(50);
        json!({ "entries": latest.iter().map(|entry| entry.as_json()).collect::<Vec<_>>() })
    }

    /// Parse the URI query string of a library resource into the same shape the tool takes.
    fn invalid_resource_params(message: impl Into<String>) -> McpError {
        McpError::new(crate::protocol::INVALID_PARAMS, message, 400)
    }

    fn query_resource_args(&self, uri: &str) -> Result<(String, Value), McpError> {
        let (path, query) = uri.split_once('?').unwrap_or((uri, ""));
        let mut args = serde_json::Map::new();
        if !query.is_empty() {
            for pair in query.split('&') {
                let Some((key, value)) = pair.split_once('=') else {
                    continue;
                };
                let key = percent_decode(key);
                let value = percent_decode(value);
                match key.as_str() {
                    "order" => {
                        // "bpm:desc,key:asc" — two columns, one direction each.
                        let mut order = Vec::new();
                        for entry in value.split(',') {
                            let mut parts = entry.split(':');
                            let Some(column) = parts.next() else { continue };
                            let ascending = match parts.next() {
                                Some("desc") => false,
                                Some("asc") => true,
                                Some(other) => {
                                    return Err(Self::invalid_resource_params(format!(
                                        "unknown sort direction '{other}'"
                                    )));
                                }
                                None => true,
                            };
                            order.push(json!({"column": column, "ascending": ascending}));
                        }
                        if !order.is_empty() {
                            args.insert("order".to_owned(), Value::Array(order));
                        }
                    }
                    "genres" => {
                        args.insert(
                            "genres".to_owned(),
                            Value::Array(
                                value
                                    .split(',')
                                    .filter(|s| !s.is_empty())
                                    .map(|s| json!(s))
                                    .collect(),
                            ),
                        );
                    }
                    "roots" => {
                        args.insert(
                            "roots".to_owned(),
                            Value::Array(
                                value
                                    .split(',')
                                    .filter(|s| !s.is_empty())
                                    .map(|s| json!(s))
                                    .collect(),
                            ),
                        );
                    }
                    "keys" => {
                        args.insert(
                            "keys".to_owned(),
                            Value::Array(
                                value
                                    .split(',')
                                    .filter(|s| !s.is_empty())
                                    .map(|s| json!(s))
                                    .collect(),
                            ),
                        );
                    }
                    "genres_only" => {
                        let on = matches!(value.as_str(), "true" | "1" | "yes");
                        args.insert("genres_only".to_owned(), json!(on));
                    }
                    "bpm_min" => {
                        let number = value.parse::<f64>().map_err(|_| {
                            Self::invalid_resource_params("bpm_min must be a number")
                        })?;
                        args.insert("bpm_min".to_owned(), json!(number));
                    }
                    "bpm_max" => {
                        let number = value.parse::<f64>().map_err(|_| {
                            Self::invalid_resource_params("bpm_max must be a number")
                        })?;
                        args.insert("bpm_max".to_owned(), json!(number));
                    }
                    "offset" => {
                        let offset = value.parse::<u64>().map_err(|_| {
                            Self::invalid_resource_params("offset must be an integer")
                        })?;
                        args.insert("offset".to_owned(), json!(offset));
                    }
                    "limit" => {
                        let limit = value.parse::<u64>().map_err(|_| {
                            Self::invalid_resource_params("limit must be an integer")
                        })?;
                        args.insert("limit".to_owned(), json!(limit));
                    }
                    "lock" => {
                        let on = match value.as_str() {
                            "true" | "1" | "yes" => true,
                            "false" | "0" | "no" => false,
                            other => {
                                return Err(Self::invalid_resource_params(format!(
                                    "lock must be true or false, not {other:?}"
                                )));
                            }
                        };
                        args.insert("lock".to_owned(), json!(on));
                    }
                    "search" => {
                        args.insert("search".to_owned(), json!(value));
                    }
                    _ => {
                        return Err(Self::invalid_resource_params(format!(
                            "unknown query parameter '{key}'"
                        )));
                    }
                }
            }
        }
        Ok((path.to_owned(), Value::Object(args)))
    }

    /// Read the library tracks resource from a URI like
    /// `hauler://library/tracks?search=run&order=bpm:desc&limit=20`.
    fn read_library_tracks(&self, uri: &str) -> Result<Value, McpError> {
        let (_path, args) = self.query_resource_args(uri)?;
        self.query_collection_page(&args).map_err(|error| {
            Self::invalid_resource_params(match error {
                ToolError::Params(message) => message,
                ToolError::Engine(message) => message,
                other => format!("{other:?}"),
            })
        })
    }

    /// Read the genres face of the collection (the same query with `genres_only = true`).
    fn read_library_genres(&self, uri: &str) -> Result<Value, McpError> {
        let (_path, mut args) = self.query_resource_args(uri)?;
        if let Some(object) = args.as_object_mut() {
            object.insert("genres_only".to_owned(), json!(true));
        }
        self.query_collection_page(&args).map_err(|error| {
            Self::invalid_resource_params(match error {
                ToolError::Params(message) => message,
                ToolError::Engine(message) => message,
                other => format!("{other:?}"),
            })
        })
    }

    /// Read one playlist's rows (or the playlist tree when the URI carries no id).
    fn read_library_playlists(&self, uri: &str) -> Result<Value, McpError> {
        let stripped = uri.trim_start_matches("hauler://library/playlists");
        let (id_part, query) = match stripped.strip_prefix('/') {
            Some(rest) => match rest.split_once('?') {
                Some((id, query)) => (id.to_owned(), query),
                None => (rest.to_owned(), ""),
            },
            None => {
                if stripped.starts_with('?') {
                    // The tree carries no query parameters.
                    return Err(Self::invalid_resource_params(
                        "the playlist tree carries no query parameters",
                    ));
                }
                (String::new(), "")
            }
        };

        if id_part.is_empty() {
            // The playlist tree: folders and the playlists, in the order the DJ set.
            let snapshot = self.snapshot().ok_or_else(|| {
                McpError::new(
                    crate::protocol::INTERNAL,
                    "engine has not published a snapshot yet",
                    503,
                )
            })?;
            let tree = snapshot.playlists.clone().unwrap_or_default();
            return Ok(json!({
                "folders": tree.folders,
                "playlists": tree.playlists,
            }));
        }

        let playlist = id_part.parse::<i64>().map_err(|_| {
            Self::invalid_resource_params(format!(
                "unknown playlist {id_part:?}; the id must be a number"
            ))
        })?;
        let mut args = serde_json::Map::new();
        args.insert("playlist".to_owned(), json!(playlist));
        if !query.is_empty() {
            for pair in query.split('&') {
                let Some((key, value)) = pair.split_once('=') else {
                    continue;
                };
                let key = percent_decode(key);
                let value = percent_decode(value);
                match key.as_str() {
                    "search" => {
                        args.insert("search".to_owned(), json!(value));
                    }
                    "offset" => {
                        let offset = value.parse::<u64>().map_err(|_| {
                            Self::invalid_resource_params("offset must be an integer")
                        })?;
                        args.insert("offset".to_owned(), json!(offset));
                    }
                    "limit" => {
                        let limit = value.parse::<u64>().map_err(|_| {
                            Self::invalid_resource_params("limit must be an integer")
                        })?;
                        args.insert("limit".to_owned(), json!(limit));
                    }
                    _ => {
                        return Err(Self::invalid_resource_params(format!(
                            "unknown query parameter '{key}'"
                        )));
                    }
                }
            }
        }
        self.query_playlist(&Value::Object(args)).map_err(|error| {
            Self::invalid_resource_params(match error {
                ToolError::Params(message) => message,
                ToolError::Engine(message) => message,
                other => format!("{other:?}"),
            })
        })
    }

    /// Send one control command and return the ack.
    fn dispatch_command(&self, name: &str, args: &Value) -> Result<Value, ToolError> {
        let command = self.build_command(name, args)?;
        let id = self.next_command_id.fetch_add(1, Ordering::SeqCst);

        if name == "deck.hand" {
            self.refresh_hand_lease(args)?;
        }

        let ack = self.send_and_wait(id, command)?;
        Ok(json!({
            "command_id": id,
            "ack": format!("{:?}", ack.status),
        }))
    }

    /// Build the engine command for a control tool.
    fn build_command(&self, name: &str, args: &Value) -> Result<DjCommand, ToolError> {
        match name {
            "deck.play" => Ok(DjCommand::Play {
                deck: parse_deck(args, "deck")?,
                enabled: arg_bool(args, "enabled")?,
            }),
            "deck.eject" => Ok(DjCommand::Eject {
                deck: parse_deck(args, "deck")?,
            }),
            "deck.seek" => Ok(DjCommand::SeekFrames {
                deck: parse_deck(args, "deck")?,
                frame: SourceFrame(arg_u64(args, "frame")?),
            }),
            "deck.beat_jump" => Ok(DjCommand::BeatJump {
                deck: parse_deck(args, "deck")?,
                beats: arg_f64(args, "beats")?,
                quantize: arg_bool_default(args, "quantize", false),
            }),
            "deck.loop_beats" => Ok(DjCommand::LoopBeats {
                deck: parse_deck(args, "deck")?,
                beats: arg_f64(args, "beats")?,
            }),
            "deck.loop_move" => Ok(DjCommand::LoopMove {
                deck: parse_deck(args, "deck")?,
                beats: arg_i32(args, "beats")?,
            }),
            "deck.loop_press" => Ok(DjCommand::LoopPress {
                deck: parse_deck(args, "deck")?,
            }),
            "deck.reverse" => Ok(DjCommand::SetReverse {
                deck: parse_deck(args, "deck")?,
                enabled: arg_bool(args, "enabled")?,
            }),
            "deck.slip" => Ok(DjCommand::SetSlip {
                deck: parse_deck(args, "deck")?,
                enabled: arg_bool(args, "enabled")?,
            }),
            "deck.metronome" => Ok(DjCommand::Metronome {
                deck: parse_deck(args, "deck")?,
                enabled: arg_bool(args, "enabled")?,
            }),
            "deck.nudge" => Ok(DjCommand::Nudge {
                deck: parse_deck(args, "deck")?,
                amount: arg_f64(args, "amount")? as f32,
            }),
            "deck.sync" => Ok(DjCommand::Sync {
                deck: parse_deck(args, "deck")?,
                mode: match arg_str(args, "mode")? {
                    "off" => SyncMode::Off,
                    "tempo" => SyncMode::Tempo,
                    "beat" => SyncMode::Beat,
                    other => return Err(ToolError::params(format!("unknown sync mode '{other}'"))),
                },
            }),
            "deck.master" => Ok(DjCommand::Master {
                deck: parse_deck(args, "deck")?,
            }),
            "deck.master_off" => Ok(DjCommand::MasterOff),
            "deck.hand" => Ok(DjCommand::Hand {
                deck: parse_deck(args, "deck")?,
                speed: arg_f64_default(args, "speed", 0.0),
                held: arg_bool(args, "engaged")?,
            }),
            "mixer.channel_gain" => Ok(DjCommand::SetChannelGain {
                deck: parse_deck(args, "deck")?,
                linear_gain: arg_f64(args, "linear_gain")? as f32,
            }),
            "mixer.channel_fader" => Ok(DjCommand::SetChannelFader {
                deck: parse_deck(args, "deck")?,
                position: arg_f64(args, "position")? as f32,
            }),
            "mixer.channel_eq" => Ok(DjCommand::SetChannelEq {
                deck: parse_deck(args, "deck")?,
                band: match arg_str(args, "band")? {
                    "low" => EqBand::Low,
                    "mid" => EqBand::Mid,
                    "high" => EqBand::High,
                    other => return Err(ToolError::params(format!("unknown band '{other}'"))),
                },
                gain_db: arg_f64(args, "gain_db")? as f32,
            }),
            "mixer.channel_cue" => Ok(DjCommand::SetChannelCue {
                deck: parse_deck(args, "deck")?,
                on: arg_bool(args, "on")?,
            }),
            "mixer.channel_send" => Ok(DjCommand::SetChannelSend {
                deck: parse_deck(args, "deck")?,
                section: arg_u8(args, "section")?,
                level: arg_f64(args, "level")? as f32,
            }),
            "mixer.crossfader" => Ok(DjCommand::SetCrossfader {
                position: arg_f64(args, "position")? as f32,
            }),
            "mixer.crossfader_curve" => {
                let curve = CrossfaderCurve::parse(arg_str(args, "curve")?)
                    .ok_or_else(|| ToolError::params("unknown crossfader curve"))?;
                Ok(DjCommand::SetCrossfaderCurve { curve })
            }
            "mixer.hamster" => Ok(DjCommand::SetHamster {
                on: arg_bool(args, "on")?,
            }),
            "mixer.master_gain" => Ok(DjCommand::SetMasterGain {
                linear_gain: arg_f64(args, "linear_gain")? as f32,
            }),
            "mixer.cue_gain" => Ok(DjCommand::SetCueGain {
                linear_gain: arg_f64(args, "linear_gain")? as f32,
            }),
            "mixer.cue_mix" => Ok(DjCommand::SetCueMix {
                mix: arg_f64(args, "mix")? as f32,
            }),
            "script.load" => Ok(DjCommand::Script {
                op: ScriptOp::Load {
                    json: arg_str(args, "json")?.to_owned(),
                },
            }),
            "script.start" => Ok(DjCommand::Script {
                op: ScriptOp::Start {
                    id: arg_str(args, "id")?.to_owned(),
                    deck: args
                        .get("deck")
                        .and_then(|value| value.as_str())
                        .map(parse_deck_text)
                        .transpose()?,
                },
            }),
            "script.stop" => Ok(DjCommand::Script {
                op: ScriptOp::Stop {
                    id: arg_str(args, "id")?.to_owned(),
                },
            }),
            "script.remove" => Ok(DjCommand::Script {
                op: ScriptOp::Remove {
                    id: arg_str(args, "id")?.to_owned(),
                },
            }),
            "script.get" => Ok(DjCommand::Script {
                op: ScriptOp::Get {
                    id: arg_str(args, "id")?.to_owned(),
                },
            }),
            "script.reset" => Ok(DjCommand::Script {
                op: ScriptOp::Reset {
                    id: arg_str(args, "id")?.to_owned(),
                },
            }),
            "library.playlists" => self.build_playlist_command(args),
            "deck.cue_meta" => Ok(DjCommand::SetCueMeta {
                deck: parse_deck(args, "deck")?,
                slot: arg_u8(args, "slot")?,
                label: args.get("label").and_then(Value::as_str).map(str::to_owned),
                color: args.get("color").and_then(Value::as_str).map(str::to_owned),
            }),
            "deck.range_point" => {
                let point = match arg_str(args, "point")? {
                    "start" => RangePoint::Start,
                    "stop" => RangePoint::Stop,
                    other => return Err(ToolError::params(format!("unknown point '{other}'"))),
                };
                let action = match arg_str(args, "action")? {
                    "set" => PointAction::Set,
                    "delete" => PointAction::Delete,
                    "jump" => PointAction::Jump,
                    other => {
                        return Err(ToolError::params(format!("unknown point action '{other}'")));
                    }
                };
                let frame = args.get("frame").and_then(Value::as_u64).map(SourceFrame);
                Ok(DjCommand::SetRangePoint {
                    deck: parse_deck(args, "deck")?,
                    point,
                    action,
                    frame,
                })
            }
            "deck.pad_loop" => Ok(DjCommand::SetPadLoop {
                deck: parse_deck(args, "deck")?,
                slot: arg_u8(args, "slot")?,
            }),
            "library.import" => Ok(DjCommand::Import {
                paths: arg_strings(args, "paths")?,
                root: arg_str(args, "root")?.to_owned(),
                parallel: arg_bool_default(args, "parallel", true),
            }),
            "library.rescan" => Ok(DjCommand::Rescan {
                roots: arg_strings(args, "roots")?,
            }),
            "library.import_answer" => Ok(DjCommand::ImportAnswer {
                answer: match arg_str(args, "answer")? {
                    "skip" => DuplicateAnswer::Skip,
                    "replace" => DuplicateAnswer::Replace,
                    "add" => DuplicateAnswer::Add,
                    "add_marked" => DuplicateAnswer::AddMarked,
                    other => return Err(ToolError::params(format!("unknown answer '{other}'"))),
                },
            }),
            "library.analyze_track" => Ok(DjCommand::AnalyzeTrack {
                path: arg_str(args, "path")?.to_owned(),
            }),
            "library.analyze_tracks" => Ok(DjCommand::AnalyzeTracks {
                paths: arg_strings(args, "paths")?,
                parallel: arg_bool_default(args, "parallel", true),
            }),
            "library.analyze_detailed" => Ok(DjCommand::AnalyzeDetailed {
                paths: arg_strings(args, "paths")?,
            }),
            "library.analyze_tempo" => Ok(DjCommand::AnalyzeTempo {
                deck: parse_deck(args, "deck")?,
                path: arg_str(args, "path")?.to_owned(),
            }),
            "library.set_analysis_lock" => Ok(DjCommand::SetAnalysisLock {
                deck: parse_deck(args, "deck")?,
                path: arg_str(args, "path")?.to_owned(),
                enabled: arg_bool(args, "enabled")?,
            }),
            "library.edit_grid" => {
                let edit_args = args
                    .get("edit")
                    .ok_or_else(|| ToolError::params("the 'edit' argument is required"))?;
                let edit =
                    if let Some(frames) = edit_args.get("shift_frames").and_then(Value::as_i64) {
                        GridEdit::Shift { frames }
                    } else if let Some(bpm) = edit_args.get("tempo_bpm").and_then(Value::as_f64) {
                        GridEdit::Tempo { bpm }
                    } else if edit_args.get("double").and_then(Value::as_bool) == Some(true) {
                        GridEdit::Double
                    } else if edit_args.get("half").and_then(Value::as_bool) == Some(true) {
                        GridEdit::Half
                    } else {
                        return Err(ToolError::params(
                            "edit needs one of shift_frames, tempo_bpm, double, half",
                        ));
                    };
                Ok(DjCommand::EditGrid {
                    deck: parse_deck(args, "deck")?,
                    path: arg_str(args, "path")?.to_owned(),
                    edit,
                })
            }
            "library.create_stems" => Ok(DjCommand::CreateStems {
                paths: arg_strings(args, "paths")?,
            }),
            "library.auto_cues" => Ok(DjCommand::AutoCues {
                paths: arg_strings(args, "paths")?,
            }),
            "library.model" => self.build_model_command(args),
            "deck.cue" => {
                let deck = parse_deck(args, "deck")?;
                let slot = arg_u8(args, "slot")?;
                if slot >= 8 {
                    return Err(ToolError::params("cue slot must be 0..8"));
                }
                let action = match arg_str(args, "action")? {
                    "set" => CueAction::Set(slot),
                    "delete" => CueAction::Delete(slot),
                    "jump" => CueAction::Jump(slot),
                    other => {
                        return Err(ToolError::params(format!("unknown cue action '{other}'")));
                    }
                };
                Ok(DjCommand::Cue { deck, action })
            }
            "deck.loop" => {
                let deck = parse_deck(args, "deck")?;
                let start = args.get("start").and_then(Value::as_u64);
                let end = args.get("end").and_then(Value::as_u64);
                let region = match (start, end) {
                    (None, None) => None,
                    (Some(start), Some(end)) => {
                        let frames = FrameRange::new(start, end).ok_or_else(|| {
                            ToolError::params("an end no later than the start is not a loop")
                        })?;
                        Some(frames)
                    }
                    _ => {
                        return Err(ToolError::params(
                            "start and end are both required, or neither",
                        ));
                    }
                };
                Ok(DjCommand::SetLoop { deck, region })
            }
            "deck.loop_mode" => Ok(DjCommand::SetLoopMode {
                deck: parse_deck(args, "deck")?,
                enabled: arg_bool(args, "enabled")?,
            }),
            "deck.tempo_ratio" => Ok(DjCommand::SetTempoRatio {
                deck: parse_deck(args, "deck")?,
                ratio: arg_f64(args, "ratio")?,
            }),
            "library.load" => Ok(DjCommand::Load {
                deck: parse_deck(args, "deck")?,
                path: arg_str(args, "path")?.to_owned(),
            }),
            "library.import_cancel" => Ok(DjCommand::ImportCancel),
            "library.analyze_cancel" => Ok(DjCommand::AnalyzeCancel),
            "library.stem_selection" => {
                let deck = parse_deck(args, "deck")?;
                let selection = args
                    .get("selection")
                    .and_then(Value::as_array)
                    .ok_or_else(|| ToolError::params("the 'selection' argument is required"))?;
                if selection.len() != 4 {
                    return Err(ToolError::params(
                        "selection is the four playable lanes (vocals, drums, bass, other): exactly 4 booleans",
                    ));
                }
                let mut lanes = [false; 4];
                for (index, lane) in selection.iter().enumerate() {
                    lanes[index] = lane.as_bool().ok_or_else(|| {
                        ToolError::params(format!("selection[{index}] must be a boolean"))
                    })?;
                }
                Ok(DjCommand::SetStemSelection {
                    deck,
                    selection: lanes,
                })
            }
            "library.plan_playlist" => Ok(DjCommand::PlanPlaylist {
                request: parse_plan_request(args)?,
            }),
            "library.automix" => self.build_automix_command(args),
            "preview.play" => {
                let op = arg_str(args, "op")?;
                let action = match op {
                    "start" => PreviewAction::Start {
                        path: arg_str(args, "path")?.to_owned(),
                    },
                    "start_cursor" => PreviewAction::StartCursor,
                    "play" => PreviewAction::Play,
                    "stop" => PreviewAction::Stop,
                    "seek" => PreviewAction::Seek {
                        position_frames: arg_u64(args, "position_frames")?,
                    },
                    "gain" => PreviewAction::Gain {
                        gain_db: arg_f64(args, "gain_db")? as f32,
                    },
                    other => {
                        return Err(ToolError::params(format!(
                            "unknown preview operation '{other}'"
                        )));
                    }
                };
                Ok(DjCommand::Preview(action))
            }
            "mixer.record_toggle" => Ok(DjCommand::RecordToggle),
            "mixer.deck_fx" => Ok(DjCommand::SetDeckFx {
                deck: parse_deck(args, "deck")?,
                patch: parse_fx_patch(args)?,
            }),
            "mixer.section_slot" => {
                let section = arg_u8(args, "section")?;
                if section > 1 {
                    return Err(ToolError::params("section must be 0 or 1"));
                }
                let slot = arg_u8(args, "slot")?;
                if slot > 3 {
                    return Err(ToolError::params("slot must be 0..4"));
                }
                Ok(DjCommand::SetSectionSlot {
                    section,
                    slot,
                    patch: parse_fx_patch(args)?,
                })
            }
            "ui.action" => Ok(DjCommand::Action {
                name: arg_str(args, "name")?.to_owned(),
                browser_cursor: args
                    .get("cursor")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                browser_open: arg_bool_default(args, "browser_open", false),
            }),
            "ui.browser_show" => Ok(DjCommand::BrowserShow {
                open: arg_bool(args, "open")?,
            }),
            "ui.browser_toggle" => Ok(DjCommand::BrowserToggle),
            "ui.panel_present" => Ok(DjCommand::PanelPresent {
                present: arg_bool(args, "present")?,
            }),
            "ui.panel_deck" => {
                let side = match arg_str(args, "side")? {
                    "left" => PanelSide::Left,
                    "right" => PanelSide::Right,
                    other => {
                        return Err(ToolError::params(format!("unknown panel side '{other}'")));
                    }
                };
                Ok(DjCommand::PanelDeck {
                    side,
                    deck: parse_deck(args, "deck")?,
                })
            }
            "ui.browser_place_step" => Ok(DjCommand::BrowserPlaceStep {
                delta: arg_i32(args, "delta")?,
            }),
            "ui.browser_place_toggle" => Ok(DjCommand::BrowserPlaceToggle),
            "ui.browser_cursor" => Ok(DjCommand::BrowserCursor {
                path: arg_str(args, "path")?.to_owned(),
            }),
            "ui.browser_step" => Ok(DjCommand::BrowserStep {
                delta: arg_i32(args, "delta")?,
            }),
            "ui.grid_modes" => Ok(DjCommand::SetGridModes {
                snap: arg_bool(args, "snap")?,
                quantize: arg_bool(args, "quantize")?,
            }),
            _ => Err(ToolError::unknown_tool(name)),
        }
    }

    /// Build the playlist command for `library.playlists`.
    fn build_playlist_command(&self, args: &Value) -> Result<DjCommand, ToolError> {
        let op = arg_str(args, "op")?;
        let op = match op {
            "create" => PlaylistOp::Create {
                name: arg_str(args, "name")?.to_owned(),
                folder: arg_str(args, "folder").unwrap_or_default().to_owned(),
            },
            "rename" => PlaylistOp::Rename {
                playlist: arg_i64(args, "playlist")?,
                name: arg_str(args, "name")?.to_owned(),
            },
            "delete" => PlaylistOp::Delete {
                playlist: arg_i64(args, "playlist")?,
            },
            "move" => PlaylistOp::Move {
                playlist: arg_i64(args, "playlist")?,
                folder: arg_str(args, "folder").unwrap_or_default().to_owned(),
            },
            "add_tracks" => PlaylistOp::AddTracks {
                playlist: arg_i64(args, "playlist")?,
                tracks: arg_strings(args, "fingerprints")?
                    .into_iter()
                    .map(|fingerprint| PlaylistAdd {
                        fingerprint,
                        path: arg_str(args, "path").unwrap_or_default().to_owned(),
                    })
                    .collect(),
            },
            "remove_rows" => PlaylistOp::RemoveRows {
                playlist: arg_i64(args, "playlist")?,
                positions: arg_usize_array(args, "positions")?,
            },
            "reorder" => PlaylistOp::Reorder {
                playlist: arg_i64(args, "playlist")?,
                from: arg_usize(args, "from_row")?,
                to: arg_usize(args, "to_row")?,
            },
            "remove_duplicates" => PlaylistOp::RemoveDuplicates {
                playlist: arg_i64(args, "playlist")?,
            },
            "folder_create" => PlaylistOp::FolderCreate {
                path: arg_str(args, "path")?.to_owned(),
            },
            "folder_rename" => PlaylistOp::FolderRename {
                from: arg_str(args, "from")?.to_owned(),
                to: arg_str(args, "to")?.to_owned(),
            },
            "folder_delete" => PlaylistOp::FolderDelete {
                path: arg_str(args, "path")?.to_owned(),
            },
            other => return Err(ToolError::params(format!("unknown playlist op '{other}'"))),
        };
        Ok(DjCommand::Playlists { op })
    }

    /// Build the model command for `library.model`.
    fn build_model_command(&self, args: &Value) -> Result<DjCommand, ToolError> {
        let op = arg_str(args, "op")?;
        let model = match op {
            "download" => ModelOp::Download {
                variant: arg_str(args, "variant")?.to_owned(),
            },
            "delete" => ModelOp::Delete {
                variant: arg_str(args, "variant")?.to_owned(),
            },
            "download_asset" => ModelOp::DownloadAsset {
                id: arg_str(args, "id")?.to_owned(),
                variant: arg_str(args, "variant")?.to_owned(),
            },
            "install_runtime" => ModelOp::InstallRuntime,
            "delete_runtime" => ModelOp::DeleteRuntime,
            other => return Err(ToolError::params(format!("unknown model op '{other}'"))),
        };
        Ok(DjCommand::Model { op: model })
    }

    /// Destructive groups the tool carries, including every protected operation in a script.
    fn destructive_groups_for(&self, name: &str, args: &Value) -> Vec<&'static str> {
        if name == "library.playlists" {
            let op = args.get("op").and_then(Value::as_str).unwrap_or("");
            return match op {
                "delete" | "remove_rows" | "remove_duplicates" | "folder_delete" => {
                    vec!["playlists"]
                }
                _ => Vec::new(),
            };
        }
        if name == "script.load" {
            return args
                .get("json")
                .and_then(Value::as_str)
                .map(script_destructive_groups)
                .unwrap_or_default();
        }
        crate::tools::tools_for(self.config.mcp.mode)
            .into_iter()
            .find(|tool| tool.name == name)
            .and_then(|tool| tool.destructive_group)
            .into_iter()
            .collect()
    }

    /// Refresh or clear the hand lease.
    fn refresh_hand_lease(&self, args: &Value) -> Result<(), ToolError> {
        let engaged = arg_bool(args, "engaged")?;
        if !engaged {
            let mut guard = self.hand_lease.lock().unwrap_or_else(|e| e.into_inner());
            *guard = None;
            return Ok(());
        }
        let deck = parse_deck(args, "deck")?;
        {
            let mut guard = self.hand_lease.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(HandLease {
                deck,
                heartbeat_at: Instant::now(),
            });
        }
        let lease = self.hand_lease.clone();
        let socket = self.tool_socket.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let release = {
                let mut guard = lease.lock().unwrap_or_else(|e| e.into_inner());
                match guard.as_ref() {
                    Some(hand) if hand.heartbeat_at.elapsed() >= Duration::from_secs(2) => {
                        let deck = hand.deck;
                        *guard = None;
                        Some(deck)
                    }
                    _ => None,
                }
            };
            if let Some(deck) = release
                && let Ok((mut connection, _welcome)) =
                    dj_bridge::connect_with_timeout(&socket, Some(Duration::from_secs(10)))
            {
                let scheduled = ScheduledCommand {
                    id: 0,
                    effective_sample: 0,
                    command: DjCommand::Hand {
                        deck,
                        speed: 0.0,
                        held: false,
                    },
                };
                let _ = connection.send_client(&dj_bridge::ClientMessage::Command(scheduled));
            }
        });
        Ok(())
    }

    /// Record the call in the journal. Never fails.
    fn record_audit(&self, name: &str, args: &Value, outcome: impl Into<String>) {
        self.audit.record(name, args, outcome);
    }

    /// Facts about the engine itself.
    fn engine_facts(&self) -> Value {
        let snapshot = self.snapshot();
        json!({
            "name": "hauler-engine",
            "build": self.build,
            "epoch": self.epoch,
            "state_protocol": self.state_protocol,
            "audio_clock_samples": snapshot.as_ref().map(|s| s.audio_clock_samples).unwrap_or(0),
            "sample_rate": snapshot.as_ref().map(|s| s.sample_rate).unwrap_or(0),
        })
    }

    /// A page of the collection, going through the engine like any other client.
    fn query_collection(&self, args: &Value) -> Result<Value, ToolError> {
        self.query_collection_page(args)
    }

    /// The shared collection-page path: parse, validate, send, wait for the page.
    fn query_collection_page(&self, args: &Value) -> Result<Value, ToolError> {
        let id = self.next_command_id.fetch_add(1, Ordering::SeqCst);
        let mut query = parse_collection_query(args)?;
        query.id = id;
        query.validate().map_err(ToolError::params)?;

        let genres_only = query.genres_only;
        let _ = self.send_and_wait(id, DjCommand::QueryCollection { query })?;

        // The answer travels through the shared snapshot: it is set before the ack is sent.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(snapshot) = self.snapshot() {
                if genres_only {
                    // The genre answer carries no marker; the ack is the answer.
                    return Ok(json!({
                        "id": id,
                        "genres": snapshot.genres,
                    }));
                }
                if let Some(collection) = snapshot.collection
                    && collection.id == id
                {
                    return Ok(json!({
                        "id": id,
                        "rows": collection.rows,
                        "total": collection.total,
                    }));
                }
            }
            if Instant::now() > deadline {
                return Err(ToolError::engine(
                    "the engine answered the query but the page did not arrive in time",
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The shared script.get path: send the question, wait for the answer that travels through the snapshot.
    fn get_script(&self, args: &Value) -> Result<Value, ToolError> {
        let id = self.next_command_id.fetch_add(1, Ordering::SeqCst);
        let script_id = arg_str(args, "id")?.to_owned();
        let _ = self.send_and_wait(
            id,
            DjCommand::Script {
                op: ScriptOp::Get {
                    id: script_id.clone(),
                },
            },
        )?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(snapshot) = self.snapshot()
                && let Some(answer) = snapshot.script_definition
                && answer.id == id
            {
                return Ok(json!({
                    "id": answer.id,
                    "script": answer.script,
                }));
            }
            if Instant::now() > deadline {
                return Err(ToolError::engine(
                    "the engine answered the query but the script definition did not arrive in time",
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The playlist auto-mix gesture: the player is not the window's state.
    fn build_automix_command(&self, args: &Value) -> Result<DjCommand, ToolError> {
        Ok(DjCommand::AutoMix {
            op: parse_automix_op(args)?,
        })
    }

    /// A page of one playlist.
    fn query_playlist(&self, args: &Value) -> Result<Value, ToolError> {
        let id = self.next_command_id.fetch_add(1, Ordering::SeqCst);
        let Some(playlist) = args.get("playlist").and_then(Value::as_i64) else {
            return Err(ToolError::params("the 'playlist' argument is required"));
        };
        let mut query = PlaylistQuery {
            id,
            playlist,
            search: None,
            offset: 0,
            limit: 100,
        };
        if let Some(search) = args.get("search").and_then(Value::as_str) {
            query.search = Some(search.to_owned());
        }
        if let Some(offset) = args.get("offset").and_then(Value::as_u64) {
            query.offset = offset as usize;
        }
        if let Some(limit) = args.get("limit").and_then(Value::as_u64) {
            query.limit = limit as usize;
        }

        let _ = self.send_and_wait(id, DjCommand::QueryPlaylist { query })?;

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(snapshot) = self.snapshot()
                && let Some(page) = snapshot.playlist_page
                && page.id == id
            {
                return Ok(json!({
                    "id": id,
                    "rows": page.rows,
                    "total": page.total,
                }));
            }
            if Instant::now() > deadline {
                return Err(ToolError::engine(
                    "the engine answered the playlist query but the page did not arrive in time",
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Send one command to the engine and wait for its ack.
    fn send_and_wait(&self, id: u64, command: DjCommand) -> Result<Ack, ToolError> {
        let mut guard = self
            .tool_connection
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(self.open_tool_connection()?);
        }
        let Some(connection) = guard.as_mut() else {
            return Err(ToolError::engine("the tool connection is not open"));
        };
        let scheduled = ScheduledCommand {
            id,
            effective_sample: 0,
            command,
        };
        connection
            .send_client(&ClientMessage::Command(scheduled))
            .map_err(|error| ToolError::engine(format!("cannot send the command: {error}")))?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let message = connection
                .recv_server()
                .map_err(|error| ToolError::engine(format!("engine went quiet: {error}")))?;
            if let ServerMessage::Ack(ack) = message
                && ack.command_id == id
            {
                return match ack.status {
                    AckStatus::Applied { .. } | AckStatus::Accepted => Ok(ack),
                    AckStatus::Rejected(reason) => Err(ToolError::engine(format!(
                        "the engine rejected the command: {reason:?}"
                    ))),
                };
            }
            // Someone else's answer or a snapshot: keep reading.
            if Instant::now() > deadline {
                return Err(ToolError::engine(
                    "the engine did not answer the command in time",
                ));
            }
        }
    }

    /// Open a dedicated write-side connection for tool calls.
    fn open_tool_connection(&self) -> Result<Connection, ToolError> {
        // The tool connection is the server's own: no subscribe, so it only receives acks.
        let (connection, _welcome) =
            dj_bridge::connect_with_timeout(&self.socket_path(), Some(Duration::from_secs(10)))
                .map_err(|error| {
                    ToolError::engine(format!("cannot connect to the engine: {error}"))
                })?;
        connection
            .set_read_timeout(Duration::from_millis(250))
            .map_err(|error| ToolError::engine(format!("cannot read the engine: {error}")))?;
        Ok(connection)
    }

    /// The socket path of the engine this connection belongs to.
    fn socket_path(&self) -> std::path::PathBuf {
        self.tool_socket.clone()
    }
}

/// Every tool's argument helpers. Params errors, never panics.
/// Parse the whole effect patch an effect tool carries: a partial patch would make the engine guess.
fn parse_fx_patch(args: &Value) -> Result<FxPatch, ToolError> {
    let patch = args
        .get("patch")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ToolError::params("the 'patch' argument is required and must be an object")
        })?;
    let kind_text = patch
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::params("patch.kind is required"))?;
    let kind: FxKind = serde_json::from_value(json!(kind_text))
        .map_err(|_| ToolError::params(format!("unknown effect kind '{kind_text}'")))?;
    let amount = patch
        .get("amount")
        .and_then(Value::as_f64)
        .ok_or_else(|| ToolError::params("patch.amount is required"))? as f32;
    if !amount.is_finite() {
        return Err(ToolError::params("patch.amount must be finite"));
    }
    let enabled = patch
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| ToolError::params("patch.enabled is required"))?;
    Ok(FxPatch {
        kind,
        amount,
        enabled,
    })
}

fn optional_strings(args: &Value, key: &str) -> Result<Vec<String>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(ToolError::params(format!(
                        "'{key}' must be an array of strings"
                    )));
                };
                out.push(text.to_owned());
            }
            Ok(out)
        }
        Some(_) => Err(ToolError::params(format!(
            "'{key}' must be an array of strings"
        ))),
    }
}

fn optional_string(args: &Value, key: &str) -> Result<Option<String>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(ToolError::params(format!("'{key}' must be a string"))),
    }
}

fn optional_f64(args: &Value, key: &str) -> Result<Option<f64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .map(Some)
            .ok_or_else(|| ToolError::params(format!("'{key}' must be a number"))),
    }
}

fn parse_energy_segments(args: &Value) -> Result<Vec<PlaylistEnergySegment>, ToolError> {
    let Some(segments) = args.get("energy_segments").and_then(Value::as_array) else {
        if args
            .get("energy_segments")
            .is_some_and(|value| !value.is_null())
        {
            return Err(ToolError::params("'energy_segments' must be an array"));
        }
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(segments.len());
    for (index, segment) in segments.iter().enumerate() {
        let duration_seconds = segment
            .get("duration_seconds")
            .and_then(Value::as_f64)
            .ok_or_else(|| {
                ToolError::params(format!(
                    "energy_segments[{index}].duration_seconds is required"
                ))
            })?;
        let energy = segment
            .get("energy")
            .and_then(Value::as_f64)
            .ok_or_else(|| {
                ToolError::params(format!("energy_segments[{index}].energy is required"))
            })? as f32;
        if !duration_seconds.is_finite() || duration_seconds <= 0.0 {
            return Err(ToolError::params(format!(
                "energy_segments[{index}].duration_seconds must be a positive finite number"
            )));
        }
        if !(0.0..=1.0).contains(&energy) {
            return Err(ToolError::params(format!(
                "energy_segments[{index}].energy must be 0.0..=1.0"
            )));
        }
        out.push(PlaylistEnergySegment {
            duration_seconds,
            energy,
        });
    }
    Ok(out)
}

/// The playlist preview request: durations are the hard constraints, everything else optional.
fn parse_plan_request(args: &Value) -> Result<PlaylistPlanRequest, ToolError> {
    let duration_min = arg_f64(args, "duration_min_seconds")?;
    let duration_max = arg_f64(args, "duration_max_seconds")?;
    if !duration_min.is_finite() || duration_min < 0.0 {
        return Err(ToolError::params(
            "duration_min_seconds must be a non-negative finite number",
        ));
    }
    if !duration_max.is_finite() || duration_max < 0.0 {
        return Err(ToolError::params(
            "duration_max_seconds must be a non-negative finite number",
        ));
    }
    if duration_min > duration_max {
        return Err(ToolError::params(
            "duration_min_seconds must not exceed duration_max_seconds",
        ));
    }
    Ok(PlaylistPlanRequest {
        genres: optional_strings(args, "genres")?,
        duration_min_seconds: duration_min,
        duration_max_seconds: duration_max,
        energy_segments: parse_energy_segments(args)?,
        start_fingerprint: optional_string(args, "start_fingerprint")?,
    })
}

/// The playlist auto-mix gesture.
fn parse_automix_op(args: &Value) -> Result<AutoMixOp, ToolError> {
    let op = arg_str(args, "op")?;
    match op {
        "stop" => Ok(AutoMixOp::Stop),
        "next" => Ok(AutoMixOp::Next),
        "start" => {
            let playlist = arg_i64(args, "playlist")?;
            let fade_seconds = optional_f64(args, "fade_seconds")?.unwrap_or(0.0);
            if !fade_seconds.is_finite() || fade_seconds < 0.0 {
                return Err(ToolError::params(
                    "fade_seconds must be a non-negative finite number",
                ));
            }
            let from = match args.get("from") {
                None | Some(Value::Null) => 0,
                Some(value) => value
                    .as_u64()
                    .map(|value| value as usize)
                    .ok_or_else(|| ToolError::params("'from' must be a non-negative integer"))?,
            };
            let beat_match = arg_bool_default(args, "beat_match", true);
            let beat_match_percent = arg_f64_default(args, "beat_match_percent", 10.0);
            if !beat_match_percent.is_finite() || beat_match_percent < 0.0 {
                return Err(ToolError::params(
                    "beat_match_percent must be a non-negative finite number",
                ));
            }
            Ok(AutoMixOp::Start {
                playlist,
                from,
                fade_seconds,
                beat_match,
                beat_match_percent,
            })
        }
        other => Err(ToolError::params(format!(
            "unknown auto-mix operation '{other}'"
        ))),
    }
}

/// Parse the arguments of a collection query, shared by the tool and the resource.
fn parse_collection_query(args: &Value) -> Result<CollectionQuery, ToolError> {
    let mut query = CollectionQuery {
        id: 0,
        order: Vec::new(),
        genres: Vec::new(),
        search: None,
        offset: 0,
        limit: 100,
        roots: Vec::new(),
        genres_only: false,
        bpm_min: None,
        bpm_max: None,
        keys: Vec::new(),
        lock: None,
    };
    if let Some(search) = args.get("search").and_then(Value::as_str) {
        query.search = Some(search.to_owned());
    }
    if let Some(roots) = args.get("roots").and_then(Value::as_array) {
        query.roots = roots
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    }
    if let Some(genres) = args.get("genres").and_then(Value::as_array) {
        query.genres = genres
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    }
    if let Some(genres_only) = args.get("genres_only").and_then(Value::as_bool) {
        query.genres_only = genres_only;
    }
    if let Some(order) = args.get("order").and_then(Value::as_array) {
        query.order = order
            .iter()
            .filter_map(|entry| {
                let column = entry.get("column").and_then(Value::as_str)?;
                let ascending = entry
                    .get("ascending")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                Some(CollectionOrder {
                    column: match column {
                        "artist" => CollectionSort::Artist,
                        "album" => CollectionSort::Album,
                        "title" => CollectionSort::Title,
                        "bpm" => CollectionSort::Bpm,
                        "key" => CollectionSort::Key,
                        "time" => CollectionSort::Time,
                        _ => return None,
                    },
                    ascending,
                })
            })
            .collect();
    }
    if let Some(bpm_min) = args.get("bpm_min").and_then(Value::as_f64) {
        query.bpm_min = Some(bpm_min);
    }
    if let Some(bpm_max) = args.get("bpm_max").and_then(Value::as_f64) {
        query.bpm_max = Some(bpm_max);
    }
    if let Some(keys) = args.get("keys").and_then(Value::as_array) {
        query.keys = keys
            .iter()
            .filter_map(|key| key.as_str().and_then(dj_domain::normalize_key))
            .collect();
    }
    if let Some(offset) = args.get("offset").and_then(Value::as_u64) {
        query.offset = offset as usize;
    }
    if let Some(limit) = args.get("limit").and_then(Value::as_u64) {
        query.limit = limit as usize;
    }
    if let Some(lock) = args.get("lock").and_then(Value::as_bool) {
        query.lock = Some(lock);
    }
    Ok(query)
}

/// Decode a percent-encoded URI component. `+` decodes to a space.
fn percent_decode(text: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 3;
            continue;
        }
        if bytes[index] == b'+' {
            out.push(b' ');
            index += 1;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_deck(args: &Value, key: &str) -> Result<DeckId, ToolError> {
    let name = arg_str(args, key)?;
    parse_deck_text(name)
}

fn parse_deck_text(text: &str) -> Result<DeckId, ToolError> {
    match text.to_ascii_lowercase().as_str() {
        "a" => Ok(DeckId::A),
        "b" => Ok(DeckId::B),
        "c" => Ok(DeckId::C),
        "d" => Ok(DeckId::D),
        other => Err(ToolError::params(format!("unknown deck '{other}'"))),
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))
}

fn arg_bool(args: &Value, key: &str) -> Result<bool, ToolError> {
    args.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))
}

fn arg_bool_default(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn arg_f64(args: &Value, key: &str) -> Result<f64, ToolError> {
    args.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))
}

fn arg_f64_default(args: &Value, key: &str, default: f64) -> f64 {
    args.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn arg_i32(args: &Value, key: &str) -> Result<i32, ToolError> {
    args.get(key)
        .and_then(Value::as_i64)
        .map(|value| value as i32)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))
}

fn arg_i64(args: &Value, key: &str) -> Result<i64, ToolError> {
    args.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))
}

fn arg_u64(args: &Value, key: &str) -> Result<u64, ToolError> {
    args.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))
}

fn arg_usize(args: &Value, key: &str) -> Result<usize, ToolError> {
    arg_u64(args, key).map(|value| value as usize)
}

fn arg_u8(args: &Value, key: &str) -> Result<u8, ToolError> {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|value| value as u8)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))
}

fn arg_strings(args: &Value, key: &str) -> Result<Vec<String>, ToolError> {
    let array = args
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))?;
    Ok(array
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect())
}

fn arg_usize_array(args: &Value, key: &str) -> Result<Vec<usize>, ToolError> {
    let array = args
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::params(format!("the '{key}' argument is required")))?;
    Ok(array
        .iter()
        .filter_map(Value::as_u64)
        .map(|value| value as usize)
        .collect())
}
