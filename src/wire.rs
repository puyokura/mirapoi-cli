use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use uuid::Uuid;

pub const DEFAULT_BASE_URL: &str = "https://mirapoi.jp";
pub const DEFAULT_TIMEOUT_SECS: u64 = 20;
pub const APP_PLATFORM_HEADER: &str = "x-app-platform";
pub const DEFAULT_APP_PLATFORM: &str = "android";

/// 全 API 共通の版数ゲート。
/// サーバーは `x-app-platform` が付いた要求に対して `x-api-version` を要求する。
/// 未指定または 5 以下は 426（アプリを終了して、開き直してください。）を返し、6 以上で通る（実測）。
pub const API_VERSION_HEADER: &str = "x-api-version";
pub const API_VERSION: &str = "6";

pub const EXIT_OK: i32 = 0;
pub const EXIT_IO_OR_CONFIG: i32 = 1;
pub const EXIT_VALIDATION_OR_ABORT: i32 = 2;
pub const EXIT_AUTH_FAILURE: i32 = 3;
pub const EXIT_API_ERROR: i32 = 4;
pub const EXIT_NOT_SENT_RETRYABLE: i32 = 5;
pub const EXIT_OUTCOME_UNKNOWN: i32 = 6;

pub const DEFAULT_QUESTION_TAB: &str = "recommended";
pub const DEFAULT_QUESTION_SORT: &str = "recommended";
pub const QUESTION_SORTS: &[&str] = &["recommended", "volume", "published", "closes", "contested"];
pub const QUESTION_HISTORY_RANGES: &[&str] = &["1h", "6h", "1d", "1w", "all"];

pub const CURRENCIES: &[&str] = &["points", "coins"];
pub const PUSH_PREFERENCE_CHANNELS: &[&str] = &["results", "offers"];

pub const REFERRAL_CODE_LENGTH: usize = 8;

pub fn validate_api_version(value: &str) -> AppResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > 3
        || !trimmed.chars().all(|c| c.is_ascii_digit())
        || trimmed == "0"
    {
        return Err(AppError::Validation(
            "api_version は 1〜3 桁の正の整数で指定してください".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Clone)]
pub enum AppError {
    Validation(String),
    ConfirmationDeclined(String),
    AuthRequired(String),
    AuthRejected {
        status: u16,
        message: String,
    },
    Api {
        status: u16,
        message: String,
        body: Option<serde_json::Value>,
    },
    RouteMismatch {
        status: u16,
        message: String,
    },
    /// 426 Upgrade Required。サーバーがクライアント仕様の更新を要求している。
    UpgradeRequired {
        status: u16,
        message: String,
        endpoint: String,
        body: Option<serde_json::Value>,
        hints: Vec<String>,
    },
    /// 406。そのパスは JSON API として提供されていない（HTML 側のルートのみ）。
    /// 認証失敗とは別物として扱う。
    JsonRouteUnavailable {
        status: u16,
        message: String,
        endpoint: String,
        body: Option<serde_json::Value>,
        hints: Vec<String>,
    },
    NotSentRetryable(String),
    OutcomeUnknownDoNotRetry(String),
    Config(String),
    Io(String),
}

impl AppError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Validation(_) | Self::ConfirmationDeclined(_) => EXIT_VALIDATION_OR_ABORT,
            Self::AuthRequired(_) | Self::AuthRejected { .. } => EXIT_AUTH_FAILURE,
            Self::Api { .. }
            | Self::RouteMismatch { .. }
            | Self::UpgradeRequired { .. }
            | Self::JsonRouteUnavailable { .. } => EXIT_API_ERROR,
            Self::NotSentRetryable(_) => EXIT_NOT_SENT_RETRYABLE,
            Self::OutcomeUnknownDoNotRetry(_) => EXIT_OUTCOME_UNKNOWN,
            Self::Config(_) | Self::Io(_) => EXIT_IO_OR_CONFIG,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Validation(_) => "VALIDATION_ERROR",
            Self::ConfirmationDeclined(_) => "CONFIRMATION_REQUIRED",
            Self::AuthRequired(_) => "AUTH_REQUIRED",
            Self::AuthRejected { .. } => "AUTH_REJECTED",
            Self::Api { .. } => "API_ERROR",
            Self::RouteMismatch { .. } => "ROUTE_MISMATCH",
            Self::JsonRouteUnavailable { .. } => "JSON_ROUTE_UNAVAILABLE",
            Self::UpgradeRequired { .. } => "CLIENT_UPGRADE_REQUIRED",
            Self::NotSentRetryable(_) => "NOT_SENT_RETRYABLE",
            Self::OutcomeUnknownDoNotRetry(_) => "OUTCOME_UNKNOWN_DO_NOT_RETRY",
            Self::Config(_) => "CONFIG_ERROR",
            Self::Io(_) => "IO_ERROR",
        }
    }

    pub fn to_error_json(&self) -> serde_json::Value {
        let mut obj = serde_json::Map::new();
        obj.insert("ok".to_string(), serde_json::Value::Bool(false));
        obj.insert(
            "code".to_string(),
            serde_json::Value::String(self.code().to_string()),
        );
        obj.insert(
            "exit_code".to_string(),
            serde_json::Value::Number(self.exit_code().into()),
        );
        // message は 1 行の要約にする。hints をここへ連結すると JSON で二重になる。
        let message_line = match self {
            Self::UpgradeRequired {
                status,
                message,
                endpoint,
                ..
            } => format!("クライアント更新要求 (HTTP {status}): {message} / 対象: {endpoint}"),
            Self::JsonRouteUnavailable {
                status,
                message,
                endpoint,
                ..
            } => format!("API 未提供 (HTTP {status}): {message} / 対象: {endpoint}"),
            other => other.to_string(),
        };
        obj.insert(
            "message".to_string(),
            serde_json::Value::String(message_line),
        );
        obj.insert(
            "retryable".to_string(),
            serde_json::Value::Bool(matches!(self, Self::NotSentRetryable(_))),
        );
        obj.insert(
            "outcome_unknown".to_string(),
            serde_json::Value::Bool(matches!(self, Self::OutcomeUnknownDoNotRetry(_))),
        );
        match self {
            Self::AuthRejected { status, .. } | Self::RouteMismatch { status, .. } => {
                obj.insert(
                    "status".to_string(),
                    serde_json::Value::Number((*status).into()),
                );
            }
            Self::UpgradeRequired {
                status,
                endpoint,
                body,
                hints,
                ..
            }
            | Self::JsonRouteUnavailable {
                status,
                endpoint,
                body,
                hints,
                ..
            } => {
                obj.insert(
                    "status".to_string(),
                    serde_json::Value::Number((*status).into()),
                );
                obj.insert(
                    "endpoint".to_string(),
                    serde_json::Value::String(endpoint.clone()),
                );
                obj.insert(
                    "hints".to_string(),
                    serde_json::Value::Array(
                        hints
                            .iter()
                            .map(|h| serde_json::Value::String(h.clone()))
                            .collect(),
                    ),
                );
                if let Some(b) = body {
                    obj.insert("response".to_string(), b.clone());
                }
            }
            Self::Api { status, body, .. } => {
                obj.insert(
                    "status".to_string(),
                    serde_json::Value::Number((*status).into()),
                );
                if let Some(b) = body {
                    obj.insert("response".to_string(), b.clone());
                }
            }
            _ => {}
        }
        serde_json::Value::Object(obj)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(m) => write!(f, "{m}"),
            Self::ConfirmationDeclined(m) => write!(f, "{m}"),
            Self::AuthRequired(m) => write!(f, "{m}"),
            Self::AuthRejected { status, message } => {
                write!(f, "認証エラー (HTTP {status}): {message}")
            }
            Self::Api {
                status, message, ..
            } => write!(f, "API エラー (HTTP {status}): {message}"),
            Self::RouteMismatch { status, message } => {
                write!(f, "ルート/形式不一致 (HTTP {status}): {message}")
            }
            Self::UpgradeRequired {
                status,
                message,
                endpoint,
                hints,
                ..
            }
            | Self::JsonRouteUnavailable {
                status,
                message,
                endpoint,
                hints,
                ..
            } => {
                let headline = if matches!(self, Self::UpgradeRequired { .. }) {
                    "クライアント更新要求"
                } else {
                    "API 未提供"
                };
                write!(
                    f,
                    "{headline} (HTTP {status}): {message} / 対象: {endpoint}"
                )?;
                for h in hints {
                    write!(f, "\n  - {h}")?;
                }
                Ok(())
            }
            Self::NotSentRetryable(m) => write!(f, "未送信（再試行可能）: {m}"),
            Self::OutcomeUnknownDoNotRetry(m) => {
                write!(f, "結果不明（二重送信防止のため自動再試行しません）: {m}")
            }
            Self::Config(m) => write!(f, "設定エラー: {m}"),
            Self::Io(m) => write!(f, "I/O エラー: {m}"),
        }
    }
}

impl std::error::Error for AppError {}

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PredictionPlaceRequest {
    pub question_id: String,
    pub outcome_index: u32,
    pub amount: u64,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PredictionIncreaseRequest {
    pub amount: u64,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimRequest {
    pub prediction_id: String,
    pub receive_as: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimAllRequest {
    pub receive_as: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedeemRequest {
    pub gift_item_id: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReferralRedeemRequest {
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneStartRequest {
    pub phone_number: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneCheckRequest {
    pub phone_number: String,
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MarkNotificationsReadRequest {
    Id { id: String },
    Ids { ids: Vec<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PushPreferenceRequest {
    Results { results: bool },
    Offers { offers: bool },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateUserNameRequest {
    pub name: String,
}

pub fn new_idempotency_key() -> String {
    Uuid::new_v4().to_string()
}

pub fn validate_uuid(label: &str, value: &str) -> AppResult<String> {
    let trimmed = value.trim();
    Uuid::parse_str(trimmed)
        .map(|u| u.to_string())
        .map_err(|_| {
            AppError::Validation(format!("{label} は UUID 形式で指定してください: {trimmed}"))
        })
}

pub fn validate_display_name(value: &str) -> AppResult<String> {
    let trimmed = value.trim();
    let count = trimmed.chars().count();
    if count == 0 {
        return Err(AppError::Validation("表示名を入力してください".to_string()));
    }
    if count > 30 {
        return Err(AppError::Validation(
            "表示名は 30 文字以内で入力してください".to_string(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(AppError::Validation(
            "表示名に使用できない制御文字が含まれています".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_safe_segment(label: &str, value: &str) -> AppResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(format!("{label} を指定してください")));
    }
    if trimmed.len() > 100
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(AppError::Validation(format!(
            "{label} は英数字・_・- で指定してください: {trimmed}"
        )));
    }
    Ok(trimmed.to_string())
}

pub fn validate_question_tab(value: &str) -> AppResult<String> {
    validate_safe_segment("tab", value)
}

pub fn validate_question_subcategory(value: &str) -> AppResult<String> {
    validate_safe_segment("subcategory", value)
}

pub fn validate_question_sort(value: &str) -> AppResult<String> {
    if QUESTION_SORTS.contains(&value) {
        Ok(value.to_string())
    } else {
        Err(AppError::Validation(format!(
            "sort は {} のいずれかを指定してください",
            QUESTION_SORTS.join(" / ")
        )))
    }
}

pub fn validate_question_history_range(value: &str) -> AppResult<String> {
    if QUESTION_HISTORY_RANGES.contains(&value) {
        Ok(value.to_string())
    } else {
        Err(AppError::Validation(format!(
            "range は {} のいずれかを指定してください",
            QUESTION_HISTORY_RANGES.join(" / ")
        )))
    }
}

pub fn validate_question_limit(limit: u32) -> AppResult<u32> {
    if !(1..=100).contains(&limit) {
        return Err(AppError::Validation(
            "limit は 1〜100 の整数で指定してください".to_string(),
        ));
    }
    Ok(limit)
}

/// 新 API は `points`（予想用） / `coins`（交換用）を使う。
/// 旧 CLI の単数形は当時の意味を保って変換する: 旧 `coin`（予想用）→ `points`、旧 `point`（交換用）→ `coins`。
pub fn validate_currency(value: &str) -> AppResult<String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "points" => Ok("points".to_string()),
        "coins" => Ok("coins".to_string()),
        "coin" => Ok("points".to_string()),
        "point" => Ok("coins".to_string()),
        other => Err(AppError::Validation(format!(
            "receive-as は {} のいずれかを指定してください: {other}",
            CURRENCIES.join(" / ")
        ))),
    }
}

pub fn validate_amount(amount: u64) -> AppResult<u64> {
    if amount == 0 {
        return Err(AppError::Validation(
            "amount は 1 以上の整数で指定してください".to_string(),
        ));
    }
    Ok(amount)
}

pub fn validate_gift_item_id(value: &str) -> AppResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "gift-id を指定してください".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_referral_code(value: &str) -> AppResult<String> {
    let normalized = value.trim().to_ascii_uppercase();
    if normalized.len() != REFERRAL_CODE_LENGTH
        || !normalized
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Err(AppError::Validation(format!(
            "紹介コードは英大文字・数字の {REFERRAL_CODE_LENGTH} 文字で指定してください"
        )));
    }
    Ok(normalized)
}

pub fn validate_push_preference_channel(value: &str) -> AppResult<String> {
    let trimmed = value.trim().to_ascii_lowercase();
    if PUSH_PREFERENCE_CHANNELS.contains(&trimmed.as_str()) {
        Ok(trimmed)
    } else {
        Err(AppError::Validation(format!(
            "channel は {} のいずれかを指定してください",
            PUSH_PREFERENCE_CHANNELS.join(" / ")
        )))
    }
}

fn to_half_width_digits(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            if ('０'..='９').contains(&c) {
                char::from_u32((c as u32) - ('０' as u32) + ('0' as u32)).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

pub fn normalize_japan_mobile_phone(input: &str) -> AppResult<String> {
    let half = to_half_width_digits(input);
    let cleaned: String = half
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '-' | '－' | 'ー' | '‐' | '\u{2011}' | '‒' | '–' | '—' | '―' | '−'
                )
        })
        .collect();
    if cleaned.len() != 11 || !cleaned.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::Validation(
            "携帯電話番号は 11 桁の数字（070/080/090）で指定してください".to_string(),
        ));
    }
    if !(cleaned.starts_with("070") || cleaned.starts_with("080") || cleaned.starts_with("090")) {
        return Err(AppError::Validation(
            "携帯電話番号は 070 / 080 / 090 から始まる番号を指定してください".to_string(),
        ));
    }
    Ok(cleaned)
}

pub fn normalize_six_digit_code(label: &str, input: &str) -> AppResult<String> {
    let half = to_half_width_digits(input);
    let cleaned: String = half.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.len() != 6 || !cleaned.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::Validation(format!(
            "{label} は 6 桁の数字で指定してください"
        )));
    }
    Ok(cleaned)
}

pub fn validate_notification_limit(limit: u32) -> AppResult<u32> {
    if !(1..=100).contains(&limit) {
        return Err(AppError::Validation(
            "limit は 1〜100 の整数で指定してください".to_string(),
        ));
    }
    Ok(limit)
}

pub fn validate_notification_ids(ids: &[String]) -> AppResult<Vec<String>> {
    if ids.is_empty() || ids.len() > 100 {
        return Err(AppError::Validation(
            "通知 ID は 1〜100 件で指定してください".to_string(),
        ));
    }
    ids.iter()
        .map(|id| validate_uuid("notification_id", id))
        .collect()
}

pub fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        let is_unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn build_questions_path(
    tab: Option<&str>,
    subcategory: Option<&str>,
    sort: Option<&str>,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> AppResult<String> {
    let tab = validate_question_tab(tab.unwrap_or(DEFAULT_QUESTION_TAB))?;
    let mut params = vec![format!("tab={}", encode_uri_component(&tab))];
    if let Some(sub) = subcategory {
        let trimmed = sub.trim();
        if !trimmed.is_empty() {
            let sub = validate_question_subcategory(trimmed)?;
            params.push(format!("subcategory={}", encode_uri_component(&sub)));
        }
    }
    if let Some(sort) = sort {
        let valid = validate_question_sort(sort)?;
        if valid != DEFAULT_QUESTION_SORT {
            params.push(format!("sort={}", encode_uri_component(&valid)));
        }
    }
    if let Some(cur) = cursor {
        let trimmed = cur.trim();
        if !trimmed.is_empty() {
            params.push(format!("cursor={}", encode_uri_component(trimmed)));
        }
    }
    if let Some(limit) = limit {
        let limit = validate_question_limit(limit)?;
        params.push(format!("limit={limit}"));
    }
    Ok(format!("/api/questions?{}", params.join("&")))
}

pub fn build_question_history_path(id: &str, range: Option<&str>) -> AppResult<String> {
    let id = validate_uuid("question_id", id)?;
    let range = match range {
        Some(r) => validate_question_history_range(r)?,
        None => "1d".to_string(),
    };
    Ok(format!(
        "/api/questions/{id}/history?range={}",
        encode_uri_component(&range)
    ))
}

pub fn build_notifications_path(limit: Option<u32>, before: Option<&str>) -> AppResult<String> {
    let mut params = Vec::new();
    if let Some(limit) = limit {
        let valid = validate_notification_limit(limit)?;
        params.push(format!("limit={valid}"));
    }
    if let Some(before) = before {
        let trimmed = before.trim();
        if !trimmed.is_empty() {
            let valid_before = validate_uuid("before", trimmed)?;
            params.push(format!("before={}", encode_uri_component(&valid_before)));
        }
    }
    if params.is_empty() {
        Ok("/api/notifications".to_string())
    } else {
        Ok(format!("/api/notifications?{}", params.join("&")))
    }
}

/// Parse a raw Cookie header string (e.g. `Cookie: a=1; b=2` or `a=1; b=2`) into a map.
pub fn parse_cookie_header_input(raw: &str) -> AppResult<BTreeMap<String, String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("Cookie 文字列が空です".to_string()));
    }
    if trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(AppError::Validation(
            "Cookie 文字列に改行を含めることはできません".to_string(),
        ));
    }
    let body = trimmed
        .strip_prefix("Cookie:")
        .or_else(|| trimmed.strip_prefix("cookie:"))
        .unwrap_or(trimmed)
        .trim();

    let mut map = BTreeMap::new();
    for pair in body.split(';') {
        let item = pair.trim();
        if item.is_empty() {
            continue;
        }
        let Some((name, val)) = item.split_once('=') else {
            return Err(AppError::Validation(
                "Cookie は `name=value`（複数の場合は `; ` 区切り）の形式で指定してください"
                    .to_string(),
            ));
        };
        let k = name.trim();
        let v = val.trim();
        if k.is_empty() || k.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(AppError::Validation("Cookie 名が不正です".to_string()));
        }
        if v.chars().any(|c| c.is_control()) {
            return Err(AppError::Validation(
                "Cookie 値に制御文字が含まれています".to_string(),
            ));
        }
        map.insert(k.to_string(), v.to_string());
    }
    if map.is_empty() {
        return Err(AppError::Validation(
            "有効な Cookie ペアが見つかりませんでした".to_string(),
        ));
    }
    Ok(map)
}

/// Apply one `Set-Cookie` header value into an existing cookie map.
/// Deletes the cookie when `Max-Age=0` or value is empty.
pub fn apply_set_cookie(jar: &mut BTreeMap<String, String>, set_cookie: &str) -> bool {
    let mut parts = set_cookie.split(';');
    let Some(first) = parts.next() else {
        return false;
    };
    let Some((raw_name, raw_val)) = first.split_once('=') else {
        return false;
    };
    let name = raw_name.trim();
    let value = raw_val.trim();
    if name.is_empty() {
        return false;
    }

    let mut expired = value.is_empty();
    for attr in parts {
        let attr = attr.trim();
        if let Some((ak, av)) = attr.split_once('=') {
            if ak.trim().eq_ignore_ascii_case("max-age") {
                if let Ok(n) = av.trim().parse::<i64>() {
                    if n <= 0 {
                        expired = true;
                    }
                }
            }
        }
    }

    if expired {
        jar.remove(name);
    } else {
        jar.insert(name.to_string(), value.to_string());
    }
    true
}

pub fn format_cookie_header(jar: &BTreeMap<String, String>) -> Option<String> {
    if jar.is_empty() {
        return None;
    }
    let joined = jar
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_normalization_handles_fullwidth_and_hyphens() {
        assert_eq!(
            normalize_japan_mobile_phone("０９０－１２３４－５６７８").unwrap(),
            "09012345678"
        );
        assert!(normalize_japan_mobile_phone("03-1234-5678").is_err());
        assert!(normalize_japan_mobile_phone("0901234567").is_err());
    }

    #[test]
    fn currency_normalization_accepts_new_plural_and_maps_old_singular() {
        assert_eq!(validate_currency("coins").unwrap(), "coins");
        assert_eq!(validate_currency("points").unwrap(), "points");
        assert_eq!(validate_currency("coin").unwrap(), "points");
        assert_eq!(validate_currency("point").unwrap(), "coins");
        assert!(validate_currency("yen").is_err());
    }

    #[test]
    fn referral_code_requires_eight_alphanumeric_chars() {
        assert_eq!(validate_referral_code("abcd1234").unwrap(), "ABCD1234");
        assert!(validate_referral_code("abcd123").is_err());
        assert!(validate_referral_code("abcd-123").is_err());
    }

    #[test]
    fn cookie_parse_and_set_cookie_merge() {
        let mut jar = parse_cookie_header_input("Cookie: a=1; b=2").unwrap();
        assert_eq!(jar.get("a").map(String::as_str), Some("1"));
        assert_eq!(jar.get("b").map(String::as_str), Some("2"));

        assert!(apply_set_cookie(&mut jar, "c=3; Path=/; HttpOnly; Secure"));
        assert!(apply_set_cookie(&mut jar, "a=; Max-Age=0; Path=/"));
        assert!(!jar.contains_key("a"));
        assert_eq!(format_cookie_header(&jar).as_deref(), Some("b=2; c=3"));
    }

    #[test]
    fn cookie_rejects_crlf() {
        assert!(parse_cookie_header_input("a=1\r\nX-Injected: 1").is_err());
    }

    #[test]
    fn questions_path_uses_new_tab_subcategory_sort_cursor_limit() {
        let p = build_questions_path(None, None, None, None, None).unwrap();
        assert_eq!(p, "/api/questions?tab=recommended");
        let p2 = build_questions_path(
            Some("baseball"),
            Some("npb"),
            Some("volume"),
            Some("abc+1"),
            Some(20),
        )
        .unwrap();
        assert_eq!(
            p2,
            "/api/questions?tab=baseball&subcategory=npb&sort=volume&cursor=abc%2B1&limit=20"
        );
        let p3 = build_questions_path(Some("new"), None, Some("recommended"), None, None).unwrap();
        assert_eq!(p3, "/api/questions?tab=new");
        assert!(build_questions_path(None, None, Some("invalid"), None, None).is_err());
    }

    #[test]
    fn question_history_and_notifications_paths() {
        let id = "11111111-1111-4111-8111-111111111111";
        assert_eq!(
            build_question_history_path(id, Some("1w")).unwrap(),
            format!("/api/questions/{id}/history?range=1w")
        );
        assert!(build_question_history_path(id, Some("2d")).is_err());
        assert!(build_question_history_path("not-a-uuid", None).is_err());

        assert_eq!(
            build_notifications_path(Some(20), None).unwrap(),
            "/api/notifications?limit=20"
        );
        assert_eq!(
            build_notifications_path(None, Some(id)).unwrap(),
            format!("/api/notifications?before={id}")
        );
        assert!(build_notifications_path(None, Some("bad")).is_err());
    }

    #[test]
    fn api_version_validation_accepts_positive_integers_only() {
        assert_eq!(validate_api_version("6").unwrap(), "6");
        assert_eq!(validate_api_version(" 12 ").unwrap(), "12");
        assert!(validate_api_version("").is_err());
        assert!(validate_api_version("0").is_err());
        assert!(validate_api_version("-1").is_err());
        assert!(validate_api_version("6\r\nX-Test: 1").is_err());
        assert!(validate_api_version("abcd").is_err());
    }
}
