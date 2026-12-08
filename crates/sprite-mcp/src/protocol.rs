//! JSON-RPC 2.0 MCP server loop over stdio (newline-delimited JSON).

use crate::store::LocalStore;
use crate::tools::{call_tool, tool_definitions, INSTRUCTIONS, SERVER_NAME, SERVER_VERSION, TOOL_NAMES};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";

/// Runs the MCP JSON-RPC 2.0 loop reading newline-delimited messages from `reader` and writing
/// responses to `writer` until EOF.
pub fn serve_stdio<R: BufRead, W: Write>(
    store: &mut LocalStore,
    reader: R,
    mut writer: W,
) -> io::Result<()> {
    for line_res in reader.lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json_rpc_error(Value::Null, -32700, format!("Parse error: {e}"));
                write_line(&mut writer, &err)?;
                continue;
            }
        };
        if let Some(response) = handle_message(store, msg) {
            write_line(&mut writer, &response)?;
        }
    }
    Ok(())
}

/// Handles a single parsed JSON-RPC 2.0 message. Returns `None` for notifications (no `id`).
pub fn handle_message(store: &mut LocalStore, msg: Value) -> Option<Value> {
    let obj = match msg.as_object() {
        Some(o) => o,
        None => {
            return Some(json_rpc_error(
                Value::Null,
                -32600,
                "Invalid Request: expected JSON object".into(),
            ));
        }
    };

    let id = obj.get("id").cloned();
    let method = match obj.get("method").and_then(Value::as_str) {
        Some(m) => m,
        None => {
            // Responses from the client (e.g. to server requests) have no method; ignore.
            return id.map(|req_id| {
                json_rpc_error(req_id, -32600, "Invalid Request: missing method".into())
            });
        }
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no id) never receive a response.
    let req_id = id?;

    let response = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            json_rpc_ok(
                req_id,
                json!({
                    "protocolVersion": requested,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    },
                    "instructions": INSTRUCTIONS
                }),
            )
        }
        "ping" => json_rpc_ok(req_id, json!({})),
        "tools/list" => json_rpc_ok(req_id, json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = match params.get("name").and_then(Value::as_str) {
                Some(n) => n,
                None => {
                    return Some(json_rpc_error(
                        req_id,
                        -32602,
                        "Invalid params: \"name\" is required.".into(),
                    ));
                }
            };
            if !TOOL_NAMES.contains(&name) {
                return Some(json_rpc_error(
                    req_id,
                    -32602,
                    format!(
                        "Unknown tool \"{name}\". The tools are: {}.",
                        TOOL_NAMES.join(", ")
                    ),
                ));
            }
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let tool_result = call_tool(store, name, args);
            json_rpc_ok(req_id, tool_result)
        }
        other => json_rpc_error(req_id, -32601, format!("Method not found: {other}")),
    };

    Some(response)
}

fn write_line<W: Write>(writer: &mut W, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *writer, value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    writer.write_all(b"\n")?;
    writer.flush()
}

fn json_rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn json_rpc_error(id: Value, code: i64, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}
