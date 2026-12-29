//! Resident brain configuration, specialist roster, and task dispatch core.
//!
//! Default brain is the built-in `doctor` runtime so unattended duty never
//! depends on an external CLI being installed or healthy. Users may switch the
//! brain or bind task kinds to specialist runtimes (e.g. `claude-code`,
//! `codex`, `openclaw`, `hermes`). Memory, permissions, and fallback always
//! stay in Agent Doctor's core store.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::normalize_runtime;
use crate::store::SettingsStore;

/// Built-in runtime used as the default brain and ultimate fallback.
pub const DEFAULT_BRAIN_RUNTIME: &str = "doctor";

/// Settings meta key storing serialized [`BrainConfig`].
pub const BRAIN_CONFIG_META_KEY: &str = "proactive.brain_config.v1";

const PROACTIVE_LOG_HEADER: &str = "# 主动记录";
const PROACTIVE_LOG_FILENAME: &str = "proactive-log.md";
const MAX_PROACTIVE_LOG_ENTRIES: usize = 60;
const MAX_SUMMARY_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    #[default]
    General,
    Coding,
    Research,
    Computer,
    Ops,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DispatchPermission {
    /// Strict read-only inspection (default for unattended runs).
    #[default]
    Readonly,
    /// Writes allowed only behind an interactive confirmation card.
    ConfirmWrite,
    /// Writes allowed only after an explicit backup snapshot exists.
    WriteWithBackup,
}

/// One specialist role in the user's personal assistant roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecialistSlot {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub kinds: Vec<TaskKind>,
    pub runtime: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub fallback_runtime: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Persisted brain and specialist-routing configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainConfig {
    /// Resident brain runtime id. Defaults to built-in `doctor`, user-selectable.
    #[serde(default = "default_brain_runtime")]
    pub brain_runtime: String,
    /// Optional model override for the brain (e.g. a fast/cheap or local model).
    #[serde(default)]
    pub brain_model: Option<String>,
    /// Optional default specialist runtime when no role slot matches.
    #[serde(default)]
    pub default_worker_runtime: Option<String>,
    /// Ordered specialist slots; first enabled slot matching `TaskKind` wins.
    #[serde(default)]
    pub specialists: Vec<SpecialistSlot>,
    /// Whether completed dispatches append a summary entry to `proactive-log.md`.
    #[serde(default = "default_true")]
    pub remember_outcomes: bool,
}

impl Default for BrainConfig {
    fn default() -> Self {
        Self {
            brain_runtime: DEFAULT_BRAIN_RUNTIME.to_string(),
            brain_model: None,
            default_worker_runtime: None,
            specialists: Vec::new(),
            remember_outcomes: true,
        }
    }
}

/// A unit of work handed by the brain to the dispatcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchRequest {
    pub task_id: String,
    pub title: String,
    #[serde(default)]
    pub kind: TaskKind,
    pub prompt: String,
    #[serde(default)]
    pub project_path: Option<PathBuf>,
    #[serde(default)]
    pub workspace_name: Option<String>,
    /// Explicit runtime override for this single dispatch.
    #[serde(default)]
    pub preferred_runtime: Option<String>,
    #[serde(default)]
    pub permission: DispatchPermission,
    /// Base-owned context snippets (user goals, preferences, recent facts).
    #[serde(default)]
    pub context_notes: Vec<String>,
    #[serde(default)]
    pub browser_tools_enabled: bool,
    #[serde(default)]
    pub computer_use_enabled: bool,
}

/// Deterministic routing choice made by [`resolve_dispatch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchDecision {
    pub runtime: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub slot_id: Option<String>,
    pub fell_back: bool,
    pub reason: String,
}

/// Final result of one dispatched task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchOutcome {
    pub task_id: String,
    pub title: String,
    pub decision: DispatchDecision,
    pub succeeded: bool,
    pub summary: String,
    #[serde(default)]
    pub error: Option<String>,
    pub memory_entry_written: bool,
}

fn default_true() -> bool {
    true
}

fn default_brain_runtime() -> String {
    DEFAULT_BRAIN_RUNTIME.to_string()
}

fn clean_runtime(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(normalize_runtime(trimmed))
}

fn clean_opt_string(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

/// Load persisted [`BrainConfig`] from `settings.db`, falling back to defaults.
pub fn load_brain_config(store: &SettingsStore) -> Result<BrainConfig> {
    let Some(raw) = store.get_meta(BRAIN_CONFIG_META_KEY)? else {
        return Ok(BrainConfig::default());
    };
    let mut cfg: BrainConfig =
        serde_json::from_str(&raw).context("parse stored proactive brain config")?;
    if cfg.brain_runtime.trim().is_empty() {
        cfg.brain_runtime = DEFAULT_BRAIN_RUNTIME.to_string();
    } else {
        cfg.brain_runtime = normalize_runtime(&cfg.brain_runtime);
    }
    Ok(cfg)
}

/// Persist [`BrainConfig`] into `settings.db`.
pub fn save_brain_config(store: &SettingsStore, config: &BrainConfig) -> Result<()> {
    let mut normalized = config.clone();
    normalized.brain_runtime =
        clean_runtime(&normalized.brain_runtime).unwrap_or_else(default_brain_runtime);
    normalized.brain_model = clean_opt_string(normalized.brain_model.as_deref());
    normalized.default_worker_runtime = normalized
        .default_worker_runtime
        .as_deref()
        .and_then(clean_runtime);
    for slot in &mut normalized.specialists {
        slot.id = slot.id.trim().to_string();
        slot.label = slot.label.trim().to_string();
        slot.runtime = clean_runtime(&slot.runtime).unwrap_or_else(default_brain_runtime);
        slot.model = clean_opt_string(slot.model.as_deref());
        slot.fallback_runtime = slot.fallback_runtime.as_deref().and_then(clean_runtime);
    }
    let json = serde_json::to_string(&normalized).context("serialize proactive brain config")?;
    store.set_meta(BRAIN_CONFIG_META_KEY, &json)
}

/// Pick the runtime and model for a [`DispatchRequest`].
///
/// Precedence:
/// 1. `req.preferred_runtime` if set and available
/// 2. First enabled [`SpecialistSlot`] matching `req.kind` (or its fallback)
/// 3. `config.default_worker_runtime` if set and available
/// 4. `config.brain_runtime` if available
/// 5. Built-in `doctor` (always available fallback)
pub fn resolve_dispatch<F>(
    config: &BrainConfig,
    req: &DispatchRequest,
    is_available: F,
) -> DispatchDecision
where
    F: Fn(&str) -> bool,
{
    let available = |runtime: &str| runtime == DEFAULT_BRAIN_RUNTIME || is_available(runtime);
    let mut wanted_other = false;

    if let Some(preferred) = req.preferred_runtime.as_deref().and_then(clean_runtime) {
        if available(&preferred) {
            return DispatchDecision {
                runtime: preferred,
                model: None,
                slot_id: None,
                fell_back: false,
                reason: "explicit preferred runtime".to_string(),
            };
        }
        wanted_other = true;
    }

    if let Some(slot) = config
        .specialists
        .iter()
        .find(|slot| slot.enabled && slot.kinds.contains(&req.kind))
    {
        if let Some(runtime) = clean_runtime(&slot.runtime) {
            if available(&runtime) {
                return DispatchDecision {
                    runtime,
                    model: clean_opt_string(slot.model.as_deref()),
                    slot_id: Some(slot.id.clone()),
                    fell_back: wanted_other,
                    reason: format!("matched specialist slot '{}'", slot.id),
                };
            }
            wanted_other = true;
        }
        if let Some(fallback) = slot.fallback_runtime.as_deref().and_then(clean_runtime) {
            if available(&fallback) {
                return DispatchDecision {
                    runtime: fallback,
                    model: None,
                    slot_id: Some(slot.id.clone()),
                    fell_back: true,
                    reason: format!(
                        "specialist slot '{}' unavailable; used slot fallback",
                        slot.id
                    ),
                };
            }
        }
    }

    if let Some(worker) = config
        .default_worker_runtime
        .as_deref()
        .and_then(clean_runtime)
    {
        if available(&worker) {
            return DispatchDecision {
                runtime: worker,
                model: None,
                slot_id: None,
                fell_back: wanted_other,
                reason: if wanted_other {
                    "preferred specialist unavailable; used default worker".to_string()
                } else {
                    "default worker runtime".to_string()
                },
            };
        }
        wanted_other = true;
    }

    let brain = clean_runtime(&config.brain_runtime).unwrap_or_else(default_brain_runtime);
    if available(&brain) {
        return DispatchDecision {
            runtime: brain,
            model: clean_opt_string(config.brain_model.as_deref()),
            slot_id: None,
            fell_back: wanted_other,
            reason: if wanted_other {
                "specialist unavailable; fell back to brain runtime".to_string()
            } else {
                "handled by resident brain".to_string()
            },
        };
    }

    DispatchDecision {
        runtime: DEFAULT_BRAIN_RUNTIME.to_string(),
        model: clean_opt_string(config.brain_model.as_deref()),
        slot_id: None,
        fell_back: true,
        reason: "configured runtimes unavailable; fell back to built-in doctor".to_string(),
    }
}

/// Build the prompt handed to the chosen specialist, carrying base-owned
/// memory and permission boundaries so specialists stay stateless workers.
pub fn assemble_dispatch_prompt(req: &DispatchRequest, decision: &DispatchDecision) -> String {
    let mut sections: Vec<String> = Vec::new();

    let boundary = match req.permission {
        DispatchPermission::Readonly => {
            "Permission boundary: read-only. Inspect and report; do not modify files or run destructive commands."
        }
        DispatchPermission::ConfirmWrite => {
            "Permission boundary: ask for user confirmation before any file edit or state-changing action."
        }
        DispatchPermission::WriteWithBackup => {
            "Permission boundary: writes are authorized inside the project folder only; never edit runtime config files."
        }
    };
    sections.push(boundary.to_string());

    let notes: Vec<&str> = req
        .context_notes
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !notes.is_empty() {
        let mut block = String::from("Context from Agent Doctor memory:\n");
        for note in notes {
            block.push_str("- ");
            block.push_str(note);
            block.push('\n');
        }
        sections.push(block.trim_end().to_string());
    }

    if let Some(slot_id) = decision.slot_id.as_deref() {
        sections.push(format!(
            "Dispatched task ({title}) via specialist slot '{slot_id}':\n{prompt}",
            title = req.title.trim(),
            prompt = req.prompt.trim()
        ));
    } else {
        sections.push(format!(
            "Dispatched task ({title}):\n{prompt}",
            title = req.title.trim(),
            prompt = req.prompt.trim()
        ));
    }

    sections.join("\n\n")
}

/// Resolve the path to `wiki/proactive-log.md` for a project or global scope.
pub fn proactive_log_path(project_path: Option<&Path>) -> Result<PathBuf> {
    let base = match project_path {
        Some(path) => path.to_path_buf(),
        None => dirs::home_dir().context("cannot resolve home directory for proactive log")?,
    };
    Ok(base
        .join(".agent-doctor")
        .join("knowledge")
        .join("wiki")
        .join(PROACTIVE_LOG_FILENAME))
}

/// Append a completed dispatch summary to `wiki/proactive-log.md` using the
/// same bullet schema parsed by `desktop/src/chat/proactive/memory.ts`.
pub fn record_dispatch_outcome(
    project_path: Option<&Path>,
    outcome: &DispatchOutcome,
) -> Result<PathBuf> {
    let path = proactive_log_path(project_path)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create proactive wiki dir {}", parent.display()))?;
    }

    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = existing
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("- "))
        .map(ToOwned::to_owned)
        .collect();

    let (date, time) = utc_date_time_now();
    let title = sanitize_inline(&outcome.title, 80);
    let body_raw = if outcome.succeeded {
        outcome.summary.as_str()
    } else {
        outcome
            .error
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("执行未完成")
    };
    let body = sanitize_inline(body_raw, MAX_SUMMARY_CHARS);
    let entry = format!(
        "- {date} {time} [结论] {title}（{runtime}）：{body}",
        runtime = outcome.decision.runtime
    );
    lines.push(entry);
    if lines.len() > MAX_PROACTIVE_LOG_ENTRIES {
        let keep_from = lines.len() - MAX_PROACTIVE_LOG_ENTRIES;
        lines.drain(0..keep_from);
    }

    let mut out = String::from(PROACTIVE_LOG_HEADER);
    out.push_str("\n\n");
    for line in &lines {
        out.push_str(line);
        out.push('\n');
    }
    fs::write(&path, out).with_context(|| format!("write proactive log {}", path.display()))?;
    Ok(path)
}

fn sanitize_inline(raw: &str, max_chars: usize) -> String {
    let collapsed = raw
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = collapsed.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

fn utc_date_time_now() -> (String, String) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc_date_time(secs)
}

/// Convert UNIX epoch seconds into `("YYYY-MM-DD", "HH:MM")` in UTC.
fn format_utc_date_time(epoch_secs: u64) -> (String, String) {
    let days = (epoch_secs / 86_400) as i64;
    let secs_of_day = epoch_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;

    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    (
        format!("{year:04}-{month:02}-{day:02}"),
        format!("{hour:02}:{minute:02}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemorySecretBackend;
    use std::sync::Arc;

    fn temp_store() -> (tempfile::TempDir, SettingsStore) {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("settings.db");
        let store =
            SettingsStore::open_at(&db_path, Arc::new(MemorySecretBackend::default())).unwrap();
        (dir, store)
    }

    fn sample_request(kind: TaskKind) -> DispatchRequest {
        DispatchRequest {
            task_id: "task-1".to_string(),
            title: "检查构建脚本".to_string(),
            kind,
            prompt: "Inspect scripts/check.sh and summarize risks.".to_string(),
            project_path: None,
            workspace_name: None,
            preferred_runtime: None,
            permission: DispatchPermission::Readonly,
            context_notes: vec!["优先保证 Windows 兼容".to_string()],
            browser_tools_enabled: false,
            computer_use_enabled: false,
        }
    }

    #[test]
    fn brain_config_defaults_to_builtin_doctor_and_roundtrips() {
        let (_dir, store) = temp_store();
        let loaded = load_brain_config(&store).unwrap();
        assert_eq!(loaded.brain_runtime, DEFAULT_BRAIN_RUNTIME);
        assert!(loaded.remember_outcomes);

        let updated = BrainConfig {
            brain_runtime: "claude".to_string(),
            brain_model: Some("claude-sonnet".to_string()),
            default_worker_runtime: Some("codex".to_string()),
            specialists: vec![SpecialistSlot {
                id: "coding".to_string(),
                label: "写代码".to_string(),
                kinds: vec![TaskKind::Coding],
                runtime: "claude".to_string(),
                model: None,
                fallback_runtime: Some("codex".to_string()),
                enabled: true,
            }],
            remember_outcomes: true,
        };
        save_brain_config(&store, &updated).unwrap();

        let reloaded = load_brain_config(&store).unwrap();
        assert_eq!(reloaded.brain_runtime, "claude-code");
        assert_eq!(reloaded.default_worker_runtime.as_deref(), Some("codex"));
        assert_eq!(reloaded.specialists.len(), 1);
        assert_eq!(reloaded.specialists[0].runtime, "claude-code");
    }

    #[test]
    fn resolve_routes_to_matching_specialist_and_falls_back_cleanly() {
        let cfg = BrainConfig {
            brain_runtime: "doctor".to_string(),
            brain_model: Some("fast-model".to_string()),
            default_worker_runtime: Some("openclaw".to_string()),
            specialists: vec![SpecialistSlot {
                id: "coding".to_string(),
                label: "写代码".to_string(),
                kinds: vec![TaskKind::Coding],
                runtime: "claude-code".to_string(),
                model: Some("sonnet".to_string()),
                fallback_runtime: Some("codex".to_string()),
                enabled: true,
            }],
            remember_outcomes: true,
        };

        let coding = sample_request(TaskKind::Coding);
        let d1 = resolve_dispatch(&cfg, &coding, |r| r == "claude-code" || r == "codex");
        assert_eq!(d1.runtime, "claude-code");
        assert_eq!(d1.model.as_deref(), Some("sonnet"));
        assert_eq!(d1.slot_id.as_deref(), Some("coding"));
        assert!(!d1.fell_back);

        // Primary specialist missing -> slot fallback wins.
        let d2 = resolve_dispatch(&cfg, &coding, |r| r == "codex");
        assert_eq!(d2.runtime, "codex");
        assert_eq!(d2.slot_id.as_deref(), Some("coding"));
        assert!(d2.fell_back);

        // All external runtimes missing -> built-in doctor always catches it.
        let d3 = resolve_dispatch(&cfg, &coding, |_| false);
        assert_eq!(d3.runtime, "doctor");
        assert_eq!(d3.model.as_deref(), Some("fast-model"));
        assert!(d3.fell_back);
    }

    #[test]
    fn preferred_runtime_overrides_specialist_when_available() {
        let cfg = BrainConfig::default();
        let mut req = sample_request(TaskKind::General);
        req.preferred_runtime = Some("hermes".to_string());

        let d = resolve_dispatch(&cfg, &req, |r| r == "hermes");
        assert_eq!(d.runtime, "hermes");
        assert!(!d.fell_back);

        let d_missing = resolve_dispatch(&cfg, &req, |_| false);
        assert_eq!(d_missing.runtime, "doctor");
        assert!(d_missing.fell_back);
    }

    #[test]
    fn assemble_prompt_injects_memory_and_permission_boundary() {
        let req = sample_request(TaskKind::Coding);
        let decision = DispatchDecision {
            runtime: "claude-code".to_string(),
            model: None,
            slot_id: Some("coding".to_string()),
            fell_back: false,
            reason: "matched specialist slot 'coding'".to_string(),
        };
        let prompt = assemble_dispatch_prompt(&req, &decision);
        assert!(prompt.contains("read-only"));
        assert!(prompt.contains("优先保证 Windows 兼容"));
        assert!(prompt.contains("specialist slot 'coding'"));
        assert!(prompt.contains("Inspect scripts/check.sh"));
    }

    #[test]
    fn record_dispatch_outcome_writes_parseable_proactive_log() {
        let dir = tempfile::tempdir().unwrap();
        let outcome = DispatchOutcome {
            task_id: "task-1".to_string(),
            title: "检查构建脚本".to_string(),
            decision: DispatchDecision {
                runtime: "claude-code".to_string(),
                model: None,
                slot_id: Some("coding".to_string()),
                fell_back: false,
                reason: "matched".to_string(),
            },
            succeeded: true,
            summary: "所有检查均通过，未发现 Windows 路径问题。".to_string(),
            error: None,
            memory_entry_written: false,
        };

        let log_path = record_dispatch_outcome(Some(dir.path()), &outcome).unwrap();
        let content = fs::read_to_string(&log_path).unwrap();
        assert!(content.starts_with("# 主动记录\n\n- "));
        assert!(content.contains("[结论] 检查构建脚本（claude-code）：所有检查均通过"));
    }

    #[test]
    fn format_utc_date_time_known_epoch() {
        // 2026-12-29 00:00:00 UTC = 1798502400
        let (date, time) = format_utc_date_time(1_798_502_400 + 3_660);
        assert_eq!(date, "2026-12-29");
        assert_eq!(time, "01:01");
    }
}
