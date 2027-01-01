//! 托盘里的「屏幕记忆」入口：显示当前状态，并提供一键开启 / 暂停 / 恢复。
//! 与设置页共用同一份偏好，改动后刷新托盘菜单并通知前端。

use agent_doctor_computer::desktop_context::{self, DesktopContextStatus};
use tauri::menu::MenuItem;
use tauri::Emitter;

pub(crate) const TOGGLE_ID: &str = "desktop_context_toggle";
const CHANGED_EVENT: &str = "desktop-context-changed";

/// 状态行（不可点击）与操作行的文字。
pub(crate) fn tray_labels(status: &DesktopContextStatus, zh: bool) -> (String, String) {
    let prefs = &status.prefs;
    if zh {
        if !prefs.enabled {
            ("屏幕记忆：未开启".into(), "开启屏幕记忆".into())
        } else if prefs.paused {
            ("屏幕记忆：已暂停".into(), "恢复屏幕记忆".into())
        } else {
            ("屏幕记忆：正在记住最近内容".into(), "暂停屏幕记忆".into())
        }
    } else if !prefs.enabled {
        ("Screen memory: off".into(), "Turn on screen memory".into())
    } else if prefs.paused {
        (
            "Screen memory: paused".into(),
            "Resume screen memory".into(),
        )
    } else {
        (
            "Screen memory: remembering".into(),
            "Pause screen memory".into(),
        )
    }
}

pub(crate) fn menu_items(
    app: &tauri::AppHandle,
    zh: bool,
) -> tauri::Result<(MenuItem<tauri::Wry>, MenuItem<tauri::Wry>)> {
    let status = desktop_context::get_status();
    let (state, action) = tray_labels(&status, zh);
    let state_item = MenuItem::with_id(app, "desktop_context_state", state, false, None::<&str>)?;
    let action_item = MenuItem::with_id(app, TOGGLE_ID, action, status.supported, None::<&str>)?;
    Ok((state_item, action_item))
}

/// 托盘点击：未开启则开启；已开启则在暂停与记录之间切换。
pub(crate) fn handle_toggle(app: &tauri::AppHandle) {
    let prefs = desktop_context::get_status().prefs;
    let result = if !prefs.enabled {
        desktop_context::set_enabled(true)
    } else {
        desktop_context::set_paused(!prefs.paused)
    };
    if let Err(err) = result {
        eprintln!("desktop context tray toggle failed: {err:#}");
    }
    notify_changed(app);
}

/// 刷新托盘菜单文字，并让打开着的设置页同步状态。
pub(crate) fn notify_changed(app: &tauri::AppHandle) {
    crate::tray::rebuild_tray_menu(app);
    let _ = app.emit(CHANGED_EVENT, ());
}

#[cfg(test)]
mod tests {
    use super::tray_labels;
    use agent_doctor_computer::desktop_context::DesktopContextStatus;
    use agent_doctor_core::store::desktop_context::DesktopContextPrefs;

    fn status(enabled: bool, paused: bool) -> DesktopContextStatus {
        DesktopContextStatus {
            prefs: DesktopContextPrefs {
                enabled,
                paused,
                ..Default::default()
            },
            supported: true,
            accessibility_trusted: true,
            screen_capture_trusted: true,
            collector_running: enabled && !paused,
            snapshot_count: 0,
        }
    }

    #[test]
    fn tray_labels_follow_enabled_and_paused_state() {
        assert_eq!(tray_labels(&status(false, false), true).1, "开启屏幕记忆");
        assert_eq!(tray_labels(&status(true, false), true).1, "暂停屏幕记忆");
        assert_eq!(tray_labels(&status(true, true), true).1, "恢复屏幕记忆");
        assert_eq!(
            tray_labels(&status(true, true), false).0,
            "Screen memory: paused"
        );
    }
}
