# Changelog

このプロジェクトの変更履歴は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/) と
[Semantic Versioning](https://semver.org/lang/ja/) に従います。

## [Unreleased]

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
