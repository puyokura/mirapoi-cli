use crate::config::{
    load_state, remove_state, save_state_atomic, RuntimeConfig, SessionState, SessionSummary,
};
use crate::http::{HttpMethod, HttpTransport};
use crate::wire::{
    apply_set_cookie, build_questions_path, default_name_from_email, encode_uri_component,
    new_idempotency_key, normalize_japan_mobile_phone, normalize_six_digit_code,
    parse_cookie_header_input, validate_currency, validate_display_name, validate_email,
    validate_gift_item_id, validate_notification_ids, validate_notification_limit,
    validate_profile_update, validate_referral_code, validate_stake, validate_uuid, AppError,
    AppResult, BetPlaceRequest, BetUpdateRequest, ClaimAllRequest, ClaimRequest,
    ConfirmEmailChangeRequest, MarkNotificationsReadRequest, PhoneCheckRequest, PhoneStartRequest,
    ProfileUpdateRequest, RedeemRequest, ReferralRedeemRequest, RequestEmailChangeRequest,
    SendOtpRequest, SetPushEnabledRequest, UpdateUserNameRequest, VerifyOtpRequest,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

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
            config.expo_origin.clone(),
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
                "未ログインです。`mirapoi auth login-start` / `login-verify` または `mirapoi auth import --stdin` で認証してください".to_string(),
            ));
        }
        Ok(state)
    }

    fn authed_request(
        &self,
        method: HttpMethod,
        path: &str,
        body: Option<&Value>,
        is_auth_route: bool,
    ) -> AppResult<Value> {
        let mut state = self.load_required_session()?;
        let before = state.cookies.clone();
        let res =
            self.http
                .request_json(method, path, body, Some(&mut state.cookies), is_auth_route);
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

    fn optional_authed_get(&self, path: &str, is_auth_route: bool) -> AppResult<Value> {
        let (mut state, _) = self.load_session()?;
        if state.cookies.is_empty() {
            self.http
                .request_json(HttpMethod::Get, path, None, None, is_auth_route)
        } else {
            let before = state.cookies.clone();
            let val = self.http.request_json(
                HttpMethod::Get,
                path,
                None,
                Some(&mut state.cookies),
                is_auth_route,
            )?;
            if state.cookies != before && !state.cookies.is_empty() {
                let _ = save_state_atomic(&self.config.state_path, &state);
            }
            Ok(val)
        }
    }

    // ---- Read: Public / Optional Auth ----

    pub fn get_config(&self) -> AppResult<Value> {
        self.http
            .request_json(HttpMethod::Get, "/api/config", None, None, false)
    }

    pub fn get_how_to_play(&self) -> AppResult<Value> {
        self.http
            .request_json(HttpMethod::Get, "/api/how-to-play", None, None, false)
    }

    pub fn get_me(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/me", false)
    }

    pub fn get_questions(
        &self,
        status: &str,
        category: Option<&str>,
        cursor: Option<&str>,
    ) -> AppResult<Value> {
        let path = build_questions_path(status, category, cursor)?;
        self.optional_authed_get(&path, false)
    }

    pub fn get_question(&self, id: &str) -> AppResult<Value> {
        let valid_id = validate_uuid("question_id", id)?;
        let path = format!("/api/questions/{valid_id}");
        self.optional_authed_get(&path, false)
    }

    pub fn get_gifts(&self) -> AppResult<Value> {
        self.optional_authed_get("/api/gifts", false)
    }

    // ---- Read: Auth Required ----

    pub fn get_predictions(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/predictions", None, false)
    }

    pub fn get_ledger_history(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/ledger-history", None, false)
    }

    pub fn get_daily_bonus_status(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/bonus/daily", None, false)
    }

    pub fn get_daily_missions(&self, one_time: bool) -> AppResult<Value> {
        let path = if one_time {
            "/api/missions/daily?oneTime=1"
        } else {
            "/api/missions/daily"
        };
        self.authed_request(HttpMethod::Get, path, None, false)
    }

    pub fn get_redemptions(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/redemptions", None, false)
    }

    pub fn get_redemptions_monthly_cap(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/redemptions/monthly-cap", None, false)
    }

    pub fn get_redemption_gift_code(&self, redemption_id: &str) -> AppResult<Value> {
        let trimmed = redemption_id.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation(
                "redemption_id を指定してください".to_string(),
            ));
        }
        let path = format!(
            "/api/redemptions/{}/gift-code",
            encode_uri_component(trimmed)
        );
        self.authed_request(HttpMethod::Get, &path, None, false)
    }

    pub fn get_referral(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/referral", None, false)
    }

    pub fn get_notifications(&self, limit: Option<u32>) -> AppResult<Value> {
        let path = match limit {
            Some(l) => {
                let valid = validate_notification_limit(l)?;
                format!("/api/notifications?limit={valid}")
            }
            None => "/api/notifications".to_string(),
        };
        self.authed_request(HttpMethod::Get, &path, None, false)
    }

    pub fn get_onboarding_first_bet(&self) -> AppResult<Value> {
        self.authed_request(HttpMethod::Get, "/api/onboarding/first-bet", None, false)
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
        self.authed_request(HttpMethod::Get, path, None, false)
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
                    true,
                )?;
                let me_resp = self.http.send_raw(
                    HttpMethod::Get,
                    "/api/me",
                    None,
                    Some(&state.cookies),
                    false,
                )?;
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

    pub fn auth_login_start(&self, email: &str, dry_run: bool) -> AppResult<Value> {
        let email = validate_email(email)?;
        let req = SendOtpRequest {
            email,
            otp_type: "sign-in".to_string(),
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview(
                "POST",
                "/api/auth/email-otp/send-verification-otp",
                Some(&body),
            ));
        }
        let resp = self.http.request_json(
            HttpMethod::Post,
            "/api/auth/email-otp/send-verification-otp",
            Some(&body),
            None,
            true,
        )?;
        Ok(json!({
            "ok": true,
            "email": req.email,
            "response": resp,
            "next_step": "メールに届いた 6 桁の認証コードで `mirapoi auth login-verify --email <EMAIL> --otp <CODE>` を実行してください"
        }))
    }

    pub fn auth_login_verify(
        &self,
        email: &str,
        otp: &str,
        name: Option<&str>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let email = validate_email(email)?;
        let otp = normalize_six_digit_code("otp", otp)?;
        let resolved_name = match name {
            Some(n) => validate_display_name(n)?,
            None => default_name_from_email(&email),
        };
        let req = VerifyOtpRequest {
            email,
            otp,
            name: resolved_name,
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            let redacted = json!({
                "email": req.email,
                "otp": "<redacted:6-digits>",
                "name": req.name,
            });
            return Ok(dry_run_preview(
                "POST",
                "/api/auth/sign-in/email-otp",
                Some(&redacted),
            ));
        }

        let resp = self.http.send_raw(
            HttpMethod::Post,
            "/api/auth/sign-in/email-otp",
            Some(&body),
            None,
            true,
        )?;
        if resp.status == 401 {
            return Err(AppError::AuthRejected {
                status: resp.status,
                message: resp
                    .json
                    .as_ref()
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("認証に失敗しました")
                    .to_string(),
            });
        }
        if !(200..300).contains(&resp.status) {
            return Err(AppError::Api {
                status: resp.status,
                message: resp
                    .json
                    .as_ref()
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("OTP 検証に失敗しました")
                    .to_string(),
                body: resp.json,
            });
        }

        let mut jar = BTreeMap::new();
        for sc in &resp.set_cookies {
            apply_set_cookie(&mut jar, sc);
        }
        if jar.is_empty() {
            return Err(AppError::AuthRejected {
                status: resp.status,
                message: "ログイン応答に Set-Cookie が含まれていませんでした".to_string(),
            });
        }

        let mut state = SessionState {
            cookies: jar,
            auth_method: None,
            updated_at_unix: None,
        };
        state.touch("email-otp");
        save_state_atomic(&self.config.state_path, &state)?;

        Ok(json!({
            "ok": true,
            "saved": true,
            "state_path": self.config.state_path.display().to_string(),
            "session": state.summary(true),
        }))
    }

    pub fn auth_import_cookie(&self, raw_cookie: &str, dry_run: bool) -> AppResult<Value> {
        let mut jar = parse_cookie_header_input(raw_cookie)?;

        let session_resp = self.http.send_raw(
            HttpMethod::Get,
            "/api/auth/get-session",
            None,
            Some(&jar),
            true,
        )?;
        for sc in &session_resp.set_cookies {
            apply_set_cookie(&mut jar, sc);
        }
        let me_resp = self
            .http
            .send_raw(HttpMethod::Get, "/api/me", None, Some(&jar), false)?;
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
                true,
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

    pub fn auth_email_change_start(&self, new_email: &str, dry_run: bool) -> AppResult<Value> {
        let new_email = validate_email(new_email)?;
        let req = RequestEmailChangeRequest { new_email };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview(
                "POST",
                "/api/auth/email-otp/request-email-change",
                Some(&body),
            ));
        }
        self.authed_request(
            HttpMethod::Post,
            "/api/auth/email-otp/request-email-change",
            Some(&body),
            true,
        )
    }

    pub fn auth_email_change_verify(
        &self,
        new_email: &str,
        otp: &str,
        dry_run: bool,
    ) -> AppResult<Value> {
        let new_email = validate_email(new_email)?;
        let otp = normalize_six_digit_code("otp", otp)?;
        let req = ConfirmEmailChangeRequest { new_email, otp };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            let redacted = json!({
                "newEmail": req.new_email,
                "otp": "<redacted:6-digits>",
            });
            return Ok(dry_run_preview(
                "POST",
                "/api/auth/email-otp/change-email",
                Some(&redacted),
            ));
        }
        self.authed_request(
            HttpMethod::Post,
            "/api/auth/email-otp/change-email",
            Some(&body),
            true,
        )
    }

    // ---- Earn & Mutations ----

    pub fn claim_daily_bonus(&self, dry_run: bool) -> AppResult<Value> {
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/bonus/daily", None));
        }
        self.authed_request(HttpMethod::Post, "/api/bonus/daily", None, false)
    }

    pub fn place_bet(
        &self,
        question_id: &str,
        option_index: u32,
        stake: u64,
        key: Option<&str>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let question_id = validate_uuid("question_id", question_id)?;
        let stake = validate_stake(stake)?;
        let key = match key {
            Some(k) => validate_uuid("key", k)?,
            None => new_idempotency_key(),
        };
        let req = BetPlaceRequest {
            question_id,
            option_index,
            stake,
            key,
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/bets", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/bets", Some(&body), false)
    }

    pub fn update_bet(
        &self,
        bet_id: &str,
        option_index: u32,
        stake: u64,
        key: Option<&str>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let bet_id = validate_uuid("bet_id", bet_id)?;
        let stake = validate_stake(stake)?;
        let key = match key {
            Some(k) => validate_uuid("key", k)?,
            None => new_idempotency_key(),
        };
        let req = BetUpdateRequest {
            option_index,
            stake,
            key,
        };
        let path = format!("/api/bets/{bet_id}");
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("PATCH", &path, Some(&body)));
        }
        self.authed_request(HttpMethod::Patch, &path, Some(&body), false)
    }

    pub fn cancel_bet(&self, bet_id: &str, dry_run: bool) -> AppResult<Value> {
        let bet_id = validate_uuid("bet_id", bet_id)?;
        let path = format!("/api/bets/{bet_id}");
        if dry_run {
            return Ok(dry_run_preview("DELETE", &path, None));
        }
        self.authed_request(HttpMethod::Delete, &path, None, false)
    }

    pub fn claim(&self, position_id: &str, receive_as: &str, dry_run: bool) -> AppResult<Value> {
        let position_id = validate_uuid("position_id", position_id)?;
        let receive_as = validate_currency(receive_as)?;
        let req = ClaimRequest {
            position_id,
            receive_as,
        };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/claims", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/claims", Some(&body), false)
    }

    pub fn claim_all(&self, receive_as: &str, dry_run: bool) -> AppResult<Value> {
        let receive_as = validate_currency(receive_as)?;
        let req = ClaimAllRequest { receive_as };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/claims/all", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/claims/all", Some(&body), false)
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
            return Ok(dry_run_preview("POST", "/api/redemptions", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/redemptions", Some(&body), false)
    }

    pub fn redeem_referral(&self, code: &str, dry_run: bool) -> AppResult<Value> {
        let code = validate_referral_code(code)?;
        let req = ReferralRedeemRequest { code };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/referral/redeem", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/referral/redeem", Some(&body), false)
    }

    pub fn update_profile(&self, req: ProfileUpdateRequest, dry_run: bool) -> AppResult<Value> {
        validate_profile_update(&req)?;
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("PATCH", "/api/me/profile", Some(&body)));
        }
        self.authed_request(HttpMethod::Patch, "/api/me/profile", Some(&body), false)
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
        self.authed_request(HttpMethod::Post, "/api/auth/update-user", Some(&body), true)
    }

    /// オンボーディング完了は、現行サーバーに JSON 経路が存在しないことを実測済み。
    /// `/api/me/onboarding/complete` は GET/POST とも 406 で、存在しないダミーパスと同じ応答になる。
    /// 未実測の書き込みを成功扱いに見せないため、送信前に明示的なエラーで止める。
    pub fn complete_onboarding(&self, dry_run: bool) -> AppResult<Value> {
        if dry_run {
            return Err(AppError::JsonRouteUnavailable {
                status: 406,
                message: "このエンドポイントは現在 JSON API を提供していません".to_string(),
                endpoint: "POST /api/me/onboarding/complete".to_string(),
                body: None,
                hints: vec![
                    "実測: POST /api/me/onboarding/complete は 406 を返し、存在しないパスと同一応答".to_string(),
                    "オンボーディングはアプリ本体の画面からのみ完了できます".to_string(),
                ],
            });
        }
        Err(AppError::JsonRouteUnavailable {
            status: 406,
            message: "オンボーディング完了の JSON API は現行サーバーに存在しません".to_string(),
            endpoint: "POST /api/me/onboarding/complete".to_string(),
            body: None,
            hints: vec![
                "実測で 406（Only HTML requests）を確認済み。認証切れではありません".to_string(),
                "この操作はアプリ本体から実行してください".to_string(),
            ],
        })
    }

    pub fn phone_start(&self, phone_number: &str, dry_run: bool) -> AppResult<Value> {
        let phone_number = normalize_japan_mobile_phone(phone_number)?;
        let req = PhoneStartRequest { phone_number };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("POST", "/api/me/phone/start", Some(&body)));
        }
        self.authed_request(HttpMethod::Post, "/api/me/phone/start", Some(&body), false)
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
        self.authed_request(HttpMethod::Post, "/api/me/phone/check", Some(&body), false)
    }

    pub fn mark_notifications_read(
        &self,
        all: bool,
        ids: Option<Vec<String>>,
        dry_run: bool,
    ) -> AppResult<Value> {
        let req = match (all, ids) {
            (true, None) => MarkNotificationsReadRequest::All { all: true },
            (false, Some(raw_ids)) => {
                let valid = validate_notification_ids(&raw_ids)?;
                MarkNotificationsReadRequest::Ids { ids: valid }
            }
            (true, Some(_)) => {
                return Err(AppError::Validation(
                    "--all と --ids は同時に指定できません".to_string(),
                ));
            }
            (false, None) => {
                return Err(AppError::Validation(
                    "--all または --ids のいずれかを指定してください".to_string(),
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
        self.authed_request(
            HttpMethod::Post,
            "/api/notifications/read",
            Some(&body),
            false,
        )
    }

    pub fn set_push_enabled(&self, enabled: bool, dry_run: bool) -> AppResult<Value> {
        let req = SetPushEnabledRequest { enabled };
        let body = serde_json::to_value(&req).unwrap();
        if dry_run {
            return Ok(dry_run_preview("PATCH", "/api/push-tokens", Some(&body)));
        }
        self.authed_request(HttpMethod::Patch, "/api/push-tokens", Some(&body), false)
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
