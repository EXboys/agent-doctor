//! Layer 2 (Gate): zero-token, zero-subprocess local change detection.
//!
//! Computes deterministic SHA-256 fingerprints over workspace files or `.git`
//! metadata so unattended schedules skip model inference when nothing changed.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::{ProactiveGateState, SettingsStore};

const MAX_SCANNED_FILES: usize = 4000;
const MAX_DELTA_NAMES: usize = 5;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "__pycache__",
    ".agent-doctor",
    ".claude",
    ".dsh",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    #[default]
    None,
    WorkspaceMtime,
    GitDiff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSignal {
    pub changed: bool,
    pub fingerprint: String,
    pub reason: String,
    pub delta_summary: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn mtime_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_ignored_dir(name: &str) -> bool {
    IGNORED_DIRS.contains(&name)
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, u64, u64)>) {
    if out.len() >= MAX_SCANNED_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .collect();
    paths.sort();

    for path in paths {
        if out.len() >= MAX_SCANNED_FILES {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if is_ignored_dir(name) {
                continue;
            }
            collect_files(root, &path, out);
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, meta.len(), mtime_ms(&meta)));
        }
    }
}

fn hash_workspace_mtime(workspace: &Path) -> (String, String) {
    let mut files = Vec::new();
    collect_files(workspace, workspace, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    for (rel, size, mt) in &files {
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(size.to_le_bytes());
        hasher.update(mt.to_le_bytes());
    }
    let fingerprint = format!("{:x}", hasher.finalize());

    let mut newest = files.clone();
    newest.sort_by_key(|a| std::cmp::Reverse(a.2));
    let sample: Vec<String> = newest
        .into_iter()
        .take(MAX_DELTA_NAMES)
        .map(|(rel, _, _)| rel)
        .collect();
    let summary = if sample.is_empty() {
        String::new()
    } else {
        format!(
            "共扫描 {} 个文件，最近改动：{}",
            files.len(),
            sample.join("、")
        )
    };
    (fingerprint, summary)
}

fn hash_git_metadata(workspace: &Path) -> Option<(String, String)> {
    let git_dir = workspace.join(".git");
    if !git_dir.is_dir() {
        return None;
    }
    let head_path = git_dir.join("HEAD");
    let head_raw = fs::read_to_string(&head_path).ok()?;
    let head_trimmed = head_raw.trim();

    let mut hasher = Sha256::new();
    hasher.update(b"HEAD:");
    hasher.update(head_trimmed.as_bytes());

    let mut ref_label = head_trimmed.to_string();
    if let Some(ref_rel) = head_trimmed.strip_prefix("ref:").map(str::trim) {
        ref_label = ref_rel.to_string();
        let ref_file = git_dir.join(ref_rel);
        if let Ok(commit) = fs::read_to_string(&ref_file) {
            hasher.update(b"\0REF:");
            hasher.update(commit.trim().as_bytes());
        } else if let Ok(packed) = fs::read_to_string(git_dir.join("packed-refs")) {
            for line in packed.lines() {
                if line.ends_with(ref_rel) {
                    hasher.update(b"\0PACKED:");
                    hasher.update(line.trim().as_bytes());
                    break;
                }
            }
        }
    }

    if let Ok(index_meta) = fs::metadata(git_dir.join("index")) {
        hasher.update(b"\0INDEX:");
        hasher.update(index_meta.len().to_le_bytes());
        hasher.update(mtime_ms(&index_meta).to_le_bytes());
    }

    let (ws_hash, ws_summary) = hash_workspace_mtime(workspace);
    hasher.update(b"\0WS:");
    hasher.update(ws_hash.as_bytes());

    let fingerprint = format!("{:x}", hasher.finalize());
    let summary = if ws_summary.is_empty() {
        format!("仓库引用：{ref_label}")
    } else {
        format!("仓库引用：{ref_label}；{ws_summary}")
    };
    Some((fingerprint, summary))
}

/// Fingerprint an explicit file list (size + mtime + path).
///
/// Used by Dock agent preflight so ignored workspace dirs like `.claude` /
/// `.dsh` still participate when they are named config paths.
pub fn evaluate_paths_fingerprint(
    paths: &[PathBuf],
    previous_fingerprint: Option<&str>,
) -> ChangeSignal {
    let mut files: Vec<(String, u64, u64)> = Vec::new();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(path) else {
            // Missing path still affects the fingerprint so create/delete is visible.
            files.push((path.to_string_lossy().replace('\\', "/"), 0, 0));
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            files.push((
                path.to_string_lossy().replace('\\', "/"),
                meta.len(),
                mtime_ms(&meta),
            ));
        } else if meta.is_dir() {
            // Directory presence/mtime only — do not recurse (callers pass files).
            files.push((
                format!("{}/", path.to_string_lossy().replace('\\', "/")),
                0,
                mtime_ms(&meta),
            ));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);

    let mut hasher = Sha256::new();
    for (rel, size, mt) in &files {
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(size.to_le_bytes());
        hasher.update(mt.to_le_bytes());
    }
    let fingerprint = format!("{:x}", hasher.finalize());
    let sample: Vec<String> = files
        .iter()
        .take(MAX_DELTA_NAMES)
        .map(|(rel, _, _)| rel.clone())
        .collect();
    let delta_summary = if sample.is_empty() {
        String::new()
    } else {
        format!("配置文件 {} 个：{}", files.len(), sample.join("、"))
    };

    if let Some(prev) = previous_fingerprint.filter(|s| !s.is_empty()) {
        if prev == fingerprint {
            return ChangeSignal {
                changed: false,
                fingerprint,
                reason: "unchanged".to_string(),
                delta_summary: String::new(),
            };
        }
        return ChangeSignal {
            changed: true,
            fingerprint,
            reason: "changed".to_string(),
            delta_summary,
        };
    }

    ChangeSignal {
        changed: true,
        fingerprint,
        reason: "first_run".to_string(),
        delta_summary,
    }
}

/// Evaluate a gate against a previous fingerprint without touching any database.
pub fn evaluate_gate(
    kind: GateKind,
    workspace_path: Option<&Path>,
    previous_fingerprint: Option<&str>,
) -> ChangeSignal {
    if kind == GateKind::None {
        return ChangeSignal {
            changed: true,
            fingerprint: String::new(),
            reason: "gate_disabled".to_string(),
            delta_summary: String::new(),
        };
    }

    let Some(root) = workspace_path.filter(|p| p.is_dir()) else {
        return ChangeSignal {
            changed: true,
            fingerprint: String::new(),
            reason: "workspace_missing_fallback".to_string(),
            delta_summary: String::new(),
        };
    };

    let (fingerprint, delta_summary) = match kind {
        GateKind::GitDiff => hash_git_metadata(root).unwrap_or_else(|| hash_workspace_mtime(root)),
        GateKind::WorkspaceMtime => hash_workspace_mtime(root),
        GateKind::None => unreachable!(),
    };

    if let Some(prev) = previous_fingerprint.filter(|s| !s.is_empty()) {
        if prev == fingerprint {
            return ChangeSignal {
                changed: false,
                fingerprint,
                reason: "unchanged".to_string(),
                delta_summary: String::new(),
            };
        }
        return ChangeSignal {
            changed: true,
            fingerprint,
            reason: "changed".to_string(),
            delta_summary,
        };
    }

    ChangeSignal {
        changed: true,
        fingerprint,
        reason: "first_run".to_string(),
        delta_summary,
    }
}

/// Evaluate a task's gate using persisted state in `SettingsStore` and update it.
pub fn check_and_record_gate(
    store: &SettingsStore,
    task_id: &str,
    kind: GateKind,
    workspace_path: Option<&Path>,
) -> Result<ChangeSignal> {
    let prev = store.get_proactive_gate_state(task_id)?;
    let prev_fp = prev.as_ref().map(|s| s.fingerprint.as_str());
    let signal = evaluate_gate(kind, workspace_path, prev_fp);

    if kind != GateKind::None && !signal.fingerprint.is_empty() {
        let now = now_ms();
        let last_changed_ms = if signal.changed {
            now
        } else {
            prev.map(|s| s.last_changed_ms).unwrap_or(now)
        };
        store.set_proactive_gate_state(&ProactiveGateState {
            task_id: task_id.to_string(),
            fingerprint: signal.fingerprint.clone(),
            last_checked_ms: now,
            last_changed_ms,
        })?;
    }

    Ok(signal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemorySecretBackend;
    use std::sync::Arc;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ad-proactive-gate-{tag}-{}", now_ms()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn workspace_mtime_gate_skips_unchanged_and_ignores_noise_dirs() {
        let dir = temp_dir("mtime");
        fs::write(dir.join("notes.md"), "v1").unwrap();
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::write(dir.join("node_modules/pkg.js"), "ignored").unwrap();

        let s1 = evaluate_gate(GateKind::WorkspaceMtime, Some(&dir), None);
        assert!(s1.changed);
        assert_eq!(s1.reason, "first_run");

        // Changing a file inside ignored node_modules must NOT trigger a change.
        fs::write(dir.join("node_modules/pkg.js"), "ignored-v2-longer").unwrap();
        let s2 = evaluate_gate(GateKind::WorkspaceMtime, Some(&dir), Some(&s1.fingerprint));
        assert!(!s2.changed);
        assert_eq!(s2.reason, "unchanged");

        // Changing a tracked file MUST trigger a change.
        fs::write(dir.join("notes.md"), "v2-updated-content").unwrap();
        let s3 = evaluate_gate(GateKind::WorkspaceMtime, Some(&dir), Some(&s2.fingerprint));
        assert!(s3.changed);
        assert_eq!(s3.reason, "changed");
        assert!(s3.delta_summary.contains("notes.md"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn git_diff_gate_detects_ref_changes_and_falls_back_without_git() {
        let dir = temp_dir("git");
        fs::write(dir.join("README.md"), "hello").unwrap();

        // Without .git, falls back cleanly to workspace_mtime.
        let no_git = evaluate_gate(GateKind::GitDiff, Some(&dir), None);
        assert!(no_git.changed);

        // With .git, ref update triggers a change even when working files stay identical.
        fs::create_dir_all(dir.join(".git/refs/heads")).unwrap();
        fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(dir.join(".git/refs/heads/main"), "1111111\n").unwrap();

        let g1 = evaluate_gate(GateKind::GitDiff, Some(&dir), None);
        let g2 = evaluate_gate(GateKind::GitDiff, Some(&dir), Some(&g1.fingerprint));
        assert!(!g2.changed);

        fs::write(dir.join(".git/refs/heads/main"), "2222222\n").unwrap();
        let g3 = evaluate_gate(GateKind::GitDiff, Some(&dir), Some(&g2.fingerprint));
        assert!(g3.changed);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_and_record_gate_persists_fingerprint_in_settings_store() {
        let dir = temp_dir("store");
        // Keep the settings database outside the scanned folder. Writing the
        // fingerprint must not look like a project change on the next check.
        let db_dir = temp_dir("store-db");
        fs::write(dir.join("a.txt"), "hello").unwrap();
        let db_path = db_dir.join("settings.db");
        let store =
            SettingsStore::open_at(&db_path, Arc::new(MemorySecretBackend::default())).unwrap();

        let r1 =
            check_and_record_gate(&store, "sched-1", GateKind::WorkspaceMtime, Some(&dir)).unwrap();
        assert!(r1.changed);

        let r2 =
            check_and_record_gate(&store, "sched-1", GateKind::WorkspaceMtime, Some(&dir)).unwrap();
        assert!(!r2.changed);

        let saved = store.get_proactive_gate_state("sched-1").unwrap().unwrap();
        assert_eq!(saved.fingerprint, r1.fingerprint);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&db_dir);
    }

    #[test]
    fn paths_fingerprint_detects_create_and_update() {
        let dir = temp_dir("paths");
        let file = dir.join("agent.json");
        let missing = evaluate_paths_fingerprint(std::slice::from_ref(&file), None);
        assert!(missing.changed);
        fs::write(&file, "{}").unwrap();
        let s1 = evaluate_paths_fingerprint(std::slice::from_ref(&file), None);
        let s2 = evaluate_paths_fingerprint(std::slice::from_ref(&file), Some(&s1.fingerprint));
        assert!(!s2.changed);
        fs::write(&file, "{\"a\":1}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&file, "{\"a\":2}").unwrap();
        let s3 = evaluate_paths_fingerprint(std::slice::from_ref(&file), Some(&s2.fingerprint));
        assert!(s3.changed);
        let _ = fs::remove_dir_all(&dir);
    }
}
