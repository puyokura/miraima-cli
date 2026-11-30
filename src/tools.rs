//! MCP tool registry.
//!
//! Every tool maps 1:1 onto a `client` operation. Read tools need no
//! confirmation. Write tools require `confirm: true` and accept `dry_run: true`;
//! a dry run never opens a socket for the write.

use serde_json::{json, Value};

use crate::client::{Client, OpError};
use crate::mcp::tool_result;

pub const INSTRUCTIONS: &str = "Tools wrap a reconstructed prediction-market HTTP API. \
Read tools are safe. Every write tool requires confirm=true and \
supports dry_run=true; a dry run reports the request shape without \
sending it. Writes never retry automatically. \
A failed write reports classification=unknown_result_do_not_retry when \
the request may have reached the server, and \
classification=not_sent_retryable when it definitely did not.";

fn schema(props: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false,
    })
}

fn confirm_props() -> Value {
    json!({
        "confirm": { "type": "boolean", "description": "must be true to actually send the write" },
        "dry_run": { "type": "boolean", "description": "report the request shape without sending" },
    })
}

pub fn list() -> Value {
    let tools = vec![
        tool(
            "service_version",
            "Latest app version the service advertises (public).",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "service_status",
            "Maintenance flag and feature flags (public).",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "me",
            "Current account profile (requires a token).",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "markets",
            "Prediction-market list.",
            schema(
                json!({
                    "page": {"type": "integer", "minimum": 1},
                    "per": {"type": "integer", "minimum": 1, "maximum": 100},
                    "status": {"type": "string", "enum": ["Waiting", "Open", "Closed", "PrizeDistributed"]}
                }),
                &[],
            ),
            false,
        ),
        tool(
            "market",
            "Single market detail plus participant counts.",
            schema(json!({ "id": {"type": "string"} }), &["id"]),
            false,
        ),
        tool(
            "market_history",
            "Probability history for a market over a fixed window.",
            schema(
                json!({
                    "id": {"type": "string"},
                    "length": {"type": "string", "enum": ["1H", "6H", "1D", "1WEEK", "1MONTH", "ALL"]}
                }),
                &["id"],
            ),
            false,
        ),
        tool(
            "market_probability",
            "Probability timeline for a market in a time window.",
            schema(
                json!({ "id": {"type": "string"}, "minutes": {"type": "integer"} }),
                &["id"],
            ),
            false,
        ),
        tool(
            "categories",
            "Market category tree.",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "labels",
            "Label/sub-label tree used for filters.",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "entries",
            "My open positions.",
            schema(
                json!({
                    "page": {"type": "integer", "minimum": 1},
                    "per": {"type": "integer", "minimum": 1, "maximum": 100},
                    "order_by": {"type": "string"}
                }),
                &[],
            ),
            false,
        ),
        tool(
            "sold_entries",
            "My closed/sold positions.",
            schema(
                json!({"page": {"type": "integer"}, "per": {"type": "integer"}}),
                &[],
            ),
            false,
        ),
        tool(
            "results",
            "My settlement results.",
            schema(
                json!({
                    "page": {"type": "integer"},
                    "per": {"type": "integer"},
                    "unclaimed_only": {"type": "boolean"}
                }),
                &[],
            ),
            false,
        ),
        tool(
            "entry_status",
            "Whether this market still grants a first-entry bonus.",
            schema(json!({ "market_id": {"type": "string"} }), &["market_id"]),
            false,
        ),
        tool(
            "rewards",
            "Reward/points ledger.",
            schema(
                json!({"page": {"type": "integer"}, "per": {"type": "integer"}}),
                &[],
            ),
            false,
        ),
        tool(
            "login_bonus",
            "Login-bonus availability.",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "missions",
            "Tutorial/mission step bonuses and claim state.",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "streak",
            "Entry streak state.",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "leaderboard",
            "Global ranking.",
            schema(
                json!({
                    "period": {"type": "string", "enum": ["daily", "weekly", "monthly", "all"]},
                    "category": {"type": "string", "enum": ["usedPoints", "earnedPoints"]},
                    "page": {"type": "integer"},
                    "per": {"type": "integer"}
                }),
                &[],
            ),
            false,
        ),
        tool(
            "my_rank",
            "My own global rank.",
            schema(
                json!({"period": {"type": "string", "enum": ["daily", "weekly", "monthly", "all"]}}),
                &["period"],
            ),
            false,
        ),
        tool(
            "notices",
            "Operator announcements (public).",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "notifications",
            "My in-app notifications.",
            schema(json!({"per": {"type": "integer"}}), &[]),
            false,
        ),
        tool(
            "faq",
            "FAQ sections and items (public).",
            schema(json!({}), &[]),
            false,
        ),
        tool(
            "claim_prizes_estimate",
            "Preview of what a bulk prize claim would pay out.",
            schema(json!({}), &[]),
            false,
        ),
                // ---- writes -----------------------------------------------------
        tool(
            "entry_create",
            "Join a market. Consumes the daily free-entry allowance.",
            schema(
                json!({
                    "market_id": {"type": "string"},
                    "choice_id": {"type": "string"},
                    "points": {"type": "integer"},
                    "confirm": {"type": "boolean"},
                    "dry_run": {"type": "boolean"}
                }),
                &["market_id", "choice_id"],
            ),
            true,
        ),
        tool(
            "entry_claim",
            "Claim a free entry for a market.",
            schema(
                json!({
                    "entry_id": {"type": "string"}, "confirm": {"type": "boolean"}, "dry_run": {"type": "boolean"}
                }),
                &["entry_id"],
            ),
            true,
        ),
        tool(
            "entry_sell",
            "Sell an open position.",
            schema(
                json!({
                    "entry_id": {"type": "string"}, "confirm": {"type": "boolean"}, "dry_run": {"type": "boolean"}
                }),
                &["entry_id"],
            ),
            true,
        ),
        tool(
            "sell_quote",
            "Preview the payout for selling (read-only, no state change).",
            schema(json!({"entry_id": {"type": "string"}}), &["entry_id"]),
            false,
        ),
        tool(
            "auth_refresh",
            "Exchange the stored refresh token for a new access token pair. Changes the stored session, not account state.",
            schema(
                json!({
                    "dry_run": {"type": "boolean"}
                }),
                &[],
            ),
            false,
        ),
        tool(
            "claim_prize",
            "Claim a settled prize for one entry.",
            schema(
                json!({
                    "market_id": {"type": "string"}, "entry_id": {"type": "string"},
                    "prize_type": {"type": "string", "enum": ["FreePoints", "RedeemablePoints"]},
                    "confirm": {"type": "boolean"}, "dry_run": {"type": "boolean"}
                }),
                &["market_id", "entry_id"],
            ),
            true,
        ),
        tool(
            "claim_all_prizes",
            "Claim every claimable prize.",
            schema(confirm_props(), &[]),
            true,
        ),
        tool(
            "login_bonus_receive",
            "Claim today's login bonus.",
            schema(confirm_props(), &[]),
            true,
        ),
        tool(
            "mission_claim",
            "Claim a mission/tutorial step bonus.",
            schema(
                json!({
                    "step": {"type": "integer", "minimum": 1},
                    "confirm": {"type": "boolean"}, "dry_run": {"type": "boolean"}
                }),
                &["step"],
            ),
            true,
        ),
        tool(
            "coupon_redeem",
            "Redeem a coupon code.",
            schema(
                json!({
                    "code": {"type": "string"},
                    "confirm": {"type": "boolean"}, "dry_run": {"type": "boolean"}
                }),
                &["code"],
            ),
            true,
        ),
        tool(
            "bookmark_add",
            "Bookmark a market.",
            schema(
                json!({
                    "market_id": {"type": "string"},
                    "confirm": {"type": "boolean"}, "dry_run": {"type": "boolean"}
                }),
                &["market_id"],
            ),
            true,
        ),
        tool(
            "notifications_read",
            "Mark notifications as read.",
            schema(
                json!({
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "confirm": {"type": "boolean"}, "dry_run": {"type": "boolean"}
                }),
                &["ids"],
            ),
            true,
        ),
        tool(
            "not_headless",
            "Endpoints this client deliberately does not implement, with the reason.",
            schema(json!({}), &[]),
            false,
        ),
    ];
    json!({ "tools": tools })
}

fn tool(name: &str, description: &str, input: Value, write: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input,
        "_meta": { "readOnlyHint": !write },
    })
}

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    args.get(key).filter(|v| !v.is_null())
}

fn s(args: &Value, key: &str) -> Option<String> {
    arg(args, key)
        .and_then(|v| v.as_str())
        .map(|x| x.to_string())
}

/// Read a numeric argument, keeping "absent" and "wrong type" distinct.
///
/// The schema advertises `integer`, but declaring a type does not enforce it:
/// a client is free to send `"abc"`. Folding that into the default would turn a
/// caller's mistake into a different request (for `points`, a different write).
fn u32_arg(args: &Value, key: &str, default: u32) -> Result<u32, OpError> {
    match arg(args, key) {
        None => Ok(default),
        Some(v) => match v.as_u64() {
            Some(n) => Ok(n as u32),
            None => Err(OpError::local(format!("{key} expects an integer"))),
        },
    }
}

/// The same rule for an optional signed number.
fn i64_arg(args: &Value, key: &str) -> Result<Option<i64>, OpError> {
    match arg(args, key) {
        None => Ok(None),
        Some(v) => match v.as_i64() {
            Some(n) if n >= 0 => Ok(Some(n)),
            Some(_) => Err(OpError::local(format!("{key} must not be negative"))),
            None => Err(OpError::local(format!("{key} expects an integer"))),
        },
    }
}

fn gate(args: &Value) -> bool {
    arg(args, "confirm")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn dry(args: &Value) -> bool {
    arg(args, "dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

pub fn call(client: &Client, params: &Value) -> Value {
    let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    // Argument types are checked here, before any arm runs: the schema is
    // documentation, not enforcement, so a caller that sends a string where an
    // integer is advertised must be told, not silently given a default. The
    // closure keeps `?` usable while the arms still evaluate to a Result.
    let result = (|| -> Result<Value, OpError> {
        match name {
            "service_version" => client.service_version(),
            "service_status" => client.maintenance().and_then(|m| {
                client
                    .feature_flags()
                    .map(|f| json!({ "maintenance": m, "feature_flags": f }))
            }),
            "me" => client.me(),
            "markets" => client.markets(
                u32_arg(&args, "page", 1)?,
                u32_arg(&args, "per", 20)?,
                s(&args, "status").as_deref(),
            ),
            "market" => match s(&args, "id") {
                Some(id) => client.market(&id),
                None => Err(OpError::local("id is required")),
            },
            "market_history" => match s(&args, "id") {
                Some(id) => {
                    client.market_history(&id, s(&args, "length").as_deref().unwrap_or("1D"))
                }
                None => Err(OpError::local("id is required")),
            },
            "market_probability" => match s(&args, "id") {
                Some(id) => client.market_probability(&id, u32_arg(&args, "minutes", 60)?),
                None => Err(OpError::local("id is required")),
            },
            "categories" => client.categories(),
            "labels" => client.labels(),
            "entries" => client.entries(
                u32_arg(&args, "page", 1)?,
                u32_arg(&args, "per", 20)?,
                s(&args, "order_by").as_deref(),
            ),
            "sold_entries" => {
                client.sold_entries(u32_arg(&args, "page", 1)?, u32_arg(&args, "per", 20)?)
            }
            "results" => client.results(
                u32_arg(&args, "page", 1)?,
                u32_arg(&args, "per", 20)?,
                arg(&args, "unclaimed_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            ),
            "entry_status" => match s(&args, "market_id") {
                Some(id) => client.entry_status(&id),
                None => Err(OpError::local("market_id is required")),
            },
            "rewards" => client.rewards(u32_arg(&args, "page", 1)?, u32_arg(&args, "per", 20)?),
            "login_bonus" => client.login_bonus(),
            "missions" => client.missions(),
            "streak" => client.streak(),
            "leaderboard" => client.leaderboard(
                s(&args, "period").as_deref().unwrap_or("all"),
                s(&args, "category").as_deref().unwrap_or("earnedPoints"),
                u32_arg(&args, "page", 1)?,
                u32_arg(&args, "per", 20)?,
            ),
            "my_rank" => client.my_rank(s(&args, "period").as_deref().unwrap_or("all")),
            "notices" => client.notices(),
            "notifications" => client.notifications(u32_arg(&args, "per", 20)?),
            "faq" => client.faq(),
            "auth_refresh" => {
                let dry = args
                    .get("dry_run")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if dry {
                    Ok(json!({
                        "dry_run": true,
                        "would_call": crate::wire::AUTH_REFRESH_MOBILE,
                        "refresh_token_present": client
                            .session_snapshot()
                            .and_then(|s| s.refresh_token)
                            .map(|t| !t.is_empty())
                            .unwrap_or(false),
                        "sent": false,
                    }))
                } else {
                    client.refresh_token()
                }
            }
            "claim_prizes_estimate" => client.claim_prizes_estimate(),
            "sell_quote" => match s(&args, "entry_id") {
                Some(id) => client.sell_quote(&id),
                None => Err(OpError::local("entry_id is required")),
            },
            "not_headless" => Ok(json!({ "not_headless": crate::wire::NOT_HEADLESS
            .iter()
            .map(|(p, why)| json!({"endpoint": p, "reason": why}))
            .collect::<Vec<_>>() })),
            // ---- writes -----------------------------------------------------
            "entry_create" => {
                // Validate before the gate: a dry run must report a bad argument
                // rather than echo a preview of a request the caller did not
                // describe.
                let market =
                    s(&args, "market_id").ok_or_else(|| OpError::local("market_id is required"))?;
                let choice =
                    s(&args, "choice_id").ok_or_else(|| OpError::local("choice_id is required"))?;
                let points = i64_arg(&args, "points")?;
                gated(
                    &args,
                    || client.entry_create(&market, &choice, points, None),
                    Client::preview("POST", crate::wire::ENTRY_CREATE),
                )
            }
            "entry_claim" => gated(
                &args,
                || match s(&args, "entry_id") {
                    Some(id) => client.entry_claim(&id),
                    None => Err(OpError::local("entry_id is required")),
                },
                Client::preview("POST", crate::wire::ENTRY_CLAIM),
            ),
            "entry_sell" => gated(
                &args,
                || match s(&args, "entry_id") {
                    Some(id) => client.entry_sell(&id),
                    None => Err(OpError::local("entry_id is required")),
                },
                Client::preview("POST", crate::wire::ENTRY_SELL),
            ),
            "claim_prize" => gated(
                &args,
                || {
                    let market = s(&args, "market_id")
                        .ok_or_else(|| OpError::local("market_id is required"))?;
                    let entry = s(&args, "entry_id")
                        .ok_or_else(|| OpError::local("entry_id is required"))?;
                    let prize_type = crate::client::prize_type(s(&args, "prize_type").as_deref())
                        .map_err(OpError::local)?;
                    client.claim_prize(&market, &entry, prize_type)
                },
                Client::preview("PUT", crate::wire::CLAIM_PRIZE),
            ),
            "claim_all_prizes" => gated(
                &args,
                || client.claim_all_prizes(),
                Client::preview("PUT", crate::wire::CLAIM_ALL_PRIZES),
            ),
            "login_bonus_receive" => gated(
                &args,
                || client.login_bonus_receive(),
                Client::preview("POST", crate::wire::LOGIN_BONUS_RECEIVE),
            ),
            "mission_claim" => {
                let step = u32_arg(&args, "step", 1)?;
                gated(
                    &args,
                    || client.mission_claim(step),
                    Client::preview("POST", crate::wire::TUTORIAL_BONUS_CLAIM),
                )
            }
            "coupon_redeem" => gated(
                &args,
                || match s(&args, "code") {
                    Some(code) => client.coupon_redeem(&code),
                    None => Err(OpError::local("code is required")),
                },
                Client::preview("POST", crate::wire::COUPON_REDEEM),
            ),
            "bookmark_add" => gated(
                &args,
                || match s(&args, "market_id") {
                    Some(id) => client.bookmark_add(&id),
                    None => Err(OpError::local("market_id is required")),
                },
                Client::preview("POST", crate::wire::BOOKMARK_ADD),
            ),
            "notifications_read" => gated(
                &args,
                || {
                    let ids: Vec<String> = arg(&args, "ids")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    if ids.is_empty() {
                        return Err(OpError::local("ids must not be empty"));
                    }
                    client.mark_notifications_read(&ids)
                },
                Client::preview("POST", crate::wire::NOTIFICATIONS_READ),
            ),
            _ => Err(OpError::local(format!("unknown tool: {name}"))),
        }
    })();
    tool_result(result)
}

/// Enforce the confirmation contract for a state-changing tool.
fn gated<F>(args: &Value, run: F, preview: Value) -> Result<Value, OpError>
where
    F: FnOnce() -> Result<Value, OpError>,
{
    if dry(args) {
        return Ok(preview);
    }
    if !gate(args) {
        return Err(OpError::local(
            "confirm=true is required for this state-changing tool",
        ));
    }
    run()
}
