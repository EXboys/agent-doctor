//! Persistent local state for proactive dispatch ledger & per-schedule bindings
//! stored in `settings.db` (single source of truth on this computer).

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::dispatch::TaskKind;
use crate::SettingsStore;

pub const DISPATCH_LEDGER_META_KEY: &str = "proactive.dispatch_ledger.v1";
pub const SCHEDULE_BINDINGS_META_KEY: &str = "proactive.schedule_bindings.v1";
pub const DISPATCH_LEDGER_MAX_ENTRIES: usize = 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DispatchLedgerEntry {
    pub session_id: String,
    pub task_kind: TaskKind,
    pub runtime: String,
    #[serde(default)]
    pub slot_id: Option<String>,
    #[serde(default)]
    pub role_label: Option<String>,
    pub reason: String,
    #[serde(default)]
    pub fell_back: bool,
    pub decided_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleBindingRecord {
    #[serde(default)]
    pub project_name: String,
    #[serde(default)]
    pub runtime: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProactiveLocalState {
    #[serde(default)]
    pub dispatch_ledger: Vec<DispatchLedgerEntry>,
    #[serde(default)]
    pub schedule_bindings: BTreeMap<String, ScheduleBindingRecord>,
}

fn normalize_ledger(entries: &[DispatchLedgerEntry]) -> Vec<DispatchLedgerEntry> {
    let mut sorted: Vec<DispatchLedgerEntry> = entries
        .iter()
        .filter(|e| !e.session_id.trim().is_empty() && !e.runtime.trim().is_empty())
        .cloned()
        .map(|mut e| {
            e.session_id = e.session_id.trim().to_string();
            e.runtime = e.runtime.trim().to_string();
            e.slot_id = e
                .slot_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            e.role_label = e
                .role_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            e
        })
        .collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.decided_at_ms));

    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(sorted.len().min(DISPATCH_LEDGER_MAX_ENTRIES));
    for entry in sorted {
        if seen.insert(entry.session_id.clone()) {
            out.push(entry);
            if out.len() >= DISPATCH_LEDGER_MAX_ENTRIES {
                break;
            }
        }
    }
    out
}

fn normalize_bindings(
    bindings: &BTreeMap<String, ScheduleBindingRecord>,
) -> BTreeMap<String, ScheduleBindingRecord> {
    let mut out = BTreeMap::new();
    for (key, rec) in bindings {
        let clean_key = key.trim();
        if clean_key.is_empty() {
            continue;
        }
        let project_name = rec.project_name.trim().to_string();
        let runtime = rec.runtime.trim().to_string();
        if project_name.is_empty() && runtime.is_empty() {
            continue;
        }
        out.insert(
            clean_key.to_string(),
            ScheduleBindingRecord {
                project_name,
                runtime,
            },
        );
    }
    out
}

pub fn load_dispatch_ledger(store: &SettingsStore) -> Result<Vec<DispatchLedgerEntry>> {
    let Some(raw) = store.get_meta(DISPATCH_LEDGER_META_KEY)? else {
        return Ok(Vec::new());
    };
    let parsed: Vec<DispatchLedgerEntry> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(normalize_ledger(&parsed))
}

pub fn save_dispatch_ledger(
    store: &SettingsStore,
    entries: &[DispatchLedgerEntry],
) -> Result<Vec<DispatchLedgerEntry>> {
    let normalized = normalize_ledger(entries);
    let json = serde_json::to_string(&normalized)?;
    store.set_meta(DISPATCH_LEDGER_META_KEY, &json)?;
    Ok(normalized)
}

pub fn load_schedule_bindings(
    store: &SettingsStore,
) -> Result<BTreeMap<String, ScheduleBindingRecord>> {
    let Some(raw) = store.get_meta(SCHEDULE_BINDINGS_META_KEY)? else {
        return Ok(BTreeMap::new());
    };
    let parsed: BTreeMap<String, ScheduleBindingRecord> =
        serde_json::from_str(&raw).unwrap_or_default();
    Ok(normalize_bindings(&parsed))
}

pub fn save_schedule_bindings(
    store: &SettingsStore,
    bindings: &BTreeMap<String, ScheduleBindingRecord>,
) -> Result<BTreeMap<String, ScheduleBindingRecord>> {
    let normalized = normalize_bindings(bindings);
    let json = serde_json::to_string(&normalized)?;
    store.set_meta(SCHEDULE_BINDINGS_META_KEY, &json)?;
    Ok(normalized)
}

pub fn load_proactive_local_state(store: &SettingsStore) -> Result<ProactiveLocalState> {
    Ok(ProactiveLocalState {
        dispatch_ledger: load_dispatch_ledger(store)?,
        schedule_bindings: load_schedule_bindings(store)?,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::store::MemorySecretBackend;
    use tempfile::tempdir;

    #[test]
    fn ledger_round_trip_dedups_and_caps_at_60() {
        let dir = tempdir().unwrap();
        let store = SettingsStore::open_at(
            &dir.path().join("settings.db"),
            Arc::new(MemorySecretBackend::default()),
        )
        .unwrap();

        let mut entries = Vec::new();
        for i in 0..70 {
            entries.push(DispatchLedgerEntry {
                session_id: format!("sess-{i}"),
                task_kind: TaskKind::Coding,
                runtime: "claude-code".into(),
                slot_id: Some("coding".into()),
                role_label: Some("写代码".into()),
                reason: "specialist".into(),
                fell_back: false,
                decided_at_ms: 1_700_000_000_000 + i,
            });
        }
        // Duplicate session with newer timestamp should win
        entries.push(DispatchLedgerEntry {
            session_id: "sess-69".into(),
            task_kind: TaskKind::Ops,
            runtime: "doctor".into(),
            slot_id: None,
            role_label: None,
            reason: "fallback".into(),
            fell_back: true,
            decided_at_ms: 1_700_000_000_999,
        });

        let saved = save_dispatch_ledger(&store, &entries).unwrap();
        assert_eq!(saved.len(), DISPATCH_LEDGER_MAX_ENTRIES);
        assert_eq!(saved[0].session_id, "sess-69");
        assert_eq!(saved[0].runtime, "doctor");
        assert!(saved[0].fell_back);

        let loaded = load_proactive_local_state(&store).unwrap();
        assert_eq!(loaded.dispatch_ledger, saved);
    }

    #[test]
    fn bindings_round_trip_trims_and_prunes_empty_rows() {
        let dir = tempdir().unwrap();
        let store = SettingsStore::open_at(
            &dir.path().join("settings.db"),
            Arc::new(MemorySecretBackend::default()),
        )
        .unwrap();

        let mut bindings = BTreeMap::new();
        bindings.insert(
            " job-1 ".into(),
            ScheduleBindingRecord {
                project_name: " demo ".into(),
                runtime: " codex ".into(),
            },
        );
        bindings.insert(
            "job-empty".into(),
            ScheduleBindingRecord {
                project_name: "  ".into(),
                runtime: "".into(),
            },
        );

        let saved = save_schedule_bindings(&store, &bindings).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved["job-1"].project_name, "demo");
        assert_eq!(saved["job-1"].runtime, "codex");

        let loaded = load_proactive_local_state(&store).unwrap();
        assert_eq!(loaded.schedule_bindings, saved);
    }
}
