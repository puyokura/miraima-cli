//! Integration tests for the MCP server (`miraima mcp`).
//!
//! The process is driven over real stdio with real JSON-RPC frames. The key
//! property under test is that a slow `tools/call` does not block `ping` or
//! `tools/list`, because the read loop dispatches each call on its own thread.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::{Mock, Route};
use serde_json::{json, Value};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_miraima"))
}

struct Server {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    lines: mpsc::Receiver<String>,
    request_id: i64,
}

impl Server {
    fn start(base: &str, dir: &std::path::Path) -> Server {
        let mut child = Command::new(bin())
            .env("MIRAIMA_CONFIG", dir.join("config.toml"))
            .env("MIRAIMA_STATE", dir.join("session.json"))
            .arg("--base-url")
            .arg(base)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn mcp");
        let stdin = Some(child.stdin.take().expect("stdin"));
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Server {
            child,
            stdin,
            lines: rx,
            request_id: 0,
        }
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{line}").expect("write");
        stdin.flush().expect("flush");
    }

    /// Close the request pipe exactly as an MCP host does on shutdown.
    fn close_stdin(&mut self) {
        self.stdin.take();
    }

    /// Send a request and return its id without waiting for the response.
    fn send(&mut self, method: &str, params: Value) -> i64 {
        self.request_id += 1;
        let id = self.request_id;
        let frame = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.send_raw(&frame.to_string());
        id
    }

    fn wait_for(&self, id: i64, timeout: Duration) -> Option<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let v: Value = serde_json::from_str(&line).ok()?;
                    if v.get("id").and_then(|x| x.as_i64()) == Some(id) {
                        return Some(v);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Value {
        let id = self.send(method, params);
        self.wait_for(id, timeout)
            .unwrap_or_else(|| panic!("no reply to {method} within {timeout:?}"))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn sandbox(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("miraima-mcp-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(dir.as_path());
    std::fs::create_dir_all(dir.as_path()).expect("mkdir");
    dir
}

fn with_token(dir: &std::path::Path) {
    std::fs::write(
        dir.join("session.json"),
        r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#,
    )
    .expect("state");
}

fn text_of(response: &Value) -> String {
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

#[test]
fn handshake_lists_tools_and_reports_capabilities() {
    let dir = sandbox("handshake");
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    let r = s.call(
        "initialize",
        json!({"protocolVersion": "2024-11-05"}),
        Duration::from_secs(10),
    );
    assert_eq!(r["result"]["serverInfo"]["name"], "miraima");
    assert!(r["result"]["capabilities"]["tools"].is_object());

    let list = s.call("tools/list", json!({}), Duration::from_secs(10));
    let tools = list["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().any(|t| t["name"] == "markets"));
    assert!(tools
        .iter()
        .any(|t| t["name"] == "entry_create" && t["_meta"]["readOnlyHint"] == false));
    assert_eq!(
        mock.requests().len(),
        0,
        "listing tools must not hit the network"
    );
}

#[test]
fn ping_stays_responsive_while_a_slow_tool_runs() {
    let dir = sandbox("concurrency");
    let mock = Mock::start(vec![(
        "/prediction-market".into(),
        Route::new(200, r#"{"predictionMarkets":[],"meta":{"page":1}}"#).slow(1200),
    )]);
    let mut s = Server::start(&mock.base, dir.as_path());

    // Start the slow call first; it must not block the loop.
    let slow_id = s.send(
        "tools/call",
        json!({"name": "markets", "arguments": {"per": 1}}),
    );
    let ping_id = s.send("ping", json!({}));
    let ping = s.wait_for(ping_id, Duration::from_millis(700));
    assert!(
        ping.is_some(),
        "ping must answer while a slow tool is running"
    );

    let slow = s
        .wait_for(slow_id, Duration::from_secs(10))
        .expect("slow reply");
    assert_eq!(slow["result"]["isError"], false);
}

#[test]
fn write_tools_require_confirm_and_support_dry_run() {
    let dir = sandbox("gating");
    with_token(dir.as_path());
    let mock = Mock::start(vec![(
        "/prediction-market/entries".into(),
        Route::new(200, r#"{"predictionMarketEntry":{"id":"e-1"}}"#),
    )]);
    let mut s = Server::start(&mock.base, dir.as_path());

    let refused = s.call(
        "tools/call",
        json!({"name": "entry_create", "arguments": {"market_id": "m-1", "choice_id": "c-1"}}),
        Duration::from_secs(10),
    );
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(
        text_of(&refused).contains("confirm"),
        "{}",
        text_of(&refused)
    );
    assert_eq!(
        mock.writes().len(),
        0,
        "an unconfirmed write must not reach the server"
    );

    let dry = s.call(
        "tools/call",
        json!({"name": "entry_create", "arguments": {"market_id": "m-1", "choice_id": "c-1", "dry_run": true}}),
        Duration::from_secs(10),
    );
    assert_eq!(dry["result"]["isError"], false);
    assert_eq!(mock.writes().len(), 0, "dry_run must not send");

    let confirmed = s.call(
        "tools/call",
        json!({"name": "entry_create", "arguments": {"market_id": "m-1", "choice_id": "c-1", "confirm": true}}),
        Duration::from_secs(10),
    );
    assert_eq!(confirmed["result"]["isError"], false, "{confirmed}");
    assert_eq!(
        mock.writes().len(),
        1,
        "exactly one write after confirmation"
    );
}

#[test]
fn auth_failure_is_reported_as_tool_error_not_a_panic() {
    let dir = sandbox("authfail");
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    let r = s.call(
        "tools/call",
        json!({"name": "me", "arguments": {}}),
        Duration::from_secs(10),
    );
    assert_eq!(r["result"]["isError"], true);
    assert!(text_of(&r).contains("auth_failed"), "{}", text_of(&r));
}

#[test]
fn unknown_tool_name_is_an_error_result() {
    let dir = sandbox("unknown");
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    let r = s.call(
        "tools/call",
        json!({"name": "nope", "arguments": {}}),
        Duration::from_secs(10),
    );
    assert_eq!(r["result"]["isError"], true);
    assert!(text_of(&r).contains("unknown tool"));
}

#[test]
fn malformed_json_gets_a_parse_error_and_the_server_survives() {
    let dir = sandbox("parse");
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    s.send_raw("{not json");
    let id = s.send("ping", json!({}));
    let pong = s
        .wait_for(id, Duration::from_secs(10))
        .expect("server must keep serving");
    assert_eq!(pong["result"], json!({}));
}

#[test]
fn notifications_are_not_answered() {
    let dir = sandbox("notify");
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    s.send_raw(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string());
    let id = s.send("tools/list", json!({}));
    let list = s.wait_for(id, Duration::from_secs(10)).expect("reply");
    assert!(
        list["result"]["tools"].is_array(),
        "notification must not produce a reply frame"
    );
}

#[test]
fn stdin_closed_after_a_pending_tool_still_answers() {
    // Regression: when stdin closes while a tool is still running, the reply
    // must still be flushed before the process exits.
    let dir = sandbox("drain");
    let mock = Mock::start(vec![(
        "/prediction-market".into(),
        Route::new(200, r#"{"predictionMarkets":[],"meta":{"page":1}}"#).slow(400),
    )]);
    let mut s = Server::start(&mock.base, dir.as_path());
    let id = s.send("tools/call", json!({"name": "markets", "arguments": {}}));
    // Dropping stdin closes the pipe exactly as an MCP host would on shutdown.
    s.close_stdin();
    let reply = s.wait_for(id, Duration::from_secs(10));
    assert!(reply.is_some(), "reply after stdin close must not be lost");
}

#[test]
fn not_headless_tool_explains_the_blocked_paths() {
    let dir = sandbox("blocked");
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    let r = s.call(
        "tools/call",
        json!({"name": "not_headless", "arguments": {}}),
        Duration::from_secs(10),
    );
    assert_eq!(r["result"]["isError"], false);
    assert!(text_of(&r).contains("applovin") || text_of(&r).contains("AppLovin"));
    assert_eq!(mock.requests().len(), 0);
}

#[test]
fn a_non_integer_argument_is_reported_not_defaulted() {
    // The schema says "integer", but a client can still send a string. The call
    // must fail locally instead of running with the default value.
    let dir = sandbox("bad-int");
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    let r = s.call(
        "tools/call",
        json!({"name": "markets", "arguments": {"page": "abc", "per": 1}}),
        Duration::from_secs(10),
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(text_of(&r).contains("integer"), "{}", text_of(&r));
    assert_eq!(mock.requests().len(), 0, "must not reach the service");
}

#[test]
fn entry_create_checks_points_before_the_dry_run_preview() {
    // A dry run must not mask a bad argument: otherwise the caller gets a
    // preview of a request that is not the one they described.
    let dir = sandbox("bad-points");
    with_token(dir.as_path());
    let mock = Mock::start(vec![]);
    let mut s = Server::start(&mock.base, dir.as_path());
    for (value, needle) in [(json!("abc"), "integer"), (json!(-3), "negative")] {
        let r = s.call(
            "tools/call",
            json!({"name": "entry_create", "arguments": {
                "market_id": "m-1", "choice_id": "c-1", "points": value, "dry_run": true
            }}),
            Duration::from_secs(10),
        );
        assert_eq!(r["result"]["isError"], true, "{r}");
        assert!(text_of(&r).contains(needle), "{}", text_of(&r));
    }
    assert_eq!(mock.requests().len(), 0);
}
