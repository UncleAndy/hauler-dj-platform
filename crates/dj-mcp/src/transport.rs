//! Streamable HTTP transport: one POST endpoint, no sessions, JSON replies.
//!
//! Per 2026-07-28: one POST `/mcp`, required `Content-Type: application/json`, an `Accept` covering
//! `application/json`, an optional `MCP-Protocol-Version` header that must agree with `_meta`, and a
//! hard size cap on the body. GET is refused.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tiny_http::{Header, Response, Server};

use crate::EnginePort;
use crate::auth::{bearer_match, origin_allowed};
use crate::protocol::{
    INVALID_PARAMS, INVALID_PROTOCOL_VERSION, MAX_BODY_BYTES, METHOD_NOT_FOUND, PROTOCOL_VERSION,
    parse_request,
};
use crate::validate;
use dj_config::McpSettings;
use serde_json::{Value, json};

/// The listener: a tiny_http server plus the address it actually bound.
pub struct Listener {
    server: Server,
    bound: String,
}

impl Listener {
    pub fn bound(&self) -> String {
        self.bound.clone()
    }
}

pub fn is_loopback(bind: &str) -> bool {
    let Ok(address) = bind.parse::<std::net::IpAddr>() else {
        return false;
    };
    address.is_loopback()
}

pub fn open_listener(bind: &str, port: u16) -> Result<Listener, String> {
    let server = Server::http((bind, port))
        .map_err(|error| format!("cannot bind {bind}:{port} — {error}"))?;
    let bound = server.server_addr().to_string();
    Ok(Listener { server, bound })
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
        std::thread::spawn(move || {
            let mut request = request;
            let response = handle(&settings, engine.as_ref(), &build, &mut request);
            let _ = request.respond(response);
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

fn reply_text(status: u16, content_type: &str, body: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body.to_string())
        .with_status_code(tiny_http::StatusCode(status))
        .with_header(text_header(content_type))
}

fn reply_json(status: u16, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let text = serde_json::to_string(body)
        .unwrap_or_else(|error| format!("{{\"jsonrpc\":\"2.0\",\"error\":{{\"code\":-32603,\"message\":\"serialize error: {error}\"}}}}"));
    Response::from_string(text)
        .with_status_code(tiny_http::StatusCode(status))
        .with_header(json_header())
}

fn rpc_response(id: Option<Value>, result: Value) -> Response<std::io::Cursor<Vec<u8>>> {
    reply_json(
        200,
        &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    )
}

fn rpc_error(
    status: u16,
    id: Option<Value>,
    code: i32,
    message: &str,
) -> Response<std::io::Cursor<Vec<u8>>> {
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
    engine: &dyn EnginePort,
    build: &str,
    request: &mut tiny_http::Request,
) -> Response<std::io::Cursor<Vec<u8>>> {
    let method = request.method().as_str().to_string();
    if method != "POST" {
        return reply_text(405, "text/plain", "method not allowed");
    }
    if !request.url().starts_with("/mcp") {
        return reply_text(404, "text/plain", "no such path");
    }

    let mut body = Vec::new();
    let mut reader = request.as_reader();
    if std::io::Read::read_to_end(&mut reader, &mut body).is_err() {
        return rpc_error(
            400,
            None,
            crate::protocol::PARSE_ERROR,
            "cannot read request body",
        );
    }
    if body.len() > MAX_BODY_BYTES {
        return rpc_error(
            413,
            None,
            crate::protocol::PARSE_ERROR,
            "request body too large",
        );
    }

    let content_type = field(request.headers(), "content-type").unwrap_or_default();
    if !content_type.to_lowercase().starts_with("application/json") {
        return rpc_error(
            400,
            None,
            crate::protocol::INVALID_REQUEST,
            "Content-Type must be application/json",
        );
    }

    let version_header = field(request.headers(), "mcp-protocol-version");
    let origin = field(request.headers(), "origin");
    let authorization = field(request.headers(), "authorization");

    if settings.require_token {
        let ok = authorization
            .as_deref()
            .is_some_and(|authz| bearer_match(authz, &settings.token));
        if !ok {
            return rpc_error(
                401,
                None,
                crate::protocol::UNAUTHORIZED,
                "missing or invalid bearer token",
            );
        }
    }
    if settings.check_origin && !origin_allowed(origin.as_deref(), &settings.allowed_origins) {
        return rpc_error(
            403,
            None,
            crate::protocol::FORBIDDEN,
            "origin is not allowed",
        );
    }

    let text = String::from_utf8_lossy(&body).to_string();
    let rpc = match parse_request(&text) {
        Ok(request) => request,
        Err(error) => {
            return rpc_error(400, None, error.code, &error.message);
        }
    };

    let meta_version = rpc.meta_protocol_version().map(str::to_owned);
    match (version_header.as_deref(), meta_version.as_deref()) {
        (Some(header), Some(meta)) if header != meta => {
            return rpc_error(
                400,
                None,
                INVALID_PROTOCOL_VERSION,
                "HeaderMismatch: MCP-Protocol-Version and _meta.protocolVersion differ",
            );
        }
        (Some(header), _) if header != PROTOCOL_VERSION => {
            return rpc_error(
                400,
                None,
                INVALID_PROTOCOL_VERSION,
                &format!("UnsupportedProtocolVersionError: {header}"),
            );
        }
        (_, Some(meta)) if meta != PROTOCOL_VERSION => {
            return rpc_error(
                400,
                None,
                INVALID_PROTOCOL_VERSION,
                &format!("UnsupportedProtocolVersionError: {meta}"),
            );
        }
        _ => {}
    }

    if rpc.is_notification() {
        return reply_text(202, "text/plain", "");
    }

    let id = rpc.id.clone().unwrap_or(Value::Null);
    match rpc.method.as_str() {
        "server/discover" => rpc_response(Some(id), crate::protocol::discover(build)),
        "tools/list" => tools_list(settings, engine, rpc.params.as_ref(), id),
        "resources/list" => resources_list(engine, rpc.params.as_ref(), id),
        "resources/templates/list" => resources_templates(id),
        "resources/read" => resources_read(engine, rpc.params.as_ref(), id),
        "tools/call" => tools_call(settings, engine, rpc.params.as_ref(), id),
        _ => rpc_error(
            200,
            Some(id),
            METHOD_NOT_FOUND,
            &format!("unknown method '{}'", rpc.method),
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
    engine: &dyn EnginePort,
    params: Option<&Value>,
    id: Value,
) -> Response<std::io::Cursor<Vec<u8>>> {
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
    rpc_response(Some(id), json!({ "tools": tools, "nextCursor": next }))
}

fn resources_list(
    engine: &dyn EnginePort,
    params: Option<&Value>,
    id: Value,
) -> Response<std::io::Cursor<Vec<u8>>> {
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
    rpc_response(
        Some(id),
        json!({ "resources": resources, "nextCursor": next }),
    )
}

fn tools_call(
    settings: &McpSettings,
    engine: &dyn EnginePort,
    params: Option<&Value>,
    id: Value,
) -> Response<std::io::Cursor<Vec<u8>>> {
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

fn resources_templates(id: Value) -> Response<std::io::Cursor<Vec<u8>>> {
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
    rpc_response(Some(id), json!({ "templates": templates }))
}

fn resources_read(
    engine: &dyn EnginePort,
    params: Option<&Value>,
    id: Value,
) -> Response<std::io::Cursor<Vec<u8>>> {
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
