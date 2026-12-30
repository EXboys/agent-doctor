//! Press a control by its name, or a point when it has no name.
//!
//! A named control is clicked at its center. A point is a screen point.
//! Reference: trycua/cua `platform-macos` `tools/click.rs`.

pub fn click_point(x: f64, y: f64) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::click_point(x, y)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (x, y);
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}

/// Click at the current pointer location without warping the cursor.
pub fn click_cursor() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::click_cursor()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}

/// `lines` above zero moves the list toward earlier rows. Below zero reveals later rows.
pub fn scroll_point(x: f64, y: f64, lines: i32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::scroll_point(x, y, lines)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (x, y, lines);
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}

/// Scroll at the current pointer location without warping the cursor.
pub fn scroll_cursor(lines: i32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::scroll_cursor(lines)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = lines;
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}

/// Drag with the primary mouse button held from `(from_x, from_y)` to `(to_x, to_y)`.
pub fn drag_points(
    from_x: f64,
    from_y: f64,
    to_x: f64,
    to_y: f64,
    duration_ms: u64,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::drag_points(from_x, from_y, to_x, to_y, duration_ms)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (from_x, from_y, to_x, to_y, duration_ms);
        Err("这台电脑（Linux）暂不支持操作屏幕。".into())
    }
}

pub fn click_control_in(app: &str, window_id: Option<u32>, label: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if agent_doctor_core::computer_prefs::effective_computer_mode()
            == agent_doctor_core::computer_prefs::ComputerMode::Background
        {
            super::mac::click_control_ax_in(app, window_id, label)
        } else {
            super::mac::click_control_in(app, window_id, label)
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, window_id, label);
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}
