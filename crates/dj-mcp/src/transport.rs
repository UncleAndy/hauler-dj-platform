//! Streamable HTTP transport: one POST endpoint, no sessions, JSON replies.
//!
//! Per 2026-07-28: one POST `/mcp`, required `Content-Type: application/json`, an `Accept` covering
//! `application/json`, an optional `MCP-Protocol-Version` header that must agree with `_meta`, and a
//! hard size cap on the body. GET is refused.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tiny_http::{Header, Response, ResponseBox, Server};

use crate::EnginePort;
use crate::auth::{bearer_match, origin_allowed};
use crate::protocol::{
    INVALID_PARAMS, INVALID_PROTOCOL_VERSION, MAX_BODY_BYTES, METHOD_NOT_FOUND, PROTOCOL_VERSION,
    parse_request,
};
use crate::tls::TlsIdentity;
use crate::validate;
use dj_config::McpSettings;
use serde_json::{Value, json};

/// The listener: a tiny_http server plus the address it actually bound.
pub struct Listener {
    server: Server,
    bound: String,
    scheme: &'static str,
}

impl Listener {
    pub fn bound(&self) -> String {
        self.bound.clone()
    }

    /// `http` or `https` — the one the handle reports up, and the one the log line uses.
    pub fn scheme(&self) -> &'static str {
        self.scheme
    }
}

pub fn is_loopback(bind: &str) -> bool {
    let Ok(address) = bind.parse::<std::net::IpAddr>() else {
        return false;
    };
    address.is_loopback()
}

/// Open the listener. With a TLS identity the server speaks HTTPS; without one, HTTP.
pub fn open_listener(bind: &str, port: u16, tls: Option<TlsIdentity>) -> Result<Listener, String> {
    let (server, scheme) = match tls {
        Some(identity) => {
            let config = tiny_http::SslConfig {
                certificate: identity.certificate,
                private_key: identity.private_key,
            };
            let server = Server::https((bind, port), config)
                .map_err(|error| format!("cannot bind {bind}:{port} — {error}"))?;
            (server, "https")
        }
        None => {
            let server = Server::http((bind, port))
                .map_err(|error| format!("cannot bind {bind}:{port} — {error}"))?;
            (server, "http")
        }
    };
    let bound = server.server_addr().to_string();
    Ok(Listener {
        server,
        bound,
        scheme,
    })
}

/// The response a request can get. Most requests get a regular `Response`;
/// `subscriptions/listen` gets a dedicated SSE stream writer (tiny_http's Response
/// machinery cannot stream: its chunked encoder only flushes at end-of-body).
enum Responder {
    Response(ResponseBox),
    Sse(SseStream),
}

/// Run the accept loop until `stop` is set. Never returns.
pub fn serve(
    listener: Listener,
    settings: &McpSettings,
    engine: &Arc<dyn EnginePort>,
    build: &str,
    stop: Arc<AtomicBool>,
) {
    let server = listener.server;
    let settings = settings.clone();
    let engine = Arc::clone(engine);
    let build = build.to_string();
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let request = match server.recv_timeout(Duration::from_millis(100)) {
            Ok(Some(request)) => request,
            _ => continue,
        };
        let settings = settings.clone();
        let engine = Arc::clone(&engine);
        let build = build.clone();
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut request = request;
            let responder = handle(&settings, &engine, &build, &stop, &mut request);
            match responder {
                Responder::Response(response) => {
                    let _ = request.respond(response);
                }
                Responder::Sse(mut stream) => {
                    let mut writer = request.into_writer();
                    let _ = stream.write_to(writer.as_mut());
                }
            }
        });
    }
}

fn json_header() -> Header {
    Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
        .unwrap_or_else(|_| panic!("application/json header fits"))
}

fn text_header(content_type: &str) -> Header {
    Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes())
        .unwrap_or_else(|_| panic!("content type header fits"))
}

fn reply_text(status: u16, content_type: &str, body: &str) -> ResponseBox {
    Response::from_string(body.to_string())
        .with_status_code(tiny_http::StatusCode(status))
        .with_header(text_header(content_type))
        .boxed()
}

fn reply_json(status: u16, body: &Value) -> ResponseBox {
    let text = serde_json::to_string(body)
        .unwrap_or_else(|error| format!("{{\"jsonrpc\":\"2.0\",\"error\":{{\"code\":-32603,\"message\":\"serialize error: {error}\"}}}}"));
    Response::from_string(text)
        .with_status_code(tiny_http::StatusCode(status))
        .with_header(json_header())
        .boxed()
}

fn rpc_response(id: Option<Value>, result: Value) -> ResponseBox {
    reply_json(
        200,
        &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    )
}

fn rpc_error(status: u16, id: Option<Value>, code: i32, message: &str) -> ResponseBox {
    reply_json(
        status,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message },
        }),
    )
}

fn field(headers: &[tiny_http::Header], name: &'static str) -> Option<String> {
    headers
        .iter()
        .find(|header| header.field.equiv(name))
        .map(|header| header.value.to_string())
}

fn handle(
    settings: &McpSettings,
    engine: &Arc<dyn EnginePort>,
    build: &str,
    stop: &Arc<AtomicBool>,
    request: &mut tiny_http::Request,
) -> Responder {
    let method = request.method().as_str().to_string();
    if method != "POST" {
        return Responder::Response(reply_text(405, "text/plain", "method not allowed"));
    }
    if !request.url().starts_with("/mcp") {
        return Responder::Response(reply_text(404, "text/plain", "no such path"));
    }

    let mut body = Vec::new();
    let mut reader = request.as_reader();
    if std::io::Read::read_to_end(&mut reader, &mut body).is_err() {
        return Responder::Response(rpc_error(
            400,
            None,
            crate::protocol::PARSE_ERROR,
            "cannot read request body",
        ));
    }
    if body.len() > MAX_BODY_BYTES {
        return Responder::Response(rpc_error(
            413,
            None,
            crate::protocol::PARSE_ERROR,
            "request body too large",
        ));
    }

    let content_type = field(request.headers(), "content-type").unwrap_or_default();
    if !content_type.to_lowercase().starts_with("application/json") {
        return Responder::Response(rpc_error(
            400,
            None,
            crate::protocol::INVALID_REQUEST,
            "Content-Type must be application/json",
        ));
    }

    let version_header = field(request.headers(), "mcp-protocol-version");
    let origin = field(request.headers(), "origin");
    let authorization = field(request.headers(), "authorization");

    if settings.require_token {
        let ok = authorization
            .as_deref()
            .is_some_and(|authz| bearer_match(authz, &settings.token));
        if !ok {
            return Responder::Response(rpc_error(
                401,
                None,
                crate::protocol::UNAUTHORIZED,
                "missing or invalid bearer token",
            ));
        }
    }
    if settings.check_origin && !origin_allowed(origin.as_deref(), &settings.allowed_origins) {
        return Responder::Response(rpc_error(
            403,
            None,
            crate::protocol::FORBIDDEN,
            "origin is not allowed",
        ));
    }

    let text = String::from_utf8_lossy(&body).to_string();
    let rpc = match parse_request(&text) {
        Ok(request) => request,
        Err(error) => {
            return Responder::Response(rpc_error(400, None, error.code, &error.message));
        }
    };

    let meta_version = rpc.meta_protocol_version().map(str::to_owned);
    match (version_header.as_deref(), meta_version.as_deref()) {
        (Some(header), Some(meta)) if header != meta => {
            return Responder::Response(rpc_error(
                400,
                None,
                INVALID_PROTOCOL_VERSION,
                "HeaderMismatch: MCP-Protocol-Version and _meta.protocolVersion differ",
            ));
        }
        (Some(header), _) if header != PROTOCOL_VERSION => {
            return Responder::Response(rpc_error(
                400,
                None,
                INVALID_PROTOCOL_VERSION,
                &format!("UnsupportedProtocolVersionError: {header}"),
            ));
        }
        (_, Some(meta)) if meta != PROTOCOL_VERSION => {
            return Responder::Response(rpc_error(
                400,
                None,
                INVALID_PROTOCOL_VERSION,
                &format!("UnsupportedProtocolVersionError: {meta}"),
            ));
        }
        _ => {}
    }

    if rpc.is_notification() {
        return Responder::Response(reply_text(202, "text/plain", ""));
    }

    let id = rpc.id.clone().unwrap_or(Value::Null);
    match rpc.method.as_str() {
        "server/discover" => {
            Responder::Response(rpc_response(Some(id), crate::protocol::discover(build)))
        }
        "tools/list" => Responder::Response(tools_list(settings, engine, rpc.params.as_ref(), id)),
        "prompts/list" => {
            Responder::Response(rpc_response(Some(id), crate::prompts::list_result()))
        }
        "prompts/get" => Responder::Response(prompts_get(rpc.params.as_ref(), id)),
        "resources/list" => Responder::Response(resources_list(engine, rpc.params.as_ref(), id)),
        "resources/templates/list" => Responder::Response(resources_templates(id)),
        "resources/read" => Responder::Response(resources_read(engine, rpc.params.as_ref(), id)),
        "subscriptions/listen" => {
            subscriptions_listen(engine, rpc.params.as_ref(), id.clone(), Arc::clone(stop))
        }
        "tools/call" => Responder::Response(tools_call(settings, engine, rpc.params.as_ref(), id)),
        _ => Responder::Response(rpc_error(
            200,
            Some(id),
            METHOD_NOT_FOUND,
            &format!("unknown method '{}'", rpc.method),
        )),
    }
}

fn prompts_get(params: Option<&Value>, id: Value) -> ResponseBox {
    let Some(name) = params
        .and_then(|params| params.get("name"))
        .and_then(Value::as_str)
    else {
        return rpc_error(
            200,
            Some(id),
            INVALID_PARAMS,
            "missing required string parameter 'name'",
        );
    };
    match crate::prompts::get_result(name) {
        Some(result) => rpc_response(Some(id), result),
        None => rpc_error(
            200,
            Some(id),
            INVALID_PARAMS,
            &format!("unknown prompt '{name}'"),
        ),
    }
}

fn list_page(params: Option<&Value>, default: usize) -> (usize, Option<String>) {
    let mut page_size = default;
    let mut cursor = None;
    if let Some(params) = params {
        if let Some(limit) = params.get("limit").and_then(Value::as_u64)
            && (1..=1_000).contains(&limit)
        {
            page_size = limit as usize;
        }
        cursor = params
            .get("cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    (page_size, cursor)
}

fn paginate<T>(
    items: Vec<T>,
    cursor: Option<String>,
    page_size: usize,
) -> (Vec<T>, Option<String>) {
    let start = cursor
        .as_deref()
        .and_then(|text| text.parse::<usize>().ok())
        .unwrap_or(0);
    let end = start.saturating_add(page_size);
    let page: Vec<T> = items.into_iter().skip(start).take(page_size).collect();
    let next = if page.len() == page_size {
        Some(end.to_string())
    } else {
        None
    };
    (page, next)
}

fn tools_list(
    settings: &McpSettings,
    engine: &Arc<dyn EnginePort>,
    params: Option<&Value>,
    id: Value,
) -> ResponseBox {
    let (page_size, cursor) = list_page(params, 500);
    let tools = engine.tools(settings.mode);
    let (page, next) = paginate(tools, cursor, page_size);
    let tools: Vec<Value> = page
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "title": tool.title,
                "description": tool.description,
                "inputSchema": tool.input_schema,
                "annotations": tool.annotations,
            })
        })
        .collect();
    // 2026-07-28 envelope: tools/list requires cacheScope, resultType and ttlMs.
    rpc_response(
        Some(id),
        json!({
            "cacheScope": "private",
            "resultType": "complete",
            "ttlMs": 0,
            "tools": tools,
            "nextCursor": next,
        }),
    )
}

fn resources_list(engine: &Arc<dyn EnginePort>, params: Option<&Value>, id: Value) -> ResponseBox {
    let (page_size, cursor) = list_page(params, 500);
    let resources = engine.resources();
    let (page, next) = paginate(resources, cursor, page_size);
    let resources: Vec<Value> = page
        .iter()
        .map(|res| {
            json!({
                "uri": res.uri,
                "name": res.name,
                "mimeType": res.mime_type,
                "uriTemplate": res.uri_template,
            })
        })
        .collect();
    // 2026-07-28 envelope: resources/list requires the same three fields.
    rpc_response(
        Some(id),
        json!({
            "cacheScope": "private",
            "resultType": "complete",
            "ttlMs": 0,
            "resources": resources,
            "nextCursor": next,
        }),
    )
}

fn tools_call(
    settings: &McpSettings,
    engine: &Arc<dyn EnginePort>,
    params: Option<&Value>,
    id: Value,
) -> ResponseBox {
    let Some(params) = params else {
        return rpc_error(400, Some(id), INVALID_PARAMS, "missing params");
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return rpc_error(
            400,
            Some(id),
            INVALID_PARAMS,
            "missing required string parameter 'name'",
        );
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or(Value::Object(serde_json::Map::new()));

    // The tool must be offered in this mode; hidden tools are refused, not listed.
    let offered = engine.tools(settings.mode);
    let Some(spec) = offered.iter().find(|tool| tool.name == name) else {
        return rpc_error(
            400,
            Some(id),
            INVALID_PARAMS,
            &format!("tool '{name}' is not available in this mode"),
        );
    };
    if let Err(message) = validate::validate(&spec.input_schema, &args) {
        return rpc_error(
            400,
            Some(id),
            INVALID_PARAMS,
            &format!("invalid arguments: {message}"),
        );
    }

    match engine.call_tool(name, args) {
        Ok(result) => rpc_response(
            Some(id),
            json!({
                "cacheScope": "private",
                "resultType": "complete",
                "ttlMs": 0,
                "content": [{"type": "text", "text": result.to_string()}],
                "isError": false,
            }),
        ),
        Err(crate::ToolError::UnknownTool(name)) => rpc_error(
            400,
            Some(id),
            INVALID_PARAMS,
            &format!("unknown tool '{name}'"),
        ),
        Err(crate::ToolError::Params(message)) => {
            rpc_error(400, Some(id), INVALID_PARAMS, &message)
        }
        Err(crate::ToolError::Engine(message)) => rpc_response(
            Some(id),
            json!({
                "cacheScope": "private",
                "resultType": "complete",
                "ttlMs": 0,
                "content": [{"type": "text", "text": message}],
                "isError": true,
            }),
        ),
        Err(crate::ToolError::DestructiveGroup(group)) => rpc_error(
            400,
            Some(id),
            INVALID_PARAMS,
            &format!(
                "destructive group '{group}' is disabled by config — enable it in [mcp.destructive] and restart the engine"
            ),
        ),
    }
}

fn resources_templates(id: Value) -> ResponseBox {
    let templates = vec![
        json!({
            "uriTemplate": "hauler://library/tracks{?search,roots,genres,order,bpm_min,bpm_max,keys,offset,limit}",
            "name": "Library tracks",
            "description": "The collection, with the full query contract (filters, sorting, BPM range and keys).",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "hauler://library/playlists/{id}{?search,offset,limit}",
            "name": "Playlist rows",
            "description": "One playlist's rows, in the DJ's order; search, offset and limit are accepted.",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "hauler://library/genres{?search,roots,genres}",
            "name": "Library genres",
            "description": "The playlist-genre histogram: which genres are in the collection and how many of each.",
            "mimeType": "application/json",
        }),
    ];
    // 2026-07-28 envelope: resources/templates/list requires the same three fields.
    rpc_response(
        Some(id),
        json!({
            "cacheScope": "private",
            "resultType": "complete",
            "ttlMs": 0,
            "templates": templates,
        }),
    )
}

fn resources_read(engine: &Arc<dyn EnginePort>, params: Option<&Value>, id: Value) -> ResponseBox {
    let Some(params) = params else {
        return rpc_error(400, Some(id), INVALID_PARAMS, "missing params");
    };
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return rpc_error(
            400,
            Some(id),
            INVALID_PARAMS,
            "missing required string parameter 'uri'",
        );
    };
    match engine.read_resource(uri) {
        Ok(content) => rpc_response(
            Some(id),
            json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": content.to_string(),
                }],
            }),
        ),
        Err(error) => rpc_error(error.http_status, Some(id), error.code, &error.message),
    }
}

// ---------------------------------------------------------------------------
// subscriptions/listen (2026-07-28): an SSE stream of resource-update events.
//
// The client posts `subscriptions/listen` with a `notifications` filter; the server answers with
// a `text/event-stream` body whose frames carry one JSON-RPC message each. The first frame is the
// acknowledgment (the honored subset of the filter); every following frame is a notification the
// client opted in to; on shutdown a graceful-closure result frame is written and the stream
// closes. Because tiny_http cannot stream (its chunked encoder flushes only at end-of-body), the
// stream is written directly through the request's raw writer instead of a `Response`.
// ---------------------------------------------------------------------------

/// One resource-update stream. `write_to` writes the acknowledgment first, then one
/// `notifications/resources/updated` frame per watched URI whenever the snapshot generation moves,
/// then a graceful-closure JSON-RPC result frame on shutdown, then closes the writer.
struct SseStream {
    // private: only used within this module's worker
    /// The acknowledgment frame, written exactly once at the start of the stream.
    ack: String,
    /// The resource URIs to watch, validated against the engine's resource set.
    watched: Vec<String>,
    /// The subscription id: the JSON-RPC id of the originating `subscriptions/listen` request.
    subscription_id: Value,
    /// The engine, polled for its snapshot generation.
    engine: Arc<dyn EnginePort>,
    /// Set when the server is shutting down: the stream ends with a completion result.
    stop: Arc<AtomicBool>,
    /// The generation seen when the stream opened (the baseline for update frames).
    last_generation: u64,
    /// When the last keepalive comment was written.
    keepalive_at: Instant,
    /// Whether the acknowledgment frame has been written.
    wrote_ack: bool,
}

impl SseStream {
    /// Write the whole stream to `writer`: headers, ack, updates, completion — then return.
    fn write_to(&mut self, writer: &mut dyn Write) -> std::io::Result<()> {
        writer.write_all(b"HTTP/1.1 200 OK\r\n")?;
        writer.write_all(b"Content-Type: text/event-stream\r\n")?;
        writer.write_all(b"Cache-Control: no-cache, no-transform\r\n")?;
        writer.write_all(b"Connection: keep-alive\r\n")?;
        writer.write_all(b"X-Accel-Buffering: no\r\n")?;
        writer.write_all(b"\r\n")?;
        writer.flush()?;

        loop {
            if !self.wrote_ack {
                self.wrote_ack = true;
                writer.write_all(self.ack.as_bytes())?;
                writer.flush()?;
                continue;
            }
            if self.stop.load(Ordering::Relaxed) {
                let event = sse_event(&json!({
                    "jsonrpc": "2.0",
                    "id": self.subscription_id,
                    "result": {
                        "resultType": "complete",
                        "_meta": {
                            "io.modelcontextprotocol/subscriptionId": self.subscription_id,
                        }
                    }
                }));
                writer.write_all(event.as_bytes())?;
                writer.flush()?;
                return Ok(());
            }
            let generation = self.engine.snapshot_generation();
            if generation != self.last_generation {
                self.last_generation = generation;
                let mut block = String::new();
                for uri in &self.watched {
                    block.push_str(&sse_event(&json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/resources/updated",
                        "params": {
                            "_meta": {
                                "io.modelcontextprotocol/subscriptionId": self.subscription_id,
                            },
                            "uri": uri,
                        }
                    })));
                }
                if !block.is_empty() {
                    writer.write_all(block.as_bytes())?;
                    writer.flush()?;
                    continue;
                }
                // Nothing watched: fall through to keepalive.
            }
            if self.keepalive_at.elapsed() >= Duration::from_secs(15) {
                self.keepalive_at = Instant::now();
                writer.write_all(b": ping\r\n\r\n")?;
                writer.flush()?;
                continue;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Serialize one JSON-RPC message as one SSE frame: `event: message` + `data: <json>`.
fn sse_event(event: &Value) -> String {
    let data = serde_json::to_string(event).unwrap_or_default();
    format!("event: message\r\ndata: {data}\r\n\r\n")
}

/// `subscriptions/listen`: validate the filter, acknowledge the honor list, and stream the events.
fn subscriptions_listen(
    engine: &Arc<dyn EnginePort>,
    params: Option<&Value>,
    id: Value,
    stop: Arc<AtomicBool>,
) -> Responder {
    let Some(params) = params else {
        return Responder::Response(rpc_error(400, Some(id), INVALID_PARAMS, "missing params"));
    };
    let Some(filter) = params.get("notifications").and_then(Value::as_object) else {
        return Responder::Response(rpc_error(
            400,
            Some(id),
            INVALID_PARAMS,
            "missing required 'notifications' filter",
        ));
    };
    let mut watched: Vec<String> = Vec::new();
    if let Some(subscriptions) = filter.get("resourceSubscriptions") {
        let Some(array) = subscriptions.as_array() else {
            return Responder::Response(rpc_error(
                400,
                Some(id),
                INVALID_PARAMS,
                "notifications.resourceSubscriptions must be an array of resource URIs",
            ));
        };
        for uri in array {
            let Some(text) = uri.as_str() else {
                return Responder::Response(rpc_error(
                    400,
                    Some(id),
                    INVALID_PARAMS,
                    "notifications.resourceSubscriptions must be an array of resource URIs",
                ));
            };
            if text.is_empty() {
                continue;
            }
            if !watched.iter().any(|existing| existing == text) {
                watched.push(text.to_owned());
            }
        }
    }
    // The acknowledgment honors only the URIs the engine actually serves; anything else the
    // client asked for is omitted (and anything it did not ask for stays unhonored).
    let available: std::collections::HashSet<String> = engine
        .resources()
        .iter()
        .map(|resource| resource.uri.clone())
        .collect();
    watched.retain(|uri| available.contains(uri));
    let ack = sse_event(&json!({
        "jsonrpc": "2.0",
        "method": "notifications/subscriptions/acknowledged",
        "params": {
            "_meta": {
                "io.modelcontextprotocol/subscriptionId": id,
            },
            "notifications": {
                "resourceSubscriptions": watched,
            }
        }
    }));
    Responder::Sse(SseStream {
        ack,
        subscription_id: id,
        watched,
        engine: Arc::clone(engine),
        stop,
        last_generation: engine.snapshot_generation(),
        keepalive_at: Instant::now(),
        wrote_ack: false,
    })
}
