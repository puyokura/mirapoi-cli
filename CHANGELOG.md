# Changelog

このプロジェクトの変更履歴は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) と
[Semantic Versioning](https://semver.org/lang/ja/) に従います。

## [0.1.6] - 2026-12-30

### 変更点

- 配当受取の旧通貨名変換を修正しました。旧 CLI の `coin`（予想用）は現行の `points`、旧 `point`（交換用）は現行の `coins` に変換します。0.1.5 では旧名を逆方向に変換していました。

### 新機能

- なし

### 注意点

- 現行の `points` / `coins` を明示指定した場合はそのまま送信します。
- 旧 `coin` / `point` は当時の意味を保って変換するため、現行の `coins` を受け取りたい場合は `--receive-as coins` を指定してください。

## [0.1.5] - 2026-12-30

### 変更点

- Android アプリ 1.0.20（versionCode 23、Hermes HBC v99）の静的解析結果に合わせ、API 呼び出しを更新しました。共通版数ヘッダ `x-api-version: 6` は継続し、アプリ 1.0.20 が送らなくなった `x-question-api-version` と `expo-origin` の送信を廃止しました。
- `questions` のクエリを `tab` / `subcategory` / `sort` / `cursor` / `limit` に変更しました。`sort` は `recommended` / `volume` / `published` / `closes` / `contested`、`tab` は `home-tabs` のキーを指定します。旧 `--status` / `--category` は廃止しました。
- ギフト交換 API を `/api/redemptions*` から `/api/exchanges*` へ移行しました。CLI は `exchanges` / `exchanges-limits` / `exchange-code` を追加し、旧 `redemptions` / `redemptions-cap` / `redemption-code` を別名として残しました。ギフト一覧の必要コストは `coinCost`、交換履歴は `giftName` / `coinAmount` になりました。
- 予想系 API を `/api/bets*` から `/api/predictions*` へ移行しました。新規予想は `POST /api/predictions`（`questionId` / `outcomeIndex` / `amount` / `key`）、増額は `POST /api/predictions/:id/increase`（`amount` / `key`）、取消は `DELETE /api/predictions/:id` です。CLI は `bet increase` を追加し、`bet update` を廃止しました。
- 配当受取は `positionId` から `predictionId` に変わり、通貨は `points` / `coins` になりました。CLI は `--prediction-id` を追加し、旧 `--position-id` も受け付けます。旧 `coin`（予想用）は `points`、旧 `point`（交換用）は `coins` に変換します。
- 紹介コード適用先を `/api/referral/apply` に変更しました。紹介コードは英大文字・数字の 8 文字で検証します。
- 通知の既読 API は `{id}` または `{ids}` のみになり、`all` は廃止しました。CLI は `notifications-read --id` / `--ids` に変更し、一覧に `--before <UUID>` を追加しました。
- プッシュ通知設定はカテゴリ別（`results` / `offers`）の boolean になりました。CLI は `push-enabled --channel results|offers --enabled true|false` に変更しました。
- `doctor` の config 項目を `minAmount` / `maxAmount` / `minExchangeAmount` に更新し、未認証 `GET /api/me` の期待応答を 200 `viewer: null` から 401 に変更しました。
- `x-api-version` の値を `config.toml` の `api_version` または環境変数 `MIRAPOI_API_VERSION` で上書きできるようにしました（既定: `6`）。`doctor` の設定表示にも `api_version` を追加しました。
- アプリ 1.0.20 で廃止されたメール OTP ログイン（`auth login-start` / `login-verify`）、メールアドレス変更（`auth email-change-*`）、オンボーディング（`onboarding status` / `complete`）、プロフィール属性更新（`profile update`）を CLI と MCP から削除しました。表示名変更（`profile update-name`）は継続します。
- MCP ツールの予想・交換・通知・プッシュ関連の引数と名称を新 API に合わせ、廃止ツールを削除しました（合計 37 ツール）。

### 新機能

- お題履歴 `question-history`（`question_history_get`）、ホームタブ `home-tabs`（`home_tabs_get`）、受付中サブカテゴリ `open-subcategories`（`open_subcategories_get`）、注目のお題 `featured-questions`（`featured_questions_get`）、新春大学駅伝キャンペーンの読み取り `hakone`（`hakone_get`）を追加しました。
- `--table` の列をお題（サブカテゴリ・予想数）、ギフト（必要コイン）、予想（`predictionId`・`amount`・`outcomeLabel`）、交換履歴、通知（タイトル・本文）、お題履歴に合わせて更新しました。
- `questions` / `notifications` に `--limit`（1〜100）と `--before` カーソルを追加しました。

### 注意点

- 現行アプリのログインは Google / Apple のソーシャルログインのみです。CLI の認証は `auth import --stdin` によるセッション Cookie 取り込みを使用してください。
- `auth import` は取り込んだ Cookie で `GET /api/auth/get-session` と `GET /api/me` を検証してから保存します。Cookie 値は出力しません。
- 指示のない書き込み操作は実行していません。書き込み系は `--dry-run`、`yes` 完全一致確認（CLI）、`confirm: true`（MCP）とモックサーバー結合テストで検証しています。
- Hermes 解析は静的解析のみで、仮想 Android 上での動的解析は行っていません。

## [0.1.4] - 2026-12-30

### 変更点

- すべての API リクエストに `x-api-version: 6` ヘッダを送信するようにしました。サーバーがネイティブ要求に共通の版数ヘッダを要求し、未指定や 5 以下では HTTP 426（アプリを終了して、開き直してください。）を返すためです。
- お題系 API への `x-question-api-version: 2` は継続して送信します。

### 新機能

- HTTP 426 の `hints` に共通の版数ヘッダ名と要求値（`x-api-version: 6`）を含めるようにしました。

### 注意点

- サーバーが受理する `x-api-version` が上がった場合は、再び 426 になります。その際は `CLIENT_UPGRADE_REQUIRED` の `hints` を確認してください。

## [0.1.3] - 2026-12-13

### 変更点

- プロキシ環境変数（`HTTPS_PROXY` / `https_proxy` / `HTTP_PROXY` / `http_proxy` / `ALL_PROXY` / `all_proxy` / `NO_PROXY` / `no_proxy`）を読み、プロキシ経由で接続するようにしました。
- 従来は ureq の `proxy-from-env` が無効な構成だったため、環境変数が設定されていても直接接続していました。

### 新機能

- 資格情報付きプロキシ（`http://user:password@host:port`）に対応しました。
- `NO_PROXY` の一致判定（`*` / `host` / `.domain` / `*.domain` / `host:port`）を実装しました。
- `doctor` の `network.proxy` で、プロキシの有無・由来・認証の有無・NO_PROXY 適用を報告します。値と資格情報は出力しません。

### 注意点

- 変数が未設定なら直接接続します。値がパースできない場合も直接接続へフォールバックします。
- `https://` のプロキシ URL は扱えません。`http://` または `socks5://` を指定してください。

## [0.1.2] - 2026-12-06

### 変更点

- HTTP 406（`Only HTML requests are supported here`）を `JSON_ROUTE_UNAVAILABLE` として扱うようにしました。従来の `ROUTE_MISMATCH` では認証切れと誤解しやすいためです。
- `onboarding complete` は現行サーバーに JSON 経路が無いことを実測したため、存在しない経路へ送信せず、同じ分類で停止するようにしました。`--dry-run` でも成功としては返しません。

### 新機能

- 406 のエラー出力に `endpoint`、`response`（応答全文）、`hints`（このパスは JSON API を提供していない旨）を追加しました。

### 注意点

- オンボーディングの完了は CLI から実行できません。アプリ本体の画面で行ってください。
- `onboarding status` は現行サーバーで常に 406 になります。これは認証の失敗ではなく、サーバー側が JSON を返さないためです。

## [0.1.1] - 2026-12-05

### 変更点

- お題系 API に `x-question-api-version: 2` を送るようにしました。サーバーがネイティブ要求に対して版数を要求し、未指定だと HTTP 426 を返すためです。
- HTTP 426 を `CLIENT_UPGRADE_REQUIRED` として扱い、対象エンドポイント・応答全文・必要手続きをエラー出力に含めるようにしました。

### 新機能

- 426 のエラー出力に `endpoint`、`response`、`hints` を追加しました。`hints` には版数ヘッダ名と、認証ではなく版数ゲートである旨の説明が入ります。

### 注意点

- 版数ヘッダはお題系（`/api/questions` 系）にだけ付与します。他のエンドポイントの挙動は変わりません。
- サーバーが受理する `x-question-api-version` は実測で `2` のみです。`1` と `3` 以上は 426 になります。サーバー側の期待値が上がった場合は、この 426 診断がそのまま切り分けの手掛かりになります。

## [0.1.0] - 2026-11-29

### 変更点

- 初回公開。単一バイナリで CLI（`mirapoi <subcommand>`）と MCP over stdio サーバー（`mirapoi mcp`）を同居させました。
- 読み取り系、獲得系、操作系サブコマンドをアプリ実在 API に基づいて実装しました。
- 状態変更・ポイント消費を伴う操作に `--dry-run` と `yes` 完全一致確認を設け、MCP では `confirm: true` を必須にしました。
- 送信系リクエストの自動リトライを廃し、終了コードで未送信・結果不明・認証失敗を分離しました。

### 新機能

- `doctor` による設定・状態ファイル・公開到達性・認証境界の非破壊診断。
- メール OTP ネイティブログイン（`auth login-start` / `auth login-verify`）。
- 検証付きセッション Cookie 取り込み（`auth import --stdin` / `--dry-run`）。
- CJK 表示幅対応かつ切り詰め無しの `--table` 出力。
- MCP ツール 37 件と、長いツール実行中も `ping` が応答する非同期ディスパッチ。

### 注意点

- 非公式クライアントです。対象サービスの利用規約とアカウントの自己責任で使用してください。
- 動画リワード広告、オファーウォール案件達成、Google OAuth、Apple Sign-In の直接実行、端末プッシュトークン登録、アカウント退会、開発用リセットはヘッドレス非対応または非実装です。
- 認証済み応答の全フィールドは実測できていません。未知フィールドを捨てないよう、応答は JSON のまま透過させています。
- 送信系は自動リトライしません。終了コード 6（結果不明）の際は、二重送信を避けるためサーバー状態を確認してから次の操作を行ってください。
