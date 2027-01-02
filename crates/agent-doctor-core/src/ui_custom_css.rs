//! `user.css` layer of the UI customization directory.
//!
//! `~/.agent-doctor/custom/user.css` is a free-form stylesheet the user (or the
//! built-in agent) can write for layout and styling that the structured
//! `manifest.json` tokens do not cover. It is snapshotted, undone and reset
//! together with the manifest. The on/off switch lives in its own small file
//! (`user_css_state.json`) so existing `manifest.json` files stay untouched.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::{
    append_intent, differs_from_official, list_snapshot_files, load_intents, manifest_path, now_ms,
    pending_path, push_snapshot, read_json, sanitize_customization, write_json_atomic,
    CustomIntent, UiCustomState, UiCustomization,
};
use crate::store::atomic_file::{atomic_write_file, FileLock};

/// Hard cap for `user.css`; larger files are ignored instead of injected.
pub const MAX_USER_CSS_BYTES: usize = 128 * 1024;

/// One snapshot holds the manifest and the `user.css` layer captured together.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SnapshotRecord {
    #[serde(flatten)]
    customization: UiCustomization,
    /// `None` for snapshots written before `user.css` existed.
    #[serde(default)]
    user_css: Option<String>,
    #[serde(default)]
    user_css_enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UserCssToggle {
    #[serde(default = "enabled_default")]
    enabled: bool,
}

fn enabled_default() -> bool {
    true
}

pub(super) fn user_css_path(root: &Path) -> PathBuf {
    root.join("user.css")
}

fn toggle_path(root: &Path) -> PathBuf {
    root.join("user_css_state.json")
}

/// Serialize every read-modify-write of the customization directory across
/// threads and processes (settings UI, chat customization, tray escape hatch).
pub(super) fn lock_custom_dir(root: &Path) -> Result<FileLock> {
    fs::create_dir_all(root)?;
    FileLock::acquire(&root.join(".ui-custom"))
}

/// Read `user.css`. Missing, unreadable, non-UTF-8 or oversized files read as
/// empty; NUL bytes are stripped so they can never reach the stylesheet.
pub fn read_user_css(root: &Path) -> String {
    let path = user_css_path(root);
    let Ok(meta) = fs::metadata(&path) else {
        return String::new();
    };
    if !meta.is_file() || meta.len() as usize > MAX_USER_CSS_BYTES {
        return String::new();
    }
    let Ok(bytes) = fs::read(&path) else {
        return String::new();
    };
    if bytes.len() > MAX_USER_CSS_BYTES {
        return String::new();
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return String::new();
    };
    text.replace('\0', "")
}

/// Validate CSS coming from the app before it is written.
pub fn sanitize_user_css(css: &str) -> Result<String> {
    let cleaned = css.replace('\0', "");
    if cleaned.len() > MAX_USER_CSS_BYTES {
        bail!(
            "自定义样式太大了（{} KB），最多支持 {} KB。",
            cleaned.len() / 1024,
            MAX_USER_CSS_BYTES / 1024
        );
    }
    Ok(cleaned)
}

pub fn user_css_enabled(root: &Path) -> bool {
    read_json::<UserCssToggle>(&toggle_path(root))
        .ok()
        .flatten()
        .map(|t| t.enabled)
        .unwrap_or(true)
}

fn write_user_css(root: &Path, css: &str) -> Result<()> {
    fs::create_dir_all(root)?;
    atomic_write_file(&user_css_path(root), css.as_bytes())
        .with_context(|| format!("write {}", user_css_path(root).display()))
}

fn write_enabled(root: &Path, enabled: bool) -> Result<()> {
    write_json_atomic(&toggle_path(root), &UserCssToggle { enabled })
}

/// Fill the `user.css` fields of a state built from the manifest.
pub(super) fn attach_into(root: &Path, mut state: UiCustomState) -> UiCustomState {
    attach_user_css(root, &mut state);
    state
}

pub(super) fn attach_user_css(root: &Path, state: &mut UiCustomState) {
    state.user_css = read_user_css(root);
    state.user_css_enabled = user_css_enabled(root);
    if !state.user_css.trim().is_empty() {
        state.has_customization = true;
    }
}

pub(super) fn write_snapshot_record(
    root: &Path,
    target: &Path,
    current: &UiCustomization,
) -> Result<()> {
    let record = SnapshotRecord {
        customization: current.clone(),
        user_css: Some(read_user_css(root)),
        user_css_enabled: Some(user_css_enabled(root)),
    };
    write_json_atomic(target, &record)
}

fn current_manifest(root: &Path, official: &UiCustomization) -> UiCustomization {
    read_json::<UiCustomization>(&manifest_path(root))
        .ok()
        .flatten()
        .map(|c| sanitize_customization(&c))
        .unwrap_or_else(|| sanitize_customization(official))
}

fn record_css_intent(root: &Path, version: &str, prompt: Option<&str>, summary: &str) {
    let prompt = prompt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(summary);
    let _ = append_intent(
        root,
        CustomIntent {
            timestamp_ms: now_ms(),
            app_version: version.to_string(),
            user_prompt: prompt.to_string(),
            summary: summary.to_string(),
            changed_fields: vec!["user_css".to_string()],
        },
    );
}

fn state_after(root: &Path, official: &UiCustomization) -> Result<UiCustomState> {
    let incoming = sanitize_customization(official);
    let active = current_manifest(root, official);
    let mut state = UiCustomState {
        has_customization: differs_from_official(&active, &incoming),
        active,
        intents: load_intents(root),
        undo_count: list_snapshot_files(root).len(),
        pending_update: read_json(&pending_path(root)).ok().flatten(),
        recovery_notice: None,
        user_css: String::new(),
        user_css_enabled: true,
    };
    attach_user_css(root, &mut state);
    Ok(state)
}

/// Replace `user.css` (snapshotting the previous state first). Saving non-empty
/// CSS also turns the layer back on, so a fresh edit is always visible.
pub fn save_user_css(
    root: &Path,
    official: &UiCustomization,
    css: &str,
    user_prompt: Option<&str>,
) -> Result<UiCustomState> {
    let _lock = lock_custom_dir(root)?;
    let cleaned = sanitize_user_css(css)?;
    let prev = read_user_css(root);
    if prev != cleaned {
        push_snapshot(root, &current_manifest(root, official))?;
        write_user_css(root, &cleaned)?;
        if !cleaned.trim().is_empty() && !user_css_enabled(root) {
            write_enabled(root, true)?;
        }
        let summary = if cleaned.trim().is_empty() {
            "清空了自定义样式 user.css"
        } else {
            "更新了自定义样式 user.css"
        };
        record_css_intent(root, &official.base_app_version, user_prompt, summary);
    }
    state_after(root, official)
}

/// Turn `user.css` on or off without deleting its contents.
pub fn set_user_css_enabled(
    root: &Path,
    official: &UiCustomization,
    enabled: bool,
) -> Result<UiCustomState> {
    let _lock = lock_custom_dir(root)?;
    if user_css_enabled(root) != enabled {
        push_snapshot(root, &current_manifest(root, official))?;
        write_enabled(root, enabled)?;
        let summary = if enabled {
            "开启了自定义样式 user.css"
        } else {
            "关闭了自定义样式 user.css"
        };
        record_css_intent(root, &official.base_app_version, None, summary);
    }
    state_after(root, official)
}

/// Empty `user.css` (snapshotting first so the clear can be undone).
pub fn clear_user_css(root: &Path, official: &UiCustomization) -> Result<UiCustomState> {
    save_user_css(root, official, "", None)
}

/// Restore the `user.css` layer stored in a snapshot file, if it has one.
pub(super) fn restore_snapshot_user_css(root: &Path, snapshot: &Path) -> Result<()> {
    let Some(record) = read_json::<SnapshotRecord>(snapshot)? else {
        return Ok(());
    };
    // Snapshots from before user.css existed describe a state without custom CSS.
    let css = record.user_css.unwrap_or_default();
    if css != read_user_css(root) {
        write_user_css(root, &sanitize_user_css(&css)?)?;
    }
    let enabled = record.user_css_enabled.unwrap_or(true);
    if enabled != user_css_enabled(root) {
        write_enabled(root, enabled)?;
    }
    Ok(())
}

/// Read a snapshot's manifest, accepting both old and new snapshot shapes.
pub(super) fn read_snapshot_customization(snapshot: &Path) -> Result<Option<UiCustomization>> {
    Ok(read_json::<SnapshotRecord>(snapshot)?.map(|r| r.customization))
}

/// Reset helper: snapshot when only `user.css` was customized, then clear it.
pub(super) fn reset_user_css(
    root: &Path,
    manifest_snapshotted: bool,
    official: &UiCustomization,
) -> Result<()> {
    let had_css = !read_user_css(root).trim().is_empty() || !user_css_enabled(root);
    if had_css && !manifest_snapshotted {
        push_snapshot(root, &current_manifest(root, official))?;
    }
    if user_css_path(root).exists() {
        write_user_css(root, "")?;
    }
    if toggle_path(root).exists() {
        write_enabled(root, true)?;
    }
    if had_css {
        record_css_intent(
            root,
            &official.base_app_version,
            None,
            "恢复默认时清空了自定义样式 user.css",
        );
    }
    Ok(())
}
