//! 托盘里的「屏幕记忆」入口：显示当前状态，并提供一键开启 / 暂停 / 恢复 / 清空。
//! 与设置页共用同一份偏好，改动后刷新托盘菜单并通知前端。

use agent_doctor_computer::desktop_context::{self, DesktopContextStatus};
use tauri::menu::MenuItem;
use tauri::Emitter;

pub(crate) const TOGGLE_ID: &str = "desktop_context_toggle";
pub(crate) const CLEAR_ID: &str = "desktop_context_clear";
const CHANGED_EVENT: &str = "desktop-context-changed";

#[cfg(target_os = "macos")]
static DISPLAYED_ACCESSIBILITY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// 状态行（不可点击）与操作行的文字。
pub(crate) fn tray_labels(status: &DesktopContextStatus, zh: bool) -> (String, String) {
    let prefs = &status.prefs;
    let (state, action) = match (
        zh,
        prefs.enabled,
        prefs.paused,
        status.supported,
        status.accessibility_trusted,
    ) {
        (true, false, ..) => ("屏幕记忆：未开启", "开启屏幕记忆"),
        (false, false, ..) => ("Screen memory: off", "Turn on screen memory"),
        (true, true, _, false, _) => ("屏幕记忆：当前系统暂不支持，未记录", "暂停屏幕记忆"),
        (false, true, _, false, _) => (
            "Screen memory: not recording on this system",
            "Pause screen memory",
        ),
        (true, true, true, ..) => ("屏幕记忆：已暂停", "恢复屏幕记忆"),
        (false, true, true, ..) => ("Screen memory: paused", "Resume screen memory"),
        (true, true, false, true, false) => {
            ("屏幕记忆：待开启辅助功能权限，暂未记录", "暂停屏幕记忆")
        }
        (false, true, false, true, false) => (
            "Screen memory: waiting for Accessibility permission",
            "Pause screen memory",
        ),
        (true, true, false, true, true) => ("屏幕记忆：正在记住最近内容", "暂停屏幕记忆"),
        (false, true, false, true, true) => ("Screen memory: remembering", "Pause screen memory"),
    };
    (state.into(), action.into())
}

pub(crate) fn menu_items(
    app: &tauri::AppHandle,
    zh: bool,
) -> tauri::Result<(
    MenuItem<tauri::Wry>,
    MenuItem<tauri::Wry>,
    MenuItem<tauri::Wry>,
)> {
    let status = desktop_context::get_status();
    #[cfg(target_os = "macos")]
    DISPLAYED_ACCESSIBILITY.store(
        if status.accessibility_trusted { 2 } else { 1 },
        std::sync::atomic::Ordering::SeqCst,
    );
    let (state, action) = tray_labels(&status, zh);
    let state_item = MenuItem::with_id(app, "desktop_context_state", state, false, None::<&str>)?;
    let action_item = MenuItem::with_id(app, TOGGLE_ID, action, status.supported, None::<&str>)?;
    let clear_item = MenuItem::with_id(
        app,
        CLEAR_ID,
        if zh {
            "清空屏幕记忆"
        } else {
            "Clear screen memory"
        },
        status.supported,
        None::<&str>,
    )?;
    Ok((state_item, action_item, clear_item))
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

pub(crate) fn handle_clear(app: &tauri::AppHandle) {
    if let Err(err) = desktop_context::clear_history() {
        eprintln!("desktop context tray clear failed: {err:#}");
    }
    notify_changed(app);
}

/// 只读检查权限变化，静默刷新托盘与设置页；不会弹出系统授权框。
#[cfg(target_os = "macos")]
pub(crate) fn watch_permissions(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("ad-context-tray".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let now = if desktop_context::accessibility_trusted() {
                2
            } else {
                1
            };
            let previous = DISPLAYED_ACCESSIBILITY.load(Ordering::SeqCst);
            if previous != 0 && previous != now {
                DISPLAYED_ACCESSIBILITY.store(now, Ordering::SeqCst);
                notify_changed(&app);
            }
        });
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
            screen_capture_trusted: false,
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
        let mut defaults = status(false, false);
        defaults.prefs = DesktopContextPrefs::default();
        assert_eq!(
            tray_labels(&defaults, true),
            ("屏幕记忆：正在记住最近内容".into(), "暂停屏幕记忆".into())
        );
    }

    #[test]
    fn tray_labels_show_waiting_for_accessibility_permission() {
        let mut waiting = status(true, false);
        waiting.accessibility_trusted = false;
        waiting.prefs = DesktopContextPrefs::default();
        assert_eq!(
            tray_labels(&waiting, true),
            (
                "屏幕记忆：待开启辅助功能权限，暂未记录".into(),
                "暂停屏幕记忆".into()
            )
        );
        assert!(tray_labels(&waiting, false)
            .0
            .contains("waiting for Accessibility"));
        waiting.prefs.paused = true;
        assert_eq!(tray_labels(&waiting, true).0, "屏幕记忆：已暂停");
        waiting.prefs.enabled = false;
        assert_eq!(tray_labels(&waiting, true).0, "屏幕记忆：未开启");

        let mut unsupported = status(true, false);
        unsupported.supported = false;
        assert!(tray_labels(&unsupported, true).0.contains("未记录"));
    }
}
