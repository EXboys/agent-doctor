//! List an app's windows and read the front window's controls.
//!
//! Reference: trycua/cua `platform-macos` `list_windows.rs`, `get_window_state.rs`,
//! and `ax/tree.rs`.

/// One window title (and native window id when available).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: Option<u32>,
    pub title: String,
    pub app: String,
}

/// A button or text field inside the window. x and y are screen points.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub role: String,
    pub label: String,
    pub x: f64,
    pub y: f64,
}

/// The target window and the controls in it.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowState {
    pub window_id: Option<u32>,
    pub app: String,
    pub title: String,
    pub controls: Vec<Control>,
}

pub fn list_windows(app: &str) -> Result<Vec<Window>, String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::list_windows(app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}

pub fn window_state(app: &str) -> Result<WindowState, String> {
    window_state_in(app, None)
}

pub fn window_state_in(app: &str, window_id: Option<u32>) -> Result<WindowState, String> {
    #[cfg(target_os = "macos")]
    {
        super::mac::window_state_in(app, window_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, window_id);
        Err("这台电脑暂不支持操作屏幕（目前支持 macOS 与 Windows）。".into())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn window_print(app: &str) -> String {
    window_state(app)
        .map(|state| {
            let mut out = state.title;
            for control in state.controls {
                out.push('|');
                out.push_str(&control.label);
            }
            out
        })
        .unwrap_or_default()
}
