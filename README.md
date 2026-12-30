# mirapoi

ミラポイ（Android アプリ 1.0.20 / API v6）の公開 API に対する非公式ヘッドレスクライアント（Rust 製・単一バイナリ）です。ターミナルや AI エージェント（MCP over stdio）から、お題の確認・予想・デイリーボーナス受取・配当受取・ギフト交換・プロフィール表示名の変更を安全に操作できます。

## 特徴

- 単一バイナリで通常 CLI（`mirapoi <subcommand>`）と MCP サーバー（`mirapoi mcp`）を両立
- 既定は構造化 JSON 出力、`--table` で CJK 全角幅に対応した切り詰め無しの表出力
- アプリの Google / Apple ログインで得たセッション Cookie を、リモート検証付きで取り込む認証に対応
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
API 版数ヘッダ `x-api-version` の値は `config.toml` の `api_version` または環境変数 `MIRAPOI_API_VERSION` で上書きできます（既定: `6`）。

`config.toml` の例:

```toml
base_url = "https://mirapoi.jp"
timeout_secs = 20
app_platform = "android"
api_version = "6"
```

`app_platform` は既定で `android` です。旧版にあった `expo_origin` はアプリ 1.0.20 で使われなくなったため削除しました。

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
HTTPS_PROXY=http://user:pass@proxy.example:8080 mirapoi questions --tab recommended
```

## 診断（doctor）

設定・状態ファイル・公開 API 到達性・認証境界を状態変更なしで診断します。

```sh
mirapoi doctor
```

現行 API の前提に合わせ、未認証の `GET /api/me` と `GET /api/predictions` は 401、`GET /api/auth/get-session` は 200 `null` を期待します。`config` の `minAmount` / `maxAmount` / `minExchangeAmount` も診断結果に含めます。

## 認証

認証情報（Cookie 値）はログ・エラー・`auth status`・`doctor` のいずれにも出力しません（`auth status` は有無・Cookie 名・件数・合計バイト数のみ表示します）。

アプリ 1.0.20 のログイン画面は Google / Apple のソーシャルログインのみで、メール OTP とメールアドレス変更の経路は廃止されています。そのため CLI では、アプリまたはブラウザでログインした後のセッション Cookie を取り込む経路を使用します。

### セッション Cookie の取り込み

シェル履歴に残らない `--stdin` を使用してください。

```sh
# 検証のみ（保存しない）
printf '%s' 'Cookieヘッダ値' | mirapoi auth import --stdin --dry-run

# 検証して保存
printf '%s' 'Cookieヘッダ値' | mirapoi auth import --stdin
```

取り込み時は `GET /api/auth/get-session` が非 null のセッションを返し、`GET /api/me` が `viewer` を返すことを確認してから保存します。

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
mirapoi questions --tab recommended --limit 20 --table
mirapoi questions --tab baseball --subcategory npb --sort volume --table
mirapoi question <QUESTION_UUID>
mirapoi question-history <QUESTION_UUID> --range 1d --table
mirapoi home-tabs
mirapoi open-subcategories
mirapoi featured-questions
mirapoi predictions --table
mirapoi history --table
mirapoi bonus status
mirapoi missions
mirapoi gifts --table
mirapoi exchanges --table
mirapoi exchanges-limits
mirapoi exchange-code <EXCHANGE_ID>
mirapoi referral status
mirapoi notifications --limit 20 --table
mirapoi notifications --limit 20 --before <NEXT_CURSOR_UUID> --table
mirapoi offerwall --provider default   # または skyflag（遷移URL取得のみ）
mirapoi hakone                         # 新春大学駅伝キャンペーンの取得のみ
```

- `questions` の `--tab` は `home-tabs` の `key`（`recommended` / `new` / `trending` / カテゴリ）、`--subcategory` は `open-subcategories` の `key`、`--sort` は `recommended` / `volume` / `published` / `closes` / `contested` を指定します。
- `question-history` の `--range` は `1h` / `6h` / `1d` / `1w` / `all` です。
- 旧版の `redemptions` / `redemptions-cap` / `redemption-code` は、それぞれ `exchanges` / `exchanges-limits` / `exchange-code` のエイリアスとして受け付けます。

### 獲得・操作系（すべて `--dry-run` または `--yes` 完全一致確認に対応）

```sh
# デイリーログインボーナス受取
mirapoi bonus claim --dry-run
mirapoi bonus claim

# 予想の新規・増額・取消
mirapoi bet place --question-id <UUID> --outcome 0 --amount 100 --dry-run
mirapoi bet increase <PREDICTION_UUID> --amount 200 --dry-run
mirapoi bet cancel <PREDICTION_UUID> --dry-run

# 配当受取（points または coins）
mirapoi claim --prediction-id <UUID> --receive-as points --dry-run
mirapoi claim-all --receive-as coins --dry-run

# ギフト交換・紹介コード・表示名・電話番号・通知
mirapoi redeem --gift-id digital-gift-300 --dry-run
mirapoi referral redeem --code ABCDEFGH --dry-run
mirapoi profile update-name --name 表示名 --dry-run
mirapoi phone start --phone 09012345678 --dry-run
mirapoi phone check --phone 09012345678 --code 123456 --dry-run
mirapoi notifications-read --id <UUID> --dry-run
mirapoi notifications-read --ids <UUID1>,<UUID2> --dry-run
mirapoi push-enabled --channel results --enabled false --dry-run
```

- `bet place` は旧 `--option` / `--stake` も `--outcome` / `--amount` の別名として受け付けます。
- `claim` は旧 `--position-id` も受け付けます。`--receive-as` は現行の `points`（予想用）/ `coins`（交換用）のほか、旧 `coin` を `points`、旧 `point` を `coins` に変換して受け付けます。
- `referral redeem` は `referral apply` も別名として受け付けます。
- 旧版の `auth login-start` / `auth login-verify` / `auth email-change-start` / `auth email-change-verify`、`onboarding status` / `onboarding complete`、`profile update`、`bet update`、`notifications-read --all` は現行 API で廃止されたため削除しました。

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

主なツール名:

- 読み取り: `questions_list`, `question_get`, `question_history_get`, `home_tabs_get`, `open_subcategories_get`, `featured_questions_get`, `exchanges_list`, `exchanges_limits`, `exchange_code_get`, `notifications_list`, `hakone_get`
- 書き込み: `bet_place`, `bet_increase`, `bet_cancel`, `claim`, `claim_all`, `redeem_gift`, `notifications_read`, `push_enabled`

状態変更・ポイント消費を伴う全ツールは `confirm: true` を指定しない限り拒否されます（`dry_run: true` で事前確認可能）。認証は CLI の `auth import` で保存した状態を利用します。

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

全 API はネイティブ要求（`x-app-platform` 付き）に対して共通の版数ヘッダを要求します。CLI は `x-api-version: 6` を自動で送るため、通常は 426 になりません。アプリ 1.0.20 は旧 `x-question-api-version` と `expo-origin` を送らなくなったため、CLI も送信しません。サーバー側で受理する版数が変わった場合は、`config.toml` の `api_version` または環境変数 `MIRAPOI_API_VERSION` で再ビルドなしに追随できます。それでも 426 になった場合は、次の形で原因を出します。

```json
{
  "code": "CLIENT_UPGRADE_REQUIRED",
  "status": 426,
  "exit_code": 4,
  "endpoint": "GET /api/questions?tab=recommended",
  "response": { "message": "アプリを終了して、開き直してください。" },
  "hints": [
    "対象エンドポイント: GET /api/questions?tab=recommended",
    "サーバー応答全文は response フィールドに含まれます",
    "全 API は x-api-version: 6 を要求します（CLI は送信済み。このメッセージが出る場合はサーバー側の版数期待値が更新されています）",
    "認証ではなく版数ゲートです"
  ]
}
```

`CLIENT_UPGRADE_REQUIRED` の `endpoint`・`response`・`hints` で、認証ではなく版数ゲートであることを確認できます。

## JSON API が 406 を返したとき

406 の `Only HTML requests are supported here` は、そのパスが JSON API として提供されていないことを意味します。認証切れではありません。CLI はこれを `JSON_ROUTE_UNAVAILABLE` として返します。

現行サーバー（1.0.20 / API v6）では、撤去された `/api/...` ルートや存在しない `/api/...` ルートは 404 JSON（`{"message":"リソースが見つかりません"}`）を返します。CLI はこれを `API_ERROR`（終了コード 4）として応答メッセージを表示します。認証切れ（401）や版数ゲート（426）とは区別されます。

## ヘッドレス非対応・非実装の機能

- **動画リワード広告**: アプリは AdMob のリワード広告を使用しますが、広告視聴と付与確認は端末 SDK 依存のため CLI では非対応です。
- **オファーウォール案件達成**: 遷移リンクの取得（`offerwall`）のみ対応します。案件の達成判定と付与は外部提携サービス側で行われます。
- **Google OAuth / Apple Sign-In の直接実行**: 外部ブラウザ OAuth または OS ネイティブ認証トークンが必須のため、セッション Cookie の検証付き取り込みで代替します。
- **メール OTP ログイン・メールアドレス変更・オンボーディング完了・プロフィール属性（性別・年齢・職業・興味テーマ）更新**: アプリ 1.0.20 で廃止されました。表示名の変更（`profile update-name`）のみ対応します。
- **端末プッシュトークン登録（`PUT/DELETE /api/push-tokens`）**: 端末 SDK 依存のため非実装です。通知カテゴリ別のプッシュ設定（`PATCH /api/push-tokens`、`push-enabled`）には対応します。
- **Hakone（新春大学駅伝）の予想登録・変更（`PUT /api/hakone`）**: 読み取り（`hakone`）のみ対応します。
- **計測テレメトリ・永久アカウント退会・開発用リセット**: 非実装です。

## テスト・検証実績

ホスト環境（Linux x86_64 / CachyOS、2026-12-30）での実測結果:

- `cargo fmt --all --check`: 成功
- `cargo clippy --all-targets -- -D warnings`: 警告 0 件
- `cargo test`: 31 件 PASS（単体テスト 26 件 + モックサーバー結合テスト 5 件、0 failed）
- 実サーバー（`https://mirapoi.jp`、API v6）に対して既存セッションで読み取り系 26 実行を確認済み（doctor、config、how-to-play、me、questions のタブ・サブカテゴリ・ソート・limit・table、question、question-history、home-tabs、open-subcategories、featured-questions、predictions、history、bonus status、missions、gifts、exchanges、exchanges-limits、referral status、notifications、offerwall 2 種、hakone、auth status --verify）
- 実アカウントでの書き込み操作は未実行です。全書き込みエンドポイントのパス・HTTP メソッド・送信 JSON・冪等キー・リトライ禁止・終了コード分離はモックサーバー結合テストで検証済みです。
- APK 1.0.20（versionCode 23、Hermes HBC v99）の静的解析とライブ読み取りの突き合わせに基づいています。仮想 Android での動的解析は行っていません。
