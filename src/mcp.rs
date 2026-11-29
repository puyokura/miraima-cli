//! JSON-RPC 2.0 over stdio for the Model Context Protocol.
//!
//! Design constraints taken from the task and from the reconstructed service:
//! * the read loop must stay responsive while a tool runs, so every `tools/call`
//!   runs on its own thread and replies are written through a shared, mutex-guarded
//!   writer;
//! * a tool never prints to stdout (stdout is the protocol channel);
//! * read-only tools are callable without confirmation; every state-changing
//!   tool requires `confirm: true` and supports `dry_run: true`;
//! * no tool retries a write.

use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::client::{Client, OpError};
use crate::tools;

pub fn serve(client: Client) {
    let stdin = std::io::stdin();
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let client = Arc::new(client);
    let inflight = Arc::new(InFlight::new());

    for line in BufReader::new(stdin.lock()).lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                write_line(
                    &out,
                    &error_response(Value::Null, -32700, &format!("parse error: {e}")),
                );
                continue;
            }
        };

        // Notifications have no id and must not be answered.
        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();

        match method.as_str() {
            "initialize" => {
                let result = json!({
                    "protocolVersion": msg.get("params").and_then(|p| p.get("protocolVersion"))
                        .and_then(|v| v.as_str()).unwrap_or("2024-11-05"),
                    "serverInfo": { "name": "miraima", "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": { "tools": { "listChanged": false } },
                    "instructions": tools::INSTRUCTIONS,
                });
                respond(&out, id, result);
            }
            "notifications/initialized" | "initialized" => {}
            "tools/list" => respond(&out, id, tools::list()),
            "tools/call" => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let out_handle = Arc::clone(&out);
                let client_handle = Arc::clone(&client);
                // Tools run off the read loop so `ping` and `tools/list` stay timely.
                inflight.add(1);
                let done = Arc::clone(&inflight);
                thread::spawn(move || {
                    let result = tools::call(&client_handle, &params);
                    respond(&out_handle, id, result);
                    done.add(-1);
                });
            }
            "ping" => respond(&out, id, json!({})),
            _ if id.is_none() => {}
            _ => respond(&out, id, json!({})),
        }
    }

    // stdin closed: let in-flight tools finish and write, otherwise the process
    // would exit while their replies are still unflushed.
    inflight.wait_zero(Duration::from_secs(120));
}

/// Counts tools still executing so shutdown can drain them.
struct InFlight {
    count: Mutex<usize>,
    cv: Condvar,
}

impl InFlight {
    fn new() -> Self {
        Self {
            count: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn add(&self, delta: isize) {
        let mut n = self.count.lock().unwrap_or_else(|e| e.into_inner());
        *n = (*n as isize + delta).max(0) as usize;
        self.cv.notify_all();
    }

    fn wait_zero(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut n = self.count.lock().unwrap_or_else(|e| e.into_inner());
        while *n > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            let (guard, _) = self
                .cv
                .wait_timeout(n, left)
                .unwrap_or_else(|e| e.into_inner());
            n = guard;
        }
    }
}

fn respond(out: &Arc<Mutex<std::io::Stdout>>, id: Option<Value>, result: Value) {
    let id = id.unwrap_or(Value::Null);
    write_line(
        out,
        &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    );
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn write_line(out: &Arc<Mutex<std::io::Stdout>>, value: &Value) {
    if let Ok(mut handle) = out.lock() {
        let _ = writeln!(handle, "{value}");
        let _ = handle.flush();
    }
}

/// Wrap a tool result in the MCP `content` envelope. Errors become `isError`
/// results so the client sees the reason instead of a silent failure.
pub fn tool_result(value: Result<Value, OpError>) -> Value {
    match value {
        Ok(v) => json!({
            "content": [{ "type": "text", "text": v.to_string() }],
            "isError": false,
        }),
        Err(e) => json!({
            "content": [{ "type": "text", "text": e.to_json().to_string() }],
            "isError": true,
        }),
    }
}
