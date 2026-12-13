use crate::client::MirapoiClient;
use crate::doctor::run_doctor;
use crate::wire::{AppError, AppResult, ProfileUpdateRequest};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex};
use std::thread;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub fn run_mcp_stdio(client: MirapoiClient) -> AppResult<()> {
    let stdin = io::stdin();
    let stdout: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(Box::new(io::stdout())));
    run_mcp_loop(client, stdin.lock(), stdout)
}

pub fn run_mcp_loop<R: BufRead>(
    client: MirapoiClient,
    reader: R,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
) -> AppResult<()> {
    let mut workers: Vec<thread::JoinHandle<()>> = Vec::new();

    for line_res in reader.lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(e) => return Err(AppError::Io(format!("MCP stdin 読み取り失敗: {e}"))),
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = jsonrpc_error(Value::Null, -32700, &format!("Parse error: {e}"));
                let _ = write_json_line(&writer, &err_resp);
                continue;
            }
        };

        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no id; acknowledge silently.
        if id.is_none() {
            continue;
        }
        let req_id = id.unwrap();

        match method.as_str() {
            "initialize" => {
                let resp = jsonrpc_result(
                    req_id,
                    json!({
                        "protocolVersion": MCP_PROTOCOL_VERSION,
                        "capabilities": {
                            "tools": {}
                        },
                        "serverInfo": {
                            "name": "mirapoi",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }),
                );
                let _ = write_json_line(&writer, &resp);
            }
            "ping" => {
                let resp = jsonrpc_result(req_id, json!({}));
                let _ = write_json_line(&writer, &resp);
            }
            "tools/list" => {
                let resp = jsonrpc_result(req_id, json!({ "tools": tool_definitions() }));
                let _ = write_json_line(&writer, &resp);
            }
            "tools/call" => {
                let client_clone = client.clone();
                let writer_clone = Arc::clone(&writer);
                let handle = thread::spawn(move || {
                    let resp = handle_tool_call(&client_clone, req_id, &params);
                    let _ = write_json_line(&writer_clone, &resp);
                });
                workers.push(handle);
            }
            other => {
                let resp = jsonrpc_error(req_id, -32601, &format!("Method not found: {other}"));
                let _ = write_json_line(&writer, &resp);
            }
        }
    }

    for h in workers {
        let _ = h.join();
    }
    Ok(())
}

fn write_json_line(writer: &Arc<Mutex<Box<dyn Write + Send>>>, value: &Value) -> io::Result<()> {
    let mut guard = writer
        .lock()
        .map_err(|_| io::Error::other("stdout mutex poisoned"))?;
    let line = serde_json::to_string(value).map_err(io::Error::other)?;
    guard.write_all(line.as_bytes())?;
    guard.write_all(b"\n")?;
    guard.flush()
}

fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn handle_tool_call(client: &MirapoiClient, id: Value, params: &Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return jsonrpc_error(id, -32602, "tools/call requires string `name`");
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return jsonrpc_error(id, -32602, "`arguments` must be a JSON object");
    }

    match dispatch_tool(client, name, &args) {
        Ok(val) => {
            let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_string());
            jsonrpc_result(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": val,
                    "isError": false
                }),
            )
        }
        Err(err) => {
            let err_val = err.to_error_json();
            let text = serde_json::to_string_pretty(&err_val).unwrap_or_else(|_| err.to_string());
            jsonrpc_result(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": err_val,
                    "isError": true
                }),
            )
        }
    }
}

fn require_confirm_or_dry_run(args: &Value, action_label: &str) -> AppResult<bool> {
    let dry_run = opt_bool(args, "dry_run")?.unwrap_or(false);
    if dry_run {
        return Ok(true);
    }
    let confirm = opt_bool(args, "confirm")?.unwrap_or(false);
    if !confirm {
        return Err(AppError::ConfirmationDeclined(format!(
            "{action_label} は状態変更・ポイント消費を伴うため `confirm: true` が必須です（事前確認には `dry_run: true` を使用してください）"
        )));
    }
    Ok(false)
}

fn req_str<'a>(args: &'a Value, key: &str) -> AppResult<&'a str> {
    args.get(key).and_then(Value::as_str).ok_or_else(|| {
        AppError::Validation(format!("必須パラメータ `{key}` (string) が不足しています"))
    })
}

fn opt_str<'a>(args: &'a Value, key: &str) -> AppResult<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(AppError::Validation(format!(
            "パラメータ `{key}` は string で指定してください"
        ))),
    }
}

fn req_u64(args: &Value, key: &str) -> AppResult<u64> {
    args.get(key).and_then(Value::as_u64).ok_or_else(|| {
        AppError::Validation(format!(
            "必須パラメータ `{key}` (非負整数) が不足しています"
        ))
    })
}

fn opt_u32(args: &Value, key: &str) -> AppResult<Option<u32>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| {
                AppError::Validation(format!("パラメータ `{key}` は非負整数で指定してください"))
            }),
    }
}

fn opt_bool(args: &Value, key: &str) -> AppResult<Option<bool>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(AppError::Validation(format!(
            "パラメータ `{key}` は boolean で指定してください"
        ))),
    }
}

fn opt_str_vec(args: &Value, key: &str) -> AppResult<Option<Vec<String>>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for v in arr {
                let s = v.as_str().ok_or_else(|| {
                    AppError::Validation(format!(
                        "パラメータ `{key}` の要素は string で指定してください"
                    ))
                })?;
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        Some(_) => Err(AppError::Validation(format!(
            "パラメータ `{key}` は string 配列で指定してください"
        ))),
    }
}

fn reject_unknown_keys(args: &Value, allowed: &[&str]) -> AppResult<()> {
    if let Some(map) = args.as_object() {
        for k in map.keys() {
            if !allowed.contains(&k.as_str()) {
                return Err(AppError::Validation(format!("未対応の引数です: {k}")));
            }
        }
    }
    Ok(())
}

fn dispatch_tool(client: &MirapoiClient, name: &str, args: &Value) -> AppResult<Value> {
    match name {
        "doctor" => {
            reject_unknown_keys(args, &[])?;
            run_doctor(client)
        }
        "config_get" => {
            reject_unknown_keys(args, &[])?;
            client.get_config()
        }
        "how_to_play_get" => {
            reject_unknown_keys(args, &[])?;
            client.get_how_to_play()
        }
        "me_get" => {
            reject_unknown_keys(args, &[])?;
            client.get_me()
        }
        "questions_list" => {
            reject_unknown_keys(args, &["status", "category", "cursor"])?;
            let status = opt_str(args, "status")?.unwrap_or("open");
            let category = opt_str(args, "category")?;
            let cursor = opt_str(args, "cursor")?;
            client.get_questions(status, category, cursor)
        }
        "question_get" => {
            reject_unknown_keys(args, &["question_id"])?;
            let id = req_str(args, "question_id")?;
            client.get_question(id)
        }
        "predictions_list" => {
            reject_unknown_keys(args, &[])?;
            client.get_predictions()
        }
        "history_list" => {
            reject_unknown_keys(args, &[])?;
            client.get_ledger_history()
        }
        "bonus_status" => {
            reject_unknown_keys(args, &[])?;
            client.get_daily_bonus_status()
        }
        "missions_list" => {
            reject_unknown_keys(args, &["one_time"])?;
            let one_time = opt_bool(args, "one_time")?.unwrap_or(true);
            client.get_daily_missions(one_time)
        }
        "gifts_list" => {
            reject_unknown_keys(args, &[])?;
            client.get_gifts()
        }
        "redemptions_list" => {
            reject_unknown_keys(args, &[])?;
            client.get_redemptions()
        }
        "redemptions_cap" => {
            reject_unknown_keys(args, &[])?;
            client.get_redemptions_monthly_cap()
        }
        "redemption_code_get" => {
            reject_unknown_keys(args, &["redemption_id"])?;
            let id = req_str(args, "redemption_id")?;
            client.get_redemption_gift_code(id)
        }
        "referral_status" => {
            reject_unknown_keys(args, &[])?;
            client.get_referral()
        }
        "notifications_list" => {
            reject_unknown_keys(args, &["limit"])?;
            let limit = opt_u32(args, "limit")?;
            client.get_notifications(limit)
        }
        "onboarding_status" => {
            reject_unknown_keys(args, &[])?;
            client.get_onboarding_first_bet()
        }
        "offerwall_link" => {
            reject_unknown_keys(args, &["provider"])?;
            let provider = opt_str(args, "provider")?.unwrap_or("default");
            client.get_offerwall_link(provider)
        }
        "auth_status" => {
            reject_unknown_keys(args, &["verify_remote"])?;
            let verify = opt_bool(args, "verify_remote")?.unwrap_or(false);
            client.auth_status(verify)
        }
        // ---- Mutating tools (confirm: true required unless dry_run: true) ----
        "auth_login_start" => {
            reject_unknown_keys(args, &["email", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "auth_login_start")?;
            let email = req_str(args, "email")?;
            client.auth_login_start(email, dry_run)
        }
        "auth_login_verify" => {
            reject_unknown_keys(args, &["email", "otp", "name", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "auth_login_verify")?;
            let email = req_str(args, "email")?;
            let otp = req_str(args, "otp")?;
            let name = opt_str(args, "name")?;
            client.auth_login_verify(email, otp, name, dry_run)
        }
        "auth_logout" => {
            reject_unknown_keys(args, &["dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "auth_logout")?;
            client.auth_logout(dry_run)
        }
        "bonus_claim" => {
            reject_unknown_keys(args, &["dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "bonus_claim")?;
            client.claim_daily_bonus(dry_run)
        }
        "bet_place" => {
            reject_unknown_keys(
                args,
                &[
                    "question_id",
                    "option_index",
                    "stake",
                    "key",
                    "dry_run",
                    "confirm",
                ],
            )?;
            let dry_run = require_confirm_or_dry_run(args, "bet_place")?;
            let qid = req_str(args, "question_id")?;
            let option_index = u32::try_from(req_u64(args, "option_index")?)
                .map_err(|_| AppError::Validation("option_index が範囲外です".to_string()))?;
            let stake = req_u64(args, "stake")?;
            let key = opt_str(args, "key")?;
            client.place_bet(qid, option_index, stake, key, dry_run)
        }
        "bet_update" => {
            reject_unknown_keys(
                args,
                &[
                    "bet_id",
                    "option_index",
                    "stake",
                    "key",
                    "dry_run",
                    "confirm",
                ],
            )?;
            let dry_run = require_confirm_or_dry_run(args, "bet_update")?;
            let bet_id = req_str(args, "bet_id")?;
            let option_index = u32::try_from(req_u64(args, "option_index")?)
                .map_err(|_| AppError::Validation("option_index が範囲外です".to_string()))?;
            let stake = req_u64(args, "stake")?;
            let key = opt_str(args, "key")?;
            client.update_bet(bet_id, option_index, stake, key, dry_run)
        }
        "bet_cancel" => {
            reject_unknown_keys(args, &["bet_id", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "bet_cancel")?;
            let bet_id = req_str(args, "bet_id")?;
            client.cancel_bet(bet_id, dry_run)
        }
        "claim" => {
            reject_unknown_keys(args, &["position_id", "receive_as", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "claim")?;
            let position_id = req_str(args, "position_id")?;
            let receive_as = req_str(args, "receive_as")?;
            client.claim(position_id, receive_as, dry_run)
        }
        "claim_all" => {
            reject_unknown_keys(args, &["receive_as", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "claim_all")?;
            let receive_as = req_str(args, "receive_as")?;
            client.claim_all(receive_as, dry_run)
        }
        "redeem_gift" => {
            reject_unknown_keys(args, &["gift_item_id", "key", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "redeem_gift")?;
            let gift_item_id = req_str(args, "gift_item_id")?;
            let key = opt_str(args, "key")?;
            client.redeem_gift(gift_item_id, key, dry_run)
        }
        "referral_redeem" => {
            reject_unknown_keys(args, &["code", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "referral_redeem")?;
            let code = req_str(args, "code")?;
            client.redeem_referral(code, dry_run)
        }
        "profile_update" => {
            reject_unknown_keys(
                args,
                &[
                    "gender",
                    "age",
                    "occupation",
                    "interests",
                    "dry_run",
                    "confirm",
                ],
            )?;
            let dry_run = require_confirm_or_dry_run(args, "profile_update")?;
            let req = ProfileUpdateRequest {
                gender: opt_str(args, "gender")?.map(str::to_string),
                age: opt_u32(args, "age")?,
                occupation: opt_str(args, "occupation")?.map(str::to_string),
                interests: opt_str_vec(args, "interests")?,
            };
            client.update_profile(req, dry_run)
        }
        "profile_update_name" => {
            reject_unknown_keys(args, &["name", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "profile_update_name")?;
            let new_name = req_str(args, "name")?;
            client.update_display_name(new_name, dry_run)
        }
        "onboarding_complete" => {
            reject_unknown_keys(args, &["dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "onboarding_complete")?;
            client.complete_onboarding(dry_run)
        }
        "phone_start" => {
            reject_unknown_keys(args, &["phone_number", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "phone_start")?;
            let phone = req_str(args, "phone_number")?;
            client.phone_start(phone, dry_run)
        }
        "phone_check" => {
            reject_unknown_keys(args, &["phone_number", "code", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "phone_check")?;
            let phone = req_str(args, "phone_number")?;
            let code = req_str(args, "code")?;
            client.phone_check(phone, code, dry_run)
        }
        "notifications_read" => {
            reject_unknown_keys(args, &["all", "ids", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "notifications_read")?;
            let all = opt_bool(args, "all")?.unwrap_or(false);
            let ids = opt_str_vec(args, "ids")?;
            client.mark_notifications_read(all, ids, dry_run)
        }
        "push_enabled" => {
            reject_unknown_keys(args, &["enabled", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "push_enabled")?;
            let enabled = opt_bool(args, "enabled")?.ok_or_else(|| {
                AppError::Validation(
                    "必須パラメータ `enabled` (boolean) が不足しています".to_string(),
                )
            })?;
            client.set_push_enabled(enabled, dry_run)
        }
        other => Err(AppError::Validation(format!("未知のツールです: {other}"))),
    }
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        tool("doctor", "設定・状態ファイル・API到達性・認証境界を診断する（状態変更なし）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("config_get", "アプリの運用パラメータ（betMin/betMax/minRedeem等）を取得する", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("how_to_play_get", "遊び方・ボーナス・交換条件を取得する", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("me_get", "アカウント状態・残高・未読通知数を取得する（未認証時はviewer=null）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("questions_list", "公開中の予想お題一覧を取得する", json!({
            "type": "object",
            "properties": {
                "status": { "type": "string", "enum": ["open", "settled"] },
                "category": { "type": "string", "enum": ["all", "baseball", "soccer", "basketball", "crypto", "weather", "market", "other"] },
                "cursor": { "type": "string" }
            },
            "additionalProperties": false
        })),
        tool("question_get", "お題ID(UUID)を指定して詳細・オッズ・自分のポジションを取得する", json!({
            "type": "object",
            "properties": { "question_id": { "type": "string" } },
            "required": ["question_id"],
            "additionalProperties": false
        })),
        tool("predictions_list", "自分の参加中・結果確定済み予想一覧を取得する（要認証）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("history_list", "ポイント・コイン台帳履歴を取得する（要認証）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("bonus_status", "デイリーログインボーナスの受取状況を取得する（要認証）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("missions_list", "デイリーミッション進捗を取得する（要認証）", json!({
            "type": "object",
            "properties": { "one_time": { "type": "boolean" } },
            "additionalProperties": false
        })),
        tool("gifts_list", "交換可能なギフト一覧を取得する", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("redemptions_list", "ギフト交換履歴を取得する（要認証）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("redemptions_cap", "月間ギフト交換上限の消化状況を取得する（要認証）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("redemption_code_get", "発行済みギフト交換のギフトURL/コードを取得する（要認証）", json!({
            "type": "object",
            "properties": { "redemption_id": { "type": "string" } },
            "required": ["redemption_id"],
            "additionalProperties": false
        })),
        tool("referral_status", "友達紹介コードと紹介状況を取得する（要認証）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("notifications_list", "お知らせ・通知一覧を取得する（要認証）", json!({
            "type": "object",
            "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 100 } },
            "additionalProperties": false
        })),
        tool("onboarding_status", "初回予想オンボーディング状況を取得する（要認証）", json!({
            "type": "object", "properties": {}, "additionalProperties": false
        })),
        tool("offerwall_link", "オファーウォール遷移リンクを取得する（案件達成は外部依存のため取得のみ・要認証）", json!({
            "type": "object",
            "properties": { "provider": { "type": "string", "enum": ["default", "skyflag"] } },
            "additionalProperties": false
        })),
        tool("auth_status", "ローカルセッションの有無・件数・長さ（値は非表示）と任意でリモート検証結果を返す", json!({
            "type": "object",
            "properties": { "verify_remote": { "type": "boolean" } },
            "additionalProperties": false
        })),
        tool("auth_login_start", "メールOTPログイン用の6桁認証コードを送信する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "email": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["email"],
            "additionalProperties": false
        })),
        tool("auth_login_verify", "メールOTPコードを検証しセッションを保存する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "email": { "type": "string" },
                "otp": { "type": "string" },
                "name": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["email", "otp"],
            "additionalProperties": false
        })),
        tool("auth_logout", "サーバーへサインアウトを送りローカル状態を削除する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        tool("bonus_claim", "デイリーログインボーナスを受け取る（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        tool("bet_place", "お題に新規ベットを行う（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "question_id": { "type": "string" },
                "option_index": { "type": "integer", "minimum": 0 },
                "stake": { "type": "integer", "minimum": 1 },
                "key": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["question_id", "option_index", "stake"],
            "additionalProperties": false
        })),
        tool("bet_update", "既存ベットの選択肢またはベット額を変更する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "bet_id": { "type": "string" },
                "option_index": { "type": "integer", "minimum": 0 },
                "stake": { "type": "integer", "minimum": 1 },
                "key": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["bet_id", "option_index", "stake"],
            "additionalProperties": false
        })),
        tool("bet_cancel", "既存ベットを取り消す（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "bet_id": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["bet_id"],
            "additionalProperties": false
        })),
        tool("claim", "確定済みポジションの配当をcoinまたはpointで受け取る（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "position_id": { "type": "string" },
                "receive_as": { "type": "string", "enum": ["coin", "point"] },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["position_id", "receive_as"],
            "additionalProperties": false
        })),
        tool("claim_all", "未受取配当をすべてcoinまたはpointで一括受取する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "receive_as": { "type": "string", "enum": ["coin", "point"] },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["receive_as"],
            "additionalProperties": false
        })),
        tool("redeem_gift", "ポイントをギフトへ交換する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "gift_item_id": { "type": "string" },
                "key": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["gift_item_id"],
            "additionalProperties": false
        })),
        tool("referral_redeem", "紹介コードを適用する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "code": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["code"],
            "additionalProperties": false
        })),
        tool("profile_update", "プロフィール（性別・年齢・職業・興味テーマ）を更新する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "gender": { "type": "string", "enum": ["male", "female", "unspecified"] },
                "age": { "type": "integer", "minimum": 10, "maximum": 99 },
                "occupation": { "type": "string", "enum": ["employee", "student", "homemaker", "freelancer", "part_timer", "other"] },
                "interests": {
                    "type": "array",
                    "items": { "type": "string", "enum": ["sports", "politics_economy", "lifestyle", "entertainment", "celebrity", "anime_game"] }
                },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        tool("profile_update_name", "表示名を更新する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["name"],
            "additionalProperties": false
        })),
        tool("onboarding_complete", "オンボーディング完了を送信する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        tool("phone_start", "SMS認証コードを送信する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "phone_number": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["phone_number"],
            "additionalProperties": false
        })),
        tool("phone_check", "SMS認証コードを検証する（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "phone_number": { "type": "string" },
                "code": { "type": "string" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["phone_number", "code"],
            "additionalProperties": false
        })),
        tool("notifications_read", "通知を既読にする（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "all": { "type": "boolean" },
                "ids": { "type": "array", "items": { "type": "string" } },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "additionalProperties": false
        })),
        tool("push_enabled", "プッシュ通知の有効・無効を切り替える（confirm: true必須、dry_run対応）", json!({
            "type": "object",
            "properties": {
                "enabled": { "type": "boolean" },
                "dry_run": { "type": "boolean" },
                "confirm": { "type": "boolean" }
            },
            "required": ["enabled"],
            "additionalProperties": false
        })),
    ]
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}
