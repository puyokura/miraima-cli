//! Command-line parsing and dispatch.
//!
//! Hand-rolled parser: the grammar is flat (subcommand + long flags) so no
//! argument-parser crate is needed, and an unknown flag is rejected before any
//! network call rather than being silently ignored.

use std::io::{self, IsTerminal, Write};

use serde_json::{json, Value};

use crate::client::{Client, Failed, OpError};
use crate::config::{self, Config, Session};
use crate::doctor;
use crate::table;

pub const HELP: &str = "\
miraima - headless client for a prediction-market service

USAGE
  miraima [GLOBAL OPTIONS] <COMMAND> [OPTIONS]
  miraima mcp [GLOBAL OPTIONS]

GLOBAL OPTIONS
  --config <path>     config file (default: OS config dir, env MIRAIMA_CONFIG)
  --state <path>      session file (default: OS config dir, env MIRAIMA_STATE)
  --base-url <url>    override the service base URL
  --table             render human tables instead of JSON
  --yes               skip the `yes` confirmation prompt on writes
  --dry-run           report the request shape without sending a write
  -h, --help          this text

READ COMMANDS
  doctor              config/state/reachability/auth-boundary diagnostics
  config show         resolved paths and effective settings
  config init         write the default config file (never overwrites)
  auth status         token presence and length only
  auth import-token   validate then store a token (--stdin, --dry-run)
  auth refresh        exchange the stored refresh token for a new pair
  auth logout         delete the stored session
  version             client and service version
  service-status      maintenance flag and feature flags
  account             my profile
  markets             market list (--page --per --status)
  market              one market (--id)
  history             probability history (--id --length)
  probability         probability timeline (--id --minutes)
  categories          category tree
  labels              label tree
  entries             my open positions (--page --per --order-by)
  sold                my sold positions
  results             settlement results (--unclaimed-only)
  entry-status        first-entry flag (--market-id)
  rewards             reward ledger
  login-bonus         login bonus state
  missions            tutorial/mission bonuses
  streak              entry streak
  leaderboard         global ranking (--period --category)
  rank                my rank (--period)
  notices             operator announcements
  notifications       my notifications
  faq                 FAQ sections and items
  claim-estimate      bulk prize claim preview
  sell-quote          sale preview for one entry (--entry-id)
  endpoints           static endpoint inventory: measured status, or unmeasured
  mcp-status          what `mcp` exposes (tools, write gating, limits)
  paths               resolved config/state paths without touching the network

WRITE COMMANDS (require `yes` or --yes; --dry-run previews)
  enter               join a market (--market-id --choice-id [--points N])
  claim-entry         claim a free entry (--entry-id)
  sell                sell a position (--entry-id)
  claim-prize         claim a settled prize (--market-id --entry-id [--prize-type FreePoints|RedeemablePoints])
  claim-all           claim every claimable prize
  receive-bonus       claim the login bonus
  claim-mission       claim a mission bonus (--step)
  redeem-coupon       redeem a code (--code)
  bookmark            bookmark a market (--market-id)
  read-notifications  mark notifications read (--ids a,b,c)

NOTES
  not-headless        read-only: endpoints that cannot work headlessly, with reasons

EXIT CODES
  0 ok   2 local/usage   3 auth   4 not sent (retry safe)   5 unknown result (do not retry)   6 rejected
";

#[derive(Debug)]
pub struct Args {
    pub config: Option<String>,
    pub state: Option<String>,
    pub base_url: Option<String>,
    pub table: bool,
    pub yes: bool,
    pub dry_run: bool,
    pub command: String,
    /// Second positional token, used by `auth <subcommand>`.
    pub auth_sub: String,
    pub flags: Vec<(String, Option<String>)>,
}

pub fn parse(argv: &[String]) -> Result<Args, String> {
    let mut args = Args {
        config: None,
        state: None,
        base_url: None,
        table: false,
        yes: false,
        dry_run: false,
        command: String::new(),
        auth_sub: String::new(),
        flags: Vec::new(),
    };

    // Global options may appear before the command name.
    let mut i = 0;
    let mut command: Option<String> = None;
    while i < argv.len() {
        let a = &argv[i];
        match a.as_str() {
            "--config" | "--state" | "--base-url" => {
                let v = argv
                    .get(i + 1)
                    .ok_or_else(|| format!("{a} requires a value"))?;
                match a.as_str() {
                    "--config" => args.config = Some(v.clone()),
                    "--state" => args.state = Some(v.clone()),
                    _ => args.base_url = Some(v.clone()),
                }
                i += 2;
            }
            "--table" => {
                args.table = true;
                i += 1;
            }
            "--yes" => {
                args.yes = true;
                i += 1;
            }
            "--dry-run" => {
                args.dry_run = true;
                i += 1;
            }
            "-h" | "--help" => {
                args.command = "help".into();
                return Ok(args);
            }
            other if other.starts_with("--config=") => {
                args.config = Some(other[9..].to_string());
                i += 1;
            }
            other if other.starts_with("--state=") => {
                args.state = Some(other[8..].to_string());
                i += 1;
            }
            other if other.starts_with("--base-url=") => {
                args.base_url = Some(other[11..].to_string());
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown global option: {other}"));
            }
            other => {
                command = Some(other.to_string());
                i += 1;
                break;
            }
        }
    }

    let command = command.ok_or_else(|| "no command given (try `miraima --help`)".to_string())?;
    args.command = command.clone();

    // `auth` and `config` take one positional sub-command.
    if command == "auth" || command == "config" {
        if let Some(next) = argv.get(i) {
            if !next.starts_with('-') {
                args.auth_sub = next.clone();
                i += 1;
            }
        }
    }

    // Per-command options (global ones may also follow the command name).
    while i < argv.len() {
        let a = &argv[i];
        match a.as_str() {
            "--config" | "--state" | "--base-url" => {
                let v = argv
                    .get(i + 1)
                    .ok_or_else(|| format!("{a} requires a value"))?;
                match a.as_str() {
                    "--config" => args.config = Some(v.clone()),
                    "--state" => args.state = Some(v.clone()),
                    _ => args.base_url = Some(v.clone()),
                }
                i += 2;
            }
            "--table" => {
                args.table = true;
                i += 1;
            }
            "--yes" => {
                args.yes = true;
                i += 1;
            }
            "--dry-run" => {
                args.dry_run = true;
                i += 1;
            }
            "-h" | "--help" => {
                args.command = "help".into();
                return Ok(args);
            }
            other if other.starts_with("--") => {
                let key = other.trim_start_matches("--").to_string();
                let value = argv.get(i + 1).cloned();
                match value {
                    Some(v) if !v.starts_with("--") => {
                        args.flags.push((key, Some(v)));
                        i += 2;
                    }
                    _ => {
                        args.flags.push((key, None));
                        i += 1;
                    }
                }
            }
            other => return Err(format!("unexpected argument: {other}")),
        }
    }
    Ok(args)
}

impl Args {
    fn flag(&self, name: &str) -> Option<String> {
        self.flags
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .and_then(|(_, v)| v.clone())
    }
    /// Parse a numeric flag, keeping "absent" and "present but not a number"
    /// distinct. Returning `Option` alone cannot express that difference, and
    /// folding the failure into `None` turns a typo into the default value: for
    /// `--points` that silently changes which write is sent.
    fn num<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        match self.flag(name) {
            None => Ok(None),
            Some(raw) => raw.trim().parse::<T>().map(Some).map_err(|_| {
                format!(
                    "--{name} expects a number (got {len} characters)",
                    len = raw.chars().count()
                )
            }),
        }
    }

    /// A numeric flag with a default, for the options that have one.
    fn num_or<T: std::str::FromStr>(&self, name: &str, default: T) -> Result<T, String> {
        Ok(self.num::<T>(name)?.unwrap_or(default))
    }
    fn flag_bool(&self, name: &str) -> bool {
        self.flags.iter().any(|(k, v)| k == name && v.is_none())
            || self
                .flags
                .iter()
                .any(|(k, v)| k == name && v.as_deref() == Some("true"))
    }

    /// Reject any flag this subcommand does not consume. A flag that is
    /// accepted but ignored is worse than a rejected one.
    fn reject_unknown(&self, allowed: &[&str]) -> Result<(), String> {
        if let Some((k, _)) = self
            .flags
            .iter()
            .find(|(k, _)| !allowed.contains(&k.as_str()))
        {
            return Err(format!("unknown option for `{}`: --{}", self.command, k));
        }
        Ok(())
    }
}

pub struct Runtime {
    pub client: Client,
    pub table: bool,
    pub yes: bool,
    pub dry_run: bool,
    pub args: Args,
}

pub fn run(args: Args) -> i32 {
    // `mcp` is handled by main because it needs stdin ownership.
    if args.command == "help" {
        println!("{HELP}");
        return 0;
    }

    let runtime = match build(args) {
        Ok(r) => r,
        Err(e) => {
            emit_error(&OpError::local(e), false);
            return 2;
        }
    };

    dispatch(runtime)
}

fn build(args: Args) -> Result<Runtime, String> {
    let (config_path, config_source) =
        config::config_path(args.config.as_deref().map(std::path::Path::new));
    let (state_path, state_source) =
        config::state_path(args.state.as_deref().map(std::path::Path::new));

    let (mut config, exists) = Config::load(&config_path)?;
    if let Some(url) = &args.base_url {
        config.base_url = url.clone();
    }
    let session = Session::load(&state_path)?;

    let runtime = Runtime {
        client: {
            let mut c = Client::new(config, state_path.clone(), session);
            c.config_path = config_path;
            c.config_source = config_source;
            c.config_exists = exists;
            c.session_source = state_source;
            c
        },
        table: args.table,
        yes: args.yes,
        dry_run: args.dry_run,
        args,
    };
    Ok(runtime)
}

fn emit_error(err: &OpError, table_mode: bool) {
    if table_mode {
        eprintln!("error: {}", err.message);
        eprintln!(
            "classification: {}",
            match err.failed {
                Failed::NotSent => "not_sent_retryable",
                Failed::Unknown => "unknown_result_do_not_retry",
                Failed::Auth => "auth_failed",
                Failed::Rejected => "rejected",
                Failed::Local => "local_error",
            }
        );
        if let Some(s) = err.status {
            eprintln!("status: {s}");
        }
        if let Some(d) = &err.detail {
            eprintln!("detail: {d}");
        }
    } else {
        println!("{}", err.to_json());
    }
}

fn output(value: Value, table_mode: bool) -> i32 {
    if table_mode {
        let mut headers: Vec<String> = Vec::new();
        let mut rows: Vec<Vec<String>> = Vec::new();
        let extra = table::flatten(&value, &mut headers, &mut rows);
        if rows.is_empty() {
            println!("{value}");
            return 0;
        }
        let header_refs: Vec<&str> = headers.iter().map(|s| s.as_str()).collect();
        println!("{}", table::render(&header_refs, &rows));
        // Envelope metadata (paging, counts) is printed in full rather than dropped.
        for (k, v) in extra {
            println!("{k}: {v}");
        }
    } else {
        println!("{value}");
    }
    0
}

/// Ask for `yes`. Returns false when not confirmed; never assumes consent.
fn confirm(prompt: &str, assume_yes: bool) -> Result<bool, String> {
    if assume_yes {
        return Ok(true);
    }
    if !io::stdin().is_terminal() {
        return Err(format!(
            "{prompt}: refusing to act without confirmation (stdin is not a terminal; pass --yes)"
        ));
    }
    print!("{prompt} Type `yes` to continue: ");
    io::stdout().flush().ok();
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("stdin read failed: {e}"))?;
    Ok(line.trim() == "yes")
}

fn read_token_from_stdin() -> Result<String, String> {
    let mut buf = String::new();
    io::stdin()
        .read_line(&mut buf)
        .map_err(|e| format!("stdin read failed: {e}"))?;
    let token = buf.trim().to_string();
    if token.is_empty() {
        return Err("no token on stdin".to_string());
    }
    Ok(token)
}

fn dispatch(rt: Runtime) -> i32 {
    let result = execute(&rt);
    match result {
        Ok(v) => output_with(rt.table, v),
        Err(e) => {
            emit_error(&e, rt.table);
            e.exit_code()
        }
    }
}

fn output_with(table_mode: bool, v: Value) -> i32 {
    output(v, table_mode)
}

fn execute(rt: &Runtime) -> Result<Value, OpError> {
    let c = &rt.client;
    match rt.args.command.as_str() {
        // ---- diagnostics ------------------------------------------------
        "doctor" => Ok(doctor::render(&doctor::run(c))),
        "endpoints" => {
            let items: Vec<Value> = crate::wire::ENDPOINTS
                .iter()
                .map(|e| {
                    json!({
                        "method": e.method, "path": e.path,
                        "auth": e.auth, "measured": e.evidence, "note": e.note,
                    })
                })
                .collect();
            Ok(json!({ "count": items.len(), "endpoints": items }))
        }
        "not-headless" => Ok(json!({
            "not_headless": crate::wire::NOT_HEADLESS.iter()
                .map(|(p, why)| json!({"endpoint": p, "reason": why})).collect::<Vec<_>>()
        })),
        // ---- configuration ----------------------------------------------
        "config" => {
            let sub = rt.args.auth_sub.as_str();
            // `config <sub>` reuses the second positional slot.
            match sub {
                "show" | "" => Ok(json!({
                    "path": c.config_path(),
                    "source": c.config_source,
                    "exists": c.config_exists,
                    "base_url": c.config.base_url,
                    "timeout_secs": c.config.timeout_secs,
                    "lang": c.config.lang,
                    "state_path": c.state_path(),
                })),
                "init" => {
                    rt.args.reject_unknown(&[]).map_err(OpError::local)?;
                    if c.config_exists {
                        return Ok(json!({ "created": false, "reason": "config already exists",
                            "path": c.config_path() }));
                    }
                    c.config.save(&c.config_path()).map_err(OpError::local)?;
                    Ok(
                        json!({ "created": true, "path": c.config_path(), "base_url": c.config.base_url }),
                    )
                }
                other => Err(OpError::local(format!(
                    "unknown config subcommand: {other} (try show, init)"
                ))),
            }
        }
        "paths" => Ok(doctor::resolved_paths(
            Some(&c.config_path()),
            Some(&c.state_path()),
            Some(c.config_source),
            Some(c.session_source),
        )),
        "mcp-status" => Ok(json!({
            "transport": "stdio",
            "protocol": "JSON-RPC 2.0 (MCP)",
            "methods": ["initialize", "tools/list", "tools/call", "ping"],
            "tool_count": crate::tools::list()["tools"].as_array().map(|a| a.len()).unwrap_or(0),
            "write_gating": "confirm=true required; dry_run=true supported; writes never retry",
            "concurrency": "each tools/call runs on its own thread",
        })),
        "version" => {
            let mut v = c.version()?;
            if let Ok(svc) = c.service_version() {
                if let Value::Object(map) = &mut v {
                    map.insert("service".into(), svc);
                }
            }
            Ok(v)
        }
        // ---- auth -------------------------------------------------------
        "auth" => auth(rt),
        // ---- reads ------------------------------------------------------
        "service-status" => c.maintenance().and_then(|m| {
            c.feature_flags()
                .map(|f| json!({"maintenance": m, "feature_flags": f}))
        }),
        "account" => c.me(),
        "markets" => {
            rt.args
                .reject_unknown(&["page", "per", "status"])
                .map_err(OpError::local)?;
            c.markets(
                rt.args.num_or("page", 1u32).map_err(OpError::local)?,
                rt.args.num_or("per", 20u32).map_err(OpError::local)?,
                rt.args.flag("status").as_deref(),
            )
        }
        "market" => {
            rt.args.reject_unknown(&["id"]).map_err(OpError::local)?;
            let id = rt
                .args
                .flag("id")
                .ok_or_else(|| OpError::local("--id is required"))?;
            c.market(&id)
        }
        "history" => {
            rt.args
                .reject_unknown(&["id", "length"])
                .map_err(OpError::local)?;
            let id = rt
                .args
                .flag("id")
                .ok_or_else(|| OpError::local("--id is required"))?;
            c.market_history(&id, rt.args.flag("length").as_deref().unwrap_or("1D"))
        }
        "probability" => {
            rt.args
                .reject_unknown(&["id", "minutes"])
                .map_err(OpError::local)?;
            let id = rt
                .args
                .flag("id")
                .ok_or_else(|| OpError::local("--id is required"))?;
            c.market_probability(
                &id,
                rt.args.num_or("minutes", 60u32).map_err(OpError::local)?,
            )
        }
        "categories" => c.categories(),
        "labels" => c.labels(),
        "entries" => {
            rt.args
                .reject_unknown(&["page", "per", "order-by"])
                .map_err(OpError::local)?;
            c.entries(
                rt.args.num_or("page", 1u32).map_err(OpError::local)?,
                rt.args.num_or("per", 20u32).map_err(OpError::local)?,
                rt.args.flag("order-by").as_deref(),
            )
        }
        "sold" => {
            rt.args
                .reject_unknown(&["page", "per"])
                .map_err(OpError::local)?;
            c.sold_entries(
                rt.args.num_or("page", 1u32).map_err(OpError::local)?,
                rt.args.num_or("per", 20u32).map_err(OpError::local)?,
            )
        }
        "results" => {
            rt.args
                .reject_unknown(&["page", "per", "unclaimed-only"])
                .map_err(OpError::local)?;
            c.results(
                rt.args.num_or("page", 1u32).map_err(OpError::local)?,
                rt.args.num_or("per", 20u32).map_err(OpError::local)?,
                rt.args.flag_bool("unclaimed-only"),
            )
        }
        "entry-status" => {
            rt.args
                .reject_unknown(&["market-id"])
                .map_err(OpError::local)?;
            let id = rt
                .args
                .flag("market-id")
                .ok_or_else(|| OpError::local("--market-id is required"))?;
            c.entry_status(&id)
        }
        "rewards" => {
            rt.args
                .reject_unknown(&["page", "per"])
                .map_err(OpError::local)?;
            c.rewards(
                rt.args.num_or("page", 1u32).map_err(OpError::local)?,
                rt.args.num_or("per", 20u32).map_err(OpError::local)?,
            )
        }
        "login-bonus" => c.login_bonus(),
        "missions" => c.missions(),
        "streak" => c.streak(),
        "leaderboard" => {
            rt.args
                .reject_unknown(&["period", "category", "page", "per"])
                .map_err(OpError::local)?;
            c.leaderboard(
                rt.args.flag("period").as_deref().unwrap_or("all"),
                rt.args
                    .flag("category")
                    .as_deref()
                    .unwrap_or("earnedPoints"),
                rt.args.num_or("page", 1u32).map_err(OpError::local)?,
                rt.args.num_or("per", 20u32).map_err(OpError::local)?,
            )
        }
        "rank" => {
            rt.args
                .reject_unknown(&["period"])
                .map_err(OpError::local)?;
            c.my_rank(rt.args.flag("period").as_deref().unwrap_or("all"))
        }
        "notices" => c.notices(),
        "notifications" => {
            rt.args.reject_unknown(&["per"]).map_err(OpError::local)?;
            c.notifications(rt.args.num_or("per", 20u32).map_err(OpError::local)?)
        }
        "faq" => c.faq(),
        "claim-estimate" => c.claim_prizes_estimate(),
        "sell-quote" => {
            rt.args
                .reject_unknown(&["entry-id"])
                .map_err(OpError::local)?;
            let id = rt
                .args
                .flag("entry-id")
                .ok_or_else(|| OpError::local("--entry-id is required"))?;
            c.sell_quote(&id)
        }
        // ---- writes -----------------------------------------------------
        "enter" => {
            rt.args
                .reject_unknown(&["market-id", "choice-id", "points"])
                .map_err(OpError::local)?;
            let market = rt
                .args
                .flag("market-id")
                .ok_or_else(|| OpError::local("--market-id is required"))?;
            let choice = rt
                .args
                .flag("choice-id")
                .ok_or_else(|| OpError::local("--choice-id is required"))?;
            // Parsed before the write gate: a typo here decides whether this is a
            // points purchase or an allowance spend, so it must fail loudly and
            // before anything is sent.
            let points: Option<i64> = rt.args.num("points").map_err(OpError::local)?;
            if matches!(points, Some(p) if p < 0) {
                return Err(OpError::local("--points must not be negative"));
            }
            write_gate(
                rt,
                "join this market (consumes the free-entry allowance)",
                || c.entry_create(&market, &choice, points, None),
                Client::preview("POST", crate::wire::ENTRY_CREATE),
            )
        }
        "claim-entry" => {
            rt.args
                .reject_unknown(&["entry-id"])
                .map_err(OpError::local)?;
            let id = rt
                .args
                .flag("entry-id")
                .ok_or_else(|| OpError::local("--entry-id is required"))?;
            write_gate(
                rt,
                "claim this free entry",
                || c.entry_claim(&id),
                Client::preview("POST", crate::wire::ENTRY_CLAIM),
            )
        }
        "sell" => {
            rt.args
                .reject_unknown(&["entry-id"])
                .map_err(OpError::local)?;
            let id = rt
                .args
                .flag("entry-id")
                .ok_or_else(|| OpError::local("--entry-id is required"))?;
            write_gate(
                rt,
                "sell this position",
                || c.entry_sell(&id),
                Client::preview("POST", crate::wire::ENTRY_SELL),
            )
        }
        "claim-prize" => {
            rt.args
                .reject_unknown(&["market-id", "entry-id", "prize-type"])
                .map_err(OpError::local)?;
            let market = rt
                .args
                .flag("market-id")
                .ok_or_else(|| OpError::local("--market-id is required"))?;
            let entry = rt
                .args
                .flag("entry-id")
                .ok_or_else(|| OpError::local("--entry-id is required"))?;
            let prize_type = crate::client::prize_type(rt.args.flag("prize-type").as_deref())
                .map_err(OpError::local)?;
            write_gate(
                rt,
                "claim this prize",
                || c.claim_prize(&market, &entry, prize_type),
                Client::preview("PUT", crate::wire::CLAIM_PRIZE),
            )
        }
        "claim-all" => write_gate(
            rt,
            "claim every claimable prize",
            || c.claim_all_prizes(),
            Client::preview("PUT", crate::wire::CLAIM_ALL_PRIZES),
        ),
        "receive-bonus" => write_gate(
            rt,
            "claim the login bonus",
            || c.login_bonus_receive(),
            Client::preview("POST", crate::wire::LOGIN_BONUS_RECEIVE),
        ),
        "claim-mission" => {
            rt.args.reject_unknown(&["step"]).map_err(OpError::local)?;
            let step = rt
                .args
                .num::<u32>("step")
                .map_err(OpError::local)?
                .ok_or_else(|| OpError::local("--step is required"))?;
            write_gate(
                rt,
                "claim this mission bonus",
                || c.mission_claim(step),
                Client::preview("POST", crate::wire::TUTORIAL_BONUS_CLAIM),
            )
        }
        "redeem-coupon" => {
            rt.args.reject_unknown(&["code"]).map_err(OpError::local)?;
            let code = rt
                .args
                .flag("code")
                .ok_or_else(|| OpError::local("--code is required"))?;
            write_gate(
                rt,
                "redeem this coupon",
                || c.coupon_redeem(&code),
                Client::preview("POST", crate::wire::COUPON_REDEEM),
            )
        }
        "bookmark" => {
            rt.args
                .reject_unknown(&["market-id"])
                .map_err(OpError::local)?;
            let id = rt
                .args
                .flag("market-id")
                .ok_or_else(|| OpError::local("--market-id is required"))?;
            write_gate(
                rt,
                "bookmark this market",
                || c.bookmark_add(&id),
                Client::preview("POST", crate::wire::BOOKMARK_ADD),
            )
        }
        "read-notifications" => {
            rt.args.reject_unknown(&["ids"]).map_err(OpError::local)?;
            let ids: Vec<String> = rt
                .args
                .flag("ids")
                .ok_or_else(|| OpError::local("--ids is required"))?
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if ids.is_empty() {
                return Err(OpError::local("--ids is required"));
            }
            write_gate(
                rt,
                "mark these notifications read",
                || c.mark_notifications_read(&ids),
                Client::preview("POST", crate::wire::NOTIFICATIONS_READ),
            )
        }
        other => Err(OpError::local(format!(
            "unknown command: {other} (try `miraima --help`)"
        ))),
    }
}

fn write_gate<F>(rt: &Runtime, prompt: &str, run: F, preview: Value) -> Result<Value, OpError>
where
    F: FnOnce() -> Result<Value, OpError>,
{
    if rt.dry_run {
        return Ok(json!({ "dry_run": true, "would_send": preview, "sent": false }));
    }
    match confirm(prompt, rt.yes) {
        Ok(true) => run(),
        Ok(false) => Err(OpError {
            message: "aborted by the operator (no request was sent)".into(),
            failed: Failed::NotSent,
            status: None,
            detail: None,
        }),
        Err(e) => Err(OpError::local(e)),
    }
}

fn auth(rt: &Runtime) -> Result<Value, OpError> {
    let c = &rt.client;
    let sub = rt.args.auth_sub.as_str();
    match sub {
        "status" => {
            rt.args.reject_unknown(&[]).map_err(OpError::local)?;
            Ok(match c.session_snapshot() {
                Some(s) => s.summary(),
                None => {
                    json!({ "present": false, "access_token_len": 0, "refresh_token_present": false, "refresh_token_len": 0 })
                }
            })
        }
        "refresh" => {
            rt.args.reject_unknown(&[]).map_err(OpError::local)?;
            if rt.dry_run {
                return Ok(json!({
                    "dry_run": true,
                    "would_call": crate::wire::AUTH_REFRESH_MOBILE,
                    "refresh_token_present": c
                        .session_snapshot()
                        .and_then(|s| s.refresh_token)
                        .map(|t| !t.is_empty())
                        .unwrap_or(false),
                    "sent": false,
                }));
            }
            c.refresh_token()
        }
        "import-token" => {
            rt.args
                .reject_unknown(&["stdin", "token", "refresh-token"])
                .map_err(OpError::local)?;
            let from_stdin = rt.args.flag_bool("stdin");
            let token = if from_stdin {
                read_token_from_stdin().map_err(OpError::local)?
            } else {
                rt.args
                    .flag("token")
                    .ok_or_else(|| OpError::local("--token or --stdin is required"))?
            };
            // A refresh token can be carried along, but it is never sent
            // anywhere: this client has no verified refresh flow, so storing one
            // must not imply the ability to refresh. It is kept as an opaque
            // value for the operator and reported only by presence and length.
            let refresh = rt.args.flag("refresh-token");
            if rt.dry_run {
                return Ok(json!({
                    "dry_run": true,
                    "would_validate": crate::wire::USER_ME,
                    "token_len": token.chars().count(),
                    "refresh_token_present": refresh.is_some(),
                    "saved": false,
                }));
            }
            // Validation is mandatory: an unvalidated token is never stored.
            let profile = doctor::validate_token(&c.config, &token).map_err(OpError::local)?;
            let session = Session {
                access_token: token,
                refresh_token: refresh,
                saved_at: config::utc_timestamp(),
                source: "import-token".into(),
            };
            session.save(&c.state_path()).map_err(OpError::local)?;
            Ok(json!({
                "saved": true,
                "state_path": c.state_path(),
                "validated_via": crate::wire::USER_ME,
                "account_name_present": profile.get("name").is_some(),
                "refresh_flow": "none; the stored refresh token is never used automatically",
            }))
        }
        "logout" => {
            rt.args.reject_unknown(&[]).map_err(OpError::local)?;
            let removed = Session::delete(&c.state_path()).map_err(OpError::local)?;
            Ok(json!({ "removed": removed, "state_path": c.state_path() }))
        }
        other => Err(OpError::local(format!(
            "unknown auth subcommand: {other} (try status, import-token, logout)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_global_options_before_command() {
        let a = parse(&argv(&[
            "--table", "--config", "c.toml", "markets", "--page", "2",
        ]))
        .unwrap();
        assert_eq!(a.command, "markets");
        assert!(a.table);
        assert_eq!(a.config.as_deref(), Some("c.toml"));
        assert_eq!(a.flag("page").as_deref(), Some("2"));
    }

    #[test]
    fn rejects_unknown_global_option() {
        let err = parse(&argv(&["--bogus", "markets"])).unwrap_err();
        assert!(err.contains("unknown global option"), "{err}");
    }

    #[test]
    fn rejects_unknown_subcommand_option() {
        let a = parse(&argv(&["markets", "--bogus"])).unwrap();
        let err = a.reject_unknown(&["page", "per"]).unwrap_err();
        assert!(err.contains("--bogus"), "{err}");
    }

    #[test]
    fn help_short_circuits() {
        let a = parse(&argv(&["markets", "--help"])).unwrap();
        assert_eq!(a.command, "help");
    }
}
