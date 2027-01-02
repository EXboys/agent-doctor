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
pub mod desktop_context;
mod geom;
pub mod grounder;
#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[path = "macos.rs"]
mod hand;
#[cfg(windows)]
#[path = "windows.rs"]
mod hand;
mod hooks;
mod watch;

pub use common::{diff_ui_snapshot, sanitize_url_for_state, DisplayBox, UiSnapshot};
pub use geom::BezierArc;
pub use grounder::{register_grounder, GroundAnchor, GroundedBox, VisualGrounder};
pub use hooks::Hooks;

/// Register host callbacks and start the background computer-hand listener.
pub fn spawn(hooks: Hooks) {
    hooks::set_hooks(hooks);
    hand::spawn();
}

/// Wake the lightweight background change-driven screen ring buffer (auto-sleeps
/// after 20s of inactivity). Call when a live voice call starts so the newest
/// frame is already in memory the moment the user finishes speaking.
pub fn warm_watch(app: &str) {
    watch::touch(app);
}

/// Read the newest changed watch frame (`seq > since_seq`) as a downscaled JPEG
/// for live voice sessions. Returns `None` when the screen has not changed.
pub fn latest_watch_jpeg(since_seq: u64, max_dim: u32) -> Option<(u64, Vec<u8>, u32, u32)> {
    watch::latest_jpeg(since_seq, max_dim)
}

/// Current monotonic cancellation generation for computer-use actions.
pub fn current_action_generation() -> u64 {
    common::current_action_generation()
}

/// Advance the cancellation generation so any queued or in-flight action from an
/// earlier generation is refused before touching the desktop.
pub fn bump_action_generation() -> u64 {
    common::bump_action_generation()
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

/// List all apps that currently have a learned multi-step workflow ready to
/// export as a cross-model `SKILL.md`.
pub fn list_suggested_skill_drafts() -> Vec<(String, String)> {
    app_hints::list_suggested_skill_drafts()
}

/// Record a verified cross-surface parameterized workflow (e.g. file/browser +
/// desktop computer hand) into the self-evolution hint store.
pub fn record_hybrid_workflow(app: &str, surfaces: &[&str], steps: &[String], params: &[String]) {
    app_hints::record_hybrid_workflow(app, surfaces, steps, params);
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
