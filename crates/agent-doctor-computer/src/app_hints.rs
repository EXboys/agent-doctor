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
const MAX_AVOID: usize = 5;
const MAX_WORKFLOWS: usize = 4;
const AVOID_MIN_FAILS: u32 = 2;
const WORKFLOW_MIN_HITS: u32 = 2;
/// Hints reuse a flow after two runs; offering it to the person takes one more.
const SKILL_MIN_HITS: u32 = 3;
const WORKFLOW_WINDOW_SECS: u64 = 25;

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
    /// Repeated failures (e.g. control clicks that failed >= 2x) to avoid retrying.
    #[serde(default)]
    avoid: Vec<ScoredHint>,
    /// Multi-step action sequences that repeatedly succeeded on this app.
    #[serde(default)]
    workflows: Vec<ScoredHint>,
    /// Surfaces involved when this app participates in cross-surface workflows
    /// (e.g. `file`, `browser`, `shell`, `computer`).
    #[serde(default)]
    hybrid_surfaces: Vec<String>,
    /// Natural-language parameter names extracted from parameterized workflows
    /// (e.g. `文件`, `联系人`, `表格`).
    #[serde(default)]
    hybrid_params: Vec<String>,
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
    /// Use gentler human-like typing and click cadence for apps with strict anti-bot checks.
    human_pace: bool,
    tip: &'static str,
}

fn builtin_playbook(app: &str) -> Option<BuiltinPlaybook> {
    let key = normalize_app_key(app);
    match key.as_str() {
        "wechat" | "微信" => Some(BuiltinPlaybook {
            sparse_ax: true,
            human_pace: true,
            tip: "Self-drawn UI (OCR enabled); Cmd+F searches contacts/chats, Enter opens chat.",
        }),
        "xiaohongshu" | "小红书" | "douyin" | "抖音" | "taobao" | "淘宝" | "alipay" | "支付宝"
        | "pinduoduo" | "拼多多" | "jd" | "京东" => Some(BuiltinPlaybook {
            sparse_ax: true,
            human_pace: true,
            tip: "Anti-bot sensitive app (gentle human cadence enabled); prefer natural GUI clicks and typing.",
        }),
        "safari" | "google chrome" | "chrome" | "arc" | "microsoft edge" | "edge" | "firefox" => {
            Some(BuiltinPlaybook {
                sparse_ax: false,
                human_pace: false,
                tip:
                    "Cmd+L focuses address bar, Cmd+T new tab, Cmd+W close tab, Cmd+F find on page.",
            })
        }
        "finder" | "访达" => Some(BuiltinPlaybook {
            sparse_ax: false,
            human_pace: false,
            tip: "Cmd+Shift+G goes to folder path, Cmd+F searches, Cmd+N opens new window.",
        }),
        "feishu" | "lark" | "飞书" | "dingtalk" | "钉钉" => Some(BuiltinPlaybook {
            sparse_ax: true,
            human_pace: true,
            tip: "Self-drawn Electron UI (OCR enabled); Cmd+K jumps to chats/docs, Cmd+F searches.",
        }),
        "notes" | "备忘录" => Some(BuiltinPlaybook {
            sparse_ax: false,
            human_pace: false,
            tip: "Cmd+N creates a new note, Cmd+F searches notes.",
        }),
        "wps office" | "wps" | "microsoft excel" | "excel" | "numbers" => Some(BuiltinPlaybook {
            sparse_ax: false,
            human_pace: false,
            tip: "Prefer screen_menu for Export/Save As; Cmd+S saves, Cmd+F finds.",
        }),
        "jianyingpro" | "capcut" | "剪映" | "剪映专业版" => Some(BuiltinPlaybook {
            sparse_ax: true,
            human_pace: false,
            tip: "Canvas/timeline UI (OCR enabled); use screen_zoom for small toolbar icons.",
        }),
        "visual studio code" | "code" | "cursor" => Some(BuiltinPlaybook {
            sparse_ax: true,
            human_pace: false,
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

/// Reject strings that look like API keys, secrets, emails, or long digit
/// sequences (phone/card/ID numbers) so sensitive data is never persisted into
/// `app-hints.json` or fed back into future prompts.
fn is_sensitive_hint(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("sk-")
        || lower.contains("ghp_")
        || lower.contains("aiza")
        || lower.contains("bearer ")
        || lower.contains("password")
        || lower.contains("secret")
        || lower.contains("token")
        || lower.contains("密码")
        || lower.contains("验证码")
    {
        return true;
    }
    if text.contains('@') && text.contains('.') && !text.starts_with("@e") {
        return true;
    }
    let digit_run = text
        .split(|c: char| !c.is_ascii_digit())
        .map(str::len)
        .max()
        .unwrap_or(0);
    if digit_run >= 8 {
        return true;
    }
    let hex_or_tok_run = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .map(str::len)
        .max()
        .unwrap_or(0);
    if hex_or_tok_run >= 28 {
        return true;
    }
    false
}

fn bump_hint(list: &mut Vec<ScoredHint>, text: &str, max_len: usize) -> bool {
    let clean = text.trim();
    if clean.is_empty() || clean.chars().count() > 64 || is_sensitive_hint(clean) {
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

/// True when this app has strict anti-bot / risk-control checks and should use
/// a gentler human-like click and typing cadence.
pub(crate) fn is_human_pace(app: &str) -> bool {
    let key = normalize_app_key(app);
    if key.is_empty() {
        return false;
    }
    builtin_playbook(&key)
        .map(|b| b.human_pace)
        .unwrap_or(false)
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

/// Evict a label that failed to match on `app` so stale hints self-heal, and
/// record it in the failure-avoidance list so repeated dead ends are surfaced.
pub(crate) fn penalize_label(app: &str, label: &str) {
    let app_key = normalize_app_key(app);
    if app_key.is_empty() {
        return;
    }
    let clean = label.trim();
    with_store(|store| {
        let entry = store.apps.entry(app_key).or_default();
        let dropped = drop_hint(&mut entry.labels, clean);
        let avoided = if !clean.is_empty() {
            bump_hint(&mut entry.avoid, &format!("click \"{clean}\""), MAX_AVOID)
        } else {
            false
        };
        let changed = dropped || avoided;
        if changed {
            entry.updated_at = now_secs();
        }
        ((), changed)
    });
}

/// Clear a failure-avoidance entry once that action succeeds again.
pub(crate) fn clear_avoid(app: &str, note: &str) {
    let app_key = normalize_app_key(app);
    if app_key.is_empty() {
        return;
    }
    with_store(|store| {
        let Some(entry) = store.apps.get_mut(&app_key) else {
            return ((), false);
        };
        let changed = drop_hint(&mut entry.avoid, note);
        if changed {
            entry.updated_at = now_secs();
        }
        ((), changed)
    });
}

struct RecentTrail {
    app_key: String,
    steps: Vec<(u64, String)>,
}

static TRAIL: OnceLock<Mutex<RecentTrail>> = OnceLock::new();

/// Track a successful step in the rolling per-app trail. When a multi-step
/// sequence (2–3 steps ending in an action like `enter` or `menu`) repeats,
/// promote it into `entry.workflows` so future runs and Skill drafts reuse it.
pub(crate) fn record_step(app: &str, step_tag: &str) {
    let app_key = normalize_app_key(app);
    let tag = step_tag.trim();
    if app_key.is_empty() || tag.is_empty() {
        return;
    }
    let now = now_secs();
    let trail = TRAIL.get_or_init(|| {
        Mutex::new(RecentTrail {
            app_key: String::new(),
            steps: Vec::new(),
        })
    });
    let sequence = {
        let mut guard = trail.lock().unwrap_or_else(|e| e.into_inner());
        if guard.app_key != app_key {
            guard.app_key = app_key.clone();
            guard.steps.clear();
        }
        guard
            .steps
            .retain(|(ts, _)| now.saturating_sub(*ts) <= WORKFLOW_WINDOW_SECS);
        if guard.steps.last().map(|(_, t)| t.as_str()) != Some(tag) {
            guard.steps.push((now, tag.to_string()));
            if guard.steps.len() > 4 {
                let drop_n = guard.steps.len() - 4;
                guard.steps.drain(0..drop_n);
            }
        }
        let finishes_flow = tag == "key:enter" || tag == "key:return" || tag.starts_with("menu:");
        if finishes_flow && guard.steps.len() >= 2 {
            let take_n = guard.steps.len().min(3);
            let start = guard.steps.len() - take_n;
            let seq = guard.steps[start..]
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join(" -> ");
            guard.steps.clear();
            Some(seq)
        } else {
            None
        }
    };
    if let Some(seq) = sequence {
        with_store(|store| {
            let entry = store.apps.entry(app_key).or_default();
            let changed = bump_hint(&mut entry.workflows, &seq, MAX_WORKFLOWS);
            if changed {
                entry.updated_at = now;
            }
            ((), changed)
        });
    }
}

/// Record a verified cross-surface parameterized workflow (e.g. file/browser +
/// desktop computer hand) so repeated executions automatically graduate into a
/// reusable parameterized `SKILL.md` with `{param}` placeholders.
pub(crate) fn record_hybrid_workflow(
    app: &str,
    surfaces: &[&str],
    steps: &[String],
    params: &[String],
) {
    let app_key = normalize_app_key(app);
    if app_key.is_empty() || steps.is_empty() {
        return;
    }
    let seq = steps
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" -> ");
    if seq.is_empty() {
        return;
    }
    let now = now_secs();
    with_store(|store| {
        let entry = store.apps.entry(app_key).or_default();
        let mut changed = bump_hint(&mut entry.workflows, &seq, MAX_WORKFLOWS);
        for surface in surfaces {
            let s = surface.trim().to_ascii_lowercase();
            if !s.is_empty() && !entry.hybrid_surfaces.contains(&s) {
                entry.hybrid_surfaces.push(s);
                changed = true;
            }
        }
        for param in params {
            let p = param.trim().trim_matches(|c| c == '{' || c == '}');
            if !p.is_empty() && !entry.hybrid_params.iter().any(|x| x == p) {
                entry.hybrid_params.push(p.to_string());
                changed = true;
            }
        }
        if changed {
            entry.updated_at = now;
        }
        ((), changed)
    });
}

/// Clear all learned per-app hints from memory and disk (`app-hints.json`).
pub(crate) fn clear_all() {
    with_store(|store| {
        if store.apps.is_empty() {
            return ((), false);
        }
        store.apps.clear();
        ((), true)
    });
}

/// Build a reusable Markdown Skill draft for `app` when repeated multi-step
/// workflows have been observed, ready to feed into the existing Skill system.
pub(crate) fn suggested_skill_draft(app: &str) -> Option<String> {
    let key = normalize_app_key(app);
    if key.is_empty() {
        return None;
    }
    let learned = with_store(|store| (store.apps.get(&key).cloned(), false))?;
    build_skill_draft(app.trim(), &learned)
}

/// List every app that currently has a learned multi-step workflow ready to
/// save as a reusable cross-model `SKILL.md` file.
pub(crate) fn list_suggested_skill_drafts() -> Vec<(String, String)> {
    let entries: Vec<(String, AppHintEntry)> = with_store(|store| {
        (
            store
                .apps
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            false,
        )
    });
    let mut out = Vec::new();
    for (name, learned) in entries {
        if let Some(md) = build_skill_draft(&name, &learned) {
            out.push((name, md));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn extract_template_params(flows: &[&str], explicit: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for p in explicit {
        let cleaned = p.trim().trim_matches(|c| c == '{' || c == '}');
        if !cleaned.is_empty() && !out.iter().any(|x| x == cleaned) {
            out.push(cleaned.to_string());
        }
    }
    for flow in flows {
        let mut rest = *flow;
        while let Some(open) = rest.find('{') {
            rest = &rest[open + 1..];
            let Some(close) = rest.find('}') else {
                break;
            };
            let name = rest[..close].trim();
            if !name.is_empty()
                && name.len() <= 24
                && !name.contains('{')
                && !out.iter().any(|x| x == name)
            {
                out.push(name.to_string());
            }
            rest = &rest[close + 1..];
        }
    }
    out
}

fn collect_surfaces(flows: &[&str], explicit: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for s in explicit {
        let norm = s.trim().to_ascii_lowercase();
        if !norm.is_empty() && !out.contains(&norm) {
            out.push(norm);
        }
    }
    for flow in flows {
        for tag in ["file", "shell", "browser", "computer"] {
            let marker = format!("[{tag}]");
            if flow.contains(&marker) && !out.iter().any(|x| x == tag) {
                out.push(tag.to_string());
            }
        }
    }
    if out.is_empty() {
        out.push("computer".to_string());
    }
    out
}

/// Typing, scrolling, Enter and everyday edit shortcuts work in every app, so
/// they say nothing about this one.
fn is_generic_step(step: &str) -> bool {
    let step = step.trim().to_ascii_lowercase();
    let (kind, value) = step.split_once(':').unwrap_or((step.as_str(), ""));
    match kind {
        "type" | "scroll" | "paste" | "copy" | "double_click" | "right_click" => true,
        "click" | "menu" => value.trim().is_empty(),
        "key" => match value.rsplit_once('+') {
            None => true,
            Some((_, key)) => matches!(key.trim(), "a" | "c" | "v" | "x" | "z" | "s"),
        },
        _ => false,
    }
}

/// Worth keeping only when at least one step names a button, menu or the like.
fn is_specific_flow(flow: &str) -> bool {
    flow.split("->").any(|step| !is_generic_step(step))
}

fn build_skill_draft(name: &str, learned: &AppHintEntry) -> Option<String> {
    let flows: Vec<&str> = learned
        .workflows
        .iter()
        .filter(|h| h.hits >= SKILL_MIN_HITS && is_specific_flow(&h.text))
        .map(|h| h.text.as_str())
        .collect();
    if flows.is_empty() {
        return None;
    }
    let slug: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let skill_name = if slug.is_empty() {
        "computer-workflow".to_string()
    } else {
        format!("computer-{slug}")
    };
    let surfaces = collect_surfaces(&flows, &learned.hybrid_surfaces);
    let params = extract_template_params(&flows, &learned.hybrid_params);
    let surfaces_line = surfaces.join(", ");
    let params_line = params.join(", ");
    let mut md = format!(
        "---\nname: {skill_name}\nsource: computer-self-evolution\nsurfaces: {surfaces_line}\n"
    );
    if !params.is_empty() {
        md.push_str(&format!("params: {params_line}\n"));
    }
    md.push_str(&format!(
        "description: {name} 的高频桌面操作流程（由本机已验证轨迹自动整理，可跨模型复用）。\n---\n\n# {name} 常用操作技能\n"
    ));
    if !surfaces.is_empty() {
        md.push_str("\n## 涉及执行面\n");
        for s in &surfaces {
            md.push_str(&format!("- {s}\n"));
        }
    }
    if !params.is_empty() {
        md.push_str("\n## 可替换参数\n");
        for p in &params {
            md.push_str(&format!("- {{{p}}}\n"));
        }
    }
    md.push_str("\n## 已验证的高频步骤\n");
    for flow in flows {
        md.push_str(&format!("- `{flow}`\n"));
    }
    if !learned.shortcuts.is_empty() {
        let keys = learned
            .shortcuts
            .iter()
            .take(4)
            .map(|h| h.text.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        md.push_str(&format!("\n## 常用快捷键\n- {keys}\n"));
    }
    Some(md)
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
        let proven_flows: Vec<&str> = entry
            .workflows
            .iter()
            .filter(|h| h.hits >= WORKFLOW_MIN_HITS)
            .take(2)
            .map(|h| h.text.as_str())
            .collect();
        if !proven_flows.is_empty() {
            parts.push(format!("proven flows: {}", proven_flows.join("; ")));
        }
        let pitfalls: Vec<&str> = entry
            .avoid
            .iter()
            .filter(|h| h.hits >= AVOID_MIN_FAILS)
            .take(2)
            .map(|h| h.text.as_str())
            .collect();
        if !pitfalls.is_empty() {
            parts.push(format!(
                "avoid repeating (failed before, try shortcut or screen_zoom): {}",
                pitfalls.join(", ")
            ));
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
        assert!(wechat.human_pace);
        assert!(wechat.tip.contains("Cmd+F"));
        assert!(is_human_pace("WeChat"));
        assert!(is_human_pace("小红书"));
        assert!(!is_human_pace("Finder"));
        assert!(!is_human_pace("Xcode"));

        let safari = builtin_playbook("Safari").unwrap();
        assert!(!safari.sparse_ax);
        assert!(!safari.human_pace);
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

        // Sensitive strings must be dropped before persisting.
        assert!(!bump_hint(&mut list, "sk-1234567890abcdef", MAX_LABELS));
        assert!(!bump_hint(&mut list, "user@example.com", MAX_LABELS));
        assert!(!bump_hint(&mut list, "13800138000", MAX_LABELS));
        assert!(!bump_hint(&mut list, "输入密码", MAX_LABELS));
        assert!(bump_hint(&mut list, "发送", MAX_LABELS));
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
            avoid: vec![
                ScoredHint {
                    text: "click \"隐藏按钮\" failed".into(),
                    hits: 1,
                },
                ScoredHint {
                    text: "click \"不存在\" failed".into(),
                    hits: 2,
                },
            ],
            workflows: vec![ScoredHint {
                text: "key:cmd+f -> type -> key:return".into(),
                hits: 3,
            }],
            hybrid_surfaces: vec!["file".into(), "computer".into()],
            hybrid_params: vec!["文件".into(), "联系人".into()],
            updated_at: 1,
        };
        let line = format_hint_parts("微信", builtin.as_ref(), Some(&learned)).unwrap();
        assert!(line.starts_with("App hints (微信):"));
        assert!(line.contains("Cmd+F"));
        assert!(line.contains("verified shortcuts: cmd+f"));
        assert!(line.contains("known controls: 发送"));
        assert!(line.contains("proven flows: key:cmd+f -> type -> key:return"));
        assert!(line.contains(
            "avoid repeating (failed before, try shortcut or screen_zoom): click \"不存在\" failed"
        ));
        assert!(!line.contains("隐藏按钮"));

        let draft = build_skill_draft("微信", &learned).unwrap();
        assert!(draft.contains("# 微信 常用操作技能"));
        assert!(draft.contains("surfaces: file, computer"));
        assert!(draft.contains("params: 文件, 联系人"));
        assert!(draft.contains("## 可替换参数"));
        assert!(draft.contains("- {文件}"));
        assert!(draft.contains("`key:cmd+f -> type -> key:return`"));
        assert!(draft.contains("cmd+f"));
    }

    #[test]
    fn skill_drafts_need_a_specific_step_and_three_runs() {
        let entry = |text: &str, hits: u32| AppHintEntry {
            workflows: vec![ScoredHint {
                text: text.into(),
                hits,
            }],
            ..Default::default()
        };
        assert!(build_skill_draft("textedit", &entry("type -> key:enter", 9)).is_none());
        assert!(build_skill_draft("textedit", &entry("key:cmd+v -> key:return", 9)).is_none());
        assert!(build_skill_draft("textedit", &entry("click:发送 -> key:enter", 2)).is_none());
        assert!(build_skill_draft("textedit", &entry("click:发送 -> key:enter", 3)).is_some());
        assert!(build_skill_draft("textedit", &entry("type -> menu:File > Save", 3)).is_some());
    }
}
