use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_mirapoi");
const SAMPLE_UUID_1: &str = "11111111-1111-4111-8111-111111111111";
const SAMPLE_UUID_2: &str = "22222222-2222-4222-8222-222222222222";
const SECRET_TOKEN: &str = "test-only-sentinel-value";
const COOKIE_NAME: &str = "session_cookie";
fn valid_session_cookie() -> String {
    format!("{COOKIE_NAME}={SECRET_TOKEN}")
}

#[derive(Debug, Clone)]
struct RecordedReq {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

struct MockServer {
    base_url: String,
    records: Arc<Mutex<Vec<RecordedReq>>>,
    stop: Arc<AtomicBool>,
    delay_config_ms: Arc<AtomicUsize>,
    drop_after_post_bets: Arc<AtomicBool>,
    /// true にすると、お題系は版数ヘッダが常に不正として 426 を返す。
    strict_question_version: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn start() -> Self {
        Self::start_inner(false)
    }

    /// お題系の版数ヘッダを常に不正扱いにして 426 を返すサーバー。
    fn start_strict_question_version() -> Self {
        Self::start_inner(true)
    }

    fn start_inner(strict_question_version: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        listener.set_nonblocking(true).expect("set nonblocking");
        let addr = listener.local_addr().unwrap();
        let records = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let delay_config_ms = Arc::new(AtomicUsize::new(0));
        let drop_after_post_bets = Arc::new(AtomicBool::new(false));
        let strict = Arc::new(AtomicBool::new(strict_question_version));

        let rec_c = Arc::clone(&records);
        let stop_c = Arc::clone(&stop);
        let delay_c = Arc::clone(&delay_config_ms);
        let drop_c = Arc::clone(&drop_after_post_bets);
        let strict_c = Arc::clone(&strict);

        let handle = thread::spawn(move || {
            while !stop_c.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let rec = Arc::clone(&rec_c);
                        let del = Arc::clone(&delay_c);
                        let drp = Arc::clone(&drop_c);
                        let st = Arc::clone(&strict_c);
                        thread::spawn(move || handle_conn(stream, rec, del, drp, st));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            records,
            stop,
            delay_config_ms,
            drop_after_post_bets,
            strict_question_version: strict,
            handle: Some(handle),
        }
    }

    fn take_records(&self) -> Vec<RecordedReq> {
        let mut g = self.records.lock().unwrap();
        std::mem::take(&mut *g)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        // 厳格モードのフラグも所有し続けることを明示（未読フィールド警告を避ける）
        self.strict_question_version.store(true, Ordering::Relaxed);
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_conn(
    mut stream: TcpStream,
    records: Arc<Mutex<Vec<RecordedReq>>>,
    delay_config_ms: Arc<AtomicUsize>,
    drop_after_post_bets: Arc<AtomicBool>,
    strict_question_version: Arc<AtomicBool>,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream.try_clone().unwrap());

    let mut req_line = String::new();
    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_string();
    let path = parts[1].to_string();

    let mut headers = HashMap::new();
    let mut content_len: usize = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vl = v.trim().to_string();
            if kl == "content-length" {
                content_len = vl.parse().unwrap_or(0);
            }
            headers.insert(kl, vl);
        }
    }

    let mut body_bytes = vec![0u8; content_len];
    if content_len > 0 {
        let _ = reader.read_exact(&mut body_bytes);
    }
    let body = String::from_utf8_lossy(&body_bytes).into_owned();

    records.lock().unwrap().push(RecordedReq {
        method: method.clone(),
        path: path.clone(),
        headers: headers.clone(),
        body: body.clone(),
    });

    if method == "POST" && path == "/api/bets" && drop_after_post_bets.load(Ordering::Relaxed) {
        // Simulate abrupt drop after server received mutating request
        drop(stream);
        return;
    }

    let authed = headers
        .get("cookie")
        .map(|c| c.contains(SECRET_TOKEN))
        .unwrap_or(false);

    if method == "GET" && path == "/api/config" {
        let ms = delay_config_ms.load(Ordering::Relaxed);
        if ms > 0 {
            thread::sleep(Duration::from_millis(ms as u64));
        }
    }

    let (status, extra_headers, resp_body) = match (method.as_str(), path.as_str()) {
        // 全 API は x-api-version: 6 を要求する（実サーバーの版数ゲートと同じ）。
        (_, p)
            if p.starts_with("/api/")
                && headers.get("x-api-version").map(String::as_str) != Some("6") =>
        {
            (
                "426 Upgrade Required",
                vec![],
                json!({"message": "アプリを終了して、開き直してください。"}).to_string(),
            )
        }
        ("GET", "/api/config") => (
            "200 OK",
            vec![],
            json!({
                "betMin": 10,
                "betMax": 5000,
                "floorMin": 1,
                "minRedeem": 300,
                "referralEnabled": true,
                "referralBonus": 400,
                "socialProviders": ["google", "apple"],
                "allowAdminBet": true
            })
            .to_string(),
        ),
        ("GET", "/api/how-to-play") => (
            "200 OK",
            vec![],
            json!({
                "signupBonus": 100,
                "loginBonus": 1,
                "floorMin": 1,
                "redeemCondition": {
                    "minRedeemPt": 300,
                    "minRedeemYen": 300,
                    "phoneVerificationRequired": true
                }
            })
            .to_string(),
        ),
        ("GET", "/api/me") => {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({
                        "viewer": {
                            "id": "user-1",
                            "name": "テスト太郎",
                            "coin": 1200,
                            "point": 450
                        },
                        "redeemCondition": { "minRedeemPt": 300 },
                        "unreadNotifications": 2,
                        "pushEnabled": true
                    })
                    .to_string(),
                )
            } else {
                (
                    "200 OK",
                    vec![],
                    json!({
                        "viewer": null,
                        "redeemCondition": null,
                        "unreadNotifications": null,
                        "pushEnabled": null
                    })
                    .to_string(),
                )
            }
        }
        ("GET", "/api/auth/get-session") => {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({"session": {"id": "sess-1"}, "user": {"id": "user-1"}}).to_string(),
                )
            } else {
                ("200 OK", vec![], "null".to_string())
            }
        }
        ("POST", "/api/auth/email-otp/send-verification-otp") => {
            ("200 OK", vec![], json!({"success": true}).to_string())
        }
        ("POST", "/api/auth/sign-in/email-otp") => (
            "200 OK",
            vec![format!(
                "Set-Cookie: {}; Path=/; HttpOnly; Secure",
                valid_session_cookie()
            )],
            json!({"user": {"id": "user-1"}}).to_string(),
        ),
        ("POST", "/api/auth/sign-out") => ("200 OK", vec![], json!({"success": true}).to_string()),
        ("POST", "/api/auth/update-user") => {
            if authed {
                ("200 OK", vec![], json!({"status": true}).to_string())
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "Unauthorized", "code": "UNAUTHORIZED"}).to_string(),
                )
            }
        }
        ("POST", "/api/auth/email-otp/request-email-change")
        | ("POST", "/api/auth/email-otp/change-email") => {
            if authed {
                ("200 OK", vec![], json!({"status": true}).to_string())
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "Unauthorized"}).to_string(),
                )
            }
        }
        ("GET", p) if p.starts_with("/api/questions?") => {
            // サーバーはネイティブ要求に対して版数ヘッダを要求する。
            // strict モードでは常に 426 を返し、CLI の診断出力を検証する。
            let has_qv = headers
                .get("x-question-api-version")
                .map(|v| v == "2")
                .unwrap_or(false);
            if strict_question_version.load(Ordering::Relaxed) || !has_qv {
                (
                    "426 Upgrade Required",
                    vec![],
                    json!({"message": "アプリを終了して、開き直してください。"}).to_string(),
                )
            } else {
                (
                    "200 OK",
                    vec![],
                    json!({
                        "items": [{
                            "id": SAMPLE_UUID_1,
                            "title": "非常に長い日本語のお題タイトルでも省略されず完全表示されることを検証する",
                            "category": "soccer",
                            "status": "open",
                            "closesAt": "2026-11-28T19:00:00.000Z",
                            "participants": 42
                        }],
                        "nextCursor": "cursor-next-1",
                        "serverNow": "2026-11-27T15:00:00.000Z",
                        "myOptionIndexes": {}
                    })
                    .to_string(),
                )
            }
        }
        ("GET", p) if p == format!("/api/questions/{SAMPLE_UUID_1}") => {
            let has_qv = headers
                .get("x-question-api-version")
                .map(|v| v == "2")
                .unwrap_or(false);
            if strict_question_version.load(Ordering::Relaxed) || !has_qv {
                (
                    "426 Upgrade Required",
                    vec![],
                    json!({"message": "アプリを終了して、開き直してください。"}).to_string(),
                )
            } else {
                (
                    "200 OK",
                    vec![],
                    json!({
                        "question": { "id": SAMPLE_UUID_1, "title": "テストお題" },
                        "myPosition": null,
                        "rakeBps": 0,
                        "ptClaimRateBps": 1000
                    })
                    .to_string(),
                )
            }
        }
        ("GET", "/api/gifts") => (
            "200 OK",
            vec![],
            json!({
                "items": [{
                    "id": "digital-gift-300",
                    "name": "選べるデジタルギフト 300円分",
                    "pointCost": 300,
                    "faceValueYen": 300
                }]
            })
            .to_string(),
        ),
        ("GET", "/api/predictions")
        | ("GET", "/api/ledger-history")
        | ("GET", "/api/bonus/daily")
        | ("GET", "/api/missions/daily?oneTime=1")
        | ("GET", "/api/missions/daily")
        | ("GET", "/api/redemptions")
        | ("GET", "/api/redemptions/monthly-cap")
        | ("GET", "/api/referral")
        | ("GET", "/api/notifications")
        | ("GET", "/api/notifications?limit=20")
        | ("GET", "/api/offerwall/link")
        | ("GET", "/api/offerwall/skyflag/link") => {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({"ok": true, "path": path, "items": [], "predictions": []}).to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "ログインが必要です"}).to_string(),
                )
            }
        }
        // 実サーバーでは /api/onboarding* が JSON を提供せず、存在しないパスと同じ 406 を返す
        ("GET", p) | ("POST", p)
            if p.starts_with("/api/onboarding") || p.starts_with("/api/me/onboarding") =>
        {
            (
                "406 Not Acceptable",
                vec![],
                json!({"error": "Only HTML requests are supported here"}).to_string(),
            )
        }
        ("GET", p) if p.starts_with("/api/redemptions/") && p.ends_with("/gift-code") => {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({"giftCode": "https://gift.example.invalid/code"}).to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "ログインが必要です"}).to_string(),
                )
            }
        }
        ("POST", "/api/bonus/daily")
        | ("POST", "/api/bets")
        | ("POST", "/api/claims")
        | ("POST", "/api/claims/all")
        | ("POST", "/api/redemptions")
        | ("POST", "/api/referral/redeem")
        | ("PATCH", "/api/me/profile")
        | ("POST", "/api/me/onboarding/complete")
        | ("POST", "/api/me/phone/start")
        | ("POST", "/api/me/phone/check")
        | ("POST", "/api/notifications/read")
        | ("PATCH", "/api/push-tokens") => {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({"ok": true, "method": method, "path": path, "echo": serde_json::from_str::<Value>(&body).unwrap_or(Value::Null)}).to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "ログインが必要です"}).to_string(),
                )
            }
        }
        ("PATCH", p) | ("DELETE", p) if p.starts_with("/api/bets/") => {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({"ok": true, "method": method, "path": path}).to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "ログインが必要です"}).to_string(),
                )
            }
        }
        _ => (
            "406 Not Acceptable",
            vec![],
            json!({"error": "Only HTML requests are supported here"}).to_string(),
        ),
    };

    let mut raw = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp_body.len()
    );
    for h in extra_headers {
        raw.push_str(&h);
        raw.push_str("\r\n");
    }
    raw.push_str("\r\n");
    raw.push_str(&resp_body);
    let _ = stream.write_all(raw.as_bytes());
    let _ = stream.flush();
}

fn run_cli(
    tmp: &TempDir,
    base_url: &str,
    args: &[&str],
    stdin_data: Option<&str>,
) -> std::process::Output {
    let cfg = tmp.path().join("config.toml");
    let st = tmp.path().join("state.json");
    let mut cmd = Command::new(BIN);
    cmd.arg("--config")
        .arg(&cfg)
        .arg("--state")
        .arg(&st)
        .arg("--base-url")
        .arg(base_url)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = cmd.spawn().expect("spawn mirapoi");
    if let Some(input) = stdin_data {
        let mut sin = child.stdin.take().unwrap();
        let _ = sin.write_all(input.as_bytes());
    }
    child.wait_with_output().expect("wait mirapoi")
}

#[test]
fn cli_public_reads_headers_table_and_doctor() {
    let srv = MockServer::start();
    let tmp = TempDir::new().unwrap();

    // version & help & bogus flag
    let out_v = run_cli(&tmp, &srv.base_url, &["version"], None);
    assert_eq!(out_v.status.code(), Some(0));
    let out_h = run_cli(&tmp, &srv.base_url, &["help"], None);
    assert_eq!(out_h.status.code(), Some(0));
    let out_b = run_cli(&tmp, &srv.base_url, &["config", "--bogus"], None);
    assert_eq!(out_b.status.code(), Some(2));

    // config JSON
    let out_cfg = run_cli(&tmp, &srv.base_url, &["config"], None);
    assert_eq!(out_cfg.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&out_cfg.stdout).unwrap();
    assert_eq!(v["betMin"], 10);

    // Verify required headers sent
    let recs = srv.take_records();
    assert_eq!(recs.len(), 1);
    assert_eq!(
        recs[0].headers.get("x-app-platform").map(String::as_str),
        Some("android")
    );
    assert_eq!(
        recs[0].headers.get("x-api-version").map(String::as_str),
        Some("6")
    );
    assert_eq!(
        recs[0].headers.get("accept").map(String::as_str),
        Some("application/json")
    );

    // questions --table (CJK full display, no truncation)
    let out_q = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "questions",
            "--status",
            "open",
            "--category",
            "soccer",
            "--table",
        ],
        None,
    );
    assert_eq!(out_q.status.code(), Some(0));
    let table_txt = String::from_utf8_lossy(&out_q.stdout);
    assert!(table_txt
        .contains("非常に長い日本語のお題タイトルでも省略されず完全表示されることを検証する"));
    assert!(!table_txt.contains("..."));

    // doctor
    let out_doc = run_cli(&tmp, &srv.base_url, &["doctor"], None);
    assert_eq!(out_doc.status.code(), Some(0));
    let doc: Value = serde_json::from_slice(&out_doc.stdout).unwrap();
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["checks"]["public_config"]["status"], 200);
    assert_eq!(doc["checks"]["unauth_me_boundary"]["viewer_is_null"], true);
    assert_eq!(doc["checks"]["unauth_predictions_boundary"]["status"], 401);
    assert_eq!(
        doc["checks"]["unauth_session_boundary"]["session_is_null"],
        true
    );
}

#[test]
fn cli_auth_otp_import_redaction_and_logout() {
    let srv = MockServer::start();
    let tmp = TempDir::new().unwrap();

    // Unauthenticated read fails with exit 3
    let out_unauth = run_cli(&tmp, &srv.base_url, &["predictions"], None);
    assert_eq!(out_unauth.status.code(), Some(3));

    // Invalid cookie import rejected (exit 3) and state not saved
    let out_bad_imp = run_cli(
        &tmp,
        &srv.base_url,
        &["auth", "import", "--stdin"],
        Some("better-auth.session_token=invalid"),
    );
    assert_eq!(out_bad_imp.status.code(), Some(3));
    assert!(!tmp.path().join("state.json").exists());

    // Valid cookie import --dry-run verifies without saving
    let out_dry_imp = run_cli(
        &tmp,
        &srv.base_url,
        &["auth", "import", "--stdin", "--dry-run"],
        Some(&valid_session_cookie()),
    );
    assert_eq!(out_dry_imp.status.code(), Some(0));
    assert!(!tmp.path().join("state.json").exists());
    let dry_txt = String::from_utf8_lossy(&out_dry_imp.stdout);
    assert!(!dry_txt.contains(SECRET_TOKEN));

    // Native OTP flow: login-start + login-verify
    let out_start = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "auth",
            "login-start",
            "--email",
            "user@example.com",
            "--yes",
        ],
        None,
    );
    assert_eq!(out_start.status.code(), Some(0));

    let out_verify = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "auth",
            "login-verify",
            "--email",
            "user@example.com",
            "--otp",
            "123456",
            "--yes",
        ],
        None,
    );
    assert_eq!(out_verify.status.code(), Some(0));
    let verify_txt = String::from_utf8_lossy(&out_verify.stdout);
    assert!(!verify_txt.contains(SECRET_TOKEN));
    assert!(tmp.path().join("state.json").exists());

    // auth status --verify must not leak cookie value
    let out_st = run_cli(&tmp, &srv.base_url, &["auth", "status", "--verify"], None);
    assert_eq!(out_st.status.code(), Some(0));
    let st_txt = String::from_utf8_lossy(&out_st.stdout);
    assert!(!st_txt.contains(SECRET_TOKEN));
    let st_json: Value = serde_json::from_str(&st_txt).unwrap();
    assert_eq!(st_json["local"]["has_session"], true);
    assert_eq!(st_json["remote"]["authenticated"], true);

    // Authenticated reads work
    for sub in [
        &["predictions"][..],
        &["history"][..],
        &["bonus", "status"][..],
        &["missions"][..],
        &["redemptions"][..],
        &["redemptions-cap"][..],
        &["redemption-code", "red-1"][..],
        &["referral", "status"][..],
        &["notifications", "--limit", "20"][..],
        &["offerwall", "--provider", "skyflag"][..],
    ] {
        let out = run_cli(&tmp, &srv.base_url, sub, None);
        assert_eq!(out.status.code(), Some(0), "failed subcommand: {:?}", sub);
    }

    // onboarding status は実サーバーに JSON 経路が無いため 4 で失敗し、
    // ROUTE_MISMATCH（認証切れと誤解しやすい）ではなく JSON_ROUTE_UNAVAILABLE を返す
    let out_onb = run_cli(&tmp, &srv.base_url, &["onboarding", "status"], None);
    assert_eq!(out_onb.status.code(), Some(4));
    let onb_err: Value = serde_json::from_slice(&out_onb.stderr).unwrap();
    assert_eq!(onb_err["code"], "JSON_ROUTE_UNAVAILABLE");
    assert_eq!(onb_err["status"], 406);
    assert_eq!(onb_err["retryable"], false);
    assert_eq!(
        onb_err["endpoint"], "GET /api/onboarding/first-bet",
        "対象エンドポイントが分かる"
    );
    assert_eq!(
        onb_err["response"]["error"], "Only HTML requests are supported here",
        "応答全文が残る"
    );
    assert!(
        onb_err["hints"].as_array().map(|a| a.len()).unwrap_or(0) > 0,
        "必要な案内が入る"
    );

    // Logout removes state
    let out_lo = run_cli(&tmp, &srv.base_url, &["auth", "logout", "--yes"], None);
    assert_eq!(out_lo.status.code(), Some(0));
    assert!(!tmp.path().join("state.json").exists());
}

#[test]
fn cli_mutations_confirmation_dry_run_and_exit_code_separation() {
    let srv = MockServer::start();
    let tmp = TempDir::new().unwrap();

    // Seed valid session
    let imp = run_cli(
        &tmp,
        &srv.base_url,
        &["auth", "import", "--stdin"],
        Some(&valid_session_cookie()),
    );
    assert_eq!(imp.status.code(), Some(0));
    let _ = srv.take_records();

    // 1. --dry-run must NOT send any HTTP request
    let dry = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "bet",
            "place",
            "--question-id",
            SAMPLE_UUID_1,
            "--option",
            "0",
            "--stake",
            "100",
            "--dry-run",
        ],
        None,
    );
    assert_eq!(dry.status.code(), Some(0));
    assert!(srv.take_records().is_empty());

    // 2. Non-exact confirmation (`y`) aborts with exit 2 and sends nothing
    let abort = run_cli(&tmp, &srv.base_url, &["bonus", "claim"], Some("y\n"));
    assert_eq!(abort.status.code(), Some(2));
    assert!(srv.take_records().is_empty());

    // 3. Exact `yes` sends once and succeeds
    let ok_yes = run_cli(&tmp, &srv.base_url, &["bonus", "claim"], Some("yes\n"));
    assert_eq!(ok_yes.status.code(), Some(0));
    let recs = srv.take_records();
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].method, "POST");
    assert_eq!(recs[0].path, "/api/bonus/daily");

    // 4. All other mutation endpoints with --yes + strict JSON body verification
    let _ = srv.take_records();
    let mutations: Vec<Vec<&str>> = vec![
        vec![
            "bet",
            "place",
            "--question-id",
            SAMPLE_UUID_1,
            "--option",
            "1",
            "--stake",
            "50",
            "--key",
            SAMPLE_UUID_2,
            "--yes",
        ],
        vec![
            "bet",
            "update",
            SAMPLE_UUID_1,
            "--option",
            "0",
            "--stake",
            "100",
            "--key",
            SAMPLE_UUID_2,
            "--yes",
        ],
        vec!["bet", "cancel", SAMPLE_UUID_1, "--yes"],
        vec![
            "claim",
            "--position-id",
            SAMPLE_UUID_1,
            "--receive-as",
            "point",
            "--yes",
        ],
        vec!["claim-all", "--receive-as", "coin", "--yes"],
        vec![
            "redeem",
            "--gift-id",
            "digital-gift-300",
            "--key",
            SAMPLE_UUID_2,
            "--yes",
        ],
        vec!["referral", "redeem", "--code", "abcd1234", "--yes"],
        vec![
            "profile",
            "update",
            "--gender",
            "male",
            "--age",
            "28",
            "--interests",
            "sports,anime_game",
            "--yes",
        ],
        vec!["profile", "update-name", "--name", "ミラポイ太郎", "--yes"],
        vec!["phone", "start", "--phone", "090-1234-5678", "--yes"],
        vec![
            "phone",
            "check",
            "--phone",
            "09012345678",
            "--code",
            "654321",
            "--yes",
        ],
        vec!["notifications-read", "--all", "--yes"],
        vec!["notifications-read", "--ids", SAMPLE_UUID_1, "--yes"],
        vec!["push-enabled", "--enabled", "false", "--yes"],
    ];
    for cmd in &mutations {
        let out = run_cli(&tmp, &srv.base_url, cmd, None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "mutation failed {:?}: stderr={}",
            cmd,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Verify exact wire JSON payloads (no guessed fields, strict omission on profile update)
    // take_records は取得と同時に記録を空にするため、先にミューテーション分を取得する。
    let mut_recs = srv.take_records();
    assert_eq!(mut_recs.len(), mutations.len());
    let bet_body: Value = serde_json::from_str(&mut_recs[0].body).unwrap();
    assert_eq!(
        bet_body,
        json!({"questionId": SAMPLE_UUID_1, "optionIndex": 1, "stake": 50, "key": SAMPLE_UUID_2})
    );
    let profile_body: Value = serde_json::from_str(&mut_recs[7].body).unwrap();
    assert!(
        profile_body.get("occupation").is_none(),
        "omitted field must not be serialized"
    );
    assert_eq!(profile_body["gender"], "male");
    assert_eq!(profile_body["age"], 28);
    let phone_body: Value = serde_json::from_str(&mut_recs[9].body).unwrap();
    assert_eq!(phone_body, json!({"phoneNumber": "09012345678"}));

    // 4c. onboarding complete は実サーバーに経路が無いため、送信せず明示エラーで止まる。
    //     記録の取得は上のミューテーション検証より後に行う。
    let _ = srv.take_records();
    let out_onb_c = run_cli(
        &tmp,
        &srv.base_url,
        &["onboarding", "complete", "--yes"],
        None,
    );
    assert_eq!(out_onb_c.status.code(), Some(4));
    let onb_c_err: Value = serde_json::from_slice(&out_onb_c.stderr).unwrap();
    assert_eq!(onb_c_err["code"], "JSON_ROUTE_UNAVAILABLE");
    assert_eq!(onb_c_err["status"], 406);
    assert_eq!(onb_c_err["retryable"], false);
    assert_eq!(onb_c_err["outcome_unknown"], false);
    assert_eq!(
        onb_c_err["endpoint"], "POST /api/me/onboarding/complete",
        "対象エンドポイントが分かる"
    );
    assert!(
        srv.take_records().is_empty(),
        "存在しない経路へは送信しない"
    );

    // --dry-run でも成功に見せない（未実測の書き込みを成功扱いにしない）
    let out_onb_d = run_cli(
        &tmp,
        &srv.base_url,
        &["onboarding", "complete", "--dry-run"],
        None,
    );
    assert_eq!(out_onb_d.status.code(), Some(4));
    let onb_d_err: Value = serde_json::from_slice(&out_onb_d.stderr).unwrap();
    assert_eq!(onb_d_err["code"], "JSON_ROUTE_UNAVAILABLE");

    // 4b. Verify 401 preserves local state file (never deletes state on auth rejection)
    let expired_state_path = tmp.path().join("expired_state.json");
    std::fs::write(
        &expired_state_path,
        r#"{"cookies":{"better-auth.session_token":"expired_tok"},"auth_method":"email-otp"}"#,
    )
    .unwrap();
    let exp_out = Command::new(BIN)
        .arg("--config")
        .arg(tmp.path().join("config.toml"))
        .arg("--state")
        .arg(&expired_state_path)
        .arg("--base-url")
        .arg(&srv.base_url)
        .arg("predictions")
        .output()
        .unwrap();
    assert_eq!(exp_out.status.code(), Some(3));
    assert!(
        expired_state_path.exists(),
        "state file must be preserved on 401"
    );

    // 5. Outcome unknown (drop after POST /api/bets) -> exit 6 and NO automatic retry (exactly 1 request)
    let _ = srv.take_records();
    srv.drop_after_post_bets.store(true, Ordering::Relaxed);
    let dropped = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "bet",
            "place",
            "--question-id",
            SAMPLE_UUID_1,
            "--option",
            "0",
            "--stake",
            "10",
            "--yes",
        ],
        None,
    );
    assert_eq!(dropped.status.code(), Some(6));
    let drop_recs = srv.take_records();
    assert_eq!(drop_recs.len(), 1, "must never auto-retry mutating request");
    let drop_err: Value = serde_json::from_slice(&dropped.stderr).unwrap();
    assert_eq!(drop_err["outcome_unknown"], true);
    assert_eq!(drop_err["retryable"], false);

    // 6. Pre-send connection refusal -> exit 5 (NotSentRetryable)
    let dead_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);
    let dead_url = format!("http://127.0.0.1:{dead_port}");
    let not_sent = run_cli(&tmp, &dead_url, &["bonus", "claim", "--yes"], None);
    assert_eq!(not_sent.status.code(), Some(5));
    let ns_err: Value = serde_json::from_slice(&not_sent.stderr).unwrap();
    assert_eq!(ns_err["retryable"], true);
    assert_eq!(ns_err["outcome_unknown"], false);
}

#[test]
fn mcp_initialize_list_confirm_gate_and_nonblocking_ping() {
    let srv = MockServer::start();
    srv.delay_config_ms.store(350, Ordering::Relaxed);
    let tmp = TempDir::new().unwrap();
    let cfg = tmp.path().join("config.toml");
    let st = tmp.path().join("state.json");

    let mut child = Command::new(BIN)
        .arg("--config")
        .arg(&cfg)
        .arg("--state")
        .arg(&st)
        .arg("--base-url")
        .arg(&srv.base_url)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    // 1. initialize
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}})
    )
    .unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let init_resp: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(init_resp["id"], 1);
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "mirapoi");

    // 2. tools/list
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
    )
    .unwrap();
    stdin.flush().unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap();
    let list_resp: Value = serde_json::from_str(&line).unwrap();
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    assert!(tools.len() >= 30);

    // 3. confirm gate on mutating tool (without confirm -> isError: true)
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"bet_place","arguments":{"question_id":SAMPLE_UUID_1,"option_index":0,"stake":10}}
        })
    )
    .unwrap();
    stdin.flush().unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap();
    let no_conf: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(no_conf["id"], 3);
    assert_eq!(no_conf["result"]["isError"], true);
    assert_eq!(
        no_conf["result"]["structuredContent"]["code"],
        "CONFIRMATION_REQUIRED"
    );

    // 4. dry_run: true works without confirm
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"bet_place","arguments":{"question_id":SAMPLE_UUID_1,"option_index":0,"stake":10,"dry_run":true}}
        })
    )
    .unwrap();
    stdin.flush().unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap();
    let dry_resp: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(dry_resp["id"], 4);
    assert_eq!(dry_resp["result"]["isError"], false);
    assert_eq!(dry_resp["result"]["structuredContent"]["dry_run"], true);

    // 5. Non-blocking concurrency test: slow config_get (350ms) followed immediately by ping
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"config_get","arguments":{}}})
    )
    .unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc":"2.0","id":11,"method":"ping","params":{}})
    )
    .unwrap();
    stdin.flush().unwrap();

    line.clear();
    reader.read_line(&mut line).unwrap();
    let first: Value = serde_json::from_str(&line).unwrap();
    line.clear();
    reader.read_line(&mut line).unwrap();
    let second: Value = serde_json::from_str(&line).unwrap();

    assert_eq!(
        first["id"], 11,
        "ping must respond before slow tools/call finishes; got first={first}, second={second}"
    );
    assert_eq!(second["id"], 10);
    assert_eq!(second["result"]["isError"], false);

    drop(stdin);
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0));
}

// ---- Issue #1: questions が 426 で落ちる回帰 ----

#[test]
fn questions_sends_version_header_and_only_on_question_routes() {
    let srv = MockServer::start();
    let tmp = TempDir::new().unwrap();

    // 1) お題系には版数ヘッダが付く
    let out_q = run_cli(
        &tmp,
        &srv.base_url,
        &["questions", "--status", "open"],
        None,
    );
    assert_eq!(out_q.status.code(), Some(0));
    let recs = srv.take_records();
    assert_eq!(recs.len(), 1);
    assert_eq!(
        recs[0]
            .headers
            .get("x-question-api-version")
            .map(String::as_str),
        Some("2"),
        "questions には x-question-api-version: 2 が必須"
    );
    assert_eq!(
        recs[0].headers.get("x-api-version").map(String::as_str),
        Some("6"),
        "全 API 共通の x-api-version: 6 が必須"
    );

    // 2) お題詳細でも付く
    let out_d = run_cli(&tmp, &srv.base_url, &["question", SAMPLE_UUID_1], None);
    assert_eq!(out_d.status.code(), Some(0));
    let recs = srv.take_records();
    assert_eq!(
        recs[0]
            .headers
            .get("x-question-api-version")
            .map(String::as_str),
        Some("2")
    );

    // 3) 他のエンドポイントには付かない（副作用が無いことの確認）
    for sub in [
        &["me"][..],
        &["config"][..],
        &["gifts"][..],
        &["how-to-play"][..],
    ] {
        let out = run_cli(&tmp, &srv.base_url, sub, None);
        assert_eq!(out.status.code(), Some(0), "failed: {:?}", sub);
    }
    let recs = srv.take_records();
    assert_eq!(recs.len(), 4);
    for r in &recs {
        assert!(
            !r.headers.contains_key("x-question-api-version"),
            "お題以外へ版数ヘッダを送ってはいけない: {} {}",
            r.method,
            r.path
        );
        assert_eq!(
            r.headers.get("x-api-version").map(String::as_str),
            Some("6"),
            "全 API 共通の版数ヘッダは全経路で送る: {} {}",
            r.method,
            r.path
        );
    }
}

#[test]
fn upgrade_required_error_reports_endpoint_body_and_hints() {
    // サーバーが 426 を返す状態を作り、CLI が診断情報を出すことを確認する。
    // 版数ヘッダを意図的に壊した応答を返す専用サーバーを立てる。
    let srv = MockServer::start_strict_question_version();
    let tmp = TempDir::new().unwrap();

    let out = run_cli(
        &tmp,
        &srv.base_url,
        &["questions", "--status", "open"],
        None,
    );
    assert_eq!(out.status.code(), Some(4), "426 は API エラー扱いの exit 4");

    let err: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["code"], "CLIENT_UPGRADE_REQUIRED");
    assert_eq!(err["status"], 426);
    assert_eq!(err["retryable"], false);
    assert_eq!(err["outcome_unknown"], false);

    let endpoint = err["endpoint"].as_str().expect("endpoint が必要");
    assert!(
        endpoint.contains("/api/questions"),
        "endpoint に対象パスが入る: {endpoint}"
    );

    assert_eq!(
        err["response"]["message"], "アプリを終了して、開き直してください。",
        "応答全文が response に入る"
    );

    let hints = err["hints"].as_array().expect("hints 配列が必要");
    let joined = hints
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        joined.contains("x-question-api-version"),
        "必要手続きのヒントに版数ヘッダ名が入る: {joined}"
    );
    assert!(
        joined.contains("x-api-version"),
        "共通版数ヘッダ名がヒントに入る: {joined}"
    );
    assert!(
        joined.contains("版数ゲート"),
        "認証ではなく版数ゲートだと分かる説明が入る"
    );

    // 人間向けの stderr 表示にも対象とヒントが出る（main の Display 経由）
    let stderr_text = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr_text.contains("クライアント更新要求"),
        "stderr の見出し: {stderr_text}"
    );
}
