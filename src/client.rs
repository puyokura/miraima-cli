//! Operations over the reconstructed API.
//!
//! Every operation names the endpoint constant it uses (see `wire`), so an
//! auditor can map a CLI command or MCP tool straight back to the measured
//! endpoint table. Writes never retry; their failures are classified as
//! *not sent* (safe to retry) or *unknown result* (do NOT retry).

use std::path::PathBuf;

use serde_json::{json, Map, Value};

use crate::config::{Config, Session};
use crate::http::{fill, Http, HttpError, SendState};
use crate::wire;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// Nothing was sent; the caller may retry.
    NotSent,
    /// The server may have processed the request. Never automatically retry.
    Unknown,
    /// Authentication is missing or rejected.
    Auth,
    /// The service rejected the request (validation or server error).
    Rejected,
    /// Local problem: config, arguments, or file access.
    Local,
}

#[derive(Debug, Clone)]
pub struct OpError {
    pub message: String,
    pub failed: Failed,
    pub status: Option<u16>,
    pub detail: Option<Value>,
}

impl OpError {
    pub fn local(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
            failed: Failed::Local,
            status: None,
            detail: None,
        }
    }

    pub fn auth(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
            failed: Failed::Auth,
            status: Some(401),
            detail: None,
        }
    }

    /// Map a transport error onto the caller-facing classification.
    ///
    /// The `SendState` is the only thing that decides between "definitely not
    /// sent" and "may have been delivered". A write does not get to be
    /// classified `Unknown` merely because it is a write: if the connection was
    /// refused, no byte left the client and retrying is safe. Conversely a
    /// timeout on any method is treated as unknown, because the server may have
    /// processed it before the client gave up.
    pub fn from_http(err: HttpError, _write: bool, path: &str) -> Self {
        match err {
            HttpError::Auth => Self::auth(format!("authentication required for {path}")),
            HttpError::Status { code, body } => Self {
                message: format!("service returned {code} for {path}"),
                failed: Failed::Rejected,
                status: Some(code),
                detail: serde_json::from_str(&body).ok(),
            },
            HttpError::Transport(state) => {
                let not_sent = state == SendState::NotSent;
                Self {
                    message: format!(
                        "transport failure for {path}: {}",
                        if not_sent {
                            "request not sent (retry is safe)"
                        } else {
                            "request may have been delivered (do not retry)"
                        }
                    ),
                    failed: if not_sent {
                        Failed::NotSent
                    } else {
                        Failed::Unknown
                    },
                    status: None,
                    detail: None,
                }
            }
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "error": {
                "message": self.message,
                "classification": match self.failed {
                    Failed::NotSent => "not_sent_retryable",
                    Failed::Unknown => "unknown_result_do_not_retry",
                    Failed::Auth => "auth_failed",
                    Failed::Rejected => "rejected",
                    Failed::Local => "local_error",
                },
                "status": self.status,
                "detail": self.detail,
            }
        })
    }

    pub fn exit_code(&self) -> i32 {
        match self.failed {
            Failed::NotSent => 4,
            Failed::Unknown => 5,
            Failed::Auth => 3,
            Failed::Rejected => 6,
            Failed::Local => 2,
        }
    }
}

pub struct Client {
    pub http: Http,
    pub config: Config,
    /// Where the config was read from, and whether it existed.
    pub config_path: PathBuf,
    pub config_source: &'static str,
    pub config_exists: bool,
    pub session_path: PathBuf,
    pub session_source: &'static str,
    /// The store is behind a lock because the MCP server may refresh the token
    /// on one thread while another is mid-request.
    pub session: std::sync::RwLock<Option<Session>>,
    /// Serialises refreshes: the service rotates the refresh token on every call,
    /// so two concurrent exchanges would leave one of them holding a dead value.
    refresh_lock: std::sync::Mutex<()>,
}

impl Client {
    pub fn new(config: Config, session_path: PathBuf, session: Option<Session>) -> Self {
        let token = session.as_ref().map(|s| s.access_token.clone());
        let http = Http::new(&config.base_url, token);
        Self {
            http,
            config,
            config_path: PathBuf::new(),
            config_source: "unknown",
            config_exists: false,
            session_path,
            session_source: "unknown",
            session: std::sync::RwLock::new(session),
            refresh_lock: std::sync::Mutex::new(()),
        }
    }

    pub fn config_path(&self) -> PathBuf {
        if self.config_path.as_os_str().is_empty() {
            crate::config::config_path(None).0
        } else {
            self.config_path.clone()
        }
    }

    pub fn state_path(&self) -> PathBuf {
        self.session_path.clone()
    }

    pub fn has_token(&self) -> bool {
        self.session
            .read()
            .ok()
            .and_then(|s| s.as_ref().map(|s| !s.access_token.is_empty()))
            .unwrap_or(false)
    }

    /// A copy of the stored session, for reporting only. Never printed.
    pub fn session_snapshot(&self) -> Option<Session> {
        self.session.read().ok().and_then(|s| s.clone())
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value, OpError> {
        match self
            .http
            .get(path, query)
            .map_err(|e| OpError::from_http(e, false, path))
        {
            Ok(resp) => Ok(resp.body),
            Err(e) => self.retry_after_refresh(e, || {
                self.http
                    .get(path, query)
                    .map_err(|err| OpError::from_http(err, false, path))
                    .map(|r| r.body)
            }),
        }
    }

    /// Retry once after refreshing the token, when a 401 says it has expired.
    ///
    /// A 401 means the service rejected the request before doing anything, so
    /// replaying it cannot duplicate a write. The refresh itself is serialised,
    /// and a failure to refresh returns the original auth error instead of
    /// masking it: the operator still needs to import a fresh token.
    fn retry_after_refresh(
        &self,
        err: OpError,
        retry: impl FnOnce() -> Result<Value, OpError>,
    ) -> Result<Value, OpError> {
        if err.failed != Failed::Auth || !self.has_refresh_token() {
            return Err(err);
        }
        let _guard = match self.refresh_lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if self.refresh_token().is_err() {
            return Err(err);
        }
        retry()
    }

    fn has_refresh_token(&self) -> bool {
        self.session_snapshot()
            .and_then(|s| s.refresh_token)
            .map(|t| !t.is_empty())
            .unwrap_or(false)
    }

    fn write(&self, method: &str, path: &str, body: &Value) -> Result<Value, OpError> {
        match self.send_write(method, path, body) {
            Ok(v) => Ok(v),
            Err(e) => self.retry_after_refresh(e, || self.send_write(method, path, body)),
        }
    }

    fn send_write(&self, method: &str, path: &str, body: &Value) -> Result<Value, OpError> {
        let resp = match method {
            "POST" => self.http.post(path, body),
            "PUT" => self.http.put(path, body),
            other => return Err(OpError::local(format!("unsupported method {other}"))),
        }
        .map_err(|e| OpError::from_http(e, true, path))?;
        Ok(resp.body)
    }

    /// Refresh the access token with the stored refresh token, then persist both.
    ///
    /// Measured flow: `POST /auth/refresh/mobile` with `{refreshToken}` returns
    /// `{accessToken, refreshToken}`, and the refresh token is rotated on every
    /// call, so the new pair must replace the stored one immediately.
    pub fn refresh_token(&self) -> Result<Value, OpError> {
        let current = self
            .session
            .read()
            .ok()
            .and_then(|s| s.clone())
            .ok_or_else(|| OpError::auth("no session stored; nothing to refresh"))?;
        let refresh = current
            .refresh_token
            .as_deref()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                OpError::auth("no refresh token stored; re-import one with --refresh-token")
            })?;

        // The refresh call is unauthenticated by design: the app never attaches
        // a bearer to it, and a stale access token must not block the exchange.
        let body = json!({ "refreshToken": refresh });
        let resp = crate::http::Http::new(&self.config.base_url, None)
            .post(wire::AUTH_REFRESH_MOBILE, &body)
            .map_err(|e| OpError::from_http(e, true, wire::AUTH_REFRESH_MOBILE))?;

        let access = resp
            .body
            .get("accessToken")
            .and_then(|v| v.as_str())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                OpError::local("refresh response had no accessToken; the stored pair is unchanged")
            })?;
        let rotated = resp
            .body
            .get("refreshToken")
            .and_then(|v| v.as_str())
            .filter(|t| !t.is_empty())
            .map(|t| t.to_string());

        let saved_at = crate::config::utc_timestamp();
        let updated = Session {
            access_token: access.to_string(),
            refresh_token: rotated.clone().or_else(|| current.refresh_token.clone()),
            saved_at: saved_at.clone(),
            source: "refresh".to_string(),
        };
        updated.save(&self.state_path()).map_err(OpError::local)?;
        self.http.set_token(Some(updated.access_token.clone()));
        if let Ok(mut slot) = self.session.write() {
            *slot = Some(updated);
        }

        Ok(json!({
            "refreshed": true,
            "access_token_len": access.chars().count(),
            "refresh_token_rotated": rotated.is_some(),
            "refresh_token_len": self
                .session_snapshot()
                .and_then(|s| s.refresh_token)
                .map(|t| t.chars().count())
                .unwrap_or(0),
            "saved_at": saved_at,
        }))
    }

    fn require_token(&self) -> Result<(), OpError> {
        if self.has_token() {
            Ok(())
        } else {
            Err(OpError::auth(
                "no token stored; run `auth import-token` first",
            ))
        }
    }

    // ---- read operations -------------------------------------------------

    pub fn version(&self) -> Result<Value, OpError> {
        Ok(json!({ "version": env!("CARGO_PKG_VERSION") }))
    }

    pub fn service_version(&self) -> Result<Value, OpError> {
        self.get(wire::APP_VERSION, &[])
    }

    pub fn maintenance(&self) -> Result<Value, OpError> {
        self.get(wire::MAINTENANCE, &[])
    }

    pub fn feature_flags(&self) -> Result<Value, OpError> {
        self.get(wire::FEATURE_FLAGS, &[])
    }

    pub fn me(&self) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(wire::USER_ME, &[])
    }

    pub fn markets(&self, page: u32, per: u32, status: Option<&str>) -> Result<Value, OpError> {
        let mut q: Vec<(&str, String)> = vec![("page", page.to_string()), ("per", per.to_string())];
        if let Some(s) = status {
            q.push(("status", s.to_string()));
        }
        if let Some(lang) = &self.config.lang {
            q.push(("lang", lang.clone()));
        }
        self.get(wire::MARKET_LIST, &q)
    }

    pub fn market(&self, id: &str) -> Result<Value, OpError> {
        let path = fill(wire::MARKET_DETAIL, "id", id);
        // `lang` was measured as optional here (200 with and without it), so it
        // is only sent when the operator configured one. The service accepts
        // only `en`; an unset value selects the Japanese labels.
        let mut q: Vec<(&str, String)> = Vec::new();
        if let Some(lang) = &self.config.lang {
            q.push(("lang", lang.clone()));
        }
        self.get(&path, &q)
    }

    pub fn market_history(&self, id: &str, length: &str) -> Result<Value, OpError> {
        let path = fill(wire::MARKET_HISTORY, "id", id);
        // `marketLength` is a closed enum, measured from the validation message:
        // '1H' | '6H' | '1D' | '1WEEK' | '1MONTH' | 'ALL'.
        self.get(&path, &[("marketLength", length.to_string())])
    }

    pub fn market_probability(&self, id: &str, minutes: u32) -> Result<Value, OpError> {
        let path = fill(wire::MARKET_PROBABILITY, "id", id);
        self.get(&path, &[("minutes", minutes.to_string())])
    }

    pub fn categories(&self) -> Result<Value, OpError> {
        self.get(wire::MARKET_CATEGORIES, &[])
    }

    pub fn labels(&self) -> Result<Value, OpError> {
        self.get(wire::MARKET_LABELS, &[])
    }

    pub fn entries(&self, page: u32, per: u32, order_by: Option<&str>) -> Result<Value, OpError> {
        self.require_token()?;
        let mut q = vec![("page", page.to_string()), ("per", per.to_string())];
        if let Some(o) = order_by {
            q.push(("orderBy", o.to_string()));
        }
        self.get(wire::MY_ENTRIES, &q)
    }

    pub fn sold_entries(&self, page: u32, per: u32) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(
            wire::SOLD_ENTRIES,
            &[("page", page.to_string()), ("per", per.to_string())],
        )
    }

    pub fn results(&self, page: u32, per: u32, unclaimed_only: bool) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(
            wire::MY_RESULTS,
            &[
                ("page", page.to_string()),
                ("per", per.to_string()),
                ("unclaimedOnly", unclaimed_only.to_string()),
            ],
        )
    }

    pub fn entry_status(&self, market_id: &str) -> Result<Value, OpError> {
        self.require_token()?;
        let path = fill(wire::ENTRY_STATUS, "marketId", market_id);
        self.get(&path, &[("marketId", market_id.to_string())])
    }

    pub fn rewards(&self, page: u32, per: u32) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(
            wire::REWARD_HISTORY,
            &[("page", page.to_string()), ("per", per.to_string())],
        )
    }

    pub fn login_bonus(&self) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(wire::LOGIN_BONUS, &[])
    }

    pub fn missions(&self) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(wire::TUTORIAL_BONUSES, &[])
    }

    pub fn streak(&self) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(wire::ENTRY_STREAK, &[])
    }

    pub fn leaderboard(
        &self,
        period: &str,
        category: &str,
        page: u32,
        per: u32,
    ) -> Result<Value, OpError> {
        // Both parameters are required and closed enums, measured:
        // period: daily | weekly | monthly | all, category: usedPoints | earnedPoints.
        self.get(
            wire::LEADERBOARD_GLOBAL,
            &[
                ("period", period.to_string()),
                ("category", category.to_string()),
                ("page", page.to_string()),
                ("per", per.to_string()),
            ],
        )
    }

    pub fn my_rank(&self, period: &str) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(wire::LEADERBOARD_ME, &[("period", period.to_string())])
    }

    pub fn notices(&self) -> Result<Value, OpError> {
        self.get(wire::OPERATOR_NOTICES, &[])
    }

    pub fn notifications(&self, per: u32) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(wire::USER_NOTIFICATIONS, &[("per", per.to_string())])
    }

    pub fn faq(&self) -> Result<Value, OpError> {
        let sections = self.get(wire::FAQ_SECTIONS, &[])?;
        let items = self.get(wire::FAQ_ITEMS, &[])?;
        Ok(json!({ "sections": sections, "items": items }))
    }

    // ---- write operations -----------------------------------------------

    /// Preview of a write. `dry_run` never touches the network.
    pub fn preview(method: &str, path: &str) -> Value {
        json!({ "dry_run": true, "method": method, "path": path, "sent": false })
    }

    pub fn entry_create(
        &self,
        market_id: &str,
        choice_id: &str,
        points: Option<i64>,
        app_lovin_token: Option<&str>,
    ) -> Result<Value, OpError> {
        self.require_token()?;
        let body = entry_body(market_id, choice_id, points, app_lovin_token);
        self.write("POST", wire::ENTRY_CREATE, &body)
    }

    pub fn entry_claim(&self, entry_id: &str) -> Result<Value, OpError> {
        self.require_token()?;
        let path = fill(wire::ENTRY_CLAIM, "id", entry_id);
        // Claim body fields observed on the wire: type, prizeType, appLovinToken.
        let body = json!({ "type": "free" });
        self.write("POST", &path, &body)
    }

    pub fn sell_quote(&self, entry_id: &str) -> Result<Value, OpError> {
        self.require_token()?;
        let path = fill(wire::ENTRY_SELL_QUOTE, "entryId", entry_id);
        self.get(&path, &[])
    }

    pub fn entry_sell(&self, entry_id: &str) -> Result<Value, OpError> {
        self.require_token()?;
        let path = fill(wire::ENTRY_SELL, "entryId", entry_id);
        // Sell body field observed on the wire: pointsType.
        self.write("POST", &path, &json!({ "pointsType": "freePoints" }))
    }

    /// Claim one settled prize.
    ///
    /// `prize_type` is the settlement currency the schema accepts:
    /// `FreePoints` or `RedeemablePoints`. The service rejects anything else
    /// (measured), including the lowercase `points` this client used to send.
    pub fn claim_prize(
        &self,
        market_id: &str,
        entry_id: &str,
        prize_type: &str,
    ) -> Result<Value, OpError> {
        self.require_token()?;
        let path = fill(wire::CLAIM_PRIZE, "predictionMarketId", market_id);
        let body = json!({ "entryId": entry_id, "prizeType": prize_type });
        self.write("PUT", &path, &body)
    }

    /// Claim every claimable prize at once.
    ///
    /// The method is PUT, not POST: the app declares this path twice with the
    /// same annotation type and the service answers only PUT (measured: POST
    /// answers 404, PUT answers the claimed total). `pointType` is the literal
    /// `freePoints`.
    pub fn claim_all_prizes(&self) -> Result<Value, OpError> {
        self.require_token()?;
        self.write(
            "PUT",
            wire::CLAIM_ALL_PRIZES,
            &json!({ "pointType": "freePoints" }),
        )
    }

    pub fn claim_prizes_estimate(&self) -> Result<Value, OpError> {
        self.require_token()?;
        self.get(wire::CLAIM_PRIZES_ESTIMATE, &[])
    }

    pub fn login_bonus_receive(&self) -> Result<Value, OpError> {
        self.require_token()?;
        // Login-bonus body field observed on the wire: appLovinToken (nullable).
        self.write("POST", wire::LOGIN_BONUS_RECEIVE, &json!({}))
    }

    pub fn mission_claim(&self, step: u32) -> Result<Value, OpError> {
        self.require_token()?;
        // Tutorial bonus body field observed on the wire: step (int).
        self.write("POST", wire::TUTORIAL_BONUS_CLAIM, &json!({ "step": step }))
    }

    pub fn coupon_redeem(&self, code: &str) -> Result<Value, OpError> {
        self.require_token()?;
        // Coupon body field observed on the wire: code.
        self.write("POST", wire::COUPON_REDEEM, &json!({ "code": code }))
    }

    pub fn mark_notifications_read(&self, ids: &[String]) -> Result<Value, OpError> {
        self.require_token()?;
        // Notification-read body field observed on the wire: ids (array).
        self.write("POST", wire::NOTIFICATIONS_READ, &json!({ "ids": ids }))
    }

    pub fn bookmark_add(&self, market_id: &str) -> Result<Value, OpError> {
        self.require_token()?;
        let path = fill(wire::BOOKMARK_ADD, "marketId", market_id);
        self.write("POST", &path, &json!({}))
    }
}

/// Resolve the settlement currency for a single-prize claim.
///
/// The service accepts exactly two values (measured from its validation error:
/// `Expected 'FreePoints' | 'RedeemablePoints'`). Accepting the lowercase forms
/// is a convenience for callers; anything else is rejected locally so a typo
/// never reaches the wire.
pub fn prize_type(arg: Option<&str>) -> Result<&'static str, String> {
    match arg.map(|s| s.to_ascii_lowercase()).as_deref() {
        None | Some("free") | Some("freepoints") => Ok("FreePoints"),
        Some("redeemable") | Some("redeemablepoints") => Ok("RedeemablePoints"),
        Some(other) => Err(format!(
            "unknown prize type: {other} (expected FreePoints or RedeemablePoints)"
        )),
    }
}

/// Build the body for `POST /prediction-market/entries`.
///
/// The one path carries two different bodies, and the app sends them as two
/// different DTOs: spending the daily allowance sends `type: "free"` with no
/// amount, while buying score sends `type: "freePoints"` with `freePoints` as a
/// decimal string. A JSON number is rejected by the schema, so the amount is
/// always serialised as a string.
pub fn entry_body(
    market_id: &str,
    choice_id: &str,
    points: Option<i64>,
    app_lovin_token: Option<&str>,
) -> Value {
    let spend = points.filter(|p| *p > 0);
    let mut body = Map::new();
    match spend {
        Some(p) => {
            body.insert("type".into(), json!("freePoints"));
            body.insert("freePoints".into(), json!(p.to_string()));
        }
        None => {
            body.insert("type".into(), json!("free"));
        }
    }
    body.insert("predictionMarketId".into(), json!(market_id));
    body.insert("predictionMarketChoiceId".into(), json!(choice_id));
    if let Some(t) = app_lovin_token {
        body.insert("appLovinToken".into(), json!(t));
    }
    Value::Object(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_body_uses_free_mode_without_an_amount() {
        let body = entry_body("m", "c", None, None);
        assert_eq!(body["type"], "free");
        assert!(body.get("freePoints").is_none(), "{body}");
    }

    #[test]
    fn entry_body_sends_the_amount_as_a_decimal_string() {
        let body = entry_body("m", "c", Some(10), None);
        assert_eq!(body["type"], "freePoints");
        assert_eq!(body["freePoints"], "10");
        assert!(body["freePoints"].is_string(), "{body}");
    }

    #[test]
    fn entry_body_treats_zero_points_as_free_mode() {
        // 0 is not a purchase; the service rejects it as "non-positive".
        let body = entry_body("m", "c", Some(0), None);
        assert_eq!(body["type"], "free");
        assert!(body.get("freePoints").is_none(), "{body}");
    }

    #[test]
    fn prize_type_defaults_to_free_points() {
        assert_eq!(prize_type(None).unwrap(), "FreePoints");
        assert_eq!(prize_type(Some("FreePoints")).unwrap(), "FreePoints");
        assert_eq!(prize_type(Some("free")).unwrap(), "FreePoints");
    }

    #[test]
    fn prize_type_accepts_redeemable() {
        assert_eq!(
            prize_type(Some("RedeemablePoints")).unwrap(),
            "RedeemablePoints"
        );
        assert_eq!(prize_type(Some("redeemable")).unwrap(), "RedeemablePoints");
    }

    #[test]
    fn prize_type_rejects_unknown_values_locally() {
        assert!(prize_type(Some("points")).is_err());
    }

    #[test]
    fn entry_body_keeps_the_ad_token_when_supplied() {
        let body = entry_body("m", "c", Some(5), Some("tok"));
        assert_eq!(body["appLovinToken"], "tok");
        assert_eq!(body["freePoints"], "5");
    }
}
