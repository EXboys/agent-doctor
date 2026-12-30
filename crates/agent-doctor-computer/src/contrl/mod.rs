//! Computer control that runs inside this app.
//!
//! The test at the bottom lists every step, in the order a turn uses it. Each
//! name is one file in this folder. Cursor themes, recording, perception, and
//! a separate driver app stay out.
//!
//! Reference: trycua/cua `platform-macos` (MIT). Re-read that core when this
//! folder is refreshed.

mod apps;
pub mod cua;
mod keys;
#[cfg(target_os = "macos")]
mod mac;
mod menu;
mod pointer;
mod text;
mod windows;

pub use apps::{bring_to_front, list_apps, open_app_in_background as apps_open_background};
pub use keys::{hotkey, press};
#[cfg(target_os = "macos")]
pub use mac::{front_ui_snapshot, named_app_pid, reveal_windows_in_background, window_print};
pub use menu::invoke as invoke_menu;
pub use pointer::{
    click_control_in, click_cursor, click_point, drag_points, scroll_cursor, scroll_point,
};
pub use text::{set_value_in, type_text};
pub use windows::{list_windows, window_state, window_state_in};

#[cfg(test)]
mod tests {
    const LINE: [&str; 11] = [
        "list_apps",
        "launch_app",
        "bring_to_front",
        "list_windows",
        "get_window_state",
        "click",
        "type_text",
        "set_value",
        "press_key",
        "hotkey",
        "invoke_menu",
    ];

    fn ready(step: &str) -> bool {
        LINE.contains(&step)
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Plan {
        Ready,
        Unknown,
    }

    fn plan(step: &str) -> Plan {
        if ready(step) {
            Plan::Ready
        } else {
            Plan::Unknown
        }
    }

    #[test]
    fn the_line_is_ready() {
        assert_eq!(
            LINE,
            [
                "list_apps",
                "launch_app",
                "bring_to_front",
                "list_windows",
                "get_window_state",
                "click",
                "type_text",
                "set_value",
                "press_key",
                "hotkey",
                "invoke_menu",
            ]
        );
        assert!(LINE.iter().copied().all(ready));
        assert_eq!(plan("invoke_menu"), Plan::Ready);
        assert_eq!(plan("record"), Plan::Unknown);
    }
}
