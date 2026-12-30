use crate::wire::{
    apply_set_cookie, format_cookie_header, AppError, AppResult, APP_PLATFORM_HEADER,
    EXPO_ORIGIN_HEADER,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Patch,
    Delete,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    pub fn is_mutating(self) -> bool {
        !matches!(self, Self::Get)
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub json: Option<Value>,
    pub raw_text: String,
    pub set_cookies: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct HttpTransport {
    base_url: String,
    timeout: Duration,
    app_platform: String,
    expo_origin: String,
    proxy: Option<ureq::Proxy>,
}

impl HttpTransport {
    pub fn new(
        base_url: String,
        timeout_secs: u64,
        app_platform: String,
        expo_origin: String,
    ) -> Self {
        // 環境変数からプロキシを解決する。未設定・NO_PROXY 一致・パース失敗は直接接続。
        let proxy = crate::proxy::from_env(&base_url).proxy;
        Self {
            base_url,
            timeout: Duration::from_secs(timeout_secs),
            app_platform,
            expo_origin,
            proxy,
        }
    }

    fn build_agent(&self) -> ureq::Agent {
        let mut builder = ureq::AgentBuilder::new()
            .timeout_connect(self.timeout)
            .timeout_read(self.timeout)
            .timeout_write(self.timeout)
            .timeout(self.timeout)
            .redirects(0)
            // 自動の環境変数読み取りは止め、NO_PROXY を含めた解決結果だけを使う。
            .try_proxy_from_env(false);
        if let Some(proxy) = &self.proxy {
            builder = builder.proxy(proxy.clone());
        }
        builder.build()
    }

    /// Sends one HTTP request without automatic retries.
    /// Separates pre-send transport failures (`NotSentRetryable`) from
    /// post-send/ambiguous failures on mutating requests (`OutcomeUnknownDoNotRetry`).
    pub fn send_raw(
        &self,
        method: HttpMethod,
        path: &str,
        body: Option<&Value>,
        cookies: Option<&BTreeMap<String, String>>,
        is_auth_route: bool,
    ) -> AppResult<HttpResponse> {
        let url = format!("{}{}", self.base_url, path);
        let agent = self.build_agent();
        let mut req = agent
            .request(method.as_str(), &url)
            .set("Accept", "application/json")
            .set(APP_PLATFORM_HEADER, &self.app_platform)
            .set(crate::wire::API_VERSION_HEADER, crate::wire::API_VERSION)
            .set(
                "User-Agent",
                concat!("mirapoi-cli/", env!("CARGO_PKG_VERSION")),
            );

        if is_auth_route {
            req = req.set(EXPO_ORIGIN_HEADER, &self.expo_origin);
        }

        // お題系 API はネイティブ要求に対して版数ヘッダを要求する。
        // 付与対象を path で限定し、他エンドポイントの挙動を変えない。
        if crate::wire::is_question_route(path) {
            req = req.set(
                crate::wire::QUESTION_API_VERSION_HEADER,
                crate::wire::QUESTION_API_VERSION,
            );
        }

        if let Some(jar) = cookies {
            if let Some(cookie_hdr) = format_cookie_header(jar) {
                req = req.set("Cookie", &cookie_hdr);
            }
        }

        let response = if let Some(val) = body {
            let payload = serde_json::to_string(val)
                .map_err(|e| AppError::Validation(format!("JSON エンコード失敗: {e}")))?;
            req = req.set("Content-Type", "application/json");
            req.send_string(&payload)
        } else {
            req.call()
        };

        let resp = match response {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(classify_transport_error(method, t));
            }
        };

        let status = resp.status();
        let content_type = resp.content_type().to_string();
        let set_cookies: Vec<String> = resp
            .all("set-cookie")
            .into_iter()
            .map(str::to_string)
            .collect();

        // Cap body reading at 8 MiB to prevent unbounded memory consumption.
        let mut buf = Vec::new();
        let mut limited = resp.into_reader().take(8 * 1024 * 1024 + 1);
        if let Err(e) = limited.read_to_end(&mut buf) {
            if method.is_mutating() {
                return Err(AppError::OutcomeUnknownDoNotRetry(format!(
                    "応答本文の読み取り中に通信が中断しました ({}): {e}",
                    method.as_str()
                )));
            } else {
                return Err(AppError::NotSentRetryable(format!(
                    "GET 応答本文の読み取り中に通信が中断しました: {e}"
                )));
            }
        }
        if buf.len() > 8 * 1024 * 1024 {
            return Err(AppError::Api {
                status,
                message: "応答サイズが上限 (8 MiB) を超えました".to_string(),
                body: None,
            });
        }

        let raw_text = String::from_utf8_lossy(&buf).into_owned();
        let json = if raw_text.trim().is_empty() {
            None
        } else {
            serde_json::from_str::<Value>(&raw_text).ok()
        };

        Ok(HttpResponse {
            status,
            content_type,
            json,
            raw_text,
            set_cookies,
        })
    }

    pub fn request_json(
        &self,
        method: HttpMethod,
        path: &str,
        body: Option<&Value>,
        cookies: Option<&mut BTreeMap<String, String>>,
        is_auth_route: bool,
    ) -> AppResult<Value> {
        let resp = self.send_raw(method, path, body, cookies.as_deref(), is_auth_route)?;

        if let Some(jar) = cookies {
            for sc in &resp.set_cookies {
                apply_set_cookie(jar, sc);
            }
        }

        // 406 はこのアプリのサーバーでは「そのパスは JSON API として提供されていない」を意味する。
        // 実測で、存在しないダミーパス（/api/__probe_nonexistent_route__）と
        // 消えた /api/onboarding* が同一の 406 応答を返すことを確認済み。
        // 認証切れ（401）と混同させないため、専用の分類で返す。
        if resp.status == 406 || resp.content_type.contains("text/html") {
            let msg = extract_message(&resp).unwrap_or_else(|| {
                "JSON API ではなく HTML/非対応ルート応答を受信しました".to_string()
            });
            let hint_had_html = resp.content_type.contains("text/html");
            let mut hints = vec![
                format!("対象エンドポイント: {} {}", method.as_str(), path),
                "このパスは現在 JSON API として提供されていません（認証切れではありません）"
                    .to_string(),
            ];
            if hint_had_html {
                hints.push(
                    "HTML ページとしてのみ存在するルートに JSON 要求を送った可能性があります"
                        .to_string(),
                );
            }
            hints.push("サーバー応答全文は response フィールドに含まれます".to_string());
            return Err(AppError::JsonRouteUnavailable {
                status: resp.status,
                message: msg,
                endpoint: format!("{} {}", method.as_str(), path),
                body: resp.json,
                hints,
            });
        }

        if resp.status == 401 {
            let msg = extract_message(&resp)
                .unwrap_or_else(|| "認証が必要です（セッション未設定または期限切れ）".to_string());
            return Err(AppError::AuthRejected {
                status: resp.status,
                message: msg,
            });
        }

        if resp.status == 426 {
            let msg = extract_message(&resp)
                .unwrap_or_else(|| "サーバーがクライアント仕様の更新を要求しています".to_string());
            let mut hints = vec![
                format!("対象エンドポイント: {} {}", method.as_str(), path),
                "サーバー応答全文は response フィールドに含まれます".to_string(),
            ];
            hints.push(format!(
                "全 API は {}: {} を要求します（CLI は送信済み。このメッセージが出る場合はサーバー側の版数期待値が更新されています）",
                crate::wire::API_VERSION_HEADER,
                crate::wire::API_VERSION
            ));
            if crate::wire::is_question_route(path) {
                hints.push(format!(
                    "お題系 API は {}: {} も送信済みです",
                    crate::wire::QUESTION_API_VERSION_HEADER,
                    crate::wire::QUESTION_API_VERSION
                ));
            }
            hints.push("認証ではなく版数ゲートです".to_string());
            hints.push(
                "アプリ本体を最新版に更新するか、同梱のアプリ内ブラウザから開き直してください"
                    .to_string(),
            );
            return Err(AppError::UpgradeRequired {
                status: resp.status,
                message: msg,
                endpoint: format!("{} {}", method.as_str(), path),
                body: resp.json,
                hints,
            });
        }

        if !(200..300).contains(&resp.status) {
            let msg =
                extract_message(&resp).unwrap_or_else(|| format!("HTTP {} エラー", resp.status));
            return Err(AppError::Api {
                status: resp.status,
                message: msg,
                body: resp.json,
            });
        }

        match resp.json {
            Some(v) => Ok(v),
            None => {
                if resp.raw_text.trim().is_empty() {
                    Ok(serde_json::json!({"ok": true, "status": resp.status}))
                } else {
                    Err(AppError::RouteMismatch {
                        status: resp.status,
                        message: "2xx 応答ですが JSON として解釈できませんでした".to_string(),
                    })
                }
            }
        }
    }
}

fn extract_message(resp: &HttpResponse) -> Option<String> {
    if let Some(v) = &resp.json {
        if let Some(m) = v.get("message").and_then(Value::as_str) {
            return Some(m.to_string());
        }
        if let Some(m) = v.get("error").and_then(Value::as_str) {
            return Some(m.to_string());
        }
    }
    None
}

fn classify_transport_error(method: HttpMethod, err: ureq::Transport) -> AppError {
    use ureq::ErrorKind;
    let detail = err.to_string();
    match err.kind() {
        ErrorKind::Dns
        | ErrorKind::ConnectionFailed
        | ErrorKind::ProxyConnect
        | ErrorKind::InvalidUrl
        | ErrorKind::UnknownScheme
        | ErrorKind::InsecureRequestHttpsOnly => {
            AppError::NotSentRetryable(format!("接続確立前に失敗しました: {detail}"))
        }
        ErrorKind::Io
        | ErrorKind::TooManyRedirects
        | ErrorKind::BadStatus
        | ErrorKind::BadHeader => {
            if method.is_mutating() {
                AppError::OutcomeUnknownDoNotRetry(format!(
                    "{} 送信後に応答を確認できませんでした（サーバー状態を確認してください）: {detail}",
                    method.as_str()
                ))
            } else {
                AppError::NotSentRetryable(format!("通信エラー: {detail}"))
            }
        }
        _ => {
            if method.is_mutating() {
                AppError::OutcomeUnknownDoNotRetry(format!(
                    "{} の完了状態が不明です: {detail}",
                    method.as_str()
                ))
            } else {
                AppError::NotSentRetryable(format!("通信エラー: {detail}"))
            }
        }
    }
}
