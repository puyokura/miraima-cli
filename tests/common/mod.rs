//! A tiny HTTP/1.1 server for integration tests.
//!
//! The shared harness defines more helpers than any single test uses; dead-code
//! warnings for unused helpers are expected here and suppressed deliberately.
#![allow(dead_code)]
//!
//! It records every request (method, path, query, auth header presence) and
//! answers from a routing table. No external crates, so the test harness stays
//! buildable offline once the binary's own dependencies are vendored.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub query: String,
    pub authorization: Option<String>,
    pub body: String,
}

#[derive(Clone)]
pub struct Route {
    pub status: u16,
    pub body: String,
    pub delay_ms: u64,
    /// When set, the route answers 401 unless the request carries this bearer
    /// value. It models a service that rejects an expired token and accepts a
    /// freshly refreshed one, without hard-coding a call count.
    pub require_bearer: Option<String>,
}

impl Route {
    pub fn new(status: u16, body: &str) -> Self {
        Self {
            status,
            body: body.to_string(),
            delay_ms: 0,
            require_bearer: None,
        }
    }

    /// Answer 401 unless the request presents `token`.
    pub fn requiring_bearer(mut self, token: &str) -> Self {
        self.require_bearer = Some(token.to_string());
        self
    }
    pub fn slow(mut self, ms: u64) -> Self {
        self.delay_ms = ms;
        self
    }
    /// Accept the request, then close the socket without any response. This
    /// reproduces "the server may have processed it" without inventing a reply.
    pub fn close_without_response() -> Self {
        Self {
            status: 0,
            body: String::new(),
            delay_ms: 0,
            require_bearer: None,
        }
    }
}

pub struct Mock {
    pub base: String,
    pub requests: Arc<Mutex<Vec<Req>>>,
}

impl Mock {
    pub fn start(routes: Vec<(String, Route)>) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_for_thread = Arc::clone(&requests);
        let routes = Arc::new(routes);

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let requests = Arc::clone(&requests_for_thread);
                let routes = Arc::clone(&routes);
                thread::spawn(move || handle(stream, requests, routes));
            }
        });

        Mock {
            base: format!("http://127.0.0.1:{port}"),
            requests,
        }
    }

    pub fn requests(&self) -> Vec<Req> {
        self.requests.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn writes(&self) -> Vec<Req> {
        self.requests()
            .into_iter()
            .filter(|r| r.method != "GET")
            .collect()
    }
}

fn handle(
    mut stream: TcpStream,
    requests: Arc<Mutex<Vec<Req>>>,
    routes: Arc<Vec<(String, Route)>>,
) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let parts: Vec<&str> = request_line.trim().split(' ').collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_string();
    let target = parts[1].to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.clone(), String::new()),
    };

    let mut content_length = 0usize;
    let mut authorization = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            break;
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        }
        if let Some(v) = trimmed.strip_prefix("Authorization:") {
            authorization = Some(v.trim().to_string());
        } else if let Some(v) = trimmed.strip_prefix("authorization:") {
            authorization = Some(v.trim().to_string());
        }
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }
    let body = String::from_utf8_lossy(&body).to_string();

    let presented_auth = authorization.clone();
    requests.lock().expect("lock").push(Req {
        method: method.clone(),
        path: path.clone(),
        query: query.clone(),
        authorization,
        body,
    });

    let route = routes
        .iter()
        .find(|(p, _)| p == &path)
        .map(|(_, r)| r.clone())
        .unwrap_or_else(|| Route::new(404, r#"{"error":{"body":{"code":"not_found"}}}"#));

    // A route that gates on a bearer rejects anything else with 401, which is
    // what an expired token looks like from the client's side.
    let mut status = route.status;
    let mut body = route.body.clone();
    if let Some(wanted) = &route.require_bearer {
        let presented = presented_auth
            .as_deref()
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if presented != wanted {
            status = 401;
            body = r#"{"error":{"body":{"code":"unauthorized"}}}"#.to_string();
        }
    }

    if route.delay_ms > 0 {
        thread::sleep(std::time::Duration::from_millis(route.delay_ms));
    }

    if status == 0 {
        // No status line at all: the client cannot tell success from failure.
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return;
    }

    let reason = match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        503 => "Service Unavailable",
        _ => "Response",
    };
    let response = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        reason,
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}
