//! Host-UI callbacks injected by the desktop app so `agent-doctor-computer`
//! stays independent of Tauri and windowing crates.

use std::sync::OnceLock;

use anyhow::Result;
use serde_json::Value;

/// Host-UI callbacks injected by the desktop app so this crate stays free of
/// Tauri and windowing code.
#[derive(Clone, Copy)]
pub struct Hooks {
    /// Called before executing any `screen_*` tool (for example, the double-Esc
    /// emergency stop latch). Returning `Err` aborts the tool call.
    pub before_tool: fn(tool: &str, args: &Value) -> Result<()>,
    /// Called right after a `screen_*` tool finishes (paired with `before_tool`
    /// so user-takeover detection can suppress briefly after agent input and
    /// live UI overlays/timelines can mark the step done or failed).
    pub after_tool: fn(tool: &str, ok: bool),
    /// Returns true once the user triggered double-Esc emergency stop or
    /// manual mouse/keyboard takeover, so long inputs abort mid-way.
    pub is_stopped: fn() -> bool,
    /// Draw a click-through guide ring on screen without clicking.
    pub show_point: fn(x: f64, y: f64, hint: &str, duration_sec: f64) -> Result<()>,
    /// Show a multi-state companion indicator (`point` | `working` | `done` |
    /// `paused` | `error` | `listening` | `thinking`) at `(x, y)` in global points.
    pub show_status: fn(state: &str, x: f64, y: f64, hint: &str, duration_sec: f64),
    /// Animate a curved dotted flight trail with a rotating teardrop from
    /// `(from_x, from_y)` (or `NaN` to start from the last drop / cursor) to
    /// `(to_x, to_y)` in global top-left coordinates.
    pub show_flight:
        fn(state: &str, from_x: f64, from_y: f64, to_x: f64, to_y: f64, duration_sec: f64),
    /// macOS: prompt the system Accessibility trust dialog on the main thread.
    pub prompt_accessibility: fn() -> bool,
    /// macOS: open System Settings → Privacy & Security → Accessibility.
    pub reveal_accessibility_settings: fn(),
    /// Ask the person sitting at this computer to explicitly approve or deny a
    /// high-risk external MCP action (payment, delete, external send, etc.).
    /// Defaults to fail-closed (`false`) when no UI host is attached.
    pub confirm_risk: fn(title: &str, detail: &str) -> bool,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            before_tool: |_, _| Ok(()),
            after_tool: |_, _| {},
            is_stopped: || false,
            show_point: |_, _, _, _| Ok(()),
            show_status: |_, _, _, _, _| {},
            show_flight: |_, _, _, _, _, _| {},
            prompt_accessibility: || false,
            reveal_accessibility_settings: || {},
            confirm_risk: |_, _| false,
        }
    }
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

pub(crate) fn set_hooks(hooks: Hooks) {
    let _ = HOOKS.set(hooks);
}

pub(crate) fn hooks() -> Hooks {
    HOOKS.get().copied().unwrap_or_default()
}

pub(crate) fn before_tool(tool: &str, args: &Value) -> Result<()> {
    (hooks().before_tool)(tool, args)
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) fn is_stopped() -> bool {
    (hooks().is_stopped)()
}

pub(crate) struct AfterToolGuard {
    pub(crate) tool: String,
    pub(crate) ok: bool,
}

impl Drop for AfterToolGuard {
    fn drop(&mut self) {
        (hooks().after_tool)(&self.tool, self.ok);
    }
}

#[cfg(unix)]
pub(crate) fn show_point(x: f64, y: f64, hint: &str, duration_sec: f64) -> Result<()> {
    (hooks().show_point)(x, y, hint, duration_sec)
}

pub(crate) fn show_status(state: &str, x: f64, y: f64, hint: &str, duration_sec: f64) {
    (hooks().show_status)(state, x, y, hint, duration_sec);
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn show_flight(
    state: &str,
    from_x: f64,
    from_y: f64,
    to_x: f64,
    to_y: f64,
    duration_sec: f64,
) {
    (hooks().show_flight)(state, from_x, from_y, to_x, to_y, duration_sec);
}

#[cfg(target_os = "macos")]
pub(crate) fn prompt_accessibility() -> bool {
    (hooks().prompt_accessibility)()
}

#[cfg(target_os = "macos")]
pub(crate) fn reveal_accessibility_settings() {
    (hooks().reveal_accessibility_settings)();
}

pub(crate) fn confirm_risk(title: &str, detail: &str) -> bool {
    (hooks().confirm_risk)(title, detail)
}
