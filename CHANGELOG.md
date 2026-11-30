# Changelog

All notable changes to this project are documented here.
The format follows Keep a Changelog, and this project uses Semantic Versioning.

## 0.2.1 - 2026-12-01

### 変更点

- 数値を受けけるオプションに非数値を渡したとき、既定値へ黙ってフォールバックするのをやめ、送信前にローカルエラー（exit 2）で止めるようにした。対象は `--page` / `--per` / `--minutes` / `--step` / `--points`。
- `--points` は負値も拒否する。`enter` は `--points` の有無で「ポイント購入」と「無料枠消費」を切り替えるため、打ち間違いが別の書き込みになる経路を塞いだ。
- MCP 側も同じ規則にした。スキーマは型を宣言するだけで強制しないので、`integer` と書かれた引数に文字列が来た場合はローカルエラーを返す。`entry_create` は `dry_run` のプレビューより前に引数を検証する。

### 新機能

- なし（入力検証の修正のみ）。

### 注意点

- 従来は `markets --page abc` が既定ページで 200 を返していた。本版では exit 2 になり、送信も行われない。
- `--points 0` と `--points` 省略は従来どおり無料枠モードで、正の値はポイント購入のまま。

## 0.2.0 - 2026-12-01

### 変更点

- `login` の持続に対応した。保存したリフレッシュトークンで `POST /auth/refresh/mobile` を呼び、新しい `accessToken` と `refreshToken` を受け取って保存し直す。サービスは交換のたびにリフレッシュトークンをローテーションするため、両方を必ず置き換える。
- `auth refresh` を追加した。`--dry-run` は送信せず、保存済みリフレッシュトークンの有無だけを返す。
- アクセストークンが失効して 401 が返ったとき、保存済みリフレッシュトークンがあれば 1 回だけ自動で更新して元の要求を再試行するようにした。401 はサービスが何も実行していないことを意味するため、書き込みの再送でも二重実行にはならない。
- 更新はプロセス内で直列化した。並行する複数の要求が同時に交換すると、ローテーションで片方が死んだ値を持つため。

### 新機能

- `auth refresh`（MCP は `auth_refresh`）で明示的に更新できる。MCP のツール数は 36 になった。
- 自動更新により、取り込みから一定時間が過ぎても手作業の再取り込みなしに読み書きが通り続ける。

### 注意点

- リフレッシュトークンは端末の暗号化ストアに由来する。本版は取り込んだ値をそのまま保持するだけで、値の取得経路は同梱しない。
- 更新に失敗した場合は元の認証エラーをそのまま返す。失効したリフレッシュトークンでは新しいトークンの取り込みが必要。
- 交換は無認証で行う（アプリも同じ）。失効したアクセストークンを付けても交換は妨げられない。
- `auth status` は従来どおり値ではなく長さのみを返す。

## 0.1.2 - 2026-11-30

### 変更点

- `claim-all` の HTTP メソッドを POST から PUT に修正した。サービスはこのパスを PUT でのみ受け付け、POST は 404 を返していた。
- `claim-prize` が送る `prizeType` を、サービスのスキーマが受理する `FreePoints` / `RedeemablePoints` に修正した。従来は小文字の `points` を送っていたため 400 で拒否されていた。
- `claim-prize` と MCP の `claim_prize` に受け取り通貨の指定を追加した（`--prize-type`、既定は `FreePoints`）。未知の値は送信前にローカルエラー（exit 2）で止める。

### 新機能

- `--prize-type`（MCP は `prize_type`）で受け取り通貨を選べるようにした。

### 注意点

- `claim-all` は未受取の賞金をまとめて受け取る。受取済みの状態で再実行しても `{count: 0}` を返すだけで失敗しない。
- 受け取りは実アカウントの残高を変える。`--dry-run` は送信せず内容だけを返す。

## 0.1.1 - 2026-11-29

### 変更点

- `enter` が送るリクエストボディを実サーバーのスキーマに合わせて修正した。無料枠での参加は `type: "free"` かつ金額なし、ポイント購入は `type: "freePoints"` かつ `freePoints` を文字列で送る。従来は常に `type: "freePoints"` と数値の金額を送っており、400（`Expected string, received number`）で必ず失敗していた。

### 新機能

- なし（挙動の修正のみ）。

### 注意点

- `--points` を省略、または 0 を指定した場合は無料枠モードになる。サーバーは 0 ポイントの購入を「non-positive」として拒否するため、0 を購入扱いで送らない。
- 参加は実アカウントの状態（無料枠の残数・保有ポイント）を変える。`--dry-run` は送信せず内容だけを返し、実行には `yes` か `--yes` が必要。

## 0.1.0 - 2026-11-29

### 変更点

- 単一の Rust バイナリとして、CLI と MCP over stdio サーバーを同居させた初回実装。
- 認証は Web セッションの流用ではなく、`/user/me` による検証を通過したトークンだけを保存する取り込み方式（`--stdin`、`--dry-run` 対応）。
- 状態を変える操作はすべて、CLI では `yes` 完全一致の確認プロンプト（`--yes` で省略可）、MCP では `confirm: true` を必須にした。

### 新機能

- 読み取り系コマンド: `doctor`、`version`、`service-status`、`account`、`markets`、`market`、`history`、`probability`、`categories`、`labels`、`entries`、`sold`、`results`、`entry-status`、`rewards`、`login-bonus`、`missions`、`streak`、`leaderboard`、`rank`、`notices`、`notifications`、`faq`、`claim-estimate`、`sell-quote`、`endpoints`、`mcp-status`、`paths`、`config`。読み取り専用の `not-headless` は診断系に分類した。
- 獲得系・操作系コマンド: `enter`、`claim-entry`、`sell`、`claim-prize`、`claim-all`、`receive-bonus`、`claim-mission`、`redeem-coupon`、`bookmark`、`read-notifications`。
- 認証コマンド: `auth status`（値非表示で長さのみ）、`auth import-token`、`auth logout`。
- `--table` による CJK 表示幅対応・切り詰め無しの表出力。既定は JSON。
- 終了コードで「未送信（再試行可）」「結果不明（二重送信防止）」「認証失敗」「サービス拒否」を分離し、送信系は自動リトライしない。
- OS 標準設定ディレクトリへの `config.toml` / セッション保存。`--config` / `--state` / 環境変数で上書き可能。
- MCP は 35 ツールを公開し、各 `tools/call` を専用スレッドで実行するため、長時間のツールが `ping` や `tools/list` を阻害しない。stdin 切断時は実行中ツールを drain して応答を取りこぼさない。

### 注意点

- 非公式の独立実装であり、サービス提供元とは関係がない。利用は各自の責任で行う。
- ヘッドレスで完結しない経路（広告視聴のサーバー側検証、ポイント交換、SMS/LINE 本人確認、画像アップロード等）は実装していない。理由は `miraima not-headless` が返す。
- トークン取り込みは、検証に失敗した値を保存しない。リフレッシュトークンの正しい送信形は実測で確定できおらず、本版は自動更新を行わない（`--refresh-token` で渡した値は保存されるが、送信には一切使わない）。
- 実アカウントの状態を変える書き込みは、確認プロンプト（MCP では `confirm: true`）を経由しない限り送信されない。
