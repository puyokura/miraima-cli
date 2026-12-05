//! Integration tests against a local mock server.
//!
//! The binary is compiled by cargo and run as a real process in every test, so
//! argv parsing, exit codes, file I/O and HTTP behavior are all exercised
//! end-to-end. No real account or real token is used.

mod common;

use std::path::PathBuf;
use std::process::{Command, Stdio};

use common::{Mock, Route};

fn bin() -> PathBuf {
    // `CARGO_BIN_EXE_<name>` is set by cargo for integration tests.
    PathBuf::from(env!("CARGO_BIN_EXE_miraima"))
}

fn sandbox(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("miraima-it-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(dir.as_path());
    std::fs::create_dir_all(dir.as_path()).expect("mkdir");
    dir
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(dir: &std::path::Path, base: &str, args: &[&str]) -> Run {
    let out = Command::new(bin())
        .env("MIRAIMA_CONFIG", dir.join("config.toml"))
        .env("MIRAIMA_STATE", dir.join("session.json"))
        .arg("--base-url")
        .arg(base)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("spawn");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    }
}

fn json(r: &Run) -> serde_json::Value {
    serde_json::from_str(r.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout not JSON: {e}\n{}", r.stdout))
}

fn market_list() -> Route {
    Route::new(
        200,
        r#"{"predictionMarkets":[{"id":"m-1","title":"未来の天気","numberOfParticipants":12,"predictionMarketChoices":[{"id":"c-1","name":"晴れ","probability":0.42}]}],"meta":{"page":1,"per":1,"totalCount":2}}"#,
    )
}

#[test]
fn reads_public_market_list_as_json() {
    let dir = sandbox("markets");
    let mock = Mock::start(vec![("/prediction-market".into(), market_list())]);
    let r = run(&dir, &mock.base, &["markets", "--per", "1"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let v = json(&r);
    assert_eq!(v["predictionMarkets"][0]["id"], "m-1");
    assert_eq!(mock.writes().len(), 0, "a read must not send a write");
}

#[test]
fn table_output_keeps_cjk_and_envelope() {
    let dir = sandbox("table");
    let mock = Mock::start(vec![("/prediction-market".into(), market_list())]);
    let r = run(&dir, &mock.base, &["--table", "markets", "--per", "1"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    assert!(r.stdout.contains("未来の天気"), "{}", r.stdout);
    assert!(
        r.stdout.contains("meta:"),
        "envelope metadata must be printed: {}",
        r.stdout
    );
}

#[test]
fn auth_boundary_is_reported_without_a_token() {
    let dir = sandbox("auth");
    let mock = Mock::start(vec![(
        "/app-version/android".into(),
        Route::new(200, r#"{"latestVersion":"1.1.43"}"#),
    )]);
    let r = run(&dir, &mock.base, &["account"]);
    assert_eq!(r.code, 3, "auth failure must exit 3, stderr={}", r.stderr);
    let v = json(&r);
    assert_eq!(v["error"]["classification"], "auth_failed");
    assert_eq!(
        mock.writes().len(),
        0,
        "no request should be sent without a token"
    );
}

#[test]
fn dry_run_never_sends_a_write() {
    let dir = sandbox("dryrun");
    let mock = Mock::start(vec![]);
    let r = run(
        &dir,
        &mock.base,
        &[
            "enter",
            "--market-id",
            "m-1",
            "--choice-id",
            "c-1",
            "--dry-run",
        ],
    );
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let v = json(&r);
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["sent"], false);
    assert_eq!(mock.requests().len(), 0, "dry run must not open a request");
}

#[test]
fn write_without_confirmation_is_refused_off_a_tty() {
    let dir = sandbox("confirm");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["claim-all"]);
    assert_eq!(r.code, 2, "must refuse: stderr={}", r.stderr);
    assert_eq!(mock.requests().len(), 0);
    assert!(
        r.stdout.contains("confirm") || r.stdout.contains("refusing"),
        "{}",
        r.stdout
    );
}

#[test]
fn write_with_yes_sends_exactly_one_request() {
    let dir = sandbox("yes");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/user/login-bonus/receive".into(),
        Route::new(200, r#"{"result":{"points":100}}"#),
    )]);
    let r = run(&dir, &mock.base, &["--yes", "receive-bonus"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let writes = mock.writes();
    assert_eq!(writes.len(), 1, "exactly one write, got {writes:?}");
    let auth = writes[0].authorization.clone().unwrap_or_default();
    assert!(
        auth.starts_with("Bearer "),
        "write must carry a bearer token, got {auth}"
    );
}

#[test]
fn enter_sends_free_mode_without_an_amount() {
    // Regression for issue #1: the service rejects the entry body when the
    // amount is a number, and it does not accept `freePoints` at all for the
    // allowance-backed entry. The request must therefore carry type "free"
    // and no amount field.
    let dir = sandbox("enter-free");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/prediction-market/entries".into(),
        Route::new(
            201,
            r#"{"predictionMarketEntry":{"id":"e-1","type":"free"}}"#,
        ),
    )]);
    let r = run(
        &dir,
        &mock.base,
        &["--yes", "enter", "--market-id", "m-1", "--choice-id", "c-1"],
    );
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let writes = mock.writes();
    assert_eq!(writes.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&writes[0].body).expect("json body");
    assert_eq!(body["type"], "free", "{body}");
    assert!(
        body.get("freePoints").is_none(),
        "no amount for the allowance path: {body}"
    );
    assert_eq!(body["predictionMarketId"], "m-1");
    assert_eq!(body["predictionMarketChoiceId"], "c-1");
}

#[test]
fn enter_sends_a_points_purchase_as_a_decimal_string() {
    let dir = sandbox("enter-points");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/prediction-market/entries".into(),
        Route::new(
            201,
            r#"{"predictionMarketEntry":{"id":"e-2","type":"freePoints"}}"#,
        ),
    )]);
    let r = run(
        &dir,
        &mock.base,
        &[
            "--yes",
            "enter",
            "--market-id",
            "m-1",
            "--choice-id",
            "c-1",
            "--points",
            "10",
        ],
    );
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let writes = mock.writes();
    let body: serde_json::Value = serde_json::from_str(&writes[0].body).expect("json body");
    assert_eq!(body["type"], "freePoints", "{body}");
    assert!(
        body["freePoints"].is_string(),
        "amount must be a string: {body}"
    );
    assert_eq!(body["freePoints"], "10");
}

#[test]
fn claim_prize_sends_the_enum_the_service_accepts() {
    // Regression for issue #2: the schema accepts FreePoints /
    // RedeemablePoints, and the lowercase "points" is rejected.
    let dir = sandbox("claim-prize");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/prediction-market/m-1/claim-prize".into(),
        Route::new(200, r#"{"points":"10"}"#),
    )]);
    let r = run(
        &dir,
        &mock.base,
        &[
            "--yes",
            "claim-prize",
            "--market-id",
            "m-1",
            "--entry-id",
            "e-1",
        ],
    );
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let writes = mock.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].method, "PUT");
    let body: serde_json::Value = serde_json::from_str(&writes[0].body).expect("json body");
    assert_eq!(body["prizeType"], "FreePoints", "{body}");
    assert_eq!(body["entryId"], "e-1");
}

#[test]
fn claim_prize_honours_the_prize_type_option() {
    let dir = sandbox("claim-prize-redeemable");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/prediction-market/m-1/claim-prize".into(),
        Route::new(200, r#"{"points":"10"}"#),
    )]);
    let r = run(
        &dir,
        &mock.base,
        &[
            "--yes",
            "claim-prize",
            "--market-id",
            "m-1",
            "--entry-id",
            "e-1",
            "--prize-type",
            "RedeemablePoints",
        ],
    );
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let body: serde_json::Value = serde_json::from_str(&mock.writes()[0].body).expect("json body");
    assert_eq!(body["prizeType"], "RedeemablePoints", "{body}");
}

#[test]
fn claim_prize_rejects_an_unknown_prize_type_before_sending() {
    let dir = sandbox("claim-prize-bad");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![]);
    let r = run(
        &dir,
        &mock.base,
        &[
            "--yes",
            "claim-prize",
            "--market-id",
            "m-1",
            "--entry-id",
            "e-1",
            "--prize-type",
            "points",
        ],
    );
    assert_eq!(r.code, 2, "stderr={}", r.stderr);
    assert_eq!(
        mock.requests().len(),
        0,
        "a bad enum must not reach the service"
    );
}

#[test]
fn claim_all_uses_put_because_post_is_not_routed() {
    // Regression for issue #2: the service answers POST with 404 and PUT with
    // the claimed total.
    let dir = sandbox("claim-all-put");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/prediction-market/claim-prizes".into(),
        Route::new(200, r#"{"count":3,"points":"238"}"#),
    )]);
    let r = run(&dir, &mock.base, &["--yes", "claim-all"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let writes = mock.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].method, "PUT", "claim-all must use PUT");
    let body: serde_json::Value = serde_json::from_str(&writes[0].body).expect("json body");
    assert_eq!(body["pointType"], "freePoints");
}

/// Write a session file with an explicit pair, for the refresh tests.
fn session_file(dir: &std::path::Path, access: &str, refresh: &str) {
    let body = format!(
        r#"{{"access_token":"{access}","refresh_token":"{refresh}","saved_at":"2026-01-01T00:00:00Z","source":"test"}}"#
    );
    std::fs::write(dir.join("session.json"), body).expect("state");
}

fn read_state(dir: &std::path::Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("session.json")).expect("read state");
    serde_json::from_str(&text).expect("state json")
}

#[test]
fn auth_refresh_stores_the_rotated_pair() {
    // The service rotates the refresh token on every exchange, so the stored
    // pair must be replaced, not just the access token.
    let dir = sandbox("refresh-rotates");
    session_file(&dir, "stale-access", "old-refresh");
    let mock = Mock::start(vec![(
        "/auth/refresh/mobile".into(),
        Route::new(
            200,
            r#"{"accessToken":"new-access","refreshToken":"new-refresh"}"#,
        ),
    )]);
    let r = run(&dir, &mock.base, &["auth", "refresh"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let out = json(&r);
    assert_eq!(out["refreshed"], true, "{out}");
    assert_eq!(out["refresh_token_rotated"], true, "{out}");
    assert!(
        !out.to_string().contains("new-access"),
        "never print the value"
    );

    let state = read_state(&dir);
    assert_eq!(state["access_token"], "new-access");
    assert_eq!(state["refresh_token"], "new-refresh");
    assert_eq!(state["source"], "refresh");

    let writes = mock.writes();
    assert_eq!(writes.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&writes[0].body).expect("json");
    assert_eq!(body["refreshToken"], "old-refresh");
    assert!(
        writes[0].authorization.is_none(),
        "the exchange must be unauthenticated"
    );
}

#[test]
fn auth_refresh_without_a_refresh_token_sends_nothing() {
    let dir = sandbox("refresh-none");
    session_file(&dir, "stale-access", "");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["auth", "refresh"]);
    assert_eq!(r.code, 3, "stderr={}", r.stderr);
    assert_eq!(mock.requests().len(), 0);
}

#[test]
fn expired_token_is_refreshed_once_and_the_read_is_retried() {
    // A 401 means nothing was executed, so replaying the read is safe.
    let dir = sandbox("refresh-auto");
    session_file(&dir, "stale-access", "old-refresh");
    let mock = Mock::start(vec![
        (
            "/auth/refresh/mobile".into(),
            Route::new(
                200,
                r#"{"accessToken":"new-access","refreshToken":"new-refresh"}"#,
            ),
        ),
        (
            "/user/me".into(),
            // Only a freshly refreshed token is accepted, so the first read
            // really does look expired to the client.
            Route::new(200, r#"{"user":{"freePoints":10}}"#).requiring_bearer("new-access"),
        ),
    ]);
    let r = run(&dir, &mock.base, &["account"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let reqs = mock.requests();
    assert_eq!(reqs.len(), 3, "read, refresh, retry: {:?}", reqs);
    assert_eq!(reqs[0].path, "/user/me");
    assert_eq!(reqs[1].path, "/auth/refresh/mobile");
    assert_eq!(reqs[2].path, "/user/me");
    assert_eq!(read_state(&dir)["access_token"], "new-access");
}

#[test]
fn refresh_is_not_attempted_without_a_stored_refresh_token() {
    let dir = sandbox("refresh-no-auto");
    session_file(&dir, "stale-access", "");
    let mock = Mock::start(vec![("/user/me".into(), Route::new(401, "{}"))]);
    let r = run(&dir, &mock.base, &["account"]);
    assert_eq!(r.code, 3, "stderr={}", r.stderr);
    let reqs = mock.requests();
    assert_eq!(reqs.len(), 1, "no exchange attempted: {:?}", reqs);
    assert_eq!(reqs[0].path, "/user/me");
}

#[test]
fn a_non_numeric_page_is_rejected_before_the_request() {
    // Regression for issue #4: a typo used to fall back to the default page and
    // still answer 200, so nothing looked wrong.
    let dir = sandbox("page-not-a-number");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["markets", "--page", "abc"]);
    assert_eq!(r.code, 2, "stderr={}", r.stderr);
    assert_eq!(mock.requests().len(), 0, "must not reach the service");
}

#[test]
fn a_non_numeric_points_value_is_rejected_before_the_write() {
    // A typo here would otherwise switch the request from a points purchase to
    // an allowance spend, which is a different write.
    let dir = sandbox("points-not-a-number");
    session_file(&dir, "test-token-value", "");
    let mock = Mock::start(vec![]);
    for value in ["abc", "-1", "1.5"] {
        let r = run(
            &dir,
            &mock.base,
            &[
                "--yes",
                "enter",
                "--market-id",
                "m-1",
                "--choice-id",
                "c-1",
                "--points",
                value,
            ],
        );
        assert_eq!(r.code, 2, "value {value}: stderr={}", r.stderr);
    }
    assert_eq!(mock.requests().len(), 0);
}

#[test]
fn valid_numeric_arguments_still_pass_through() {
    let dir = sandbox("numbers-ok");
    session_file(&dir, "test-token-value", "");
    let mock = Mock::start(vec![
        ("/user/me".into(), Route::new(200, r#"{"user":{}}"#)),
        (
            "/prediction-market/entries".into(),
            Route::new(201, r#"{"predictionMarketEntry":{"id":"e"}}"#),
        ),
    ]);
    let r = run(
        &dir,
        &mock.base,
        &[
            "--yes",
            "enter",
            "--market-id",
            "m-1",
            "--choice-id",
            "c-1",
            "--points",
            "10",
        ],
    );
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let body: serde_json::Value = serde_json::from_str(&mock.writes()[0].body).expect("json body");
    assert_eq!(body["freePoints"], "10");
}

/// Display width of a line, counting a full-width character as two columns.
fn display_width(line: &str) -> usize {
    line.chars()
        .map(|c| unicode_width::UnicodeWidthChar::width(c).unwrap_or(0))
        .sum()
}

/// Column offset of every occurrence of `marker` in display columns.
fn marker_columns(line: &str, marker: char) -> Vec<usize> {
    let mut out = Vec::new();
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == marker {
            out.push(col);
        }
        col += unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
    }
    out
}

/// The table lines of stdout: the separator and cell rows only.
fn table_lines(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter(|l| l.starts_with('+') || l.starts_with('|'))
        .collect()
}

#[test]
fn table_rows_agree_on_display_width_with_cjk_and_newlines() {
    // Regression for issue #5: a cell holding a newline was measured as 0
    // columns but printed as the two characters `\n`, so the data row came out
    // 18 columns wider than its borders on a real market.
    let dir = sandbox("table-alignment");
    session_file(&dir, "test-token-value", "");
    // The newline must be the two characters `\n` inside the JSON value, so the
    // raw string keeps the backslash and the response stays parseable.
    let markets = r#"{"predictionMarkets":[
        {"id":"m-1","title":"日本語のタイトル","description":"1行目\n2行目\n3行目","slug":"a"},
        {"id":"m-2","title":"大谷翔平が2025年7月4日（金）のMLB公式戦において","description":"全角のみ","slug":"b"}
    ],"meta":{"page":1,"per":2}}"#;
    let mock = Mock::start(vec![(
        "/prediction-market".into(),
        Route::new(200, markets),
    )]);
    let r = run(&dir, &mock.base, &["--table", "markets", "--per", "2"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let lines = table_lines(&r.stdout);
    assert!(lines.len() >= 4, "expected a bordered table: {}", r.stdout);

    let widths: Vec<usize> = lines.iter().map(|l| display_width(l)).collect();
    assert!(
        widths.iter().all(|w| *w == widths[0]),
        "rows disagree on display width: {widths:?}"
    );

    // And the borders must actually coincide, not merely measure the same.
    let separators: Vec<Vec<usize>> = lines
        .iter()
        .filter(|l| l.starts_with('+'))
        .map(|l| marker_columns(l, '+'))
        .collect();
    let pipes: Vec<Vec<usize>> = lines
        .iter()
        .filter(|l| l.starts_with('|'))
        .map(|l| marker_columns(l, '|'))
        .collect();
    for (i, s) in separators.iter().enumerate() {
        assert_eq!(s, &separators[0], "separator {i} differs: {s:?}");
    }
    for p in &pipes {
        assert_eq!(
            p, &separators[0],
            "a cell row's pipe columns do not match the separators"
        );
    }
}

#[test]
fn table_never_truncates_the_cell() {
    let dir = sandbox("table-no-truncate");
    session_file(&dir, "test-token-value", "");
    let long = "あ".repeat(120);
    let body =
        format!(r#"{{"predictionMarkets":[{{"id":"m-1","title":"{long}"}}],"meta":{{"page":1}}}}"#);
    let mock = Mock::start(vec![(
        "/prediction-market".into(),
        Route::new(200, body.as_str()),
    )]);
    let r = run(&dir, &mock.base, &["--table", "markets"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    assert!(r.stdout.contains(&long), "the whole cell must be printed");
    assert!(!r.stdout.contains("..."), "no ellipsis in table output");
}

#[test]
fn server_error_on_write_is_classified_as_rejected() {
    let dir = sandbox("rejected");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/prediction-market/claim-prizes".into(),
        Route::new(409, r#"{"error":{"body":{"code":"conflict"}}}"#),
    )]);
    let r = run(&dir, &mock.base, &["--yes", "claim-all"]);
    assert_eq!(
        r.code, 6,
        "server rejection must exit 6, stderr={}",
        r.stderr
    );
    assert_eq!(
        mock.writes().len(),
        1,
        "a rejected write must not be retried"
    );
}

#[test]
fn ambiguous_write_reports_unknown_result_and_is_not_retried() {
    let dir = sandbox("ambiguous");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"test-token-value","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![(
        "/prediction-market/claim-prizes".into(),
        Route::close_without_response(),
    )]);
    let r = run(&dir, &mock.base, &["--yes", "claim-all"]);
    assert_eq!(
        r.code, 5,
        "an ambiguous write must exit 5, stderr={}",
        r.stderr
    );
    let v = json(&r);
    assert_eq!(v["error"]["classification"], "unknown_result_do_not_retry");
    assert_eq!(
        mock.writes().len(),
        1,
        "an ambiguous write must never be retried"
    );
}

#[test]
fn unreachable_server_reports_not_sent_for_reads() {
    let dir = sandbox("offline");
    // A port that is bound then dropped: connections are refused.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        l.local_addr().expect("addr").port()
    };
    let base = format!("http://127.0.0.1:{port}");
    let r = run(&dir, &base, &["markets"]);
    assert_ne!(r.code, 0, "transport failure must not exit 0");
    let v = json(&r);
    let class = v["error"]["classification"].as_str().unwrap_or("");
    assert!(
        class == "not_sent_retryable" || class == "rejected",
        "{class}"
    );
}

#[test]
fn auth_import_token_validates_before_storing() {
    let dir = sandbox("import");
    let mock = Mock::start(vec![(
        "/user/me".into(),
        Route::new(200, r#"{"id":"u-1","name":"tester"}"#),
    )]);
    // `run` passes --base-url, which overrides the config file for this process.
    let r = run(
        &dir,
        &mock.base,
        &["auth", "import-token", "--token", "valid-token-value"],
    );
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let state = std::fs::read_to_string(dir.join("session.json")).expect("state file");
    assert!(state.contains("valid-token-value"));
    // The output must never echo the token.
    assert!(
        !r.stdout.contains("valid-token-value"),
        "token leaked into stdout: {}",
        r.stdout
    );
}

#[test]
fn auth_import_token_rejects_invalid_token() {
    let dir = sandbox("badimport");
    let mock = Mock::start(vec![("/user/me".into(), Route::new(401, "Unauthorized"))]);
    let r = run(
        &dir,
        &mock.base,
        &["auth", "import-token", "--token", "bad-token"],
    );
    assert_eq!(r.code, 2, "stderr={}", r.stderr);
    assert!(
        !dir.join("session.json").exists(),
        "an unvalidated token must not be stored"
    );
}

#[test]
fn auth_status_reports_length_not_value() {
    let dir = sandbox("status");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"abcdefghij","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["auth", "status"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let v = json(&r);
    assert_eq!(v["present"], true);
    assert_eq!(v["access_token_len"], 10);
    assert!(
        !r.stdout.contains("abcdefghij"),
        "token leaked: {}",
        r.stdout
    );
}

#[test]
fn auth_logout_removes_the_session() {
    let dir = sandbox("logout");
    std::fs::write(dir.join("session.json"), r#"{"access_token":"x","refresh_token":null,"saved_at":"2026-01-01T00:00:00Z","source":"test"}"#).expect("state");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["auth", "logout"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    assert!(!dir.join("session.json").exists());
    assert_eq!(json(&r)["removed"], true);
}

#[test]
fn unknown_flag_is_rejected_before_any_request() {
    let dir = sandbox("bogus");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["markets", "--bogus"]);
    assert_ne!(r.code, 0);
    assert_eq!(mock.requests().len(), 0);
    assert!(r.stdout.contains("--bogus"), "{}", r.stdout);
}

#[test]
fn doctor_reports_unknown_instead_of_guessing() {
    let dir = sandbox("doctor");
    let mock = Mock::start(vec![
        (
            "/app-version/android".into(),
            Route::new(200, r#"{"latestVersion":"1.1.43"}"#),
        ),
        (
            "/maintenance".into(),
            Route::new(200, r#"{"enabled":false,"message":""}"#),
        ),
        ("/user/me".into(), Route::new(401, "Unauthorized")),
    ]);
    let r = run(&dir, &mock.base, &["doctor"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let v = json(&r);
    assert_eq!(v["ok"], true);
    let checks = v["checks"].as_array().expect("checks");
    let states: Vec<&str> = checks
        .iter()
        .map(|c| c["state"].as_str().unwrap_or(""))
        .collect();
    assert!(
        states.contains(&"unknown"),
        "unverifiable checks must be `unknown`: {states:?}"
    );
    assert_eq!(v["failed"], 0);
}

#[test]
fn value_free_endpoints_are_reported() {
    let dir = sandbox("notheadless");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["not-headless"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let v = json(&r);
    let list = v["not_headless"].as_array().expect("list");
    assert!(list.len() >= 3);
    for item in list {
        assert!(
            item["reason"].as_str().unwrap_or("").len() > 20,
            "reason must explain why"
        );
    }
    assert_eq!(mock.requests().len(), 0);
}

#[test]
fn endpoints_inventory_lists_auth_requirement() {
    let dir = sandbox("endpoints");
    let mock = Mock::start(vec![]);
    let r = run(&dir, &mock.base, &["endpoints"]);
    assert_eq!(r.code, 0, "stderr={}", r.stderr);
    let v = json(&r);
    let list = v["endpoints"].as_array().expect("list");
    assert!(list
        .iter()
        .any(|e| e["path"] == "/user/me" && e["auth"] == true));
    assert!(list
        .iter()
        .any(|e| e["path"] == "/prediction-market" && e["auth"] == false));
}
