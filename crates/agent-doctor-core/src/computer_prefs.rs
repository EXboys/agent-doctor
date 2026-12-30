//! Shared desktop computer-use preferences: execution mode (`drive`, `guide`,
//! `dry-run`), privacy app exclusions, and per-app prompt notes.
//!
//! Stored under `agent_doctor_config_dir()` as small JSON files so
//! `agent-doctor-computer`, `agent-doctor-repair`, and the desktop shell read
//! the exact same source of truth without duplicating schemas.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::store::agent_doctor_config_dir;

const PREFS_FILE: &str = "computer-prefs.json";
const APP_NOTES_FILE: &str = "app-notes.json";

/// Maximum number of apps allowed in per-app notes.
pub const MAX_NOTE_APPS: usize = 10;
/// Maximum number of notes allowed for a single app.
pub const MAX_NOTES_PER_APP: usize = 5;
/// Maximum character length of a single note.
pub const MAX_NOTE_CHARS: usize = 200;

/// Built-in sensitive apps excluded from screenshots and AX reads by default
/// (covers display names as well as macOS bundle IDs).
pub const DEFAULT_EXCLUDED_APPS: &[&str] = &[
    "1Password",
    "com.1password.1password",
    "com.agilebits.onepassword7",
    "Bitwarden",
    "com.bitwarden.desktop",
    "KeePassXC",
    "org.keepassxc.keepassxc",
    "Dashlane",
    "com.dashlane.dashlanephonefinal",
    "LastPass",
    "com.lastpass.LastPass",
    "Keychain Access",
    "钥匙串访问",
    "com.apple.keychainaccess",
    "Passwords",
    "密码",
    "com.apple.Passwords",
];

/// How desktop computer-use tools interact with the real screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComputerMode {
    /// Normal mode: reads the screen and sends real input after confirmation.
    Drive,
    /// Background mode: acts inside the target app via Accessibility without
    /// moving the user's pointer or stealing focus; refuses raw cursor/focus tools.
    #[default]
    Background,
    /// Point-only mode: blocks every click/type/key/scroll/open tool and asks
    /// the model to use `screen_point` to guide the user instead.
    Guide,
    /// Preview mode: reads the screen and circles where a click would land,
    /// returning a simulated result without posting any real OS input.
    DryRun,
}

impl ComputerMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "drive" | "normal" => Some(Self::Drive),
            "background" | "bg" => Some(Self::Background),
            "guide" | "point" | "point-only" => Some(Self::Guide),
            "dry-run" | "dry_run" | "dryrun" | "preview" => Some(Self::DryRun),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Drive => "drive",
            Self::Background => "background",
            Self::Guide => "guide",
            Self::DryRun => "dry-run",
        }
    }
}

/// Privacy controls for computer-use screen reading and screenshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComputerPrivacy {
    /// Exclude built-in password managers and system keychain apps.
    pub use_default_excludes: bool,
    /// Additional app names (case-insensitive) to exclude from reading/capture.
    pub exclude_apps: Vec<String>,
    /// When a named app is requested in `screen_look`, refuse to fall back to
    /// the frontmost app or full display if that app cannot be found.
    pub strict_single_app: bool,
}

impl Default for ComputerPrivacy {
    fn default() -> Self {
        Self {
            use_default_excludes: true,
            exclude_apps: Vec::new(),
            strict_single_app: false,
        }
    }
}

impl ComputerPrivacy {
    /// All active excluded app names, including built-in defaults (when on) and
    /// comma-separated `AGENT_DOCTOR_PRIVACY_EXCLUDE_APPS` entries.
    pub fn effective_excluded_apps(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.use_default_excludes {
            for name in DEFAULT_EXCLUDED_APPS {
                push_unique_app(&mut out, name);
            }
        }
        for name in &self.exclude_apps {
            push_unique_app(&mut out, name);
        }
        if let Ok(extra) = std::env::var("AGENT_DOCTOR_PRIVACY_EXCLUDE_APPS") {
            for name in extra.split([',', ';', '，']) {
                push_unique_app(&mut out, name);
            }
        }
        out
    }

    /// True if `app_name` matches any excluded app (ignoring case and `.app`/`.exe`).
    pub fn is_app_excluded(&self, app_name: &str) -> bool {
        let target = normalize_app_name(app_name);
        if target.is_empty() {
            return false;
        }
        self.effective_excluded_apps()
            .iter()
            .any(|item| normalize_app_name(item) == target)
    }

    pub fn has_any_exclusion(&self) -> bool {
        !self.effective_excluded_apps().is_empty()
    }
}

/// Default local `whisper.cpp` server endpoint (literal loopback only).
pub const DEFAULT_WHISPER_LOCAL_URL: &str = "http://127.0.0.1:8178/v1";

/// Strict loopback-only local speech-to-text configuration ("voice stays on this Mac").
/// Refuses non-loopback hosts, redirects, proxies, and API keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WhisperLocalConfig {
    pub enabled: bool,
    pub base_url: String,
    pub language: Option<String>,
}

impl Default for WhisperLocalConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: DEFAULT_WHISPER_LOCAL_URL.to_string(),
            language: None,
        }
    }
}

/// Validate that a `whisper-local` base URL targets a literal loopback IP
/// (`127.0.0.1` or `[::1]`) over plain HTTP, with no credentials, query, or fragment.
pub fn validate_loopback_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("本地语音服务地址不能为空。");
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c == '@' || c == '?' || c == '#')
    {
        bail!("本地语音服务地址格式不合法，只允许填写本机地址。");
    }
    let rest = trimmed.strip_prefix("http://").ok_or_else(|| {
        anyhow::anyhow!("本地语音服务只允许使用 http://127.0.0.1 或 http://[::1]。")
    })?;
    let authority = rest.split('/').next().unwrap_or("");
    let is_v4 = authority.strip_prefix("127.0.0.1").is_some_and(|after| {
        after.is_empty() || after.starts_with(':') && after[1..].parse::<u16>().is_ok()
    });
    let is_v6 = authority.strip_prefix("[::1]").is_some_and(|after| {
        after.is_empty() || after.starts_with(':') && after[1..].parse::<u16>().is_ok()
    });
    if !is_v4 && !is_v6 {
        bail!("为保护隐私，本地语音只允许连接 127.0.0.1 或 [::1]（不接受域名或远程地址）。");
    }
    Ok(trimmed.to_string())
}

/// Skydive-style companion overlay and move-to-take-over.
/// Both start on so existing installs keep the current control feel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComputerCompanion {
    /// Follow the pointer with the on-screen drop, flight trail, and island HUD.
    pub enabled: bool,
    /// Pause Drive-mode runs when the person moves the mouse or presses a key.
    pub mouse_takeover: bool,
}

impl Default for ComputerCompanion {
    fn default() -> Self {
        Self {
            enabled: true,
            mouse_takeover: true,
        }
    }
}

/// Combined persisted preferences stored in `computer-prefs.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComputerPrefs {
    pub mode: ComputerMode,
    /// True after the person picked a mode. An old saved `drive` without this
    /// flag was the previous default and now resolves to background.
    #[serde(default)]
    pub mode_explicit: bool,
    pub privacy: ComputerPrivacy,
    pub whisper_local: WhisperLocalConfig,
    pub companion: ComputerCompanion,
}

/// Per-app instructions sent only when that app is the active/target app.
/// Never suppresses confirmation prompts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppNotesConfig {
    pub enabled: bool,
    pub apps: BTreeMap<String, Vec<String>>,
}

impl Default for AppNotesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            apps: BTreeMap::new(),
        }
    }
}

impl AppNotesConfig {
    /// Notes for `app_name` (case-insensitive, stripping `.app`/`.exe`).
    pub fn notes_for_app(&self, app_name: &str) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let target = normalize_app_name(app_name);
        if target.is_empty() {
            return Vec::new();
        }
        for (name, notes) in &self.apps {
            if normalize_app_name(name) == target {
                return notes.clone();
            }
        }
        Vec::new()
    }

    /// Find apps whose configured name appears in `text` (case-insensitive for
    /// ASCII, substring match for CJK/multi-word names).
    pub fn matching_apps_in_text(&self, text: &str) -> Vec<(String, Vec<String>)> {
        if !self.enabled || self.apps.is_empty() || text.trim().is_empty() {
            return Vec::new();
        }
        let lower_text = text.to_lowercase();
        let mut matched = Vec::new();
        for (name, notes) in &self.apps {
            if notes.is_empty() {
                continue;
            }
            let needle = normalize_app_name(name);
            if needle.is_empty() {
                continue;
            }
            let hit = if needle.is_ascii() {
                contains_ascii_word(&lower_text, &needle)
            } else {
                lower_text.contains(&needle)
            };
            if hit {
                matched.push((name.clone(), notes.clone()));
            }
        }
        matched
    }

    pub fn add_note(&mut self, app: &str, note: &str) -> Result<()> {
        let app_clean = app.trim();
        let note_clean = note.trim();
        if app_clean.is_empty() {
            bail!("应用名不能为空。");
        }
        if note_clean.is_empty() {
            bail!("备注内容不能为空。");
        }
        let note_cut: String = note_clean.chars().take(MAX_NOTE_CHARS).collect();
        let norm = normalize_app_name(app_clean);
        let existing_key = self
            .apps
            .keys()
            .find(|k| normalize_app_name(k) == norm)
            .cloned();
        let key = match existing_key {
            Some(k) => k,
            None => {
                if self.apps.len() >= MAX_NOTE_APPS {
                    bail!("最多只能给 {MAX_NOTE_APPS} 个应用保存备注。");
                }
                app_clean.to_string()
            }
        };
        let entry = self.apps.entry(key).or_default();
        if entry.iter().any(|existing| existing == &note_cut) {
            return Ok(());
        }
        if entry.len() >= MAX_NOTES_PER_APP {
            bail!("单个应用最多保存 {MAX_NOTES_PER_APP} 条备注。");
        }
        entry.push(note_cut);
        Ok(())
    }

    pub fn remove_note(&mut self, app: &str, index: usize) -> bool {
        let norm = normalize_app_name(app);
        let Some(key) = self
            .apps
            .keys()
            .find(|k| normalize_app_name(k) == norm)
            .cloned()
        else {
            return false;
        };
        if let Some(list) = self.apps.get_mut(&key) {
            if index < list.len() {
                list.remove(index);
                if list.is_empty() {
                    self.apps.remove(&key);
                }
                return true;
            }
        }
        false
    }

    pub fn clear_app(&mut self, app: &str) -> bool {
        let norm = normalize_app_name(app);
        let Some(key) = self
            .apps
            .keys()
            .find(|k| normalize_app_name(k) == norm)
            .cloned()
        else {
            return false;
        };
        self.apps.remove(&key).is_some()
    }
}

fn contains_ascii_word(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let idx = start + pos;
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_idx = idx + nlen;
        let right_ok = right_idx >= bytes.len() || !bytes[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

pub fn normalize_app_name(name: &str) -> String {
    let trimmed = name.trim();
    let stripped = trimmed
        .strip_suffix(".app")
        .or_else(|| trimmed.strip_suffix(".APP"))
        .or_else(|| trimmed.strip_suffix(".exe"))
        .or_else(|| trimmed.strip_suffix(".EXE"))
        .unwrap_or(trimmed);
    stripped.trim().to_lowercase()
}

fn push_unique_app(out: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let norm = normalize_app_name(trimmed);
    if !norm.is_empty() && !out.iter().any(|item| normalize_app_name(item) == norm) {
        out.push(trimmed.to_string());
    }
}

fn prefs_path() -> Result<PathBuf> {
    Ok(agent_doctor_config_dir()
        .context("could not find the app config folder")?
        .join(PREFS_FILE))
}

fn app_notes_path() -> Result<PathBuf> {
    Ok(agent_doctor_config_dir()
        .context("could not find the app config folder")?
        .join(APP_NOTES_FILE))
}

fn read_json_or_default<T>(path: &Path) -> T
where
    T: Default + for<'de> Deserialize<'de>,
{
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let data = serde_json::to_string_pretty(value)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, data).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("rename {}", path.display()))?;
    Ok(())
}

pub fn load_computer_prefs() -> ComputerPrefs {
    prefs_path()
        .map(|path| read_json_or_default(&path))
        .unwrap_or_default()
}

pub fn save_computer_prefs(prefs: &ComputerPrefs) -> Result<()> {
    let path = prefs_path()?;
    write_json_atomic(&path, prefs)
}

/// Active computer-use mode (`AGENT_DOCTOR_COMPUTER_MODE` env overrides disk).
pub fn effective_computer_mode() -> ComputerMode {
    if let Ok(raw) = std::env::var("AGENT_DOCTOR_COMPUTER_MODE") {
        if let Some(mode) = ComputerMode::parse(&raw) {
            return mode;
        }
    }
    saved_computer_mode(&load_computer_prefs())
}

/// Disk mode after the old default (`drive` with no explicit choice) is treated
/// as background.
pub fn saved_computer_mode(prefs: &ComputerPrefs) -> ComputerMode {
    if !prefs.mode_explicit && prefs.mode == ComputerMode::Drive {
        ComputerMode::Background
    } else {
        prefs.mode
    }
}

pub fn set_computer_mode(mode: ComputerMode) -> Result<ComputerPrefs> {
    let mut prefs = load_computer_prefs();
    prefs.mode = mode;
    prefs.mode_explicit = true;
    save_computer_prefs(&prefs)?;
    Ok(prefs)
}

pub fn load_computer_privacy() -> ComputerPrivacy {
    load_computer_prefs().privacy
}

pub fn set_computer_privacy(mut privacy: ComputerPrivacy) -> Result<ComputerPrefs> {
    let mut deduped = Vec::new();
    for app in &privacy.exclude_apps {
        push_unique_app(&mut deduped, app);
    }
    privacy.exclude_apps = deduped;
    let mut prefs = load_computer_prefs();
    prefs.privacy = privacy;
    save_computer_prefs(&prefs)?;
    Ok(prefs)
}

pub fn load_whisper_local() -> WhisperLocalConfig {
    let mut cfg = load_computer_prefs().whisper_local;
    if let Ok(env_url) = std::env::var("AGENT_DOCTOR_WHISPER_LOCAL_URL") {
        if let Ok(valid) = validate_loopback_url(&env_url) {
            cfg.base_url = valid;
        }
    }
    cfg
}

pub fn load_computer_companion() -> ComputerCompanion {
    load_computer_prefs().companion
}

pub fn companion_overlay_enabled() -> bool {
    load_computer_companion().enabled
}

pub fn mouse_takeover_enabled() -> bool {
    load_computer_companion().mouse_takeover
}

pub fn set_computer_companion(companion: ComputerCompanion) -> Result<ComputerPrefs> {
    let mut prefs = load_computer_prefs();
    prefs.companion = companion;
    save_computer_prefs(&prefs)?;
    Ok(prefs)
}

pub fn set_whisper_local(mut cfg: WhisperLocalConfig) -> Result<ComputerPrefs> {
    cfg.base_url = validate_loopback_url(&cfg.base_url)?;
    if let Some(lang) = cfg.language.as_deref() {
        let trimmed = lang.trim();
        cfg.language = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    let mut prefs = load_computer_prefs();
    prefs.whisper_local = cfg;
    save_computer_prefs(&prefs)?;
    Ok(prefs)
}

pub fn load_app_notes() -> AppNotesConfig {
    app_notes_path()
        .map(|path| read_json_or_default(&path))
        .unwrap_or_default()
}

pub fn save_app_notes(config: &AppNotesConfig) -> Result<()> {
    let path = app_notes_path()?;
    write_json_atomic(&path, config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_excludes_defaults_and_normalizes_suffix() {
        let privacy = ComputerPrivacy {
            use_default_excludes: true,
            exclude_apps: vec!["MyBank.app".to_string()],
            strict_single_app: false,
        };
        assert!(privacy.is_app_excluded("1Password"));
        assert!(privacy.is_app_excluded("1password.app"));
        assert!(privacy.is_app_excluded("钥匙串访问"));
        assert!(privacy.is_app_excluded("mybank"));
        assert!(!privacy.is_app_excluded("Safari"));

        let off = ComputerPrivacy {
            use_default_excludes: false,
            exclude_apps: Vec::new(),
            strict_single_app: false,
        };
        assert!(!off.is_app_excluded("1Password"));
    }

    #[test]
    fn app_notes_enforce_limits_and_match_only_named_apps() {
        let mut cfg = AppNotesConfig::default();
        cfg.add_note("Mail", "Sign with Best, Sam").unwrap();
        cfg.add_note("微信", "尽量简短回复").unwrap();
        // Case-insensitive duplicate is ignored.
        cfg.add_note("mail.app", "Sign with Best, Sam").unwrap();
        assert_eq!(cfg.notes_for_app("MAIL").len(), 1);
        assert!(cfg.notes_for_app("Safari").is_empty());

        let matched = cfg.matching_apps_in_text("帮我在微信里回一下消息");
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].0, "微信");

        // ASCII word boundary: "mail" should not match "gmail".
        assert!(cfg.matching_apps_in_text("open gmail").is_empty());
        assert_eq!(cfg.matching_apps_in_text("open Mail please").len(), 1);

        // Max 5 notes per app.
        for i in 0..4 {
            cfg.add_note("Mail", &format!("note {i}")).unwrap();
        }
        assert!(cfg.add_note("Mail", "note 5").is_err());

        // Max 10 apps.
        for i in 0..8 {
            cfg.add_note(&format!("App{i}"), "ok").unwrap();
        }
        assert!(cfg.add_note("AppOverflow", "ok").is_err());
    }

    #[test]
    fn companion_defaults_keep_overlay_and_takeover_on() {
        let prefs = ComputerPrefs::default();
        assert_eq!(prefs.mode, ComputerMode::Background);
        assert!(!prefs.mode_explicit);
        assert!(prefs.companion.enabled);
        assert!(prefs.companion.mouse_takeover);

        let parsed: ComputerPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.mode, ComputerMode::Background);
        assert!(parsed.companion.enabled);
        assert!(parsed.companion.mouse_takeover);

        let old_drive: ComputerPrefs = serde_json::from_str(r#"{"mode":"drive"}"#).unwrap();
        assert_eq!(old_drive.mode, ComputerMode::Drive);
        assert!(!old_drive.mode_explicit);
        assert_eq!(saved_computer_mode(&old_drive), ComputerMode::Background);

        let chosen_drive: ComputerPrefs =
            serde_json::from_str(r#"{"mode":"drive","mode_explicit":true}"#).unwrap();
        assert_eq!(saved_computer_mode(&chosen_drive), ComputerMode::Drive);

        let off: ComputerCompanion =
            serde_json::from_str(r#"{"enabled":false,"mouse_takeover":false}"#).unwrap();
        assert!(!off.enabled);
        assert!(!off.mouse_takeover);
    }

    #[test]
    fn computer_mode_parses_aliases() {
        assert_eq!(ComputerMode::parse("drive"), Some(ComputerMode::Drive));
        assert_eq!(
            ComputerMode::parse("background"),
            Some(ComputerMode::Background)
        );
        assert_eq!(ComputerMode::parse("bg"), Some(ComputerMode::Background));
        assert_eq!(ComputerMode::parse("guide"), Some(ComputerMode::Guide));
        assert_eq!(ComputerMode::parse("dry-run"), Some(ComputerMode::DryRun));
        assert_eq!(ComputerMode::parse("dry_run"), Some(ComputerMode::DryRun));
        assert_eq!(ComputerMode::parse("unknown"), None);
    }

    #[test]
    fn whisper_local_url_allows_only_literal_loopback() {
        assert!(validate_loopback_url("http://127.0.0.1:8178/v1").is_ok());
        assert!(validate_loopback_url("http://127.0.0.1:8178/v1/").is_ok());
        assert!(validate_loopback_url("http://[::1]:8178/v1").is_ok());
        assert!(validate_loopback_url("http://localhost:8178/v1").is_err());
        assert!(validate_loopback_url("https://127.0.0.1:8178/v1").is_err());
        assert!(validate_loopback_url("http://192.168.1.10:8178/v1").is_err());
        assert!(validate_loopback_url("http://127.0.0.1@evil.com/v1").is_err());
        assert!(validate_loopback_url("http://127.0.0.1:8178/v1?x=1").is_err());
    }
}
