//! プロキシ設定の解決。
//!
//! HTTPS_PROXY / https_proxy / HTTP_PROXY / http_proxy / ALL_PROXY / all_proxy / NO_PROXY / no_proxy
//! を読み、対象 URL に対して使うプロキシを決める。
//!
//! 方針:
//! - 変数が未設定なら直接接続する。
//! - 対象が https なら HTTPS_PROXY 系を、http なら HTTP_PROXY 系を優先し、ALL_PROXY を共通の控えとする。
//! - NO_PROXY に一致するホストは直接接続する。
//! - 選んだ値がパースできないときは直接接続へフォールバックする（別の変数へは切り替えない）。
//! - 資格情報を含む値は出力しない。呼び出し側へは「認証付きか」だけを渡す。

/// 対象 URL に使うプロキシの決定結果。
#[derive(Debug, Clone, Default)]
pub struct ProxyDecision {
    /// 実際に使うプロキシ。None なら直接接続。
    pub proxy: Option<ureq::Proxy>,
    /// 値を提供した環境変数名。値そのものは保持しない。
    pub source: Option<&'static str>,
    /// プロキシ URL に資格情報が含まれていたか。
    pub uses_authentication: bool,
    /// NO_PROXY に一致して直接接続へ倒したか。
    pub bypassed_by_no_proxy: bool,
    /// 値は設定されていたがパースに失敗し、直接接続へ倒したか。
    pub parse_failed: bool,
}

impl ProxyDecision {
    pub fn is_direct(&self) -> bool {
        self.proxy.is_none()
    }
}

const HTTPS_ORDER: &[&str] = &[
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "HTTP_PROXY",
    "http_proxy",
];
const HTTP_ORDER: &[&str] = &["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"];

/// 実環境の環境変数から解決する。
pub fn from_env(target_url: &str) -> ProxyDecision {
    let lookup = |name: &str| std::env::var(name).ok();
    resolve(target_url, lookup)
}

/// 環境変数の取得方法を差し替えられる形の解決処理。
pub fn resolve<F>(target_url: &str, lookup: F) -> ProxyDecision
where
    F: Fn(&str) -> Option<String>,
{
    let Some(target) = parse_target(target_url) else {
        return ProxyDecision::default();
    };

    if let Some(no_proxy) = first_value(&lookup, &["NO_PROXY", "no_proxy"]) {
        if no_proxy_matches(&no_proxy, &target.host, target.port) {
            return ProxyDecision {
                bypassed_by_no_proxy: true,
                ..ProxyDecision::default()
            };
        }
    }

    let order = if target.is_https {
        HTTPS_ORDER
    } else {
        HTTP_ORDER
    };

    let Some((name, raw)) = order
        .iter()
        .find_map(|name| lookup(name).map(|v| (*name, v)))
        .map(|(name, v)| (name, v.trim().to_string()))
        .filter(|(_, v)| !v.is_empty())
    else {
        return ProxyDecision::default();
    };

    let uses_authentication = has_credentials(&raw);

    match ureq::Proxy::new(&raw) {
        Ok(proxy) => ProxyDecision {
            proxy: Some(proxy),
            source: Some(name),
            uses_authentication,
            ..ProxyDecision::default()
        },
        Err(_) => ProxyDecision {
            source: Some(name),
            parse_failed: true,
            ..ProxyDecision::default()
        },
    }
}

fn first_value<F>(lookup: &F, names: &[&str]) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    names
        .iter()
        .find_map(|n| lookup(n))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn has_credentials(raw: &str) -> bool {
    match raw.split_once("://") {
        Some((_, rest)) => rest.contains('@'),
        None => raw.contains('@'),
    }
}

struct Target {
    host: String,
    port: u16,
    is_https: bool,
}

/// `scheme://[userinfo@]host[:port][/path]` からホストとポートを取り出す。
fn parse_target(url: &str) -> Option<Target> {
    let (scheme, rest) = url.split_once("://")?;
    let is_https = scheme.eq_ignore_ascii_case("https");
    let is_http = scheme.eq_ignore_ascii_case("http");
    if !is_https && !is_http {
        return None;
    }

    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    if host_port.is_empty() {
        return None;
    }

    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse::<u16>().ok()?,
            None => default_port(is_https),
        };
        (host.to_string(), port)
    } else {
        match host_port.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
                (h.to_string(), p.parse::<u16>().ok()?)
            }
            _ => (host_port.to_string(), default_port(is_https)),
        }
    };

    if host.is_empty() {
        return None;
    }

    Some(Target {
        host: host.to_ascii_lowercase(),
        port,
        is_https,
    })
}

fn default_port(is_https: bool) -> u16 {
    if is_https {
        443
    } else {
        80
    }
}

/// NO_PROXY の一致判定。
///
/// 対応する書式: `*`、`host`、`.domain`、`*.domain`、`domain`（接尾辞一致）、`host:port`。
/// 区切りはカンマ・セミコロン・空白。大文字小文字は区別しない。
pub fn no_proxy_matches(list: &str, host: &str, port: u16) -> bool {
    let host = host.trim().to_ascii_lowercase();
    for raw in list.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        if entry == "*" {
            return true;
        }

        let lowered = entry.to_ascii_lowercase();
        let lowered = lowered.split("://").last().unwrap_or(&lowered);
        let lowered = lowered.trim_end_matches('/');

        if let Some((eh, ep)) = lowered.rsplit_once(':') {
            if !eh.is_empty()
                && !eh.contains(':')
                && !ep.is_empty()
                && ep.chars().all(|c| c.is_ascii_digit())
            {
                if let Ok(ep) = ep.parse::<u16>() {
                    if ep == port && (eh == host || domain_suffix(eh, &host)) {
                        return true;
                    }
                }
                continue;
            }
        }

        let domain = lowered.trim_start_matches('*').trim_start_matches('.');
        if domain.is_empty() {
            continue;
        }
        if domain == host || domain_suffix(domain, &host) {
            return true;
        }
    }
    false
}

/// `host` が `suffix` 自身の下位ドメインか。境界のドットを要求する。
fn domain_suffix(suffix: &str, host: &str) -> bool {
    if suffix.is_empty() || host.len() <= suffix.len() {
        return false;
    }
    if !host.ends_with(suffix) {
        return false;
    }
    host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn resolver(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name: &str| map.get(name).cloned()
    }

    #[test]
    fn no_vars_means_direct() {
        let d = resolve("https://mirapoi.jp/api/config", resolver(&[]));
        assert!(d.is_direct());
        assert_eq!(d.source, None);
    }

    #[test]
    fn empty_value_is_treated_as_unset() {
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[("HTTPS_PROXY", "  ")]),
        );
        assert!(d.is_direct());
    }

    #[test]
    fn https_prefers_https_proxy_then_all_proxy() {
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[
                ("HTTPS_PROXY", "http://proxy.local:8080"),
                ("ALL_PROXY", "http://fallback.local:3128"),
            ]),
        );
        assert_eq!(d.source, Some("HTTPS_PROXY"));

        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[("ALL_PROXY", "http://fallback.local:3128")]),
        );
        assert_eq!(d.source, Some("ALL_PROXY"));
    }

    #[test]
    fn lowercase_variants_are_accepted() {
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[("https_proxy", "http://proxy.local:8080")]),
        );
        assert_eq!(d.source, Some("https_proxy"));
    }

    #[test]
    fn http_target_prefers_http_proxy() {
        let d = resolve(
            "http://127.0.0.1:9000/api/config",
            resolver(&[
                ("HTTPS_PROXY", "http://unused.local:8080"),
                ("HTTP_PROXY", "http://proxy.local:8080"),
            ]),
        );
        assert_eq!(d.source, Some("HTTP_PROXY"));
    }

    #[test]
    fn credentials_are_detected_but_not_exposed() {
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[("HTTPS_PROXY", "http://user:secret@proxy.local:8080")]),
        );
        assert!(d.proxy.is_some());
        assert!(d.uses_authentication);
        // Debug 表現にも値が入らないこと
        let dbg = format!("{:?}", d.source);
        assert!(!dbg.contains("secret"));
    }

    #[test]
    fn parse_failure_falls_back_to_direct() {
        // ureq が扱えるのは http / socks 系のみ。https:// のプロキシ URL はパースできない。
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[("HTTPS_PROXY", "https://proxy.local:8080")]),
        );
        assert!(d.is_direct());
        assert!(d.parse_failed);
        assert_eq!(d.source, Some("HTTPS_PROXY"));
    }

    #[test]
    fn no_proxy_bypasses_matching_host() {
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[
                ("HTTPS_PROXY", "http://proxy.local:8080"),
                ("NO_PROXY", "mirapoi.jp"),
            ]),
        );
        assert!(d.is_direct());
        assert!(d.bypassed_by_no_proxy);
    }

    #[test]
    fn no_proxy_does_not_bypass_other_host() {
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[
                ("HTTPS_PROXY", "http://proxy.local:8080"),
                ("NO_PROXY", "example.com"),
            ]),
        );
        assert!(!d.is_direct());
    }

    #[test]
    fn no_proxy_wildcard_bypasses_everything() {
        let d = resolve(
            "https://mirapoi.jp/api/config",
            resolver(&[
                ("HTTPS_PROXY", "http://proxy.local:8080"),
                ("NO_PROXY", "*"),
            ]),
        );
        assert!(d.is_direct());
        assert!(d.bypassed_by_no_proxy);
    }

    #[test]
    fn no_proxy_matching_rules() {
        assert!(no_proxy_matches("mirapoi.jp", "mirapoi.jp", 443));
        assert!(no_proxy_matches(".mirapoi.jp", "www.mirapoi.jp", 443));
        assert!(no_proxy_matches("*.mirapoi.jp", "a.b.mirapoi.jp", 443));
        assert!(no_proxy_matches("mirapoi.jp:443", "mirapoi.jp", 443));
        assert!(no_proxy_matches("localhost,mirapoi.jp", "mirapoi.jp", 443));
        assert!(no_proxy_matches(
            "  example.com ; mirapoi.jp ",
            "mirapoi.jp",
            443
        ));
        assert!(no_proxy_matches("127.0.0.1", "127.0.0.1", 9000));

        // 部分一致やポート違いは一致しない
        assert!(!no_proxy_matches("rapoi.jp", "mirapoi.jp", 443));
        assert!(!no_proxy_matches("mirapoi.jp:8080", "mirapoi.jp", 443));
        assert!(!no_proxy_matches("example.com", "mirapoi.jp", 443));
    }

    #[test]
    fn target_parsing_handles_ports_and_ipv6() {
        let t = parse_target("https://mirapoi.jp/api/questions").unwrap();
        assert_eq!(t.host, "mirapoi.jp");
        assert_eq!(t.port, 443);
        assert!(t.is_https);

        let t = parse_target("http://127.0.0.1:9000/api").unwrap();
        assert_eq!(t.port, 9000);
        assert!(!t.is_https);

        let t = parse_target("http://[::1]:8080/x").unwrap();
        assert_eq!(t.host, "::1");
        assert_eq!(t.port, 8080);
    }
}
