# miraima

A headless client (CLI + MCP stdio server) for a Japanese prediction-market
service, reconstructed by static analysis of a shipped Android package plus
unauthenticated measurement of the live endpoints.

This is an independent implementation built from observed wire behavior. It is
not affiliated with the service, and it does not redistribute any part of the
analyzed package.

## What works headlessly, and what does not

Read-only paths fall into three groups, and `miraima endpoints` shows which is
which. Probed without a credential, some paths answered `200` (public), some
`401` (the route exists and needs auth), and two answered `400` (the route
exists and rejected the probe's parameters). The remainder are marked
`unmeasured` because no such probe was made. Nothing in that table is guessed. Award paths
work only when the award is decided server-side from data the client already
sends. Anything that depends on a device-bound SDK (ad-view attestation, SMS,
LINE, Coincheck identity, camera or photo picker) is deliberately **not**
implemented; `miraima not-headless` prints the exact list with the reason for each
entry.

Authentication is deliberately *not* a web-session transplant. The app's native
login endpoints exist (`POST /auth/login/mobile`, `POST /oauth/{apple,line,google}/login/mobile`,
`POST /auth/refresh/mobile`), but none of them can be completed without a
credential or a device-issued OAuth code, and the password path returned
`401 unauthorized` for every probe. So the client ships a validated token
import: `miraima auth import-token` calls `/user/me`, and only stores the token
when that call succeeds.

## Install

```sh
cargo build --release
# binary: target/release/miraima
```

A single binary serves both modes:

```sh
miraima <command>      # CLI
miraima mcp            # MCP over stdio (JSON-RPC 2.0)
```

## Configuration

Resolution order for both files: explicit flag, then environment variable,
then the OS standard config directory.

| File | Flag | Env | Default |
|---|---|---|---|
| config | `--config <path>` | `MIRAIMA_CONFIG` | `config.toml` in the OS config dir |
| session | `--state <path>` | `MIRAIMA_STATE` | `session.json` in the OS config dir |

OS config directory: `%APPDATA%\miraima\` on Windows,
`~/Library/Application Support/miraima/` on macOS,
`$XDG_CONFIG_HOME/miraima/` (or `~/.config/miraima/`) on Linux.

`miraima config` shows the resolved paths and effective settings; `miraima config init`
writes the default file and refuses to overwrite an existing one. On Unix the
session file is `0600` and program-created config directories are `0700`; writes
go through a temporary file plus rename so an interrupted run cannot leave a
half-written state.

## Commands

Read (no confirmation needed):

`doctor`, `version`, `service-status`, `account`, `markets`, `market`, `history`,
`probability`, `categories`, `labels`, `entries`, `sold`, `results`,
`entry-status`, `rewards`, `login-bonus`, `missions`, `streak`, `leaderboard`,
`rank`, `notices`, `notifications`, `faq`, `claim-estimate`, `sell-quote`,
`endpoints`, `mcp-status`, `paths`, `config`.

Diagnostics and inventory: `not-headless` (read-only, no credential needed),
`mcp-status`, `paths`, `config`.

Write (confirmation required):

`enter` (without `--points` it spends the daily allowance; with a positive
`--points` it buys score, and the amount is sent as a decimal string because the
service requires that type), `claim-entry`, `sell`, `claim-prize`
(`--prize-type FreePoints|RedeemablePoints`, default `FreePoints`), `claim-all`
(PUT), `receive-bonus`,
`claim-mission`, `redeem-coupon`, `bookmark`, `read-notifications`.

Auth:

`auth status`, `auth import-token`, `auth refresh`, `auth logout`. `import-token`
takes the token from `--token` or `--stdin` and accepts an optional
`--refresh-token`. `auth refresh` exchanges the stored refresh token for a new
pair over `POST /auth/refresh/mobile`; the service rotates the refresh token on
every exchange, so both values are replaced. When an authenticated request comes
back 401 and a refresh token is stored, the client performs that exchange once
by itself and replays the request — a 401 means the service executed nothing,
so a write is replayed safely. Refreshes are serialised inside the process so
concurrent requests cannot race the rotation.

### Output

Default output is JSON. `--table` renders a table whose columns are sized by
display width (a full-width character counts as two columns) and never
truncates: a long cell widens the column instead of being cut. Envelope fields
such as paging metadata are printed below the table, not dropped.

### Confirmation and dry runs

Every state-changing command prints a one-line description of what it will do
and requires typing `yes` exactly. `--yes` skips the prompt; a non-interactive
stdin without `--yes` is refused rather than assumed. `--dry-run` reports the
request shape and sends nothing:

```
$ miraima enter --market-id m --choice-id c --dry-run
{"dry_run":true,"sent":false,"would_send":{"dry_run":true,"method":"POST","path":"/prediction-market/entries","sent":false}}
```

MCP tools use the same contract: `confirm: true` is required, `dry_run: true`
is supported.

### Exit codes

| Code | Meaning |
|---|---|
| 0 | ok |
| 2 | local/usage error (bad flag, missing argument, refused confirmation, failed token validation) |
| 3 | authentication missing, or the service rejected the credential (401/403 on a request) |
| 4 | not sent — the request never left the client, retry is safe |
| 5 | unknown result — the request may have reached the server, **do not retry** |
| 6 | rejected by the service (validation or business error) |

Writes never retry automatically. Read retries are also not performed: a
transport failure is reported, not hidden.

## MCP server

```sh
miraima mcp
```

- `initialize`, `tools/list`, `tools/call`, `ping`
- each `tools/call` runs on its own thread, so a slow tool does not block
  `ping` or `tools/list`
- on stdin close, in-flight tools are drained before the process exits, so a
  reply is never lost
- tool errors are returned as `isError` results with the same classification
  vocabulary as the CLI (`not_sent_retryable`, `unknown_result_do_not_retry`,
  `auth_failed`, `rejected`, `local_error`)
- stdout carries only protocol frames; diagnostics go to stderr

Example session:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"markets","arguments":{"per":5}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"claim_all_prizes","arguments":{"dry_run":true}}}
```

## Doctor

`miraima doctor` reports config resolution, session presence and token length,
public reachability, the maintenance flag, the measured auth boundary, and token
validity when a token exists. A check that cannot be verified is reported as
`unknown`; it is never reported as `pass`.

## Reconstruction notes

The endpoint and field tables, the measurement logs, and the provenance record
are kept out of this repository on purpose: they quote decompiled class names
and raw service responses, which do not belong in a public distribution. What is
published is the result — `miraima endpoints` prints, for each path it lists,
the auth requirement and the HTTP status the live service returned when the path
was requested without a token, or `unmeasured` where no such probe was made. The
list covers every path this client calls, plus the public metadata endpoints it
exposes. Entries without a measured status are marked `unmeasured`; none of them
is presented as verified.

Nothing in the client is inferred from a guess. Where a shape could not be
established, the tool reports it as unverified rather than filling it in, and
`miraima not-headless` lists the paths that are deliberately absent together with
the reason each one cannot be driven headlessly.

## Tests

```sh
cargo test
```

Measured on Windows with Rust 1.96.0: `cargo test` reports 13 unit, 17 CLI
integration and 9 MCP integration tests, all passing.

Suites: unit tests (argv parser, table widths, config resolution, timestamp),
CLI integration tests against a loopback mock (exit codes, confirmation gating,
token import validation, dry-run and no-send guarantees, ambiguous-write
handling), and MCP integration tests over real stdio (handshake, tool gating,
concurrency, shutdown drain, malformed frames).

No test uses a real account, and no test writes to the live service: the
integration suites run against a loopback mock. When the client itself was
checked against the live service, the activity was unauthenticated reads,
authenticated reads, and deliberately invalid auth calls; no state-changing
request was ever sent.

## License

MIT
