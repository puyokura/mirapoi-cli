use crate::client::MirapoiClient;
use crate::http::HttpMethod;
use crate::wire::AppResult;
use serde_json::{json, Value};

/// プロキシ設定の有無を、値や資格情報を出さずに要約する。
fn proxy_report(base_url: &str) -> Value {
    let decision = crate::proxy::from_env(base_url);
    json!({
        "enabled": !decision.is_direct(),
        "source": decision.source,
        "uses_authentication": decision.uses_authentication,
        "bypassed_by_no_proxy": decision.bypassed_by_no_proxy,
        "parse_failed": decision.parse_failed,
    })
}

/// Runs read-only layered diagnostics without mutating local state or hitting rate-limited OTP routes.
pub fn run_doctor(client: &MirapoiClient) -> AppResult<Value> {
    let cfg = client.config();
    let config_exists = cfg.config_path.exists();
    let (state, state_exists) = client.load_session()?;
    let session_summary = state.summary(state_exists);

    let http = client.transport();

    // 1. Public reachability: GET /api/config
    let config_check = match http.send_raw(HttpMethod::Get, "/api/config", None, None, false) {
        Ok(r) => json!({
            "ok": r.status == 200 && r.json.is_some(),
            "status": r.status,
            "content_type": r.content_type,
            "bet_min": r.json.as_ref().and_then(|v| v.get("betMin")),
            "bet_max": r.json.as_ref().and_then(|v| v.get("betMax")),
            "min_redeem": r.json.as_ref().and_then(|v| v.get("minRedeem")),
        }),
        Err(e) => json!({
            "ok": false,
            "error_code": e.code(),
            "error": e.to_string(),
        }),
    };

    // 2. Unauthenticated boundary checks:
    //    - GET /api/me (without cookies -> expects 200 with viewer: null)
    //    - GET /api/predictions (without cookies -> expects 401)
    //    - GET /api/auth/get-session (without cookies -> expects 200 null)
    let unauth_me = match http.send_raw(HttpMethod::Get, "/api/me", None, None, false) {
        Ok(r) => {
            let viewer_is_null = r
                .json
                .as_ref()
                .and_then(|v| v.get("viewer"))
                .map(Value::is_null)
                .unwrap_or(false);
            json!({
                "ok": r.status == 200 && viewer_is_null,
                "status": r.status,
                "viewer_is_null": viewer_is_null,
            })
        }
        Err(e) => json!({ "ok": false, "error_code": e.code(), "error": e.to_string() }),
    };

    let unauth_predictions =
        match http.send_raw(HttpMethod::Get, "/api/predictions", None, None, false) {
            Ok(r) => json!({
                "ok": r.status == 401,
                "status": r.status,
            }),
            Err(e) => json!({ "ok": false, "error_code": e.code(), "error": e.to_string() }),
        };

    let unauth_session =
        match http.send_raw(HttpMethod::Get, "/api/auth/get-session", None, None, true) {
            Ok(r) => {
                let is_null = r.json.as_ref().map(Value::is_null).unwrap_or(false);
                json!({
                    "ok": r.status == 200 && is_null,
                    "status": r.status,
                    "session_is_null": is_null,
                })
            }
            Err(e) => json!({ "ok": false, "error_code": e.code(), "error": e.to_string() }),
        };

    // 3. Stored session check (read-only, only when cookies exist)
    let stored_session_check = if state.cookies.is_empty() {
        json!({
            "checked": false,
            "authenticated": false,
            "reason": "no local session stored",
        })
    } else {
        let sess = http.send_raw(
            HttpMethod::Get,
            "/api/auth/get-session",
            None,
            Some(&state.cookies),
            true,
        );
        let me = http.send_raw(
            HttpMethod::Get,
            "/api/me",
            None,
            Some(&state.cookies),
            false,
        );
        match (sess, me) {
            (Ok(sr), Ok(mr)) => {
                let sess_active =
                    sr.status == 200 && sr.json.as_ref().map(|v| !v.is_null()).unwrap_or(false);
                let viewer_present = mr.status == 200
                    && mr
                        .json
                        .as_ref()
                        .and_then(|v| v.get("viewer"))
                        .map(|v| !v.is_null())
                        .unwrap_or(false);
                json!({
                    "checked": true,
                    "authenticated": sess_active && viewer_present,
                    "get_session_status": sr.status,
                    "me_status": mr.status,
                })
            }
            (Err(e), _) | (_, Err(e)) => json!({
                "checked": true,
                "authenticated": false,
                "error_code": e.code(),
                "error": e.to_string(),
            }),
        }
    };

    let overall_reachable = config_check
        .get("ok")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && unauth_me
            .get("ok")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        && unauth_predictions
            .get("ok")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        && unauth_session
            .get("ok")
            .and_then(Value::as_bool)
            .unwrap_or(false);

    Ok(json!({
        "ok": overall_reachable,
        "config": {
            "path": cfg.config_path.display().to_string(),
            "exists": config_exists,
            "base_url": cfg.base_url,
            "timeout_secs": cfg.timeout_secs,
            "app_platform": cfg.app_platform,
        },
        "state": {
            "path": cfg.state_path.display().to_string(),
            "summary": session_summary,
        },
        "network": {
            // プロキシの値（資格情報を含みうる）は出さない。有無と由来だけを報告する。
            "proxy": proxy_report(&cfg.base_url),
        },
        "checks": {
            "public_config": config_check,
            "unauth_me_boundary": unauth_me,
            "unauth_predictions_boundary": unauth_predictions,
            "unauth_session_boundary": unauth_session,
            "stored_session": stored_session_check,
        }
    }))
}
