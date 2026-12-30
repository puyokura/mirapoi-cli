# mirapoi

ミラポイの公開 API に対する非公式ヘッドレスクライアント（Rust 製・単一バイナリ）です。ターミナルや AI エージェント（MCP over stdio）から、お題の確認・予想ベット・デイリーボーナス受取・配当受取・ギフト交換・プロフィール管理を安全に操作できます。

## 特徴

- 単一バイナリで通常 CLI（`mirapoi <subcommand>`）と MCP サーバー（`mirapoi mcp`）を両立
- 既定は構造化 JSON 出力、`--table` で CJK 全角幅に対応した切り詰め無しの表出力
- アプリ標準のメール OTP 経路によるネイティブ認証に加え、ソーシャルログイン利用者向けの検証付きセッション Cookie 取り込みに対応
- ポイント消費や状態変更を伴う操作は `--dry-run` で送信内容を確認でき、実行には `yes` 完全一致の確認（CLI）または `confirm: true`（MCP）を要求（`auth import` は取り込み前にリモート検証を行うため確認プロンプトを持たない）
- 送信系リクエストは自動リトライせず、終了コードで「未送信（再試行可）」「結果不明（二重送信防止）」「認証失敗」を明確に分離

## ビルド

Rust ツールチェーン（edition 2021）が必要です。

```sh
cargo build --release
```

生成バイナリは `target/release/mirapoi`（Windows は `target/release/mirapoi.exe`）です。

## 設定ファイル・状態ファイル

設定（`config.toml`）とセッション状態（`state.json`）は OS 標準の設定ディレクトリに保存されます。Unix 系ではディレクトリ `0700`、状態ファイルは作成時と置換後のいずれも `0600` に設定し、一時ファイル経由の原子書き込みを行います。Windows では既定の ACL に従います。

`base_url` は `https://` を既定とし、`http://` はループバック（`127.0.0.1` / `localhost` / `[::1]`）に限って許可します。セッション Cookie は `base_url` のオリジンへ送られるため、`--base-url` と環境変数 `MIRAPOI_BASE_URL` には信頼できる値だけを指定してください。

| OS | 既定の保存先 |
| --- | --- |
| Windows | `%APPDATA%\mirapoi\` |
| macOS | `~/Library/Application Support/mirapoi/` |
| Linux | `$XDG_CONFIG_HOME/mirapoi/`（未設定時は `~/.config/mirapoi/`） |

上書きはフラグ `--config <PATH>` / `--state <PATH>` / `--base-url <URL>` または環境変数 `MIRAPOI_CONFIG` / `MIRAPOI_STATE` / `MIRAPOI_BASE_URL` で行えます。

`config.toml` の例:

```toml
base_url = "https://mirapoi.jp"
timeout_secs = 20
```

## プロキシ

外部へ直接接続できない環境では、標準のプロキシ環境変数を読みます。変数が未設定なら直接接続します。

| 環境変数 | 用途 | 優先順位 |
| --- | --- | --- |
| `HTTPS_PROXY` / `https_proxy` | https 宛のプロキシ | 1（https 宛） |
| `HTTP_PROXY` / `http_proxy` | http 宛のプロキシ | 1（http 宛）、5（https 宛） |
| `ALL_PROXY` / `all_proxy` | 全スキーム共通のプロキシ | 3（https 宛）、3（http 宛） |
| `NO_PROXY` / `no_proxy` | プロキシを使わない宛先 | 一致したら直接接続 |

- 値は `http://host:port`、`socks5://host:port`、`user:password@host:port` の形式を受けます。資格情報付きのプロキシにも対応します。
- `NO_PROXY` は `*`、`host`、`.domain`、`*.domain`、`host:port` を受けます。大文字小文字は区別しません。
- 値がパースできない場合は直接接続へフォールバックします。別の変数へは切り替えません。
- プロキシの値と資格情報は、`doctor` を含むいかなる出力にも含めません。有無・由来・認証の有無だけを報告します。

```sh
HTTPS_PROXY=http://user:pass@proxy.example:8080 mirapoi questions --status open
```

## 診断（doctor）

設定・状態ファイル・公開 API 到達性・認証境界を状態変更なしで診断します。

```sh
mirapoi doctor
```

## 認証

認証情報（Cookie 値や OTP）はログ・エラー・`auth status`・`doctor` のいずれにも出力しません（`auth status` は有無・Cookie 名・件数・合計バイト数のみ表示します）。

### 1. メール OTP ログイン（推奨・ネイティブ経路）

```sh
# 1) 6桁の認証コードを送信（--dry-run で送信内容の事前確認が可能）
mirapoi auth login-start --email you@example.com

# 2) 届いたコードで検証してセッションを保存
mirapoi auth login-verify --email you@example.com --otp 123456
```

### 2. セッション Cookie の取り込み（Google / Apple ログイン利用者向け）

外部 OAuth（Google）および端末ネイティブ認証（Apple）はヘッドレス環境で完結しないため、該当アカウントではセッション Cookie を標準入力から検証付きで取り込めます。シェル履歴に残らない `--stdin` を使用してください。

```sh
# 検証のみ（保存しない）
printf '%s' 'Cookieヘッダ値' | mirapoi auth import --stdin --dry-run

# 検証して保存
printf '%s' 'Cookieヘッダ値' | mirapoi auth import --stdin
```

### 状態確認とログアウト

```sh
mirapoi auth status --verify
mirapoi auth logout
```

`401` が返った場合、ローカルの状態ファイルは削除せず保持したまま終了コード `3` で再認証を案内します。

## 主なサブコマンド

### 読み取り系（`--table` 対応）

```sh
mirapoi config
mirapoi how-to-play
mirapoi me
mirapoi questions --status open --category soccer --table
mirapoi question <QUESTION_UUID>
mirapoi gifts --table
mirapoi predictions --table
mirapoi history --table
mirapoi bonus status
mirapoi missions
mirapoi redemptions --table
mirapoi redemptions-cap
mirapoi redemption-code <REDEMPTION_ID>
mirapoi referral status
mirapoi notifications --limit 20 --table
mirapoi onboarding status   # 現行サーバーは JSON 未提供のため JSON_ROUTE_UNAVAILABLE を返す
mirapoi offerwall --provider default   # または skyflag（遷移URL取得のみ）
```

### 獲得・操作系（すべて `--dry-run` / `yes` 完全一致確認 / `--yes` 対応）

```sh
# デイリーログインボーナス受取
mirapoi bonus claim --dry-run
mirapoi bonus claim

# 予想ベットの新規・変更・取消
mirapoi bet place --question-id <UUID> --option 0 --stake 100 --dry-run
mirapoi bet update <BET_UUID> --option 1 --stake 200 --dry-run
mirapoi bet cancel <BET_UUID> --dry-run

# 配当受取（coin または point）
mirapoi claim --position-id <UUID> --receive-as point --dry-run
mirapoi claim-all --receive-as point --dry-run

# ギフト交換・紹介コード・プロフィール・通知
mirapoi redeem --gift-id digital-gift-300 --dry-run
mirapoi referral redeem --code <CODE> --dry-run
mirapoi profile update --gender male --age 25 --interests sports,anime_game --dry-run
mirapoi profile update-name --name 表示名 --dry-run
mirapoi phone start --phone 09012345678 --dry-run
mirapoi phone check --phone 09012345678 --code 123456 --dry-run
mirapoi notifications-read --all --dry-run
mirapoi notifications-read --ids <UUID1>,<UUID2> --dry-run
mirapoi push-enabled --enabled false --dry-run
mirapoi auth email-change-start --new-email new@example.com --dry-run
mirapoi auth email-change-verify --new-email new@example.com --otp 123456 --dry-run
```

## MCP サーバー

`mirapoi mcp` は stdio 上の JSON-RPC 2.0 MCP サーバーとして動作します（`initialize` / `ping` / `tools/list` / `tools/call` に対応、37 ツールを提供）。各ツール実行は別スレッドで処理されるため、時間のかかるリクエスト実行中でも `ping` や他のツールが阻害されません。

MCP クライアント設定例:

```json
{
  "mcpServers": {
    "mirapoi": {
      "command": "mirapoi",
      "args": ["mcp"]
    }
  }
}
```

状態変更・ポイント消費を伴う全ツールは `confirm: true` を指定しない限り拒否されます（`dry_run: true` で事前確認可能）。

## 終了コード

| コード | 意味 | 再試行の目安 |
| --- | --- | --- |
| `0` | 成功 | — |
| `1` | ローカル I/O・設定エラー | 設定・権限を確認 |
| `2` | 引数・入力バリデーションエラー・確認中止 | 未送信（入力を修正） |
| `3` | 認証エラー（未ログイン・セッション失効・401） | 再認証が必要 |
| `4` | API 業務エラー・ルート/形式不一致・クライアント更新要求（400/404/406/426/429/5xx 等） | 応答メッセージを確認 |
| `5` | 未送信エラー（接続確立前の失敗） | 再試行可能 |
| `6` | 結果不明エラー（送信後の通信断・タイムアウト） | 自動再試行禁止（二重送信防止のためサーバー状態を確認） |

## サーバーがクライアント更新を要求したとき（HTTP 426）

全 API はネイティブ要求（`x-app-platform` 付き）に対して共通の版数ヘッダを要求します。CLI は `x-api-version: 6` を自動で送るため、通常は 426 になりません。お題系 API には `x-question-api-version: 2` も送ります。サーバー側で受理する版数が変わった場合は、次の形で原因を出します。

```json
{
  "code": "CLIENT_UPGRADE_REQUIRED",
  "status": 426,
  "exit_code": 4,
  "endpoint": "GET /api/questions?status=open",
  "response": { "message": "アプリを終了して、開き直してください。" },
  "hints": [
    "全 API は x-api-version: 6 を要求します（CLI は送信済み。このメッセージが出る場合はサーバー側の版数期待値が更新されています）",
    "お題系 API は x-question-api-version: 2 も送信済みです",
    "認証ではなく版数ゲートです"
  ]
}
```

`CLIENT_UPGRADE_REQUIRED` の `endpoint`・`response`・`hints` で、認証ではなく版数ゲートであることを確認できます。

## サーバーに JSON 経路が無いとき（HTTP 406）

406 の `Only HTML requests are supported here` は、そのパスが JSON API として提供されていないことを意味します。認証切れではありません。CLI はこれを `JSON_ROUTE_UNAVAILABLE` として返します。

```json
{
  "code": "JSON_ROUTE_UNAVAILABLE",
  "status": 406,
  "exit_code": 4,
  "endpoint": "GET /api/onboarding/first-bet",
  "response": { "error": "Only HTML requests are supported here" },
  "hints": [
    "このパスは現在 JSON API として提供されていません（認証切れではありません）"
  ]
}
```

オンボーディングは現行サーバーに JSON 経路が無いため、`onboarding status` はこの分類で止まります。`onboarding complete` は存在しない経路へ送信せず、同じ分類で失敗します。`--dry-run` でも成功としては返しません。オンボーディングの完了はアプリ本体の画面から行ってください。

## ヘッドレス非対応・非実装の機能

- **動画リワード広告・ログインボーナス倍増動画**: 広告ネットワーク側のサーバー検証コールバックのみで付与され、クライアントから直接叩ける付与 API が存在しないため非対応です。
- **オファーウォール案件達成**: 遷移リンクの取得（`offerwall`）のみ対応します。案件の達成判定と付与は外部提携サービス側で行われます。
- **Google OAuth / Apple Sign-In の直接実行**: 外部ブラウザ OAuth または OS ネイティブ認証トークンが必須のため、メール OTP 認証と検証付き Cookie 取り込みで代替します。
- **端末プッシュトークン登録・計測テレメトリ・永久アカウント退会・開発用リセット**: 端末 SDK 依存または破壊的すぎる操作のため非実装です。

## テスト・検証実績

ホスト環境（Windows x86_64）での実測結果:

- `cargo test`: 計 17 件 PASS（単体テスト 11 件 + モックサーバー結合テスト 6 件、0 failed）
- `cargo clippy --all-targets -- -D warnings`: 警告 0 件
- リリースバイナリ（`target/release/mirapoi.exe`）を隔離した一時 `--config` / `--state` で実行し、`doctor`・公開読み取り・`--table`・未認証境界（exit 3）・未知フラグ拒否（exit 2）・`--dry-run`・MCP stdio（`initialize` / `tools/list` / `ping` / `tools/call` / `confirm` ガード / `dry_run`）の動作を確認済み
- 実サーバーで `questions`（`open` / `settled` / カテゴリ指定 / 詳細 / `--table` / MCP `questions_list`）が継続取得できることを実測済み
- 実サーバーで読み取り系 15 コマンドがすべて成功することを実測済み。`onboarding status` は `JSON_ROUTE_UNAVAILABLE` で 406 を返し、`onboarding complete` は送信せずに同じ分類で止まることを確認済み
- 実アカウントでの書き込み操作は未実行（モックサーバー結合テストで全書き込みエンドポイント・冪等キー・送信 JSON 形状・リトライ禁止・終了コード分離を検証済み）
