//! Preferences, path resolution, data types, and helper utilities for
//! rolling desktop context memory.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::agent_doctor_config_dir;

pub const DESKTOP_CONTEXT_DB_ENV: &str = "AGENT_DOCTOR_DESKTOP_CONTEXT_DB";
pub const DESKTOP_CONTEXT_DB_FILE: &str = "desktop-context.db";
pub const DESKTOP_CONTEXT_PREFS_FILE: &str = "desktop-context.json";

pub const DEFAULT_RETENTION_MINUTES: u32 = 120;
pub const MIN_RETENTION_MINUTES: u32 = 60;
pub const MAX_RETENTION_MINUTES: u32 = 120;

pub const MAX_APP_ID_BYTES: usize = 256;
pub const MAX_APP_NAME_BYTES: usize = 128;
pub const MAX_TITLE_BYTES: usize = 256;
pub const MAX_URL_BYTES: usize = 512;
pub const MAX_WINDOW_KEY_BYTES: usize = 64;
pub const MAX_TEXT_BYTES: usize = 8192;

/// User preferences for lightweight desktop context memory.
/// Text-only memory defaults to ON; visual access is opt-in. Separate from computer-use control consent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopContextPrefs {
    pub enabled: bool,
    pub paused: bool,
    /// Retention window in minutes (60 or 120; defaults to 120).
    pub retention_minutes: u32,
    /// Separate opt-in for on-demand single-window screenshot / OCR.
    pub allow_visual: bool,
    /// Additional app identifiers excluded specifically from desktop context.
    pub exclude_apps: Vec<String>,
    /// Monotonic generation bumped on pause, clear, disable, or exclusion change
    /// so in-flight captures are discarded.
    pub generation: u64,
}

impl Default for DesktopContextPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            paused: false,
            retention_minutes: DEFAULT_RETENTION_MINUTES,
            allow_visual: false,
            exclude_apps: Vec::new(),
            generation: 1,
        }
    }
}

impl DesktopContextPrefs {
    pub fn normalized_retention_minutes(&self) -> u32 {
        normalize_retention_minutes(self.retention_minutes)
    }

    pub fn is_capturing_active(&self) -> bool {
        self.enabled && !self.paused
    }
}

pub fn normalize_retention_minutes(minutes: u32) -> u32 {
    if minutes <= MIN_RETENTION_MINUTES {
        MIN_RETENTION_MINUTES
    } else {
        MAX_RETENTION_MINUTES
    }
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Resolve the SQLite database path. Honors `AGENT_DOCTOR_DESKTOP_CONTEXT_DB`
/// for process-level test isolation.
pub fn desktop_context_db_path() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var(DESKTOP_CONTEXT_DB_ENV) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    agent_doctor_config_dir().map(|dir| dir.join(DESKTOP_CONTEXT_DB_FILE))
}

/// Resolve the preferences file path. When `AGENT_DOCTOR_DESKTOP_CONTEXT_DB`
/// is set, places `desktop-context.json` beside that isolated DB file.
pub fn desktop_context_prefs_path() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var(DESKTOP_CONTEXT_DB_ENV) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let db = PathBuf::from(trimmed);
            if let Some(parent) = db.parent() {
                return Some(parent.join(DESKTOP_CONTEXT_PREFS_FILE));
            }
        }
    }
    agent_doctor_config_dir().map(|dir| dir.join(DESKTOP_CONTEXT_PREFS_FILE))
}

fn disabled_prefs() -> DesktopContextPrefs {
    DesktopContextPrefs {
        enabled: false,
        ..Default::default()
    }
}

pub fn load_prefs_at(path: &Path) -> DesktopContextPrefs {
    // Only missing preferences use the default. Unreadable or corrupt saved
    // preferences must not override the user's privacy choices.
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return match fs::symlink_metadata(path) {
                Err(meta) if meta.kind() == std::io::ErrorKind::NotFound => {
                    DesktopContextPrefs::default()
                }
                _ => disabled_prefs(),
            };
        }
        Err(_) => return disabled_prefs(),
    };
    let mut prefs: DesktopContextPrefs =
        serde_json::from_str(&raw).unwrap_or_else(|_| disabled_prefs());
    prefs.retention_minutes = normalize_retention_minutes(prefs.retention_minutes);
    prefs.exclude_apps = dedup_apps(&prefs.exclude_apps);
    if prefs.generation == 0 {
        prefs.generation = 1;
    }
    prefs
}

pub fn save_prefs_at(path: &Path, prefs: &DesktopContextPrefs) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut clean = prefs.clone();
    clean.retention_minutes = normalize_retention_minutes(clean.retention_minutes);
    clean.exclude_apps = dedup_apps(&clean.exclude_apps);
    if clean.generation == 0 {
        clean.generation = 1;
    }
    let payload = serde_json::to_string_pretty(&clean)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, payload.as_bytes())
        .with_context(|| format!("failed to write {}", tmp.display()))?;
    set_owner_only_permissions(&tmp);
    fs::rename(&tmp, path).with_context(|| format!("failed to save {}", path.display()))?;
    Ok(())
}

pub fn load_desktop_context_prefs() -> DesktopContextPrefs {
    desktop_context_prefs_path()
        .map(|p| load_prefs_at(&p))
        .unwrap_or_else(disabled_prefs)
}

pub fn save_desktop_context_prefs(prefs: &DesktopContextPrefs) -> Result<()> {
    let path = desktop_context_prefs_path().ok_or_else(|| anyhow::anyhow!("无法定位配置目录"))?;
    save_prefs_at(&path, prefs)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSnapshot {
    pub captured_at: i64,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub url: String,
    pub window_key: String,
    pub text: String,
    pub content_hash: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRecord {
    pub id: i64,
    pub captured_at: i64,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub url: String,
    pub window_key: String,
    pub text: String,
    pub content_hash: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryQuery {
    pub query: Option<String>,
    pub since_minutes: u32,
    pub app: Option<String>,
    pub limit: usize,
    pub cursor: Option<(i64, i64)>,
    pub excluded_apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryHit {
    pub id: i64,
    pub captured_at: i64,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub results: Vec<HistoryHit>,
    pub next_cursor: Option<String>,
    pub truncated: bool,
}

pub fn compute_content_hash(title: &str, url: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(title.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(url.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

pub fn parse_cursor(raw: &str) -> Option<(i64, i64)> {
    let (ts, id) = raw.trim().split_once(':')?;
    Some((ts.parse().ok()?, id.parse().ok()?))
}

pub fn format_cursor(captured_at: i64, id: i64) -> String {
    format!("{captured_at}:{id}")
}

/// Truncate UTF-8 text to at most `max_bytes` on a valid char boundary.
pub fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_string(), true)
}

pub(crate) fn normalize_app_key(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    trimmed
        .strip_suffix(".app")
        .or_else(|| trimmed.strip_suffix(".exe"))
        .unwrap_or(&trimmed)
        .to_string()
}

pub(crate) fn dedup_apps(apps: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for app in apps {
        let trimmed = app.trim();
        let key = normalize_app_key(trimmed);
        if key.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing: &String| normalize_app_key(existing) == key)
        {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub(crate) fn is_app_in_list(app_id: &str, app_name: &str, excluded: &[String]) -> bool {
    if excluded.is_empty() {
        return false;
    }
    let id_key = normalize_app_key(app_id);
    let name_key = normalize_app_key(app_name);
    excluded.iter().any(|ex| {
        let ex_key = normalize_app_key(ex);
        !ex_key.is_empty() && (ex_key == id_key || ex_key == name_key)
    })
}

#[cfg(unix)]
pub(crate) fn set_owner_only_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub(crate) fn set_owner_only_permissions(_path: &Path) {}

/// Redact inline secrets (via `SecretVault::mask_text`) plus common Bearer /
/// PEM private key / API token patterns, replacing every match with `[已隐藏]`.
pub fn redact_desktop_context_text(raw: &str) -> String {
    use regex::Regex;
    use std::sync::OnceLock;

    let mut vault = crate::mask::SecretVault::default();
    let masked = vault.mask_text(raw);

    static VAULT_RE: OnceLock<Regex> = OnceLock::new();
    static BEARER_RE: OnceLock<Regex> = OnceLock::new();
    static PEM_RE: OnceLock<Regex> = OnceLock::new();
    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();

    let vault_re = VAULT_RE.get_or_init(|| Regex::new(r"\{\{SECRET:\d+\}\}").unwrap());
    let bearer_re =
        BEARER_RE.get_or_init(|| Regex::new(r"(?i)(Bearer\s+)[A-Za-z0-9._~+/=-]{12,}").unwrap());
    let pem_re = PEM_RE.get_or_init(|| {
        Regex::new(
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
        )
        .unwrap()
    });
    let token_re = TOKEN_RE.get_or_init(|| {
        Regex::new(r"\b(sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|xox[baprs]-[A-Za-z0-9-]{16,}|AKIA[0-9A-Z]{16})\b")
            .unwrap()
    });

    let step1 = vault_re.replace_all(&masked, "[已隐藏]");
    let step2 = pem_re.replace_all(&step1, "[已隐藏私钥]");
    let step3 = bearer_re.replace_all(&step2, "$1[已隐藏]");
    token_re.replace_all(&step3, "[已隐藏]").into_owned()
}

/// Strip embedded username/password credentials from a URL while preserving
/// scheme, host, and path.
pub fn strip_url_credentials(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(mut parsed) = url::Url::parse(trimmed) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        return parsed.to_string();
    }
    trimmed.to_string()
}

/// Base64-encode bytes using standard alphabet (used for inline MCP image blocks).
pub fn encode_base64_std(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
