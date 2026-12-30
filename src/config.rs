use crate::wire::{
    validate_api_version, AppError, AppResult, API_VERSION, DEFAULT_APP_PLATFORM, DEFAULT_BASE_URL,
    DEFAULT_TIMEOUT_SECS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const ENV_CONFIG: &str = "MIRAPOI_CONFIG";
pub const ENV_STATE: &str = "MIRAPOI_STATE";
pub const ENV_BASE_URL: &str = "MIRAPOI_BASE_URL";
pub const ENV_API_VERSION: &str = "MIRAPOI_API_VERSION";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileConfig {
    pub base_url: Option<String>,
    pub timeout_secs: Option<u64>,
    pub app_platform: Option<String>,
    pub api_version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub config_path: PathBuf,
    pub state_path: PathBuf,
    pub base_url: String,
    pub timeout_secs: u64,
    pub app_platform: String,
    pub api_version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionState {
    #[serde(default)]
    pub cookies: BTreeMap<String, String>,
    pub auth_method: Option<String>,
    pub updated_at_unix: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub state_path_exists: bool,
    pub has_session: bool,
    pub cookie_count: usize,
    pub cookie_names: Vec<String>,
    pub total_value_bytes: usize,
    pub auth_method: Option<String>,
    pub updated_at_unix: Option<u64>,
}

impl SessionState {
    pub fn summary(&self, exists: bool) -> SessionSummary {
        let cookie_names: Vec<String> = self.cookies.keys().cloned().collect();
        let total_value_bytes: usize = self.cookies.values().map(|v| v.len()).sum();
        SessionSummary {
            state_path_exists: exists,
            has_session: !self.cookies.is_empty(),
            cookie_count: self.cookies.len(),
            cookie_names,
            total_value_bytes,
            auth_method: self.auth_method.clone(),
            updated_at_unix: self.updated_at_unix,
        }
    }

    pub fn touch(&mut self, auth_method: &str) {
        self.auth_method = Some(auth_method.to_string());
        self.updated_at_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs());
    }
}

pub fn default_app_dir() -> AppResult<PathBuf> {
    let base = dirs::config_dir().ok_or_else(|| {
        AppError::Config("OS 標準の設定ディレクトリを解決できませんでした".to_string())
    })?;
    Ok(base.join("mirapoi"))
}

pub fn resolve_runtime_config(
    config_override: Option<&Path>,
    state_override: Option<&Path>,
    base_url_override: Option<&str>,
) -> AppResult<RuntimeConfig> {
    let default_dir = default_app_dir()?;

    let config_path = if let Some(p) = config_override {
        p.to_path_buf()
    } else if let Ok(env_p) = std::env::var(ENV_CONFIG) {
        if env_p.trim().is_empty() {
            default_dir.join("config.toml")
        } else {
            PathBuf::from(env_p)
        }
    } else {
        default_dir.join("config.toml")
    };

    let state_path = if let Some(p) = state_override {
        p.to_path_buf()
    } else if let Ok(env_p) = std::env::var(ENV_STATE) {
        if env_p.trim().is_empty() {
            default_dir.join("state.json")
        } else {
            PathBuf::from(env_p)
        }
    } else {
        default_dir.join("state.json")
    };

    let file_cfg = load_file_config(&config_path)?;

    let raw_base = base_url_override
        .map(str::to_string)
        .or_else(|| {
            std::env::var(ENV_BASE_URL)
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .or(file_cfg.base_url)
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());

    let base_url = raw_base.trim().trim_end_matches('/').to_string();
    if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
        return Err(AppError::Config(format!(
            "base_url は http:// または https:// で指定してください: {base_url}"
        )));
    }
    // 平文 HTTP はループバック（テスト・ローカルモック）に限る。
    // セッション Cookie は base_url のオリジンへ送られるため、任意の http:// を許すと
    // 誤設定や環境変数の差し替えで Cookie が平文送信される。
    if base_url.starts_with("http://") && !is_loopback_host(&base_url) {
        return Err(AppError::Config(format!(
            "http:// はループバックのみ許可します。外部ホストは https:// で指定してください: {base_url}"
        )));
    }

    let timeout_secs = file_cfg.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if timeout_secs == 0 || timeout_secs > 300 {
        return Err(AppError::Config(
            "timeout_secs は 1〜300 の範囲で指定してください".to_string(),
        ));
    }

    let app_platform = file_cfg
        .app_platform
        .unwrap_or_else(|| DEFAULT_APP_PLATFORM.to_string());
    let raw_api_version = std::env::var(ENV_API_VERSION)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or(file_cfg.api_version)
        .unwrap_or_else(|| API_VERSION.to_string());
    let api_version = validate_api_version(&raw_api_version).map_err(|e| {
        AppError::Config(format!(
            "api_version の設定が不正です（{ENV_API_VERSION} または config.toml）: {e}"
        ))
    })?;

    Ok(RuntimeConfig {
        config_path,
        state_path,
        base_url,
        timeout_secs,
        app_platform,
        api_version,
    })
}

/// Loopback-only plaintext HTTP check (127.0.0.1, localhost, [::1]).
fn is_loopback_host(base_url: &str) -> bool {
    let after_scheme = match base_url.strip_prefix("http://") {
        Some(rest) => rest,
        None => return false,
    };
    let host_port = after_scheme.split('/').next().unwrap_or("");
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

pub fn load_file_config(path: &Path) -> AppResult<FileConfig> {
    if !path.exists() {
        return Ok(FileConfig::default());
    }
    let raw = fs::read_to_string(path).map_err(|e| {
        AppError::Config(format!(
            "設定ファイルを読めません ({}): {e}",
            path.display()
        ))
    })?;
    toml::from_str(&raw).map_err(|e| AppError::Config(format!("config.toml の構文が不正です: {e}")))
}

pub fn load_state(path: &Path) -> AppResult<(SessionState, bool)> {
    if !path.exists() {
        return Ok((SessionState::default(), false));
    }
    let raw = fs::read_to_string(path).map_err(|e| {
        AppError::Io(format!(
            "状態ファイルを読めません ({}): {e}",
            path.display()
        ))
    })?;
    let state: SessionState = serde_json::from_str(&raw)
        .map_err(|e| AppError::Config(format!("状態ファイルの JSON が破損しています: {e}")))?;
    Ok((state, true))
}

pub fn save_state_atomic(path: &Path, state: &SessionState) -> AppResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| AppError::Io("状態ファイルの親ディレクトリを特定できません".to_string()))?;
    ensure_secure_dir(parent)?;

    let serialized = serde_json::to_string_pretty(state)
        .map_err(|e| AppError::Io(format!("状態のシリアライズに失敗しました: {e}")))?;

    let tmp_name = format!(
        ".{}.tmp.{}.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("state.json"),
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    let tmp_path = parent.join(tmp_name);

    {
        let mut f = create_secure_file(&tmp_path)?;
        f.write_all(serialized.as_bytes())
            .map_err(|e| AppError::Io(format!("一時状態ファイルの書き込みに失敗しました: {e}")))?;
        f.sync_all()
            .map_err(|e| AppError::Io(format!("一時状態ファイルの同期に失敗しました: {e}")))?;
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::Io(format!(
            "状態ファイルの置換に失敗しました ({}): {e}",
            path.display()
        )));
    }

    // rename はモードを引き継がない場合があるため、置換後にも 0600 を明示する。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| AppError::Io(format!("状態ファイルの権限設定に失敗しました: {e}")))?;
    }
    Ok(())
}

pub fn remove_state(path: &Path) -> AppResult<bool> {
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(path)
        .map_err(|e| AppError::Io(format!("状態ファイルの削除に失敗しました: {e}")))?;
    Ok(true)
}

fn ensure_secure_dir(dir: &Path) -> AppResult<()> {
    fs::create_dir_all(dir).map_err(|e| {
        AppError::Io(format!(
            "ディレクトリを作成できません ({}): {e}",
            dir.display()
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| AppError::Io(format!("ディレクトリ権限の設定に失敗しました: {e}")))?;
    }
    Ok(())
}

fn create_secure_file(path: &Path) -> AppResult<fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| AppError::Io(format!("一時ファイルを作成できません: {e}")))
    }
    #[cfg(not(unix))]
    {
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)
            .map_err(|e| AppError::Io(format!("一時ファイルを作成できません: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn state_save_load_remove_and_summary_redacts_values() {
        let tmp = TempDir::new().unwrap();
        let state_file = tmp.path().join("nested").join("state.json");

        let mut st = SessionState::default();
        st.cookies.insert(
            "better-auth.session_token".to_string(),
            "super-secret-value-123".to_string(),
        );
        st.touch("cookie-import");

        save_state_atomic(&state_file, &st).unwrap();
        let (loaded, exists) = load_state(&state_file).unwrap();
        assert!(exists);
        assert_eq!(loaded.cookies.len(), 1);

        let summary = loaded.summary(exists);
        let summary_json = serde_json::to_string(&summary).unwrap();
        assert!(!summary_json.contains("super-secret"));
        assert!(summary_json.contains("better-auth.session_token"));
        assert_eq!(summary.total_value_bytes, "super-secret-value-123".len());

        assert!(remove_state(&state_file).unwrap());
        assert!(!remove_state(&state_file).unwrap());
    }

    #[test]
    fn resolve_config_respects_toml_and_override() {
        let tmp = TempDir::new().unwrap();
        let cfg_file = tmp.path().join("config.toml");
        let st_file = tmp.path().join("state.json");
        fs::write(
            &cfg_file,
            "base_url = \"http://127.0.0.1:9999/\"\ntimeout_secs = 12\napi_version = \"7\"\n",
        )
        .unwrap();

        let rt = resolve_runtime_config(Some(&cfg_file), Some(&st_file), None).unwrap();
        assert_eq!(rt.base_url, "http://127.0.0.1:9999");
        assert_eq!(rt.timeout_secs, 12);
        assert_eq!(rt.api_version, "7");

        let rt2 = resolve_runtime_config(
            Some(&cfg_file),
            Some(&st_file),
            Some("https://example.invalid/"),
        )
        .unwrap();
        assert_eq!(rt2.base_url, "https://example.invalid");
    }

    #[test]
    fn plain_http_is_allowed_only_for_loopback() {
        let tmp = TempDir::new().unwrap();
        let cfg_file = tmp.path().join("config.toml");
        let st_file = tmp.path().join("state.json");

        for ok in [
            "http://127.0.0.1:9000",
            "http://localhost:8080",
            "http://[::1]:9000",
        ] {
            assert!(
                resolve_runtime_config(Some(&cfg_file), Some(&st_file), Some(ok)).is_ok(),
                "loopback should be allowed: {ok}"
            );
        }

        for bad in [
            "http://example.com",
            "http://10.0.0.1:8080",
            "http://127.0.0.1.evil.example",
        ] {
            assert!(
                resolve_runtime_config(Some(&cfg_file), Some(&st_file), Some(bad)).is_err(),
                "non-loopback plaintext http must be rejected: {bad}"
            );
        }

        assert!(resolve_runtime_config(
            Some(&cfg_file),
            Some(&st_file),
            Some("https://mirapoi.jp")
        )
        .is_ok());
    }
}
