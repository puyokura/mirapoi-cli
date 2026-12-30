use crate::client::MirapoiClient;
use crate::doctor::run_doctor;
use crate::wire::{AppError, AppResult};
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
            reject_unknown_keys(args, &["tab", "subcategory", "sort", "cursor", "limit"])?;
            let tab = opt_str(args, "tab")?;
            let subcategory = opt_str(args, "subcategory")?;
            let sort = opt_str(args, "sort")?;
            let cursor = opt_str(args, "cursor")?;
            let limit = opt_u32(args, "limit")?;
            client.get_questions(tab, subcategory, sort, cursor, limit)
        }
        "question_get" => {
            reject_unknown_keys(args, &["question_id"])?;
            let id = req_str(args, "question_id")?;
            client.get_question(id)
        }
        "question_history_get" => {
            reject_unknown_keys(args, &["question_id", "range"])?;
            let id = req_str(args, "question_id")?;
            let range = opt_str(args, "range")?;
            client.get_question_history(id, range)
        }
        "home_tabs_get" => {
            reject_unknown_keys(args, &[])?;
            client.get_home_tabs()
        }
        "open_subcategories_get" => {
            reject_unknown_keys(args, &[])?;
            client.get_open_subcategories()
        }
        "featured_questions_get" => {
            reject_unknown_keys(args, &[])?;
            client.get_featured_questions()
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
        "exchanges_list" => {
            reject_unknown_keys(args, &[])?;
            client.get_exchanges()
        }
        "exchanges_limits" => {
            reject_unknown_keys(args, &[])?;
            client.get_exchanges_limits()
        }
        "exchange_code_get" => {
            reject_unknown_keys(args, &["exchange_id"])?;
            let id = req_str(args, "exchange_id")?;
            client.get_exchange_gift_code(id)
        }
        "referral_status" => {
            reject_unknown_keys(args, &[])?;
            client.get_referral()
        }
        "notifications_list" => {
            reject_unknown_keys(args, &["limit", "before"])?;
            let limit = opt_u32(args, "limit")?;
            let before = opt_str(args, "before")?;
            client.get_notifications(limit, before)
        }
        "offerwall_link" => {
            reject_unknown_keys(args, &["provider"])?;
            let provider = opt_str(args, "provider")?.unwrap_or("default");
            client.get_offerwall_link(provider)
        }
        "hakone_get" => {
            reject_unknown_keys(args, &[])?;
            client.get_hakone()
        }
        "auth_status" => {
            reject_unknown_keys(args, &["verify_remote"])?;
            let verify = opt_bool(args, "verify_remote")?.unwrap_or(false);
            client.auth_status(verify)
        }
        // ---- Mutating tools (confirm: true required unless dry_run: true) ----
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
                    "outcome_index",
                    "amount",
                    "key",
                    "dry_run",
                    "confirm",
                ],
            )?;
            let dry_run = require_confirm_or_dry_run(args, "bet_place")?;
            let qid = req_str(args, "question_id")?;
            let outcome_index = u32::try_from(req_u64(args, "outcome_index")?)
                .map_err(|_| AppError::Validation("outcome_index が範囲外です".to_string()))?;
            let amount = req_u64(args, "amount")?;
            let key = opt_str(args, "key")?;
            client.place_prediction(qid, outcome_index, amount, key, dry_run)
        }
        "bet_increase" => {
            reject_unknown_keys(
                args,
                &["prediction_id", "amount", "key", "dry_run", "confirm"],
            )?;
            let dry_run = require_confirm_or_dry_run(args, "bet_increase")?;
            let prediction_id = req_str(args, "prediction_id")?;
            let amount = req_u64(args, "amount")?;
            let key = opt_str(args, "key")?;
            client.increase_prediction(prediction_id, amount, key, dry_run)
        }
        "bet_cancel" => {
            reject_unknown_keys(args, &["prediction_id", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "bet_cancel")?;
            let prediction_id = req_str(args, "prediction_id")?;
            client.cancel_prediction(prediction_id, dry_run)
        }
        "claim" => {
            reject_unknown_keys(args, &["prediction_id", "receive_as", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "claim")?;
            let prediction_id = req_str(args, "prediction_id")?;
            let receive_as = req_str(args, "receive_as")?;
            client.claim(prediction_id, receive_as, dry_run)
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
        "profile_update_name" => {
            reject_unknown_keys(args, &["name", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "profile_update_name")?;
            let new_name = req_str(args, "name")?;
            client.update_display_name(new_name, dry_run)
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
            reject_unknown_keys(args, &["id", "ids", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "notifications_read")?;
            let id = opt_str(args, "id")?;
            let ids = opt_str_vec(args, "ids")?;
            client.mark_notifications_read(id, ids, dry_run)
        }
        "push_enabled" => {
            reject_unknown_keys(args, &["channel", "enabled", "dry_run", "confirm"])?;
            let dry_run = require_confirm_or_dry_run(args, "push_enabled")?;
            let channel = req_str(args, "channel")?;
            let enabled = opt_bool(args, "enabled")?.ok_or_else(|| {
                AppError::Validation(
                    "必須パラメータ `enabled` (boolean) が不足しています".to_string(),
                )
            })?;
            client.set_push_enabled(enabled, channel, dry_run)
        }
        other => Err(AppError::Validation(format!("未知のツールです: {other}"))),
    }
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        tool(
            "doctor",
            "設定・状態ファイル・API到達性・認証境界を診断する（状態変更なし）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "config_get",
            "アプリの運用パラメータ（minAmount/maxAmount/minExchangeAmount等）を取得する",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "how_to_play_get",
            "遊び方・ボーナス・交換条件を取得する",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "me_get",
            "アカウント状態・残高・交換条件・プッシュ設定を取得する（要認証）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "questions_list",
            "タブ・サブカテゴリ・並び順を指定してお題一覧を取得する",
            json!({
                "type": "object",
                "properties": {
                    "tab": { "type": "string", "description": "home-tabs の key（例: recommended, new, trending, soccer, baseball）" },
                    "subcategory": { "type": "string", "description": "open-subcategories の key（例: npb, mlb, j1）" },
                    "sort": { "type": "string", "enum": ["recommended", "volume", "published", "closes", "contested"] },
                    "cursor": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "question_get",
            "お題ID(UUID)を指定して詳細・オッズ・自分のポジションを取得する",
            json!({
                "type": "object",
                "properties": { "question_id": { "type": "string" } },
                "required": ["question_id"],
                "additionalProperties": false
            }),
        ),
        tool(
            "question_history_get",
            "お題の予想推移履歴を取得する",
            json!({
                "type": "object",
                "properties": {
                    "question_id": { "type": "string" },
                    "range": { "type": "string", "enum": ["1h", "6h", "1d", "1w", "all"] }
                },
                "required": ["question_id"],
                "additionalProperties": false
            }),
        ),
        tool(
            "home_tabs_get",
            "ホームのタブ・カテゴリ一覧を取得する",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "open_subcategories_get",
            "受付中のお題があるサブカテゴリ一覧を取得する",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "featured_questions_get",
            "注目のお題一覧を取得する",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "predictions_list",
            "自分の参加中・結果確定済み予想一覧を取得する（要認証）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "history_list",
            "ポイント・コイン台帳履歴を取得する（要認証）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "bonus_status",
            "デイリーログインボーナスの受取状況を取得する（要認証）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "missions_list",
            "デイリーミッション進捗を取得する（要認証）",
            json!({
                "type": "object",
                "properties": { "one_time": { "type": "boolean" } },
                "additionalProperties": false
            }),
        ),
        tool(
            "gifts_list",
            "交換可能なギフト一覧を取得する",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "exchanges_list",
            "コイン交換履歴を取得する（要認証）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "exchanges_limits",
            "交換上限（月間・日間）の消化状況を取得する（要認証）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "exchange_code_get",
            "発行済み交換のギフトURL/コードを取得する（要認証）",
            json!({
                "type": "object",
                "properties": { "exchange_id": { "type": "string" } },
                "required": ["exchange_id"],
                "additionalProperties": false
            }),
        ),
        tool(
            "referral_status",
            "友達紹介コードと紹介状況を取得する（要認証）",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "notifications_list",
            "お知らせ・通知一覧を取得する（要認証）",
            json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                    "before": { "type": "string", "description": "nextCursor の UUID" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "offerwall_link",
            "オファーウォール遷移リンクを取得する（案件達成は外部依存のため取得のみ・要認証）",
            json!({
                "type": "object",
                "properties": { "provider": { "type": "string", "enum": ["default", "skyflag"] } },
                "additionalProperties": false
            }),
        ),
        tool(
            "hakone_get",
            "新春大学駅伝キャンペーンのお題・自分の予想を取得する",
            json!({
                "type": "object", "properties": {}, "additionalProperties": false
            }),
        ),
        tool(
            "auth_status",
            "ローカルセッションの有無・件数・長さ（値は非表示）と任意でリモート検証結果を返す",
            json!({
                "type": "object",
                "properties": { "verify_remote": { "type": "boolean" } },
                "additionalProperties": false
            }),
        ),
        tool(
            "auth_logout",
            "サーバーへサインアウトを送りローカル状態を削除する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "bonus_claim",
            "デイリーログインボーナスを受け取る（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "bet_place",
            "お題に新規予想を行う（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "question_id": { "type": "string" },
                    "outcome_index": { "type": "integer", "minimum": 0 },
                    "amount": { "type": "integer", "minimum": 1 },
                    "key": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["question_id", "outcome_index", "amount"],
                "additionalProperties": false
            }),
        ),
        tool(
            "bet_increase",
            "既存予想のポイントを増額する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "prediction_id": { "type": "string" },
                    "amount": { "type": "integer", "minimum": 1 },
                    "key": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["prediction_id", "amount"],
                "additionalProperties": false
            }),
        ),
        tool(
            "bet_cancel",
            "既存予想を取り消す（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "prediction_id": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["prediction_id"],
                "additionalProperties": false
            }),
        ),
        tool(
            "claim",
            "確定済み予想の配当をcoinsまたはpointsで受け取る（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "prediction_id": { "type": "string" },
                    "receive_as": { "type": "string", "enum": ["points", "coins"] },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["prediction_id", "receive_as"],
                "additionalProperties": false
            }),
        ),
        tool(
            "claim_all",
            "未受取配当をすべてcoinsまたはpointsで一括受取する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "receive_as": { "type": "string", "enum": ["points", "coins"] },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["receive_as"],
                "additionalProperties": false
            }),
        ),
        tool(
            "redeem_gift",
            "コインをギフトへ交換する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "gift_item_id": { "type": "string" },
                    "key": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["gift_item_id"],
                "additionalProperties": false
            }),
        ),
        tool(
            "referral_redeem",
            "紹介コードを適用する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["code"],
                "additionalProperties": false
            }),
        ),
        tool(
            "profile_update_name",
            "表示名を更新する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        ),
        tool(
            "phone_start",
            "SMS認証コードを送信する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "phone_number": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["phone_number"],
                "additionalProperties": false
            }),
        ),
        tool(
            "phone_check",
            "SMS認証コードを検証する（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "phone_number": { "type": "string" },
                    "code": { "type": "string" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["phone_number", "code"],
                "additionalProperties": false
            }),
        ),
        tool(
            "notifications_read",
            "通知を既読にする（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "ids": { "type": "array", "items": { "type": "string" } },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "additionalProperties": false
            }),
        ),
        tool(
            "push_enabled",
            "プッシュ通知の有効・無効を切り替える（confirm: true必須、dry_run対応）",
            json!({
                "type": "object",
                "properties": {
                    "channel": { "type": "string", "enum": ["results", "offers"] },
                    "enabled": { "type": "boolean" },
                    "dry_run": { "type": "boolean" },
                    "confirm": { "type": "boolean" }
                },
                "required": ["channel", "enabled"],
                "additionalProperties": false
            }),
        ),
    ]
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}
