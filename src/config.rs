//! Configuration and state-file locations.
//!
//! Resolution order is identical for both files:
//! 1. explicit `--config` / `--state`
//! 2. `MIRAIMA_CONFIG` / `MIRAIMA_STATE`
//! 3. the OS standard config directory:
//!    * Windows `%APPDATA%\miraima\`
//!    * macOS `~/Library/Application Support/miraima/`
//!    * Linux `$XDG_CONFIG_HOME/miraima/` (fallback `~/.config/miraima/`)

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const PRODUCT: &str = "miraima";
pub const CONFIG_FILE: &str = "config.toml";
pub const STATE_FILE: &str = "session.json";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Config {
    /// Base URL of the reconstructed service.
    pub base_url: String,
    /// Per-request timeout in seconds (must stay finite).
    pub timeout_secs: u64,
    /// Default language query value accepted by the service (`en` is the only
    /// value the service accepts; an unset value selects the Japanese labels).
    pub lang: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base_url: crate::wire::BASE_URL.to_string(),
            timeout_secs: 20,
            lang: None,
        }
    }
}

/// OS standard config directory for this product.
pub fn default_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join(PRODUCT);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library/Application Support")
                .join(PRODUCT);
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join(PRODUCT);
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config").join(PRODUCT);
        }
    }
    PathBuf::from(".").join(PRODUCT)
}

fn resolve(explicit: Option<&Path>, env_key: &str, filename: &str) -> (PathBuf, &'static str) {
    if let Some(p) = explicit {
        return (p.to_path_buf(), "flag");
    }
    if let Some(v) = std::env::var_os(env_key) {
        if !v.is_empty() {
            return (PathBuf::from(v), "env");
        }
    }
    (default_dir().join(filename), "default")
}

pub fn config_path(explicit: Option<&Path>) -> (PathBuf, &'static str) {
    resolve(explicit, "MIRAIMA_CONFIG", CONFIG_FILE)
}

pub fn state_path(explicit: Option<&Path>) -> (PathBuf, &'static str) {
    resolve(explicit, "MIRAIMA_STATE", STATE_FILE)
}

impl Config {
    /// Load the config file. A missing file yields defaults and `exists=false`;
    /// a malformed file is a hard error so a typo never silently changes behavior.
    pub fn load(path: &Path) -> Result<(Config, bool), String> {
        match fs::read_to_string(path) {
            Ok(text) => {
                let cfg: Config =
                    toml::from_str(&text).map_err(|e| format!("config parse failed: {e}"))?;
                if cfg.base_url.trim().is_empty() {
                    return Err("config parse failed: base_url is empty".to_string());
                }
                Ok((cfg, true))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((Config::default(), false)),
            Err(e) => Err(format!("config read failed: {e}")),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
            restrict_dir(parent);
        }
        let text =
            toml::to_string_pretty(self).map_err(|e| format!("config encode failed: {e}"))?;
        atomic_write(path, text.as_bytes()).map_err(|e| format!("config write failed: {e}"))
    }
}

/// Atomic replace: a partially written state file must never be observable.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    // Creating the directory also restricts it, so a session written before a
    // config file exists still lands in a 0700 directory on Unix.
    if !parent.as_os_str().is_empty() && !parent.exists() {
        fs::create_dir_all(parent)?;
        restrict_dir(parent);
    }
    let tmp = parent.join(format!(
        ".{}.tmp{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp"),
        std::process::id()
    ));
    fs::write(&tmp, bytes)?;
    restrict_file(&tmp);
    fs::rename(&tmp, path)?;
    restrict_file(path);
    Ok(())
}

#[cfg(unix)]
fn restrict_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
#[allow(dead_code)]
fn restrict_file(_path: &Path) {}

#[cfg(unix)]
fn restrict_dir(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
#[allow(dead_code)]
fn restrict_dir(_path: &Path) {}

/// Persisted session. The values are never printed; only presence and length.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct Session {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// ISO-8601 UTC timestamp of when the token was written.
    pub saved_at: String,
    /// How the token was obtained: `import-token` today.
    pub source: String,
}

impl Session {
    pub fn load(path: &Path) -> Result<Option<Session>, String> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| format!("state parse failed: {e}")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("state read failed: {e}")),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text =
            serde_json::to_string_pretty(self).map_err(|e| format!("state encode failed: {e}"))?;
        atomic_write(path, text.as_bytes()).map_err(|e| format!("state write failed: {e}"))
    }

    pub fn delete(path: &Path) -> Result<bool, String> {
        match fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("state delete failed: {e}")),
        }
    }

    /// Token presence and length only. Never the value, never a prefix.
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "present": !self.access_token.is_empty(),
            "access_token_len": self.access_token.chars().count(),
            "refresh_token_present": self.refresh_token.as_deref().map(|t| !t.is_empty()).unwrap_or(false),
            "refresh_token_len": self.refresh_token.as_deref().map(|t| t.chars().count()).unwrap_or(0),
            "saved_at": self.saved_at,
            "source": self.source,
        })
    }
}

/// Minimal UTC timestamp without a date library: seconds since epoch formatted
/// from the OS clock is not needed for correctness here, so the value is taken
/// from `date`-style system time via `chrono`-free arithmetic.
pub fn utc_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Convert epoch seconds to a civil date (days -> y/m/d) with the standard
    // proleptic Gregorian algorithm; avoids adding a date dependency.
    let days = (secs / 86_400) as i64;
    let secs_of_day = (secs % 86_400) as u32;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_is_iso8601_utc() {
        let ts = utc_timestamp();
        assert!(ts.ends_with('Z'), "{ts}");
        assert_eq!(ts.len(), 20, "{ts}");
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[10..11], "T");
    }

    #[test]
    fn session_summary_never_contains_token() {
        let s = Session {
            access_token: "secret-value".into(),
            refresh_token: Some("refresh-value".into()),
            saved_at: "2026-01-01T00:00:00Z".into(),
            source: "import-token".into(),
        };
        let v = s.summary();
        let text = v.to_string();
        assert!(!text.contains("secret-value"));
        assert!(!text.contains("refresh-value"));
        assert_eq!(v["access_token_len"], 12);
    }

    #[test]
    fn config_defaults_when_missing() {
        let tmp = std::env::temp_dir().join(format!("miraima-missing-{}.toml", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let (cfg, exists) = Config::load(&tmp).expect("load");
        assert!(!exists);
        assert_eq!(cfg.base_url, crate::wire::BASE_URL);
    }
}
