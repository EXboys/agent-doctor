//! Desktop computer hand: screenshots, accessibility controls, and input.
//!
//! Runs inside the signed desktop app process so OS permissions (Accessibility,
//! Screen Recording) bind to the app itself. Host-UI concerns (the guide ring
//! overlay, double-Esc stop latch, and macOS permission prompts) are injected
//! through [`Hooks`] so this crate stays independent of Tauri.

mod app_hints;
mod common;
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]
mod contrl;
mod geom;
pub mod grounder;
#[cfg(unix)]
#[path = "macos.rs"]
mod hand;
#[cfg(windows)]
#[path = "windows.rs"]
mod hand;
mod watch;

pub use common::{diff_ui_snapshot, sanitize_url_for_state, DisplayBox, Hooks, UiSnapshot};
pub use geom::BezierArc;
pub use grounder::{register_grounder, GroundAnchor, GroundedBox, VisualGrounder};

/// Register host callbacks and start the background computer-hand listener.
pub fn spawn(hooks: Hooks) {
    common::set_hooks(hooks);
    hand::spawn();
}

/// Wake the lightweight background change-driven screen ring buffer (auto-sleeps
/// after 20s of inactivity). Call when a live voice call starts so the newest
/// frame is already in memory the moment the user finishes speaking.
pub fn warm_watch(app: &str) {
    watch::touch(app);
}

/// Clear all learned per-app computer-use hints (`app-hints.json`).
pub fn clear_app_hints() {
    app_hints::clear_all();
}

/// Build a reusable Markdown Skill draft for `app` when repeated multi-step
/// workflows have been observed, ready to feed into the existing Skill system.
pub fn suggested_skill_draft(app: &str) -> Option<String> {
    app_hints::suggested_skill_draft(app)
}

/// Enumerate displays in the platform's capture coordinate space.
pub fn capture_screen_displays() -> Vec<DisplayBox> {
    hand::capture_screen_displays()
}

/// Capture a rectangular region on `display` and return the saved PNG path.
pub fn capture_screen_region(
    display: DisplayBox,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<String, String> {
    hand::capture_screen_region(display, x, y, width, height)
}
