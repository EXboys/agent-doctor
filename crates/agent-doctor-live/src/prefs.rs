//! Persisted live-duplex preferences (`live-prefs.json`).

use std::fs;
use std::path::{Path, PathBuf};

use agent_doctor_core::store::agent_doctor_config_dir;
use anyhow::{Context, Result};

use crate::types::LivePrefs;

const PREFS_FILE: &str = "live-prefs.json";

pub fn live_prefs_path() -> Result<PathBuf> {
    Ok(agent_doctor_config_dir()
        .context("config directory unavailable")?
        .join(PREFS_FILE))
}

pub fn load_live_prefs() -> LivePrefs {
    let Ok(path) = live_prefs_path() else {
        return LivePrefs::default();
    };
    load_live_prefs_from(&path)
}

pub fn load_live_prefs_from(path: &Path) -> LivePrefs {
    let Ok(raw) = fs::read_to_string(path) else {
        return LivePrefs::default();
    };
    let mut prefs: LivePrefs = serde_json::from_str(&raw).unwrap_or_default();
    if prefs.idle_timeout_secs == 0 {
        prefs.idle_timeout_secs = crate::types::DEFAULT_IDLE_TIMEOUT_SECS;
    }
    prefs
}

pub fn save_live_prefs(prefs: &LivePrefs) -> Result<LivePrefs> {
    let path = live_prefs_path()?;
    save_live_prefs_to(&path, prefs)
}

pub fn save_live_prefs_to(path: &Path, prefs: &LivePrefs) -> Result<LivePrefs> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut normalized = prefs.clone();
    if normalized.idle_timeout_secs == 0 {
        normalized.idle_timeout_secs = crate::types::DEFAULT_IDLE_TIMEOUT_SECS;
    }
    let body = serde_json::to_string_pretty(&normalized)?;
    fs::write(path, body).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::LiveRegion;

    #[test]
    fn defaults_to_disabled_domestic_aec_on() {
        let dir = std::env::temp_dir().join(format!("ad-live-prefs-{}", std::process::id()));
        let path = dir.join("missing.json");
        let prefs = load_live_prefs_from(&path);
        assert!(!prefs.enabled);
        assert_eq!(prefs.region, LiveRegion::Domestic);
        assert!(prefs.aec_enabled);
        assert_eq!(prefs.idle_timeout_secs, 60);
    }

    #[test]
    fn round_trips_saved_prefs() {
        let dir = std::env::temp_dir().join(format!("ad-live-prefs-rt-{}", std::process::id()));
        let path = dir.join(PREFS_FILE);
        let saved = save_live_prefs_to(
            &path,
            &LivePrefs {
                enabled: true,
                region: LiveRegion::Overseas,
                aec_enabled: true,
                idle_timeout_secs: 90,
            },
        )
        .expect("save prefs");
        let loaded = load_live_prefs_from(&path);
        assert_eq!(loaded, saved);
        let _ = fs::remove_dir_all(&dir);
    }
}
