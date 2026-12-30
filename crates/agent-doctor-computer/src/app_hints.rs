//! Per-app execution hints: built-in playbooks for common desktop apps plus a
//! lightweight self-healing cache (`app-hints.json`) of AX sparsity and
//! verified shortcuts/menus/labels.
//!
//! Stored inside the computer-hand config folder as an execution cache — never
//! a second user-facing memory system.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_APPS: usize = 64;
const MAX_SHORTCUTS: usize = 6;
const MAX_MENUS: usize = 5;
const MAX_LABELS: usize = 6;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ScoredHint {
    text: String,
    hits: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AppHintEntry {
    /// Whether this app's accessibility tree is typically sparse (self-drawn /
    /// Electron / Canvas), so local Vision OCR should run in parallel with AX.
    #[serde(default)]
    sparse_ax: bool,
    #[serde(default)]
    shortcuts: Vec<ScoredHint>,
    #[serde(default)]
    menus: Vec<ScoredHint>,
    #[serde(default)]
    labels: Vec<ScoredHint>,
    #[serde(default)]
    updated_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AppHintsStore {
    #[serde(default)]
    apps: HashMap<String, AppHintEntry>,
}

struct BuiltinPlaybook {
    sparse_ax: bool,
    tip: &'static str,
}

fn builtin_playbook(app: &str) -> Option<BuiltinPlaybook> {
    let key = normalize_app_key(app);
    match key.as_str() {
        "wechat" | "微信" => Some(BuiltinPlaybook {
            sparse_ax: true,
            tip: "Self-drawn UI (OCR enabled); Cmd+F searches contacts/chats, Enter opens chat.",
        }),
        "safari" | "google chrome" | "chrome" | "arc" | "microsoft edge" | "edge" | "firefox" => {
            Some(BuiltinPlaybook {
                sparse_ax: false,
                tip:
                    "Cmd+L focuses address bar, Cmd+T new tab, Cmd+W close tab, Cmd+F find on page.",
            })
        }
        "finder" | "访达" => Some(BuiltinPlaybook {
            sparse_ax: false,
            tip: "Cmd+Shift+G goes to folder path, Cmd+F searches, Cmd+N opens new window.",
        }),
        "feishu" | "lark" | "飞书" | "dingtalk" | "钉钉" => Some(BuiltinPlaybook {
            sparse_ax: true,
            tip: "Self-drawn Electron UI (OCR enabled); Cmd+K jumps to chats/docs, Cmd+F searches.",
        }),
        "notes" | "备忘录" => Some(BuiltinPlaybook {
            sparse_ax: false,
            tip: "Cmd+N creates a new note, Cmd+F searches notes.",
        }),
        "wps office" | "wps" | "microsoft excel" | "excel" | "numbers" => Some(BuiltinPlaybook {
            sparse_ax: false,
            tip: "Prefer screen_menu for Export/Save As; Cmd+S saves, Cmd+F finds.",
        }),
        "jianyingpro" | "capcut" | "剪映" | "剪映专业版" => Some(BuiltinPlaybook {
            sparse_ax: true,
            tip: "Canvas/timeline UI (OCR enabled); use screen_zoom for small toolbar icons.",
        }),
        "visual studio code" | "code" | "cursor" => Some(BuiltinPlaybook {
            sparse_ax: true,
            tip: "Cmd+P opens file, Cmd+Shift+P opens command palette, Cmd+F finds.",
        }),
        _ => None,
    }
}

fn normalize_app_key(app: &str) -> String {
    app.trim().to_ascii_lowercase()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn store_path() -> Option<PathBuf> {
    agent_doctor_core::store::agent_doctor_config_dir().map(|dir| dir.join("app-hints.json"))
}

fn load_from_disk(path: &Path) -> AppHintsStore {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_to_disk(path: &Path, store: &AppHintsStore) {
    let Some(parent) = path.parent() else {
        return;
    };
    let _ = fs::create_dir_all(parent);
    let Ok(payload) = serde_json::to_string_pretty(store) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, payload).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

static STORE: OnceLock<Mutex<AppHintsStore>> = OnceLock::new();

fn with_store<R>(f: impl FnOnce(&mut AppHintsStore) -> (R, bool)) -> R {
    let mutex = STORE.get_or_init(|| {
        let loaded = store_path().map(|p| load_from_disk(&p)).unwrap_or_default();
        Mutex::new(loaded)
    });
    let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
    let (res, dirty) = f(&mut guard);
    if dirty {
        evict_lru(&mut guard);
        if let Some(path) = store_path() {
            save_to_disk(&path, &guard);
        }
    }
    res
}

fn evict_lru(store: &mut AppHintsStore) {
    while store.apps.len() > MAX_APPS {
        let oldest = store
            .apps
            .iter()
            .min_by_key(|(_, entry)| entry.updated_at)
            .map(|(k, _)| k.clone());
        let Some(key) = oldest else {
            break;
        };
        store.apps.remove(&key);
    }
}

fn bump_hint(list: &mut Vec<ScoredHint>, text: &str, max_len: usize) -> bool {
    let clean = text.trim();
    if clean.is_empty() || clean.chars().count() > 64 {
        return false;
    }
    if let Some(item) = list.iter_mut().find(|h| h.text.eq_ignore_ascii_case(clean)) {
        item.hits = item.hits.saturating_add(1);
    } else {
        list.push(ScoredHint {
            text: clean.to_string(),
            hits: 1,
        });
    }
    list.sort_by(|a, b| b.hits.cmp(&a.hits).then_with(|| a.text.cmp(&b.text)));
    list.truncate(max_len);
    true
}

fn drop_hint(list: &mut Vec<ScoredHint>, text: &str) -> bool {
    let clean = text.trim();
    let before = list.len();
    list.retain(|h| !h.text.eq_ignore_ascii_case(clean));
    list.len() != before
}

/// True when this app is known (by built-in playbook or prior observation) to
/// have a sparse accessibility tree, so Vision OCR can run in parallel with AX.
pub(crate) fn is_sparse_ax(app: &str) -> bool {
    let key = normalize_app_key(app);
    if key.is_empty() {
        return false;
    }
    if builtin_playbook(&key).map(|b| b.sparse_ax).unwrap_or(false) {
        return true;
    }
    with_store(|store| {
        let sparse = store.apps.get(&key).map(|e| e.sparse_ax).unwrap_or(false);
        (sparse, false)
    })
}

/// Update whether `app` has a sparse AX tree based on the observed AX control count.
pub(crate) fn record_ax_density(app: &str, ax_count: usize, sparse_threshold: usize) {
    let key = normalize_app_key(app);
    if key.is_empty() {
        return;
    }
    let sparse = ax_count < sparse_threshold;
    with_store(|store| {
        let entry = store.apps.entry(key).or_default();
        if entry.sparse_ax == sparse && entry.updated_at > 0 {
            return ((), false);
        }
        entry.sparse_ax = sparse;
        entry.updated_at = now_secs();
        ((), true)
    });
}

/// Record a verified modifier shortcut (e.g. `cmd+f`, `cmd+shift+g`) that
/// succeeded on `app`. Plain navigation/typing keys are ignored.
pub(crate) fn record_shortcut(app: &str, key_spec: &str) {
    let app_key = normalize_app_key(app);
    let spec = key_spec.trim().to_ascii_lowercase();
    if app_key.is_empty()
        || !(spec.contains("cmd+") || spec.contains("command+") || spec.contains("ctrl+"))
    {
        return;
    }
    with_store(|store| {
        let entry = store.apps.entry(app_key).or_default();
        let changed = bump_hint(&mut entry.shortcuts, &spec, MAX_SHORTCUTS);
        if changed {
            entry.updated_at = now_secs();
        }
        ((), changed)
    });
}

/// Record a verified menu path (e.g. `["文件", "导出"]`) that succeeded on `app`.
pub(crate) fn record_menu(app: &str, names: &[String]) {
    let app_key = normalize_app_key(app);
    if app_key.is_empty() || names.is_empty() {
        return;
    }
    let joined = names
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" > ");
    if joined.is_empty() {
        return;
    }
    with_store(|store| {
        let entry = store.apps.entry(app_key).or_default();
        let changed = bump_hint(&mut entry.menus, &joined, MAX_MENUS);
        if changed {
            entry.updated_at = now_secs();
        }
        ((), changed)
    });
}

/// Record a verified control label click that succeeded on `app`.
pub(crate) fn record_label(app: &str, label: &str) {
    let app_key = normalize_app_key(app);
    if app_key.is_empty() {
        return;
    }
    with_store(|store| {
        let entry = store.apps.entry(app_key).or_default();
        let changed = bump_hint(&mut entry.labels, label, MAX_LABELS);
        if changed {
            entry.updated_at = now_secs();
        }
        ((), changed)
    });
}

/// Evict a label that failed to match on `app` so stale hints self-heal.
pub(crate) fn penalize_label(app: &str, label: &str) {
    let app_key = normalize_app_key(app);
    if app_key.is_empty() {
        return;
    }
    with_store(|store| {
        let Some(entry) = store.apps.get_mut(&app_key) else {
            return ((), false);
        };
        let changed = drop_hint(&mut entry.labels, label);
        if changed {
            entry.updated_at = now_secs();
        }
        ((), changed)
    });
}

/// Format a compact 1–2 line hint for `app` to attach to `screen_look` /
/// `screen_open` replies. Returns `None` when nothing useful is known yet.
pub(crate) fn format_prompt_hint(app: &str) -> Option<String> {
    let key = normalize_app_key(app);
    if key.is_empty() {
        return None;
    }
    let builtin = builtin_playbook(&key);
    let learned = with_store(|store| (store.apps.get(&key).cloned(), false));
    format_hint_parts(app.trim(), builtin.as_ref(), learned.as_ref())
}

fn format_hint_parts(
    display_name: &str,
    builtin: Option<&BuiltinPlaybook>,
    learned: Option<&AppHintEntry>,
) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(b) = builtin {
        parts.push(b.tip.to_string());
    } else if learned.map(|e| e.sparse_ax).unwrap_or(false) {
        parts.push("Self-drawn/sparse AX UI (local OCR enabled).".to_string());
    }
    if let Some(entry) = learned {
        if !entry.shortcuts.is_empty() {
            let list = entry
                .shortcuts
                .iter()
                .take(4)
                .map(|h| h.text.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("verified shortcuts: {list}"));
        }
        if !entry.menus.is_empty() {
            let list = entry
                .menus
                .iter()
                .take(3)
                .map(|h| h.text.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("verified menus: {list}"));
        }
        if !entry.labels.is_empty() {
            let list = entry
                .labels
                .iter()
                .take(4)
                .map(|h| h.text.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("known controls: {list}"));
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("App hints ({display_name}): {}", parts.join(" | ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_playbooks_cover_common_chinese_and_english_apps() {
        let wechat = builtin_playbook("微信").unwrap();
        assert!(wechat.sparse_ax);
        assert!(wechat.tip.contains("Cmd+F"));

        let safari = builtin_playbook("Safari").unwrap();
        assert!(!safari.sparse_ax);
        assert!(safari.tip.contains("Cmd+L"));

        let jianying = builtin_playbook("剪映").unwrap();
        assert!(jianying.sparse_ax);
    }

    #[test]
    fn bump_and_drop_hints_rank_by_hits_and_self_heal() {
        let mut list = Vec::new();
        bump_hint(&mut list, "cmd+f", MAX_SHORTCUTS);
        bump_hint(&mut list, "cmd+k", MAX_SHORTCUTS);
        bump_hint(&mut list, "cmd+k", MAX_SHORTCUTS);
        assert_eq!(list[0].text, "cmd+k");
        assert_eq!(list[0].hits, 2);

        assert!(drop_hint(&mut list, "cmd+f"));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn format_hint_parts_merges_builtin_and_learned_into_one_compact_line() {
        let builtin = builtin_playbook("微信");
        let learned = AppHintEntry {
            sparse_ax: true,
            shortcuts: vec![ScoredHint {
                text: "cmd+f".into(),
                hits: 3,
            }],
            menus: vec![],
            labels: vec![ScoredHint {
                text: "发送".into(),
                hits: 5,
            }],
            updated_at: 1,
        };
        let line = format_hint_parts("微信", builtin.as_ref(), Some(&learned)).unwrap();
        assert!(line.starts_with("App hints (微信):"));
        assert!(line.contains("Cmd+F"));
        assert!(line.contains("verified shortcuts: cmd+f"));
        assert!(line.contains("known controls: 发送"));
    }
}
