//! The stdio server loop: `morytools.exe mcp`.
//!
//! JSON-RPC 2.0, one message per line (the MCP stdio transport). Hand-rolled
//! on purpose, like morytools' CLI: the protocol surface a tool server needs is
//! small (initialize, tools/list, tools/call, ping, cancel, progress) and a
//! framework would pin us to its async runtime.
//!
//! Every `tools/call` runs on its own thread, so a long upscale does not block
//! a quick `image_info`; `notifications/cancelled` trips the call's
//! [`CancelToken`], which the tools check between units of work. Progress is
//! sent as `notifications/progress` when the client asked for it.
//!
//! Nothing but protocol messages may reach stdout; logs go to stderr.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use mory_core::job::CancelToken;
use mory_core::JobContext;
use serde_json::{json, Value};

use crate::{extra, general, repix, schema, util};

const SERVER_NAME: &str = "morytools";
const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL: &str = "2025-06-18";

/// Read by the model on every turn: short (D-101).
const INSTRUCTIONS: &str = "Local offline morytools engine (the app's own). Paths are absolute. Tools write a NEW \
file beside the input unless `output` is set and return its path. Sprites: repix_variants, repix, repix_inspect, \
repix_edit; view_image shows any file. A pack_missing error names the pack: `packs` installs it, only if the user \
agrees. Network (packs download, download) follows the app's Allow network setting.";

type Out = Arc<Mutex<std::io::Stdout>>;

fn send(out: &Out, msg: &Value) {
    let mut line = serde_json::to_string(msg).unwrap_or_default();
    line.push('\n');
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = o.write_all(line.as_bytes());
    let _ = o.flush();
}

fn reply(out: &Out, id: &Value, result: Value) {
    send(out, &json!({ "jsonrpc": "2.0", "id": id, "result": result }));
}

fn reply_error(out: &Out, id: &Value, code: i64, message: &str) {
    send(out, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }));
}

/// The running calls, by request id, so a cancel can reach them.
type Running = Arc<Mutex<HashMap<String, CancelToken>>>;

fn id_key(id: &Value) -> String {
    id.to_string()
}

/// Serves MCP on stdin/stdout until the client closes stdin.
pub fn serve() {
    let out: Out = Arc::new(Mutex::new(std::io::stdout()));
    let running: Running = Arc::new(Mutex::new(HashMap::new()));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                reply_error(&out, &Value::Null, -32700, &format!("parse error: {e}"));
                continue;
            }
        };
        // A batch (older protocol revisions) is handled message by message.
        let messages = match msg {
            Value::Array(items) => items,
            other => vec![other],
        };
        for msg in messages {
            handle(&out, &running, msg);
        }
    }
    // stdin closed: the client is gone; stop whatever still runs.
    for token in running.lock().unwrap_or_else(|e| e.into_inner()).values() {
        token.cancel();
    }
}

fn handle(out: &Out, running: &Running, msg: Value) {
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
    let id = msg.get("id").cloned();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let Some(id) = id else {
        // Notifications.
        if method == "notifications/cancelled" {
            if let Some(req) = params.get("requestId") {
                if let Some(t) = running.lock().unwrap_or_else(|e| e.into_inner()).get(&id_key(req)) {
                    t.cancel();
                }
            }
        }
        return;
    };
    if method.is_empty() {
        // A response to something we never send; ignore.
        return;
    }
    match method.as_str() {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL);
            let version = if PROTOCOLS.contains(&asked) { asked } else { DEFAULT_PROTOCOL };
            reply(
                out,
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "title": "morytools",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": INSTRUCTIONS,
                }),
            );
        }
        "ping" => reply(out, &id, json!({})),
        "tools/list" => reply(out, &id, json!({ "tools": schema::tools() })),
        "resources/list" => reply(out, &id, json!({ "resources": [] })),
        "resources/templates/list" => reply(out, &id, json!({ "resourceTemplates": [] })),
        "prompts/list" => reply(out, &id, json!({ "prompts": [] })),
        "tools/call" => call(out, running, id, params),
        _ => reply_error(out, &id, -32601, &format!("method not found: {method}")),
    }
}

fn call(out: &Out, running: &Running, id: Value, params: Value) {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let progress_token = params.get("_meta").and_then(|m| m.get("progressToken")).cloned();
    let token = CancelToken::new();
    running.lock().unwrap_or_else(|e| e.into_inner()).insert(id_key(&id), token.clone());
    let (out, running) = (out.clone(), running.clone());
    std::thread::spawn(move || {
        let ctx = {
            let out = out.clone();
            let last = AtomicI32::new(-1);
            JobContext::new(token, move |p| {
                let Some(tok) = &progress_token else { return };
                let pct = (p * 100.0).round() as i32;
                if last.swap(pct, Ordering::Relaxed) == pct {
                    return;
                }
                send(
                    &out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/progress",
                        "params": { "progressToken": tok, "progress": pct, "total": 100 },
                    }),
                );
            })
        };
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| dispatch(&name, &args, &ctx)));
        running.lock().unwrap_or_else(|e| e.into_inner()).remove(&id_key(&id));
        let result = match result {
            Ok(Ok(r)) => r.into_json(false),
            Ok(Err(util::ToolError::Unknown)) => None,
            Ok(Err(e)) => util::Reply::text(e.to_string()).into_json(true),
            Err(panic) => {
                let what = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "unknown".into());
                util::Reply::text(format!("internal error (panic): {what}")).into_json(true)
            }
        };
        match result {
            Some(r) => reply(&out, &id, r),
            None => reply_error(&out, &id, -32602, &format!("unknown tool: {name}")),
        }
    });
}

fn dispatch(name: &str, args: &Value, ctx: &JobContext) -> Result<util::Reply, util::ToolError> {
    let a = util::Args(args);
    match name {
        "morytools_status" => general::status(&a),
        "packs" => general::packs(&a, ctx),
        "image_info" => general::image_info(&a, ctx),
        "view_image" => general::view_image(&a),
        "crop_stretch" => general::crop_stretch(&a, ctx),
        "compress" => general::compress(&a, ctx),
        "texture_rip" => general::texture_rip(&a, ctx),
        "upscale" => general::upscale(&a, ctx),
        "remove_background" => general::remove_background(&a, ctx),
        "ico_generate" => general::ico_generate(&a, ctx),
        "metadata" => general::metadata(&a, ctx),
        "palette" => general::palette(&a, ctx),
        "sprite_sheet_slice" => general::sheet_slice(&a, ctx),
        "sprite_sheet_pack" => general::sheet_pack(&a, ctx),
        "convert" => general::convert(&a, ctx),
        "text_style" => general::text_style(&a),
        "pdf_info" => general::pdf_info(&a, ctx),
        "pdf" => general::pdf(&a, ctx),
        "editor_filter" => general::editor_filter(&a, ctx),
        "repix" => repix::render(&a, ctx),
        "repix_variants" => repix::variants(&a, ctx),
        "repix_inspect" => repix::inspect(&a),
        "repix_edit" => repix::edit(&a),
        "download" => extra::download(&a, ctx),
        "video" => extra::video(&a, ctx),
        "psd" => extra::psd(&a, ctx),
        "font" => extra::font(&a, ctx),
        _ => Err(util::ToolError::Unknown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_are_short() {
        assert!(INSTRUCTIONS.len() < 500, "{} chars", INSTRUCTIONS.len());
    }

    #[test]
    fn every_listed_tool_is_served() {
        let ctx = JobContext::detached();
        for t in schema::tools() {
            let name = t["name"].as_str().unwrap();
            let r = dispatch(name, &json!({}), &ctx);
            assert!(!matches!(r, Err(util::ToolError::Unknown)), "{name} is listed but not served");
        }
    }
}
