use crate::config::{
    load_state, remove_state, save_state_atomic, RuntimeConfig, SessionState, SessionSummary,
};
use crate::http::{HttpMethod, HttpTransport};
use crate::wire::{
    apply_set_cookie, build_notifications_path, build_question_history_path, build_questions_path,
    encode_uri_component, new_idempotency_key, normalize_japan_mobile_phone,
    normalize_six_digit_code, parse_cookie_header_input, validate_amount, validate_currency,
    validate_display_name, validate_gift_item_id, validate_notification_ids,
    validate_push_preference_channel, validate_referral_code, validate_uuid, AppError, AppResult,
    ClaimAllRequest, ClaimRequest, MarkNotificationsReadRequest, PhoneCheckRequest,
    PhoneStartRequest, PredictionIncreaseRequest, PredictionPlaceRequest, PushPreferenceRequest,
    RedeemRequest, ReferralRedeemRequest, UpdateUserNameRequest,
};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct MirapoiClient {
    config: RuntimeConfig,
    http: HttpTransport,
}

impl MirapoiClient {
    pub fn new(config: RuntimeConfig) -> Self {
        let http = HttpTransport::new(
            config.base_url.clone(),
            config.timeout_secs,
            config.app_platform.clone(),
            config.api_version.clone(),
        );
        Self { config, http }
    }

    pub fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    pub fn transport(&self) -> &HttpTransport {
        &self.http
    }

    pub fn load_session(&self) -> AppResult<(SessionState, bool)> {
        load_state(&self.config.state_path)
    }

    fn load_required_session(&self) -> AppResult<SessionState> {
        let (state, _) = self.load_session()?;
        if state.cookies.is_empty() {
            return Err(AppError::AuthRequired(
                "未ログインです。`mirapoi auth import --stdin` でセッション Cookie を取り込んでください"
                    .to_string(),
            ));
        }
        Ok(state)
    }

    fn authed_request(
        &self,
        method: HttpMethod,
        path: &str,
        body: Option<&Value>,
    ) -> AppResult<Value> {
        let mut state = self.load_required_session()?;
        let before = state.cookies.clone();
        let res = self
            .http
            .request_json(method, path, body, Some(&mut state.cookies));
        match res {
            Ok(val) => {
                if state.cookies != before && !state.cookies.is_empty() {
                    let _ = save_state_atomic(&self.config.state_path, &state);
                }
                Ok(val)
            }
            Err(AppError::AuthRejected { status, message }) => Err(AppError::AuthRejected {
                status,
                message: format!(
                    "{message}（ローカル状態は保持しています。再ログインまたは再取り込みを行ってください）"
                ),
            }),
            Err(e) => Err(e),
        }
    }

    fn optional_authed_get(&self, path: &str) -> AppResult<Value> {
        let (mut state, _) = self.load_session()?;
        if state.cookies.is_empty() {
            self.http.request_json(HttpMethod::Get, path, None, None)
        } else {
            let before = state.cookies.clone();
            let val =
                self.http
                    .request_json(HttpMethod::Get, path, None, Some(&mut state.cookies))?;
            if state.cookies != before && !state.cookies.is_empty() {
                let _ = save_state_atomic(&self.config.state_path, &state);
            }
            Ok(val)
        }
    }

    // ---- Read: Public / Optional Auth ----

    pub fn get_config(&self) -> AppResult<Value> {
        self.http
            .request_json(HttpMethod::Get, "/api/config", None, None)
    }

    pub fn get_how_to_play(&self) -> AppResult<Value> {
        self.http
            .request_json(HttpMethod::Get, "/api/how-to-play", None, None)
    }

    pub fn get_me(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/me")
    }

    pub fn get_questions(
        &self,
        tab: Option<&str>,
        subcategory: Option<&str>,
        sort: Option<&str>,
        cursor: Option<&str>,
        limit: Option<u32>,
    ) -> AppResult<Value> {
        let path = build_questions_path(tab, subcategory, sort, cursor, limit)?;
        self.optional_authed_get(&path)
    }

    pub fn get_question(&self, id: &str) -> AppResult<Value> {
        let valid_id = validate_uuid("question_id", id)?;
        let path = format!("/api/questions/{valid_id}");
        self.optional_authed_get(&path)
    }

    pub fn get_question_history(&self, id: &str, range: Option<&str>) -> AppResult<Value> {
        let path = build_question_history_path(id, range)?;
        self.optional_authed_get(&path)
    }

    pub fn get_home_tabs(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/home-tabs")
    }

    pub fn get_open_subcategories(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/open-subcategories")
    }

    pub fn get_featured_questions(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/featured-questions")
    }

    pub fn get_gifts(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/gifts")
    }

    pub fn get_hakone(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/hakone")
    }

    // ---- Read: Auth Required ----

    pub fn get_predictions(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/predictions", None)
    }

    pub fn get_ledger_history(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/ledger-history", None)
    }

    pub fn get_daily_bonus_status(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/bonus/daily", None)
    }

    pub fn get_daily_missions(&self, one_time: bool) -> AppResult<Value> {
        let path = if one_time {
            "/api/missions/daily?oneTime=1"
        } else {
            "/api/missions/daily"
        };
        self.authed_request(HttpMethod::Get, path, None)
    }

    pub fn get_exchanges(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/exchanges", None)
    }

    pub fn get_exchanges_limits(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/exchanges/limits", None)
    }

    pub fn get_exchange_gift_code(&self, exchange_id: &str) -> AppResult<Value> {
        let trimmed = exchange_id.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation(
                "exchange_id を指定してください".to_string(),
            ));
        }
        let path = format!("/api/exchanges/{}/gift-code", encode_uri_component(trimmed));
        self.authed_request(HttpMethod::Get, &path, None)
    }

    pub fn get_referral(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/referral", None)
    }

    pub fn get_notifications(&self, limit: Option<u32>, before: Option<&str>) -> AppResult<Value> {
        let path = build_notifications_path(limit, before)?;
        self.authed_request(HttpMethod::Get, &path, None)
    }

    pub fn get_offerwall_link(&self, provider: &str) -> AppResult<Value> {
        let path = match provider {
            "default" | "gf" => "/api/offerwall/link",
            "skyflag" => "/api/offerwall/skyflag/link",
            other => {
                return Err(AppError::Validation(format!(
                    "provider は default または skyflag を指定してください: {other}"
                )));
            }
        };
        self.authed_request(HttpMethod::Get, path, None)
    }

    // ---- Auth ----

    pub fn auth_status(&self, verify_remote: bool) -> AppResult<Value> {
        let (state, exists) = self.load_session()?;
        let summary: SessionSummary = state.summary(exists);
        let mut out = json!({
            "state_path": self.config.state_path.display().to_string(),
            "local": summary,
        });

        if verify_remote {
            if state.cookies.is_empty() {
                out["remote"] = json!({
                    "checked": false,
                    "authenticated": false,
                    "reason": "no local cookies stored",
                });
            } else {
                let session_resp = self.http.send_raw(
                    HttpMethod::Get,
                    "/api/auth/get-session",
                    None,
                    Some(&state.cookies),
                )?;
                let me_resp =
                    self.http
                        .send_raw(HttpMethod::Get, "/api/me", None, Some(&state.cookies))?;
                let session_active = session_resp
                    .json
                    .as_ref()
                    .map(|v| !v.is_null())
                    .unwrap_or(false);
                let viewer_present = me_resp
                    .json
                    .as_ref()
                    .and_then(|v| v.get("viewer"))
                    .map(|v| !v.is_null())
                    .unwrap_or(false);
                out["remote"] = json!({
                    "checked": true,
                    "authenticated": session_active && viewer_present,
                    "get_session_status": session_resp.status,
                    "get_session_active": session_active,
                    "me_status": me_resp.status,
                    "me_viewer_present": viewer_present,
                });
            }
        }
        Ok(out)
    }

    pub fn auth_import_cookie(&self, raw_cookie: &str, dry_run: bool) -> AppResult<Value> {
        let mut jar = parse_cookie_header_input(raw_cookie)?;

        let session_resp =
            self.http
                .send_raw(HttpMethod::Get, "/api/auth/get-session", None, Some(&jar))?;
        for sc in &session_resp.set_cookies {
            apply_set_cookie(&mut jar, sc);
        }
        let me_resp = self
            .http
            .send_raw(HttpMethod::Get, "/api/me", None, Some(&jar))?;
        for sc in &me_resp.set_cookies {
            apply_set_cookie(&mut jar, sc);
        }

        let session_active = session_resp.status == 200
            && session_resp
                .json
                .as_ref()
                .map(|v| !v.is_null())
                .unwrap_or(false);
        let viewer_present = me_resp.status == 200
            && me_resp
                .json
                .as_ref()
                .and_then(|v| v.get("viewer"))
                .map(|v| !v.is_null())
                .unwrap_or(false);

        if !(session_active && viewer_present) {
            return Err(AppError::AuthRejected {
                status: 401,
                message: format!(
                    "取り込み対象の Cookie は有効なセッションとして検証できませんでした (get-session={}, active={}, me={}, viewer_present={})",
                    session_resp.status, session_active, me_resp.status, viewer_present
                ),
            });
        }

        let mut state = SessionState {
            cookies: jar,
            auth_method: None,
            updated_at_unix: None,
        };
        state.touch("cookie-import");

        if !dry_run {
            save_state_atomic(&self.config.state_path, &state)?;
        }

        Ok(json!({
            "ok": true,
            "dry_run": dry_run,
            "verified": true,
            "saved": !dry_run,
            "state_path": self.config.state_path.display().to_string(),
            "session": state.summary(!dry_run),
        }))
    }

    pub fn auth_logout(&self, dry_run: bool) -> AppResult<Value> {
        if dry_run {
            return Ok(json!({
                "dry_run": true,
                "method": "POST",
                "path": "/api/auth/sign-out",
                "local_state_will_be_removed": self.config.state_path.exists(),
                "state_path": self.config.state_path.display().to_string(),
            }));
        }

        let (state, exists) = self.load_session()?;
        let remote_result = if !state.cookies.is_empty() {
            let body = json!({});
            match self.http.send_raw(
                HttpMethod::Post,
                "/api/auth/sign-out",
                Some(&body),
                Some(&state.cookies),
            ) {
                Ok(r) => json!({ "attempted": true, "status": r.status }),
                Err(e) => json!({ "attempted": true, "error": e.to_string() }),
            }
        } else {
            json!({ "attempted": false })
        };

        let removed = remove_state(&self.config.state_path)?;
        Ok(json!({
            "ok": true,
            "had_local_state": exists,
            "local_state_removed": removed,
            "remote_sign_out": remote_result,
        }))
    }

    // ---- Earn & Mutations ----

    pub fn claim_daily_bonus(&self, dry_run: bool) -> AppResult<Value> {
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/bonus/daily", None));
        }
        self.authed_request(HttpMethod::Post, "/api/bonus/daily", None)
    }

    pub fn place_prediction(
        &self,
        question_id: &str,
        outcome_index: u32,
        amount: u64,
        key: Option<&str>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let question_id = validate_uuid("question_id", question_id)?;
        let amount = validate_amount(amount)?;
        let key = match key {
            Some(k) => validate_uuid("key", k)?,
            None => new_idempotency_key(),
        };
        let req = PredictionPlaceRequest {
            question_id,
            outcome_index,
            amount,
            key,
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/predictions", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/predictions", Some(&body))
    }

    pub fn increase_prediction(
        &self,
        prediction_id: &str,
        amount: u64,
        key: Option<&str>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let prediction_id = validate_uuid("prediction_id", prediction_id)?;
        let amount = validate_amount(amount)?;
        let key = match key {
            Some(k) => validate_uuid("key", k)?,
            None => new_idempotency_key(),
        };
        let req = PredictionIncreaseRequest { amount, key };
        let path = format!("/api/predictions/{prediction_id}/increase");
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", &path, Some(&body)));
        }
        self.authed_request(HttpMethod::Post, &path, Some(&body))
    }

    pub fn cancel_prediction(&self, prediction_id: &str, dry_run: bool) -> AppResult<Value> {
        let prediction_id = validate_uuid("prediction_id", prediction_id)?;
        let path = format!("/api/predictions/{prediction_id}");
        if dry_run {
            return Ok(dry_run_preview("DELETE", &path, None));
        }
        self.authed_request(HttpMethod::Delete, &path, None)
    }

    pub fn claim(&self, prediction_id: &str, receive_as: &str, dry_run: bool) -> AppResult<Value> {
        let prediction_id = validate_uuid("prediction_id", prediction_id)?;
        let receive_as = validate_currency(receive_as)?;
        let req = ClaimRequest {
            prediction_id,
            receive_as,
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/claims", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/claims", Some(&body))
    }

    pub fn claim_all(&self, receive_as: &str, dry_run: bool) -> AppResult<Value> {
        let receive_as = validate_currency(receive_as)?;
        let req = ClaimAllRequest { receive_as };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/claims/all", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/claims/all", Some(&body))
    }

    pub fn redeem_gift(
        &self,
        gift_item_id: &str,
        key: Option<&str>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let gift_item_id = validate_gift_item_id(gift_item_id)?;
        let key = match key {
            Some(k) => validate_uuid("key", k)?,
            None => new_idempotency_key(),
        };
        let req = RedeemRequest { gift_item_id, key };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/exchanges", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/exchanges", Some(&body))
    }

    pub fn redeem_referral(&self, code: &str, dry_run: bool) -> AppResult<Value> {
        let code = validate_referral_code(code)?;
        let req = ReferralRedeemRequest { code };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/referral/apply", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/referral/apply", Some(&body))
    }

    pub fn update_display_name(&self, name: &str, dry_run: bool) -> AppResult<Value> {
        let name = validate_display_name(name)?;
        let req = UpdateUserNameRequest { name };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview(
                "POST",
                "/api/auth/update-user",
                Some(&body),
            ));
        }
        self.authed_request(HttpMethod::Post, "/api/auth/update-user", Some(&body))
    }

    pub fn phone_start(&self, phone_number: &str, dry_run: bool) -> AppResult<Value> {
        let phone_number = normalize_japan_mobile_phone(phone_number)?;
        let req = PhoneStartRequest { phone_number };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/me/phone/start", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/me/phone/start", Some(&body))
    }

    pub fn phone_check(&self, phone_number: &str, code: &str, dry_run: bool) -> AppResult<Value> {
        let phone_number = normalize_japan_mobile_phone(phone_number)?;
        let code = normalize_six_digit_code("sms_code", code)?;
        let req = PhoneCheckRequest { phone_number, code };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            let redacted = json!({
                "phoneNumber": req.phone_number,
                "code": "<redacted:6-digits>",
            });
            return Ok(dry_run_preview(
                "POST",
                "/api/me/phone/check",
                Some(&redacted),
            ));
        }
        self.authed_request(HttpMethod::Post, "/api/me/phone/check", Some(&body))
    }

    pub fn mark_notifications_read(
        &self,
        id: Option<&str>,
        ids: Option<Vec<String>>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let req = match (id, ids) {
            (Some(raw_id), None) => MarkNotificationsReadRequest::Id {
                id: validate_uuid("notification_id", raw_id)?,
            },
            (None, Some(raw_ids)) => MarkNotificationsReadRequest::Ids {
                ids: validate_notification_ids(&raw_ids)?,
            },
            (Some(_), Some(_)) => {
                return Err(AppError::Validation(
                    "--id と --ids は同時に指定できません".to_string(),
                ));
            }
            (None, None) => {
                return Err(AppError::Validation(
                    "--id または --ids のいずれかを指定してください".to_string(),
                ));
            }
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview(
                "POST",
                "/api/notifications/read",
                Some(&body),
            ));
        }
        self.authed_request(HttpMethod::Post, "/api/notifications/read", Some(&body))
    }

    pub fn set_push_enabled(
        &self,
        enabled: bool,
        channel: &str,
        dry_run: bool,
    ) -> AppResult<Value> {
        let channel = validate_push_preference_channel(channel)?;
        let req = match channel.as_str() {
            "results" => PushPreferenceRequest::Results { results: enabled },
            "offers" => PushPreferenceRequest::Offers { offers: enabled },
            _ => unreachable!("validated push preference channel"),
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("PATCH", "/api/push-tokens", Some(&body)));
        }
        self.authed_request(HttpMethod::Patch, "/api/push-tokens", Some(&body))
    }
}

fn dry_run_preview(method: &str, path: &str, body: Option<&Value>) -> Value {
    json!({
        "dry_run": true,
        "sent": false,
        "method": method,
        "path": path,
        "body": body,
    })
}
