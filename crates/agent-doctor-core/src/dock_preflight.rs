//! Dock one-click agent environment preflight.
//!
//! Aggregates existing doctor/probe checks (including mode drift) and provider
//! cooldown state. Results are cached behind the zero-token path fingerprint
//! from `proactive::gate` so automatic refreshes skip work when configs are
//! unchanged. A manual `force` refresh always recomputes.

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::doctor::run_doctor;
use crate::proactive::{evaluate_paths_fingerprint, ChangeSignal};
use crate::probe::{probe_runtime, ProbeStatus, RuntimeProbeReport};
use crate::profile::agent_profile_path;
use crate::runtime::all_adapters;
use crate::setup::{
    cooldown_reason, list_provider_cooldowns, personal_providers_path, ProviderCooldownStatus,
};
use crate::store::{open_settings_store, ProactiveGateState, SettingsStore};

const PREFLIGHT_TASK_ID: &str = "dock-agent-preflight";
const PREFLIGHT_REPORT_META: &str = "dock_preflight_report_v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightHealth {
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePreflight {
    pub runtime_id: String,
    pub display_name: String,
    pub health: PreflightHealth,
    pub reason: String,
    pub repair_preview_available: bool,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockPreflightReport {
    pub fingerprint: String,
    pub cached: bool,
    pub ok: usize,
    pub warn: usize,
    pub error: usize,
    pub runtimes: Vec<RuntimePreflight>,
    pub cooldowns: Vec<ProviderCooldownStatus>,
}

fn collect_config_fingerprint_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(profile) = agent_profile_path() {
        paths.push(profile);
    }
    if let Some(providers) = personal_providers_path() {
        paths.push(providers);
    }
    for adapter in all_adapters() {
        paths.extend(adapter.all_config_paths());
    }
    paths.sort();
    paths.dedup();
    paths
}

fn classify_probe(report: &RuntimeProbeReport) -> (PreflightHealth, String, Vec<String>) {
    let mut sources = Vec::new();
    let mut health = PreflightHealth::Ok;
    let mut reason = String::new();

    for check in &report.checks {
        let is_drift = check.id.starts_with("mode.")
            || check.id.starts_with("runtime.env_stale")
            || check.id.starts_with("runtime.model_unroutable");
        match check.status {
            ProbeStatus::Fail => {
                health = PreflightHealth::Error;
                if reason.is_empty() {
                    reason = check.message.clone();
                }
                if is_drift {
                    if !sources.iter().any(|s| s == "mode_drift") {
                        sources.push("mode_drift".into());
                    }
                } else if !sources.iter().any(|s| s == "probe") {
                    sources.push("probe".into());
                }
            }
            ProbeStatus::Warn => {
                if health == PreflightHealth::Ok {
                    health = PreflightHealth::Warn;
                    if reason.is_empty() {
                        reason = check.message.clone();
                    }
                }
                if is_drift {
                    if !sources.iter().any(|s| s == "mode_drift") {
                        sources.push("mode_drift".into());
                    }
                } else if !sources.iter().any(|s| s == "probe") {
                    sources.push("probe".into());
                }
            }
            _ => {}
        }
    }

    if reason.is_empty() {
        reason = "就绪".into();
    }
    (health, reason, sources)
}

fn apply_cooldown(
    mut item: RuntimePreflight,
    cooldowns: &[ProviderCooldownStatus],
) -> RuntimePreflight {
    if cooldowns.is_empty() {
        return item;
    }
    // Native subscription runtimes do not ride the personal-provider failover map.
    if crate::setup::is_native_subscription(&item.runtime_id) {
        return item;
    }
    let Some(cool) = cooldowns.first() else {
        return item;
    };
    if !item.sources.iter().any(|s| s == "provider_cooldown") {
        item.sources.push("provider_cooldown".into());
    }
    if item.health == PreflightHealth::Ok {
        item.health = PreflightHealth::Warn;
        item.reason = cooldown_reason(cool);
    } else if !item.reason.contains("冷却") {
        item.reason = format!("{}；{}", item.reason, cooldown_reason(cool));
    }
    item
}

fn tally(runtimes: &[RuntimePreflight]) -> (usize, usize, usize) {
    let mut ok = 0;
    let mut warn = 0;
    let mut error = 0;
    for rt in runtimes {
        match rt.health {
            PreflightHealth::Ok => ok += 1,
            PreflightHealth::Warn => warn += 1,
            PreflightHealth::Error => error += 1,
        }
    }
    (ok, warn, error)
}

fn persist_report(
    store: &SettingsStore,
    signal: &ChangeSignal,
    report: &DockPreflightReport,
) -> Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let prev = store.get_proactive_gate_state(PREFLIGHT_TASK_ID)?;
    store.set_proactive_gate_state(&ProactiveGateState {
        task_id: PREFLIGHT_TASK_ID.to_string(),
        fingerprint: signal.fingerprint.clone(),
        last_checked_ms: now,
        last_changed_ms: if signal.changed {
            now
        } else {
            prev.map(|s| s.last_changed_ms).unwrap_or(now)
        },
    })?;
    store.set_meta(PREFLIGHT_REPORT_META, &serde_json::to_string(report)?)?;
    Ok(())
}

fn load_cached_report(store: &SettingsStore, fingerprint: &str) -> Option<DockPreflightReport> {
    let raw = store.get_meta(PREFLIGHT_REPORT_META).ok().flatten()?;
    let mut report: DockPreflightReport = serde_json::from_str(&raw).ok()?;
    if report.fingerprint != fingerprint {
        return None;
    }
    report.cached = true;
    Some(report)
}

fn compute_report(fingerprint: String) -> Result<DockPreflightReport> {
    let doctor = run_doctor();
    let cooldowns = list_provider_cooldowns();
    // Prefer active provider cooldown first for stable copy.
    let mut ordered_cooldowns = cooldowns;
    if let Ok(doc) = crate::setup::list_personal_providers() {
        if let Some(active) = doc.active_id.as_deref() {
            ordered_cooldowns.sort_by_key(|c| if c.provider_id == active { 0 } else { 1 });
        }
    }

    let mut runtimes = Vec::new();
    for rt in doctor.runtimes.iter().filter(|r| r.installed) {
        let probe = match probe_runtime(&rt.id) {
            Ok(report) => report,
            Err(err) => {
                runtimes.push(apply_cooldown(
                    RuntimePreflight {
                        runtime_id: rt.id.clone(),
                        display_name: rt.display_name.clone(),
                        health: PreflightHealth::Error,
                        reason: format!("探针失败：{err:#}"),
                        repair_preview_available: true,
                        sources: vec!["probe".into()],
                    },
                    &ordered_cooldowns,
                ));
                continue;
            }
        };
        let (health, reason, sources) = classify_probe(&probe);
        let incomplete = rt.incomplete_install;
        let mut item = RuntimePreflight {
            runtime_id: rt.id.clone(),
            display_name: rt.display_name.clone(),
            health: if incomplete && health == PreflightHealth::Ok {
                PreflightHealth::Warn
            } else {
                health
            },
            reason: if incomplete && health == PreflightHealth::Ok {
                "安装不完整，待修复".into()
            } else {
                reason
            },
            repair_preview_available: true,
            sources: if incomplete && sources.is_empty() {
                vec!["probe".into()]
            } else {
                sources
            },
        };
        if incomplete && !item.sources.iter().any(|s| s == "probe") {
            item.sources.push("probe".into());
        }
        runtimes.push(apply_cooldown(item, &ordered_cooldowns));
    }

    let (ok, warn, error) = tally(&runtimes);
    Ok(DockPreflightReport {
        fingerprint,
        cached: false,
        ok,
        warn,
        error,
        runtimes,
        cooldowns: ordered_cooldowns,
    })
}

/// Run Dock agent preflight. When `force` is false and the config fingerprint
/// is unchanged, returns the cached report.
pub fn run_dock_preflight(force: bool) -> Result<DockPreflightReport> {
    let store = open_settings_store()?;
    let paths = collect_config_fingerprint_paths();
    let prev = store
        .get_proactive_gate_state(PREFLIGHT_TASK_ID)?
        .map(|s| s.fingerprint);
    let signal = evaluate_paths_fingerprint(&paths, prev.as_deref());

    if !force && !signal.changed {
        if let Some(cached) = load_cached_report(&store, &signal.fingerprint) {
            return Ok(cached);
        }
    }

    let report = compute_report(signal.fingerprint.clone())?;
    persist_report(&store, &signal, &report)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::{ProbeCheck, ProbeSeverity};
    use crate::repair_types::SensitivityLevel;
    use crate::setup::{clear_provider_cooldown, remember_provider_outage};

    fn check(id: &str, status: ProbeStatus, message: &str) -> ProbeCheck {
        ProbeCheck::new(
            id,
            id,
            status,
            match status {
                ProbeStatus::Fail => ProbeSeverity::Error,
                ProbeStatus::Warn => ProbeSeverity::Warning,
                _ => ProbeSeverity::Info,
            },
            message,
            SensitivityLevel::Public,
        )
    }

    #[test]
    fn classify_probe_maps_fail_warn_and_mode_drift_source() {
        let report = RuntimeProbeReport {
            runtime_id: "claude-code".into(),
            display_name: "Claude Code".into(),
            binary_name: "claude".into(),
            checks: vec![
                check("binary.exists", ProbeStatus::Pass, "ok"),
                check("mode.overlay_mismatch", ProbeStatus::Warn, "URL drift"),
            ],
            facts: vec![],
        };
        let (health, reason, sources) = classify_probe(&report);
        assert_eq!(health, PreflightHealth::Warn);
        assert_eq!(reason, "URL drift");
        assert!(sources.contains(&"mode_drift".to_string()));

        let report = RuntimeProbeReport {
            runtime_id: "codex".into(),
            display_name: "Codex".into(),
            binary_name: "codex".into(),
            checks: vec![check("config.schema", ProbeStatus::Fail, "bad json")],
            facts: vec![],
        };
        let (health, reason, sources) = classify_probe(&report);
        assert_eq!(health, PreflightHealth::Error);
        assert_eq!(reason, "bad json");
        assert!(sources.contains(&"probe".to_string()));
    }

    #[test]
    fn apply_cooldown_promotes_ok_to_warn_and_tags_source() {
        clear_provider_cooldown("preflight-test-provider");
        remember_provider_outage(Some("preflight-test-provider"), "429 rate limit");
        let cools = list_provider_cooldowns();
        // May be empty if provider id is not in the personal list — synthesize.
        let cools = if cools.is_empty() {
            vec![ProviderCooldownStatus {
                provider_id: "preflight-test-provider".into(),
                provider_name: "Test".into(),
                outage: "down".into(),
                remaining_ms: 30_000,
            }]
        } else {
            cools
        };
        let item = RuntimePreflight {
            runtime_id: "hermes".into(),
            display_name: "Hermes".into(),
            health: PreflightHealth::Ok,
            reason: "就绪".into(),
            repair_preview_available: true,
            sources: vec![],
        };
        let next = apply_cooldown(item, &cools);
        assert_eq!(next.health, PreflightHealth::Warn);
        assert!(next.sources.contains(&"provider_cooldown".to_string()));
        assert!(
            next.reason.contains("冷却")
                || next.reason.contains("Test")
                || next.reason.contains("服务商")
        );
        clear_provider_cooldown("preflight-test-provider");
    }

    #[test]
    fn paths_fingerprint_changes_when_file_updates() {
        let dir = std::env::temp_dir().join(format!(
            "ad-dock-preflight-fp-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("providers.json");
        std::fs::write(&file, "v1").unwrap();
        let s1 = evaluate_paths_fingerprint(std::slice::from_ref(&file), None);
        assert!(s1.changed);
        let s2 = evaluate_paths_fingerprint(std::slice::from_ref(&file), Some(&s1.fingerprint));
        assert!(!s2.changed);
        std::fs::write(&file, "v2-changed").unwrap();
        // Ensure mtime advances on coarse filesystems.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&file, "v2-changed-more").unwrap();
        let s3 = evaluate_paths_fingerprint(std::slice::from_ref(&file), Some(&s2.fingerprint));
        assert!(s3.changed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tally_counts_health_buckets() {
        let rows = vec![
            RuntimePreflight {
                runtime_id: "a".into(),
                display_name: "A".into(),
                health: PreflightHealth::Ok,
                reason: String::new(),
                repair_preview_available: true,
                sources: vec![],
            },
            RuntimePreflight {
                runtime_id: "b".into(),
                display_name: "B".into(),
                health: PreflightHealth::Warn,
                reason: String::new(),
                repair_preview_available: true,
                sources: vec![],
            },
            RuntimePreflight {
                runtime_id: "c".into(),
                display_name: "C".into(),
                health: PreflightHealth::Error,
                reason: String::new(),
                repair_preview_available: true,
                sources: vec![],
            },
        ];
        assert_eq!(tally(&rows), (1, 1, 1));
    }
}
