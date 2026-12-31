//! The engine seen by the MCP server over the bridge.
//!
//! `BridgeEngine` connects to the engine's socket as an ordinary client, subscribes to the state
//! publication, and serves the latest snapshot to the MCP layer. It never touches the audio graph:
//! the engine is the only process that owns sound, and the bridge is its only window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use dj_bridge::{ClientMessage, ServerMessage};
use dj_config::Config;
use dj_domain::Snapshot;
use serde_json::{Value, json};

use crate::{EnginePort, McpError, Resource, ToolSpec};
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
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let snapshots_thread = Arc::clone(&snapshots);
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
            _ => Err(McpError::new(
                crate::protocol::INTERNAL,
                format!("unknown resource {uri:?}"),
                404,
            )),
        }
    }

    fn tools(&self, mode: McpMode) -> Vec<ToolSpec> {
        let _ = mode; // mutating tools land in stage 4; read-only ones arrive with tools/call.
        Vec::new()
    }
}
