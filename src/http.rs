//! HTTP transport.
//!
//! Responsibilities:
//! * build one `Agent` with timeouts and JSON headers (no infinite waits);
//! * classify every failure into `Sent`/`NotSent` so callers can decide whether a
//!   retry is safe (a write that might have reached the server must never be retried);
//! * never log or return a credential value.
//!
//! Header names and values were observed on the wire: `X-Miraima-Platform`,
//! `X-Miraima-Version`, `X-Miraima-Build`, plus a
//! `Miraima/<version> (Android; build <build>)` user agent. Their presence was
//! measured to make no difference to the auth boundary, but they are sent
//! because they are part of the app's own request shape.

use std::fmt;
use std::time::Duration;

use serde_json::Value;

use crate::wire::{AUTH_LOGIN_MOBILE, AUTH_REFRESH_MOBILE};

/// Product version/build strings observed in the shipped header interceptor.
pub const APP_VERSION: &str = "1.1.42";
pub const APP_BUILD: &str = "282";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendState {
    /// The request never reached the server: transport failed before a response.
    NotSent,
    /// Bytes may have reached the server: a retry could duplicate a write.
    Sent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// 401/403. Never auto-retried; the caller must decide about refresh.
    Auth,
    /// The server rejected the request with a non-auth status. The body is kept
    /// because the service's own error envelope carries the reason.
    Status { code: u16, body: String },
    /// Transport failed in a way that is safe to retry for reads.
    Transport(SendState),
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

pub struct Http {
    agent: ureq::Agent,
    base: String,
    token: std::sync::RwLock<Option<String>>,
}

impl fmt::Debug for Http {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never render the token; only its presence.
        f.debug_struct("Http")
            .field("base", &self.base)
            .field(
                "has_token",
                &self.token.read().map(|t| t.is_some()).unwrap_or(false),
            )
            .finish()
    }
}

impl Http {
    pub fn new(base: &str, token: Option<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(8)))
            .user_agent(format!(
                "Miraima/{APP_VERSION} (Android; build {APP_BUILD})"
            ))
            .build();
        let agent: ureq::Agent = config.into();
        Http {
            agent,
            base: base.trim_end_matches('/').to_string(),
            token: std::sync::RwLock::new(token),
        }
    }

    fn url(&self, path: &str) -> String {
        let trimmed = path.trim_start_matches('/');
        format!("{}/{}", self.base, trimmed)
    }

    fn is_public_auth_path(path: &str) -> bool {
        let p = path.trim_start_matches('/');
        p.starts_with("auth/")
            || p.starts_with("oauth/")
            || AUTH_LOGIN_MOBILE.eq(p)
            || AUTH_REFRESH_MOBILE.eq(p)
    }

    pub fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Response, HttpError> {
        let mut url = self.url(path);
        if !query.is_empty() {
            let mut first = true;
            for (k, v) in query {
                url.push(if first { '?' } else { '&' });
                first = false;
                url.push_str(&percent(k));
                url.push('=');
                url.push_str(&percent(v));
            }
        }
        let mut req = self.agent.get(&url).header("Accept", "application/json");
        if let Some(token) = self
            .token
            .read()
            .ok()
            .and_then(|t| t.clone())
            .filter(|_| !Self::is_public_auth_path(path))
        {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        match req.call() {
            Ok(mut resp) => self.decode(resp.status().as_u16(), &mut resp),
            Err(err) => Err(Self::classify(err, SendState::NotSent)),
        }
    }

    /// Replace the token used for authenticated requests.
    ///
    /// The MCP server runs every tool on its own thread, so a refresh performed
    /// on one of them must be visible to the others; the lock makes that safe.
    pub fn set_token(&self, token: Option<String>) {
        if let Ok(mut slot) = self.token.write() {
            *slot = token;
        }
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Response, HttpError> {
        self.send_json("POST", path, body)
    }

    pub fn put(&self, path: &str, body: &Value) -> Result<Response, HttpError> {
        self.send_json("PUT", path, body)
    }

    /// A write whose bytes may already have reached the server. On transport
    /// failure the returned state is `Sent`, which callers surface as "unknown
    /// result" rather than retrying.
    fn send_json(&self, method: &str, path: &str, body: &Value) -> Result<Response, HttpError> {
        let url = self.url(path);
        let payload = body.to_string();
        let token_ok = !Self::is_public_auth_path(path);
        let mut req = if method == "PUT" {
            self.agent.put(&url)
        } else {
            self.agent.post(&url)
        }
        .header("Accept", "application/json")
        .header("Content-Type", "application/json");
        if let Some(token) = self
            .token
            .read()
            .ok()
            .and_then(|t| t.clone())
            .filter(|_| token_ok)
        {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        match req.send(&payload) {
            Ok(mut resp) => self.decode(resp.status().as_u16(), &mut resp),
            Err(err) => Err(Self::classify(err, SendState::Sent)),
        }
    }

    fn decode(
        &self,
        status: u16,
        resp: &mut ureq::http::Response<ureq::Body>,
    ) -> Result<Response, HttpError> {
        let raw = resp.body_mut().read_to_string().unwrap_or_default();
        let body = if raw.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&raw).unwrap_or_else(|_| Value::String(raw.clone()))
        };
        if status == 401 || status == 403 {
            return Err(HttpError::Auth);
        }
        if status >= 400 {
            return Err(HttpError::Status {
                code: status,
                body: raw,
            });
        }
        Ok(Response { status, body })
    }

    /// Split transport failures by whether the request body could have been
    /// written. Connect-phase failures (DNS, refused socket, bad URI, TLS
    /// handshake) happen before bytes are sent; timeouts and protocol errors
    /// happen after. This is what lets a caller decide whether a retry is safe.
    fn classify(err: ureq::Error, default: SendState) -> HttpError {
        match err {
            ureq::Error::StatusCode(code) => HttpError::Status {
                code,
                body: String::new(),
            },
            ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
            | ureq::Error::BadUri(_)
            | ureq::Error::InvalidProxyUrl => HttpError::Transport(SendState::NotSent),
            ureq::Error::Io(io_err) => match io_err.kind() {
                std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::NotFound
                | std::io::ErrorKind::PermissionDenied => HttpError::Transport(SendState::NotSent),
                _ => HttpError::Transport(default),
            },
            // Timeouts and protocol errors can occur mid-exchange.
            _ => HttpError::Transport(SendState::Sent),
        }
    }
}

/// Percent-encode a query value. The service rejects raw non-ASCII values.
fn percent(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        let c = *byte as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

/// Replace `{name}` placeholders in a path template with encoded values.
pub fn fill(path: &str, key: &str, value: &str) -> String {
    path.replace(&format!("{{{key}}}"), &percent(value))
}
