//! Pre-capture privacy filter for lightweight desktop context memory.
//!
//! Enforces:
//! 1. Enabled / paused state
//! 2. Built-in password managers (always active, including Windows/Linux names)
//! 3. Union of `computer-prefs.json` and `desktop-context.json` user exclusions
//! 4. Own app (Agent Doctor itself)
//! 5. Browser incognito / private windows
//! 6. Unknown app identity

use agent_doctor_core::computer_prefs::{ComputerPrivacy, DEFAULT_EXCLUDED_APPS};
use agent_doctor_core::store::desktop_context::DesktopContextPrefs;

const EXTRA_PASSWORD_MANAGERS: &[&str] = &[
    "1password.exe",
    "bitwarden.exe",
    "keepassxc.exe",
    "keepass.exe",
    "dashlane.exe",
    "lastpass.exe",
    "enpass",
    "enpass.exe",
    "proton pass",
    "me.proton.pass",
    "nordpass",
    "roboform",
];

const OWN_APP_IDS: &[&str] = &[
    "agent doctor",
    "agent doctor dev",
    "agent-doctor",
    "agent-doctor-desktop",
    "com.agentdoctor.desktop",
    "com.agentdoctor.app",
    "com.exboys.agent-doctor",
];

const BROWSER_MARKERS: &[&str] = &[
    "safari",
    "com.apple.safari",
    "chrome",
    "google chrome",
    "com.google.chrome",
    "chromium",
    "edge",
    "microsoft edge",
    "com.microsoft.edgemac",
    "msedge",
    "firefox",
    "org.mozilla.firefox",
    "brave",
    "com.brave.browser",
    "arc",
    "company.thebrowser.browser",
    "opera",
    "vivaldi",
    "orion",
    "dia",
    "comet",
];

const PRIVATE_WINDOW_MARKERS: &[&str] = &[
    "incognito",
    "inprivate",
    "private browsing",
    "private window",
    "无痕",
    "隐私浏览",
    "隐私窗口",
    "隐私模式",
    "隐身",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyDecision {
    Allowed,
    Disabled,
    Paused,
    OwnApp,
    ExcludedApp,
    PrivateBrowserWindow,
    UnknownApp,
}

pub fn normalize_ident(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    trimmed
        .strip_suffix(".app")
        .or_else(|| trimmed.strip_suffix(".exe"))
        .unwrap_or(&trimmed)
        .to_string()
}

/// Union of forced built-in password managers, `computer-prefs.json` exclusions,
/// `desktop-context.json` exclusions, and `AGENT_DOCTOR_PRIVACY_EXCLUDE_APPS`.
pub fn effective_excluded_apps(prefs: &DesktopContextPrefs, comp: &ComputerPrivacy) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |raw: &str| {
        let key = normalize_ident(raw);
        if key.is_empty() {
            return;
        }
        if !out
            .iter()
            .any(|existing: &String| normalize_ident(existing) == key)
        {
            out.push(raw.trim().to_string());
        }
    };
    // Built-in password managers are ALWAYS enforced for desktop context.
    for item in DEFAULT_EXCLUDED_APPS {
        push(item);
    }
    for item in EXTRA_PASSWORD_MANAGERS {
        push(item);
    }
    for item in &comp.exclude_apps {
        push(item);
    }
    for item in &prefs.exclude_apps {
        push(item);
    }
    if let Ok(extra) = std::env::var("AGENT_DOCTOR_PRIVACY_EXCLUDE_APPS") {
        for item in extra.split([',', ';', '，']) {
            push(item);
        }
    }
    out
}

pub fn is_own_app(app_id: &str, app_name: &str) -> bool {
    let id = normalize_ident(app_id);
    let name = normalize_ident(app_name);
    OWN_APP_IDS.iter().any(|own| *own == id || *own == name) || id.starts_with("com.agentdoctor.")
}

pub fn is_browser_app(app_id: &str, app_name: &str) -> bool {
    let id = normalize_ident(app_id);
    let name = normalize_ident(app_name);
    BROWSER_MARKERS
        .iter()
        .any(|m| id == *m || name == *m || name.contains(m) || id.contains(m))
}

pub fn looks_private_browser_window(
    app_id: &str,
    app_name: &str,
    title: &str,
    chrome_markers: &[String],
) -> bool {
    if !is_browser_app(app_id, app_name) {
        return false;
    }
    let title_lower = title.to_ascii_lowercase();
    if PRIVATE_WINDOW_MARKERS
        .iter()
        .any(|marker| title_lower.contains(marker) || title.contains(marker))
    {
        return true;
    }
    chrome_markers.iter().any(|raw| {
        let lower = raw.to_ascii_lowercase();
        PRIVATE_WINDOW_MARKERS
            .iter()
            .any(|marker| lower.contains(marker) || raw.contains(marker))
    })
}

pub fn check_window_privacy(
    prefs: &DesktopContextPrefs,
    comp: &ComputerPrivacy,
    app_id: &str,
    app_name: &str,
    title: &str,
    chrome_markers: &[String],
) -> PrivacyDecision {
    if !prefs.enabled {
        return PrivacyDecision::Disabled;
    }
    if prefs.paused {
        return PrivacyDecision::Paused;
    }
    if app_id.trim().is_empty() && app_name.trim().is_empty() {
        return PrivacyDecision::UnknownApp;
    }
    if is_own_app(app_id, app_name) {
        return PrivacyDecision::OwnApp;
    }
    let excluded = effective_excluded_apps(prefs, comp);
    let id_key = normalize_ident(app_id);
    let name_key = normalize_ident(app_name);
    if excluded.iter().any(|ex| {
        let key = normalize_ident(ex);
        !key.is_empty() && (key == id_key || key == name_key)
    }) {
        return PrivacyDecision::ExcludedApp;
    }
    if looks_private_browser_window(app_id, app_name, title, chrome_markers) {
        return PrivacyDecision::PrivateBrowserWindow;
    }
    PrivacyDecision::Allowed
}
