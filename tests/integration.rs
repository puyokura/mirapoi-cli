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
    drop_after_post_predictions: Arc<AtomicBool>,
    /// true にすると、お題系は常に 426 を返す。
    force_upgrade: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn start() -> Self {
        Self::start_inner(false)
    }

    fn start_force_upgrade() -> Self {
        Self::start_inner(true)
    }

    fn start_inner(force_upgrade: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        listener.set_nonblocking(true).expect("set nonblocking");
        let addr = listener.local_addr().unwrap();
        let records = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let delay_config_ms = Arc::new(AtomicUsize::new(0));
        let drop_after_post_predictions = Arc::new(AtomicBool::new(false));
        let force_upgrade = Arc::new(AtomicBool::new(force_upgrade));

        let rec_c = Arc::clone(&records);
        let stop_c = Arc::clone(&stop);
        let delay_c = Arc::clone(&delay_config_ms);
        let drop_c = Arc::clone(&drop_after_post_predictions);
        let force_c = Arc::clone(&force_upgrade);

        let handle = thread::spawn(move || {
            while !stop_c.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let rec = Arc::clone(&rec_c);
                        let del = Arc::clone(&delay_c);
                        let drp = Arc::clone(&drop_c);
                        let force = Arc::clone(&force_c);
                        thread::spawn(move || handle_conn(stream, rec, del, drp, force));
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
            drop_after_post_predictions,
            force_upgrade,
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
        self.force_upgrade.store(true, Ordering::Relaxed);
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn question_item() -> Value {
    json!({
        "id": SAMPLE_UUID_1,
        "title": "非常に長い日本語のお題タイトルでも省略されず完全表示されることを検証する",
        "rule": {"source": null, "conditions": [], "exceptions": []},
        "category": "baseball",
        "subcategory": "npb",
        "outcomes": [{"label": "讀賣ジャイアンツ"}, {"label": "阪神タイガース"}],
        "status": "open",
        "closesAt": "2026-11-28T19:00:00.000Z",
        "predictionCount": 42,
        "estimatedOdds": [1.8, 2.1]
    })
}

fn handle_conn(
    mut stream: TcpStream,
    records: Arc<Mutex<Vec<RecordedReq>>>,
    delay_config_ms: Arc<AtomicUsize>,
    drop_after_post_predictions: Arc<AtomicBool>,
    force_upgrade: Arc<AtomicBool>,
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

    if method == "POST"
        && path == "/api/predictions"
        && drop_after_post_predictions.load(Ordering::Relaxed)
    {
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

    let (status, extra_headers, resp_body): (&str, Vec<String>, String) =
        match (method.as_str(), path.as_str()) {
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
        ("GET", p)
            if p.starts_with("/api/questions")
                && force_upgrade.load(Ordering::Relaxed) =>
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
                "minAmount": 10,
                "maxAmount": 5000,
                "minExchangeAmount": 300,
                "referralEnabled": true,
                "referralBonus": 400,
                "socialProviders": ["google", "apple"]
            })
            .to_string(),
        ),
        ("GET", "/api/how-to-play") => (
            "200 OK",
            vec![],
            json!({
                "signupBonus": 100,
                "loginBonus": 1,
                "exchangeCondition": {
                    "minCoins": 300,
                    "minYen": 300,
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
                            "userId": "user-1",
                            "name": "テスト太郎",
                            "email": "user@example.com",
                            "points": 450,
                            "coins": 1200,
                            "createdAt": "2026-01-01T00:00:00.000Z",
                            "nextExpiry": {"amount": 100, "expiresAt": "2027-01-01T00:00:00.000Z"},
                            "phoneVerified": true,
                            "phoneNumberMasked": "090****5678",
                            "referralCodeApplicable": true
                        },
                        "exchangeCondition": {"minCoins": 300, "minYen": 300, "phoneVerificationRequired": true},
                        "unreadNotifications": 2,
                        "pushPreferences": {"results": true, "offers": null}
                    })
                    .to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "ログインが必要です"}).to_string(),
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
        ("GET", "/api/home-tabs") => (
            "200 OK",
            vec![],
            json!({
                "tabs": [
                    {"key": "recommended", "label": "おすすめ", "kind": "feed", "showFeatured": true},
                    {"key": "new", "label": "新着", "kind": "feed", "showFeatured": false},
                    {"key": "baseball", "label": "野球", "kind": "category", "showFeatured": false}
                ],
                "categories": [{"key": "baseball", "label": "野球"}]
            })
            .to_string(),
        ),
        ("GET", "/api/open-subcategories") => (
            "200 OK",
            vec![],
            json!({"items": [{"category": "baseball", "key": "npb", "label": "NPB"}]}).to_string(),
        ),
        ("GET", "/api/featured-questions") => (
            "200 OK",
            vec![],
            json!({
                "items": [question_item()],
                "serverNow": "2026-11-27T15:00:00.000Z",
                "myOutcomeIndexes": {SAMPLE_UUID_1: 0}
            })
            .to_string(),
        ),
        ("GET", p) if p.starts_with("/api/questions?") => (
            "200 OK",
            vec![],
            json!({
                "items": [question_item()],
                "nextCursor": "cursor-next-1",
                "serverNow": "2026-11-27T15:00:00.000Z",
                "myOutcomeIndexes": {SAMPLE_UUID_1: 0}
            })
            .to_string(),
        ),
        ("GET", p)
            if p.starts_with("/api/questions/") && p.contains("/history?") =>
        {
            (
                "200 OK",
                vec![],
                json!({"points": [{"at": "2026-11-27T14:00:00.000Z", "poolShares": [0.4, 0.6]}]})
                    .to_string(),
            )
        }
        ("GET", p) if p == format!("/api/questions/{SAMPLE_UUID_1}") => (
            "200 OK",
            vec![],
            json!({
                "question": question_item(),
                "resolutionBasis": null,
                "clarifications": [],
                "myPrediction": null,
                "coinClaimRateBps": 1000
            })
            .to_string(),
        ),
        ("GET", "/api/gifts") => (
            "200 OK",
            vec![],
            json!({
                "items": [{
                    "id": "digital-gift-300",
                    "name": "選べるデジルギフト 300円分",
                    "coinCost": 300,
                    "faceValueYen": 300
                }]
            })
            .to_string(),
        ),
        ("GET", "/api/hakone") => (
            "200 OK",
            vec![],
            json!({
                "race": {"name": "第103回東京箱根間往復大学駅伝競走", "schools": []},
                "entryLimit": 1,
                "entries": [],
                "period": "open",
                "serverNow": "2026-11-27T15:00:00.000Z"
            })
            .to_string(),
        ),
        ("GET", "/api/predictions") => {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({
                        "predictions": [],
                        "winRate": {"won": 0, "total": 0},
                        "predictionsTotal": 0,
                        "resolvedTotal": 0,
                        "maxWonPayout": 0,
                        "unclaimed": {"count": 0, "totalPayout": 0, "totalCoins": 0},
                        "serverNow": "2026-11-27T15:00:00.000Z"
                    })
                    .to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "ログインが必要です"}).to_string(),
                )
            }
        }
        ("GET", p)
            if matches!(
                p,
                "/api/ledger-history"
                    | "/api/bonus/daily"
                    | "/api/missions/daily?oneTime=1"
                    | "/api/missions/daily"
                    | "/api/exchanges"
                    | "/api/exchanges/limits"
                    | "/api/referral"
            ) || p.starts_with("/api/notifications")
                || p == "/api/offerwall/link"
                || p == "/api/offerwall/skyflag/link" =>
        {
            if authed {
                (
                    "200 OK",
                    vec![],
                    json!({"ok": true, "path": path, "items": []}).to_string(),
                )
            } else {
                (
                    "401 Unauthorized",
                    vec![],
                    json!({"message": "ログインが必要です"}).to_string(),
                )
            }
        }
        ("GET", p) if p.starts_with("/api/exchanges/") && p.ends_with("/gift-code") => {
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
        | ("POST", "/api/predictions")
        | ("POST", "/api/claims")
        | ("POST", "/api/claims/all")
        | ("POST", "/api/exchanges")
        | ("POST", "/api/referral/apply")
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
        ("POST", p) if p.starts_with("/api/predictions/") && p.ends_with("/increase") => {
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
        ("DELETE", p) if p.starts_with("/api/predictions/") => {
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
            "404 Not Found",
            vec![],
            json!({"message": "リソースが見つかりません"}).to_string(),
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
    let help = String::from_utf8_lossy(&out_h.stdout);
    assert!(help.contains("bet increase"));
    assert!(help.contains("exchanges"));
    assert!(help.contains("question-history"));
    assert!(!help.contains("login-verify"));
    assert!(!help.contains("onboarding"));
    let out_b = run_cli(&tmp, &srv.base_url, &["config", "--bogus"], None);
    assert_eq!(out_b.status.code(), Some(2));

    // config JSON (new 1.0.20 fields)
    let out_cfg = run_cli(&tmp, &srv.base_url, &["config"], None);
    assert_eq!(out_cfg.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&out_cfg.stdout).unwrap();
    assert_eq!(v["minAmount"], 10);
    assert_eq!(v["maxAmount"], 5000);
    assert_eq!(v["minExchangeAmount"], 300);

    // Verify required headers sent and removed headers absent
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
    assert!(!recs[0].headers.contains_key("x-question-api-version"));
    assert!(!recs[0].headers.contains_key("expo-origin"));

    // questions --table with new query params (CJK full display, no truncation)
    let out_q = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "questions",
            "--tab",
            "baseball",
            "--subcategory",
            "npb",
            "--sort",
            "volume",
            "--limit",
            "20",
            "--table",
        ],
        None,
    );
    assert_eq!(out_q.status.code(), Some(0));
    let table_txt = String::from_utf8_lossy(&out_q.stdout);
    assert!(table_txt
        .contains("非常に長い日本語のお題タイトルでも省略されず完全表示されることを検証する"));
    assert!(table_txt.contains("予想数"));
    assert!(table_txt.contains("サブカテゴリ"));
    assert!(!table_txt.contains("..."));
    let recs = srv.take_records();
    assert_eq!(recs.len(), 1);
    assert_eq!(
        recs[0].path,
        "/api/questions?tab=baseball&subcategory=npb&sort=volume&limit=20"
    );
    assert!(!recs[0].headers.contains_key("x-question-api-version"));

    // New read endpoints
    for sub in [
        &["question", SAMPLE_UUID_1][..],
        &["question-history", SAMPLE_UUID_1, "--range", "1w"][..],
        &["home-tabs"][..],
        &["open-subcategories"][..],
        &["featured-questions"][..],
        &["hakone"][..],
        &["gifts", "--table"][..],
    ] {
        let out = run_cli(&tmp, &srv.base_url, sub, None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "failed {:?}: stderr={}",
            sub,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let recs = srv.take_records();
    assert!(recs
        .iter()
        .any(|r| r.path == format!("/api/questions/{SAMPLE_UUID_1}/history?range=1w")));
    let gift_out = run_cli(&tmp, &srv.base_url, &["gifts", "--table"], None);
    assert!(String::from_utf8_lossy(&gift_out.stdout).contains("必要コイン"));

    // doctor
    let _ = srv.take_records();
    let out_doc = run_cli(&tmp, &srv.base_url, &["doctor"], None);
    assert_eq!(out_doc.status.code(), Some(0));
    let doc: Value = serde_json::from_slice(&out_doc.stdout).unwrap();
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["checks"]["public_config"]["status"], 200);
    assert_eq!(doc["checks"]["public_config"]["min_amount"], 10);
    assert_eq!(doc["checks"]["public_config"]["max_amount"], 5000);
    assert_eq!(doc["checks"]["public_config"]["min_exchange_amount"], 300);
    assert_eq!(doc["checks"]["unauth_me_boundary"]["status"], 401);
    assert_eq!(doc["checks"]["unauth_me_boundary"]["auth_required"], true);
    assert_eq!(doc["checks"]["unauth_predictions_boundary"]["status"], 401);
    assert_eq!(
        doc["checks"]["unauth_session_boundary"]["session_is_null"],
        true
    );

    // Removed options are rejected by the CLI
    for sub in [
        &["questions", "--status", "open"][..],
        &["onboarding", "status"][..],
        &["auth", "login-start", "--email", "user@example.com"][..],
        &["profile", "update", "--gender", "male"][..],
        &[
            "bet",
            "update",
            SAMPLE_UUID_1,
            "--option",
            "1",
            "--stake",
            "50",
        ][..],
        &["notifications-read", "--all"][..],
        &["push-enabled", "--enabled", "false"][..],
    ] {
        let out = run_cli(&tmp, &srv.base_url, sub, None);
        assert_eq!(
            out.status.code(),
            Some(2),
            "removed command should be validation error {:?}",
            sub
        );
        let err: Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(err["code"], "VALIDATION_ERROR");
    }
}

#[test]
fn cli_auth_import_status_and_authenticated_reads() {
    let srv = MockServer::start();
    let tmp = TempDir::new().unwrap();

    // Unauthenticated read fails with exit 3 (me is now 401 too)
    let out_unauth = run_cli(&tmp, &srv.base_url, &["predictions"], None);
    assert_eq!(out_unauth.status.code(), Some(3));
    let out_me_unauth = run_cli(&tmp, &srv.base_url, &["me"], None);
    assert_eq!(out_me_unauth.status.code(), Some(3));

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

    // Valid import saves state and never echoes the secret
    let out_imp = run_cli(
        &tmp,
        &srv.base_url,
        &["auth", "import", "--stdin"],
        Some(&valid_session_cookie()),
    );
    assert_eq!(out_imp.status.code(), Some(0));
    assert!(tmp.path().join("state.json").exists());
    assert!(!String::from_utf8_lossy(&out_imp.stdout).contains(SECRET_TOKEN));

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
        &["me"][..],
        &["predictions"][..],
        &["history"][..],
        &["bonus", "status"][..],
        &["missions"][..],
        &["exchanges"][..],
        &["exchanges-limits"][..],
        &["exchange-code", SAMPLE_UUID_1][..],
        &["redemptions"][..],
        &["redemptions-cap"][..],
        &["redemption-code", SAMPLE_UUID_1][..],
        &["referral", "status"][..],
        &["notifications", "--limit", "20"][..],
        &["notifications", "--before", SAMPLE_UUID_2][..],
        &["offerwall", "--provider", "skyflag"][..],
        &["offerwall"][..],
        &["hakone"][..],
    ] {
        let out = run_cli(&tmp, &srv.base_url, sub, None);
        assert_eq!(
            out.status.code(),
            Some(0),
            "failed subcommand: {:?}, stderr={}",
            sub,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let recs = srv.take_records();
    assert!(recs.iter().any(|r| r.path == "/api/exchanges"));
    assert!(recs.iter().any(|r| r.path == "/api/exchanges/limits"));
    assert!(recs
        .iter()
        .any(|r| r.path == format!("/api/exchanges/{SAMPLE_UUID_1}/gift-code")));
    assert!(recs.iter().any(|r| r.path == "/api/notifications?limit=20"));
    assert!(recs
        .iter()
        .any(|r| r.path == format!("/api/notifications?before={SAMPLE_UUID_2}")));

    // Removed OTP auth command is rejected without touching network
    let _ = srv.take_records();
    let out_otp = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "auth",
            "login-verify",
            "--email",
            "user@example.com",
            "--otp",
            "123456",
        ],
        None,
    );
    assert_eq!(out_otp.status.code(), Some(2));
    let otp_err: Value = serde_json::from_slice(&out_otp.stderr).unwrap();
    assert_eq!(otp_err["code"], "VALIDATION_ERROR");
    assert!(srv.take_records().is_empty());
    let alias_place = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "bet",
            "place",
            "--question-id",
            SAMPLE_UUID_1,
            "--option",
            "1",
            "--stake",
            "50",
            "--dry-run",
        ],
        None,
    );
    assert_eq!(alias_place.status.code(), Some(0));
    let alias_place_json: Value = serde_json::from_slice(&alias_place.stdout).unwrap();
    assert_eq!(alias_place_json["body"]["outcomeIndex"], 1);
    assert_eq!(alias_place_json["body"]["amount"], 50);
    let alias_apply = run_cli(
        &tmp,
        &srv.base_url,
        &["referral", "apply", "--code", "abcd1234", "--dry-run"],
        None,
    );
    assert_eq!(alias_apply.status.code(), Some(0));
    let alias_apply_json: Value = serde_json::from_slice(&alias_apply.stdout).unwrap();
    assert_eq!(alias_apply_json["path"], "/api/referral/apply");
    assert_eq!(alias_apply_json["body"]["code"], "ABCD1234");
    assert!(srv.take_records().is_empty());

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
            "--outcome",
            "0",
            "--amount",
            "100",
            "--dry-run",
        ],
        None,
    );
    assert_eq!(dry.status.code(), Some(0));
    let dry_json: Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(dry_json["path"], "/api/predictions");
    assert_eq!(dry_json["body"]["outcomeIndex"], 0);
    assert_eq!(dry_json["body"]["amount"], 100);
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
    let notification_ids = format!("{SAMPLE_UUID_1},{SAMPLE_UUID_2}");
    let mutations: Vec<Vec<&str>> = vec![
        vec![
            "bet",
            "place",
            "--question-id",
            SAMPLE_UUID_1,
            "--outcome",
            "1",
            "--amount",
            "50",
            "--key",
            SAMPLE_UUID_2,
            "--yes",
        ],
        vec![
            "bet",
            "increase",
            SAMPLE_UUID_1,
            "--amount",
            "100",
            "--key",
            SAMPLE_UUID_2,
            "--yes",
        ],
        vec!["bet", "cancel", SAMPLE_UUID_1, "--yes"],
        vec![
            "claim",
            "--prediction-id",
            SAMPLE_UUID_1,
            "--receive-as",
            "points",
            "--yes",
        ],
        vec![
            "claim",
            "--position-id",
            SAMPLE_UUID_2,
            "--receive-as",
            "coin",
            "--yes",
        ],
        vec!["claim-all", "--receive-as", "coins", "--yes"],
        vec![
            "redeem",
            "--gift-id",
            "digital-gift-300",
            "--key",
            SAMPLE_UUID_2,
            "--yes",
        ],
        vec!["referral", "redeem", "--code", "abcd1234", "--yes"],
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
        vec!["notifications-read", "--id", SAMPLE_UUID_1, "--yes"],
        vec![
            "notifications-read",
            "--ids",
            notification_ids.as_str(),
            "--yes",
        ],
        vec![
            "push-enabled",
            "--channel",
            "results",
            "--enabled",
            "false",
            "--yes",
        ],
        vec![
            "push-enabled",
            "--channel",
            "offers",
            "--enabled",
            "true",
            "--yes",
        ],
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

    let mut_recs = srv.take_records();
    assert_eq!(mut_recs.len(), mutations.len());
    let expected: Vec<(&str, String, Option<Value>)> = vec![
        (
            "POST",
            "/api/predictions".to_string(),
            Some(
                json!({"questionId": SAMPLE_UUID_1, "outcomeIndex": 1, "amount": 50, "key": SAMPLE_UUID_2}),
            ),
        ),
        (
            "POST",
            format!("/api/predictions/{SAMPLE_UUID_1}/increase"),
            Some(json!({"amount": 100, "key": SAMPLE_UUID_2})),
        ),
        ("DELETE", format!("/api/predictions/{SAMPLE_UUID_1}"), None),
        (
            "POST",
            "/api/claims".to_string(),
            Some(json!({"predictionId": SAMPLE_UUID_1, "receiveAs": "points"})),
        ),
        (
            "POST",
            "/api/claims".to_string(),
            Some(json!({"predictionId": SAMPLE_UUID_2, "receiveAs": "points"})),
        ),
        (
            "POST",
            "/api/claims/all".to_string(),
            Some(json!({"receiveAs": "coins"})),
        ),
        (
            "POST",
            "/api/exchanges".to_string(),
            Some(json!({"giftItemId": "digital-gift-300", "key": SAMPLE_UUID_2})),
        ),
        (
            "POST",
            "/api/referral/apply".to_string(),
            Some(json!({"code": "ABCD1234"})),
        ),
        (
            "POST",
            "/api/auth/update-user".to_string(),
            Some(json!({"name": "ミラポイ太郎"})),
        ),
        (
            "POST",
            "/api/me/phone/start".to_string(),
            Some(json!({"phoneNumber": "09012345678"})),
        ),
        (
            "POST",
            "/api/me/phone/check".to_string(),
            Some(json!({"phoneNumber": "09012345678", "code": "654321"})),
        ),
        (
            "POST",
            "/api/notifications/read".to_string(),
            Some(json!({"id": SAMPLE_UUID_1})),
        ),
        (
            "POST",
            "/api/notifications/read".to_string(),
            Some(json!({"ids": [SAMPLE_UUID_1, SAMPLE_UUID_2]})),
        ),
        (
            "PATCH",
            "/api/push-tokens".to_string(),
            Some(json!({"results": false})),
        ),
        (
            "PATCH",
            "/api/push-tokens".to_string(),
            Some(json!({"offers": true})),
        ),
    ];
    for (rec, (method, path, body)) in mut_recs.iter().zip(expected.iter()) {
        assert_eq!(rec.method, *method, "method mismatch for {}", rec.path);
        assert_eq!(rec.path, *path, "path mismatch");
        match body {
            Some(expected_body) => {
                let actual: Value = serde_json::from_str(&rec.body).unwrap();
                assert_eq!(&actual, expected_body, "body mismatch for {}", rec.path);
            }
            None => assert!(rec.body.is_empty(), "DELETE must have no body"),
        }
    }

    // 4b. Verify 401 preserves local state file (never deletes state on auth rejection)
    let expired_state_path = tmp.path().join("expired_state.json");
    std::fs::write(
        &expired_state_path,
        r#"{"cookies":{"better-auth.session_token":"expired_tok"},"auth_method":"cookie-import"}"#,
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

    // 5. Outcome unknown (drop after POST /api/predictions) -> exit 6 and NO automatic retry
    let _ = srv.take_records();
    srv.drop_after_post_predictions
        .store(true, Ordering::Relaxed);
    let dropped = run_cli(
        &tmp,
        &srv.base_url,
        &[
            "bet",
            "place",
            "--question-id",
            SAMPLE_UUID_1,
            "--outcome",
            "0",
            "--amount",
            "10",
            "--yes",
        ],
        None,
    );
    assert_eq!(dropped.status.code(), Some(6));
    srv.drop_after_post_predictions
        .store(false, Ordering::Relaxed);
    let drop_recs = srv.take_records();
    assert_eq!(drop_recs.len(), 1, "must never auto-retry mutating request");
    assert_eq!(drop_recs[0].path, "/api/predictions");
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
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "questions_list",
        "question_history_get",
        "home_tabs_get",
        "open_subcategories_get",
        "featured_questions_get",
        "exchanges_list",
        "exchanges_limits",
        "exchange_code_get",
        "hakone_get",
        "bet_place",
        "bet_increase",
        "bet_cancel",
        "claim",
        "push_enabled",
    ] {
        assert!(names.contains(&expected), "missing MCP tool: {expected}");
    }
    for removed in [
        "auth_login_start",
        "auth_login_verify",
        "onboarding_status",
        "onboarding_complete",
        "profile_update",
        "bet_update",
        "redemptions_list",
    ] {
        assert!(
            !names.contains(&removed),
            "removed MCP tool still listed: {removed}"
        );
    }
    let questions_tool = tools
        .iter()
        .find(|t| t["name"] == "questions_list")
        .unwrap();
    let qprops = questions_tool["inputSchema"]["properties"]
        .as_object()
        .unwrap();
    assert!(qprops.contains_key("tab"));
    assert!(qprops.contains_key("subcategory"));
    assert!(qprops.contains_key("sort"));
    assert!(!qprops.contains_key("status"));

    // 3. confirm gate on mutating tool (without confirm -> isError: true)
    writeln!(
        stdin,
        "{}",
        json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{"name":"bet_place","arguments":{"question_id":SAMPLE_UUID_1,"outcome_index":0,"amount":10}}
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
            "params":{"name":"bet_place","arguments":{"question_id":SAMPLE_UUID_1,"outcome_index":0,"amount":10,"dry_run":true}}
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

#[test]
fn api_version_header_and_426_diagnostics() {
    let srv = MockServer::start();
    let tmp = TempDir::new().unwrap();

    // お題系を含め全 API に x-api-version: 6 が付き、旧お題版数ヘッダは付かない
    let out_q = run_cli(&tmp, &srv.base_url, &["questions", "--tab", "new"], None);
    assert_eq!(out_q.status.code(), Some(0));
    let recs = srv.take_records();
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].path, "/api/questions?tab=new");
    assert_eq!(
        recs[0].headers.get("x-api-version").map(String::as_str),
        Some("6")
    );
    assert!(!recs[0].headers.contains_key("x-question-api-version"));
    assert!(!recs[0].headers.contains_key("expo-origin"));

    let out_d = run_cli(&tmp, &srv.base_url, &["question", SAMPLE_UUID_1], None);
    assert_eq!(out_d.status.code(), Some(0));

    for sub in [
        &["config"][..],
        &["how-to-play"][..],
        &["gifts"][..],
        &["home-tabs"][..],
    ] {
        let out = run_cli(&tmp, &srv.base_url, sub, None);
        assert_eq!(out.status.code(), Some(0), "failed: {:?}", sub);
    }
    let recs = srv.take_records();
    assert_eq!(recs.len(), 5);
    for r in &recs {
        assert_eq!(
            r.headers.get("x-api-version").map(String::as_str),
            Some("6"),
            "全 API 共通の版数ヘッダは全経路で送る: {} {}",
            r.method,
            r.path
        );
        assert!(!r.headers.contains_key("x-question-api-version"));
        assert!(!r.headers.contains_key("expo-origin"));
    }

    // 426 diagnostics
    let upgraded = MockServer::start_force_upgrade();
    let tmp2 = TempDir::new().unwrap();
    let out = run_cli(
        &tmp2,
        &upgraded.base_url,
        &["questions", "--tab", "new"],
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
        joined.contains("x-api-version"),
        "共通版数ヘッダ名がヒントに入る: {joined}"
    );
    assert!(
        joined.contains("版数ゲート"),
        "認証ではなく版数ゲートだと分かる説明が入る"
    );
    assert!(!joined.contains("x-question-api-version"));
    let stderr_text = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr_text.contains("クライアント更新要求"),
        "stderr の見出し: {stderr_text}"
    );

    // config.toml の api_version を変えると送信ヘッダも変わる（再ビルド不要の上書き）
    let tmp_cfg = TempDir::new().unwrap();
    let cfg_path = tmp_cfg.path().join("config.toml");
    let state_path = tmp_cfg.path().join("state.json");
    std::fs::write(&cfg_path, "api_version = \"7\"\n").unwrap();
    let _ = srv.take_records();
    let overridden = Command::new(BIN)
        .arg("--config")
        .arg(&cfg_path)
        .arg("--state")
        .arg(&state_path)
        .arg("--base-url")
        .arg(&srv.base_url)
        .arg("config")
        .output()
        .unwrap();
    assert_eq!(overridden.status.code(), Some(4));
    let overridden_err: Value = serde_json::from_slice(&overridden.stderr).unwrap();
    assert_eq!(overridden_err["code"], "CLIENT_UPGRADE_REQUIRED");
    let recs = srv.take_records();
    assert_eq!(recs.len(), 1);
    assert_eq!(
        recs[0].headers.get("x-api-version").map(String::as_str),
        Some("7")
    );
}
