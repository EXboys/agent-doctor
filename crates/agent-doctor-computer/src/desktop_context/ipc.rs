//! IPC handlers for `screen_current` and `screen_history_search`.

use anyhow::Result;
use serde_json::{json, Value};

use agent_doctor_core::computer_prefs::load_computer_privacy;
use agent_doctor_core::store::desktop_context::{
    compute_content_hash, encode_base64_std, load_desktop_context_prefs, now_unix_ms, parse_cursor,
    truncate_utf8_bytes, DesktopContextPrefs, DesktopContextStore, HistoryQuery, NewSnapshot,
    MAX_TEXT_BYTES,
};

use super::privacy::{check_window_privacy, effective_excluded_apps, PrivacyDecision};
use super::{
    platform_accessibility_trusted, platform_capture_single_window_jpeg,
    platform_ocr_single_window, platform_read_foreground_meta, platform_read_window_meta_for_pid,
    platform_read_window_text, platform_supported, remember_external_window, state, text,
    ForegroundWindow, LastExternal,
};

const DEFAULT_CURRENT_MAX_BYTES: usize = 3072;
const MAX_DETAIL_TEXT_BYTES: usize = 6 * 1024;

pub(crate) fn try_handle_ipc(tool: &str, args: &Value) -> Option<Result<Value>> {
    match tool {
        "screen_current" => Some(handle_screen_current(args)),
        "screen_history_search" => Some(handle_screen_history_search(args)),
        _ => None,
    }
}

pub(crate) fn handle_screen_current(args: &Value) -> Result<Value> {
    let prefs = load_desktop_context_prefs();
    if !prefs.enabled {
        return Ok(json!({
            "status": "disabled",
            "message": "「记住最近看过的内容」尚未开启，你可以在设置中打开。"
        }));
    }
    if prefs.paused {
        return Ok(json!({
            "status": "paused",
            "message": "已暂停记录最近内容，恢复后可继续读取。"
        }));
    }
    if !platform_supported() {
        return Ok(json!({
            "status": "unsupported",
            "message": "当前系统暂时无法自动读取窗口，你可以把内容发给我。"
        }));
    }
    if !platform_accessibility_trusted() {
        return Ok(json!({
            "status": "permission_denied",
            "message": "要让助手看懂你正在看的内容，请在系统设置 → 隐私与安全性 → 辅助功能中打开 Agent Doctor。"
        }));
    }

    let mode = args.get("mode").and_then(Value::as_str).unwrap_or("text");
    let max_bytes = args
        .get("max_bytes")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(512, MAX_TEXT_BYTES))
        .unwrap_or(DEFAULT_CURRENT_MAX_BYTES);
    let window_ref = args
        .get("window_ref")
        .and_then(Value::as_str)
        .map(str::trim);

    let comp = load_computer_privacy();
    let meta = match resolve_target_window(&prefs, &comp, window_ref) {
        TargetResolution::Ready(meta) => meta,
        TargetResolution::Excluded => {
            return Ok(
                json!({ "status": "excluded", "message": "当前窗口受隐私保护，不会读取它的内容。" }),
            );
        }
        TargetResolution::Unavailable => {
            return Ok(json!({ "status": "unavailable", "message": "暂时没有可读取的外部窗口。" }));
        }
    };

    if matches!(mode, "image" | "ocr") && !prefs.allow_visual {
        return Ok(json!({
            "status": "visual_disabled",
            "message": "查看单窗口截图或文字识别未开启，你可以在设置中允许。"
        }));
    }

    let gen_before = prefs.generation;
    let ax_res = platform_read_window_text(Some(meta.pid), max_bytes);

    if mode == "image" || mode == "ocr" {
        return handle_visual_mode(mode, &meta, ax_res.ok(), gen_before, max_bytes);
    }

    match ax_res {
        Ok(read) => {
            let now = now_unix_ms();
            if !read.text.is_empty() {
                if let Ok(store) = DesktopContextStore::open_default() {
                    let snap = NewSnapshot {
                        captured_at: now,
                        app_id: meta.app_id.clone(),
                        app_name: meta.app_name.clone(),
                        title: meta.title.clone(),
                        url: read.url.clone(),
                        window_key: meta.window_key.clone(),
                        content_hash: compute_content_hash(&meta.title, &read.url, &read.text),
                        text: read.text.clone(),
                        truncated: read.truncated,
                    };
                    let _ = store.insert_or_dedup(&snap, prefs.normalized_retention_minutes());
                }
            }
            let visual_suggested =
                crate::app_hints::is_sparse_ax(&meta.app_name) || read.text.len() < 40;
            Ok(json!({
                "status": "ok",
                "window_ref": meta.window_key,
                "app": meta.app_name,
                "title": meta.title,
                "captured_at": now,
                "source": "accessibility",
                "text": read.text,
                "truncated": read.truncated,
                "visual_suggested": visual_suggested
            }))
        }
        Err(_) => {
            if let Ok(store) = DesktopContextStore::open_default() {
                if let Ok(Some(rec)) = store.latest_for_window(
                    &meta.window_key,
                    now_unix_ms(),
                    prefs.normalized_retention_minutes(),
                ) {
                    let (body, cut) = truncate_utf8_bytes(&rec.text, max_bytes);
                    return Ok(json!({
                        "status": "ok",
                        "window_ref": rec.window_key,
                        "app": rec.app_name,
                        "title": rec.title,
                        "captured_at": rec.captured_at,
                        "source": "cached",
                        "text": body,
                        "truncated": rec.truncated || cut,
                        "visual_suggested": false
                    }));
                }
            }
            Ok(json!({ "status": "unavailable", "message": "该窗口已关闭或暂时无法读取。" }))
        }
    }
}

fn handle_visual_mode(
    mode: &str,
    meta: &ForegroundWindow,
    ax_opt: Option<super::AxTextRead>,
    gen_before: u64,
    max_bytes: usize,
) -> Result<Value> {
    let Some(wid) = meta.window_id else {
        return Ok(json!({ "status": "unavailable", "message": "目标窗口已关闭或无法定位。" }));
    };
    let (frame, secure_rects, unlocated_secure) = match ax_opt {
        Some(r) => (
            r.frame.or(meta.frame),
            r.secure_rects,
            r.has_unlocated_secure_field,
        ),
        None => (meta.frame, Vec::new(), false),
    };
    let prefs_now = load_desktop_context_prefs();
    if prefs_now.generation != gen_before || !prefs_now.is_capturing_active() {
        return Ok(json!({ "status": "paused", "message": "记录已暂停或状态已变更。" }));
    }
    if mode == "image" {
        let jpeg = match platform_capture_single_window_jpeg(
            wid,
            frame,
            &secure_rects,
            unlocated_secure,
        ) {
            Ok(bytes) => bytes,
            Err(e) if e.to_string().contains("permission_denied") => {
                return Ok(json!({
                    "status": "permission_denied",
                    "message": "这个窗口读取不到文字。需要查看画面时，请打开屏幕录制权限。"
                }));
            }
            Err(e) if e.to_string().contains("excluded") => {
                return Ok(
                    json!({ "status": "excluded", "message": "窗口含密码框且无法遮盖，已取消截图。" }),
                );
            }
            Err(_) => {
                return Ok(json!({ "status": "unavailable", "message": "目标窗口无法截图。" }))
            }
        };
        return Ok(json!({
            "status": "ok",
            "window_ref": meta.window_key,
            "app": meta.app_name,
            "title": meta.title,
            "captured_at": now_unix_ms(),
            "source": "image",
            "mime_type": "image/jpeg",
            "image_base64": encode_base64_std(&jpeg),
            "truncated": false,
            "visual_suggested": false
        }));
    }
    let raw_ocr = match platform_ocr_single_window(wid, frame, &secure_rects, unlocated_secure) {
        Ok(t) => t,
        Err(e) if e.to_string().contains("permission_denied") => {
            return Ok(json!({
                "status": "permission_denied",
                "message": "需要查看画面进行文字识别时，请打开屏幕录制权限。"
            }));
        }
        Err(_) => {
            return Ok(json!({ "status": "unavailable", "message": "目标窗口文字识别失败。" }))
        }
    };
    let (cleaned, cut) = text::redact_and_budget_text(&raw_ocr, max_bytes);
    Ok(json!({
        "status": "ok",
        "window_ref": meta.window_key,
        "app": meta.app_name,
        "title": meta.title,
        "captured_at": now_unix_ms(),
        "source": "ocr",
        "text": cleaned,
        "truncated": cut,
        "visual_suggested": false
    }))
}

pub(crate) fn handle_screen_history_search(args: &Value) -> Result<Value> {
    let prefs = load_desktop_context_prefs();
    if !prefs.enabled {
        return Ok(json!({
            "status": "disabled",
            "message": "「记住最近看过的内容」尚未开启，你可以在设置中打开。"
        }));
    }
    if prefs.paused {
        return Ok(json!({
            "status": "paused",
            "message": "已暂停记录最近内容，暂停期间不会读取历史记录。"
        }));
    }
    let comp = load_computer_privacy();
    let excluded = effective_excluded_apps(&prefs, &comp);
    let store = DesktopContextStore::open_default()?;
    let now = now_unix_ms();
    let retention = prefs.normalized_retention_minutes();

    if let Some(id) = args.get("id").and_then(Value::as_i64).filter(|&v| v >= 1) {
        return match store.get_by_id(id, now, retention, &excluded)? {
            Some(rec) => {
                let (body, cut) = truncate_utf8_bytes(&rec.text, MAX_DETAIL_TEXT_BYTES);
                Ok(json!({
                    "status": "ok",
                    "result": {
                        "id": rec.id,
                        "captured_at": rec.captured_at,
                        "app": rec.app_name,
                        "title": rec.title,
                        "url": rec.url,
                        "text": body
                    },
                    "truncated": rec.truncated || cut
                }))
            }
            None => Ok(json!({ "status": "not_found", "message": "该记录已过期或不存在。" })),
        };
    }

    let page = store.search(
        &HistoryQuery {
            query: args
                .get("query")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            since_minutes: args
                .get("since_minutes")
                .and_then(Value::as_u64)
                .map(|v| v as u32)
                .unwrap_or(retention),
            app: args
                .get("app")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            limit: args
                .get("limit")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(5),
            cursor: args
                .get("cursor")
                .and_then(Value::as_str)
                .and_then(parse_cursor),
            excluded_apps: excluded,
        },
        now,
        retention,
    )?;

    let results: Vec<Value> = page
        .results
        .into_iter()
        .map(|h| json!({ "id": h.id, "captured_at": h.captured_at, "app": h.app_name, "title": h.title, "snippet": h.snippet }))
        .collect();
    Ok(json!({
        "status": "ok",
        "results": results,
        "next_cursor": page.next_cursor,
        "truncated": page.truncated
    }))
}

enum TargetResolution {
    Ready(ForegroundWindow),
    Excluded,
    Unavailable,
}

fn resolve_target_window(
    prefs: &DesktopContextPrefs,
    comp: &agent_doctor_core::computer_prefs::ComputerPrivacy,
    window_ref: Option<&str>,
) -> TargetResolution {
    if let Some(wref) = window_ref.filter(|s| !s.is_empty()) {
        let cached = state().lock().ok().and_then(|g| g.refs.get(wref).cloned());
        let Some(prev) = cached else {
            return TargetResolution::Unavailable;
        };
        let meta = platform_read_window_meta_for_pid(prev.pid).unwrap_or(prev);
        return match check_window_privacy(
            prefs,
            comp,
            &meta.app_id,
            &meta.app_name,
            &meta.title,
            &meta.chrome_markers,
        ) {
            PrivacyDecision::Allowed => TargetResolution::Ready(meta),
            PrivacyDecision::ExcludedApp | PrivacyDecision::PrivateBrowserWindow => {
                TargetResolution::Excluded
            }
            _ => TargetResolution::Unavailable,
        };
    }
    if let Some(meta) = platform_read_foreground_meta() {
        match check_window_privacy(
            prefs,
            comp,
            &meta.app_id,
            &meta.app_name,
            &meta.title,
            &meta.chrome_markers,
        ) {
            PrivacyDecision::Allowed => {
                remember_external_window(meta.clone());
                return TargetResolution::Ready(meta);
            }
            PrivacyDecision::ExcludedApp | PrivacyDecision::PrivateBrowserWindow => {
                return TargetResolution::Excluded
            }
            PrivacyDecision::OwnApp => {}
            _ => return TargetResolution::Unavailable,
        }
    }
    let last = state()
        .lock()
        .ok()
        .map(|g| g.last_external.clone())
        .unwrap_or(LastExternal::None);
    match last {
        LastExternal::Excluded => TargetResolution::Excluded,
        LastExternal::None => TargetResolution::Unavailable,
        LastExternal::Allowed(prev) => {
            let meta = platform_read_window_meta_for_pid(prev.pid).unwrap_or(prev);
            match check_window_privacy(
                prefs,
                comp,
                &meta.app_id,
                &meta.app_name,
                &meta.title,
                &meta.chrome_markers,
            ) {
                PrivacyDecision::Allowed => TargetResolution::Ready(meta),
                PrivacyDecision::ExcludedApp | PrivacyDecision::PrivateBrowserWindow => {
                    TargetResolution::Excluded
                }
                _ => TargetResolution::Unavailable,
            }
        }
    }
}
