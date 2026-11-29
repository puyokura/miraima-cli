//! `doctor`: an honest, reproducible health report.
//!
//! Each check reports what was actually observed, and unknown checks stay
//! unknown. Nothing here consumes points, sends a write, or fabricates a value.

use serde_json::{json, Value};

use crate::client::Client;
use crate::config::{self, Config, Session};
use crate::http::{Http, HttpError};
use crate::wire;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Pass,
    Fail,
    Unknown,
}

pub struct Check {
    pub name: &'static str,
    pub state: CheckState,
    pub detail: String,
}

fn check(name: &'static str, state: CheckState, detail: impl Into<String>) -> Check {
    Check {
        name,
        state,
        detail: detail.into(),
    }
}

pub fn run(client: &Client) -> Vec<Check> {
    let mut checks = Vec::new();

    // 1. Config file
    let cfg_path = client.config_path();
    checks.push(check(
        "config",
        if client.config_exists {
            CheckState::Pass
        } else {
            CheckState::Unknown
        },
        format!(
            "{} ({}){}",
            cfg_path.display(),
            client.config_source,
            if client.config_exists {
                " - loaded"
            } else {
                " - default in use"
            }
        ),
    ));

    // 2. State file and token presence (never the value)
    let state_path = client.state_path();
    match Session::load(&state_path) {
        Ok(Some(session)) => checks.push(check(
            "state",
            CheckState::Pass,
            format!(
                "{} - token present ({} chars), saved {}",
                state_path.display(),
                session.access_token.chars().count(),
                session.saved_at
            ),
        )),
        Ok(None) => checks.push(check(
            "state",
            CheckState::Unknown,
            format!("{} - no session file", state_path.display()),
        )),
        Err(e) => checks.push(check("state", CheckState::Fail, e)),
    }

    // 3. DNS/TLS + public reachability. A public endpoint is used because it needs no token.
    match Http::new(&client.config.base_url, None).get(wire::APP_VERSION, &[]) {
        Ok(resp) => checks.push(check(
            "reachability",
            if resp.ok() {
                CheckState::Pass
            } else {
                CheckState::Fail
            },
            format!("GET {} -> {}", wire::APP_VERSION, resp.status),
        )),
        Err(e) => checks.push(check("reachability", CheckState::Fail, format!("{e:?}"))),
    }

    // 4. Maintenance gate (503 + error code `maintenance` is the interceptor contract)
    match client.maintenance() {
        Ok(v) => checks.push(check(
            "maintenance",
            CheckState::Pass,
            format!(
                "enabled={}",
                v.get("enabled")
                    .map(|x| x.to_string())
                    .unwrap_or_else(|| "?".into())
            ),
        )),
        Err(e) => checks.push(check("maintenance", CheckState::Fail, e.message)),
    }

    // 5. Auth boundary: the measured 401 without a token is the expected result.
    match Http::new(&client.config.base_url, None).get(wire::USER_ME, &[]) {
        Err(HttpError::Auth) => checks.push(check(
            "auth-boundary",
            CheckState::Pass,
            format!("GET {} without a token -> 401 (as measured)", wire::USER_ME),
        )),
        Err(e) => checks.push(check(
            "auth-boundary",
            CheckState::Unknown,
            format!("{e:?}"),
        )),
        Ok(resp) => checks.push(check(
            "auth-boundary",
            CheckState::Fail,
            format!(
                "GET {} without a token -> {} (expected 401)",
                wire::USER_ME,
                resp.status
            ),
        )),
    }

    // 6. Token validity, only when one is stored.
    if client.has_token() {
        match client.me() {
            Ok(v) => checks.push(check(
                "token",
                CheckState::Pass,
                format!(
                    "GET {} with the stored token -> 200 (name field present: {})",
                    wire::USER_ME,
                    v.get("name").is_some()
                ),
            )),
            Err(e) => checks.push(check("token", CheckState::Fail, e.message)),
        }
    } else {
        checks.push(check(
            "token",
            CheckState::Unknown,
            "no token stored; authenticated endpoints cannot be verified",
        ));
    }

    checks
}

pub fn render(checks: &[Check]) -> Value {
    let items: Vec<Value> = checks
        .iter()
        .map(|c| {
            json!({
                "check": c.name,
                "state": match c.state {
                    CheckState::Pass => "pass",
                    CheckState::Fail => "fail",
                    CheckState::Unknown => "unknown",
                },
                "detail": c.detail,
            })
        })
        .collect();
    let failed = checks
        .iter()
        .filter(|c| c.state == CheckState::Fail)
        .count();
    let unknown = checks
        .iter()
        .filter(|c| c.state == CheckState::Unknown)
        .count();
    json!({ "ok": failed == 0, "failed": failed, "unknown": unknown, "checks": items })
}

/// Re-exported so `main` can report the resolved paths without duplicating logic.
pub fn resolved_paths(
    explicit_config: Option<&std::path::Path>,
    explicit_state: Option<&std::path::Path>,
    // The source labels the client computed during start-up, so `paths` reports
    // the same resolution (`flag` > env > default) that the run actually used.
    config_source: Option<&'static str>,
    state_source: Option<&'static str>,
) -> Value {
    let (c, cs) = config::config_path(explicit_config);
    let (s, ss) = config::state_path(explicit_state);
    let cs = config_source.unwrap_or(cs);
    let ss = state_source.unwrap_or(ss);
    json!({
        "config": { "path": c, "source": cs },
        "state": { "path": s, "source": ss },
        "default_dir": config::default_dir(),
    })
}

/// Validate a token by calling `/user/me`. Used by `auth import-token`.
pub fn validate_token(config: &Config, token: &str) -> Result<Value, String> {
    let http = Http::new(&config.base_url, Some(token.to_string()));
    match http.get(wire::USER_ME, &[]) {
        Ok(resp) => Ok(resp.body),
        Err(HttpError::Auth) => Err("token rejected (401)".to_string()),
        Err(e) => Err(format!("token validation failed: {e:?}")),
    }
}
