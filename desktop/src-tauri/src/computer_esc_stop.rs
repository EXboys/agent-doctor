//! Emergency stop for desktop computer-use runs: press Esc twice within 1 second.
//!
//! Only armed after a live prompt run actually calls a `screen_*` tool through
//! `computer_hand`, and disarmed as soon as that run finishes. Normal chat and
//! coding turns are never interrupted.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::prompt_log;
use crate::state::PromptSessionState;

/// Two physical Esc presses within this window stop active computer-use runs.
pub const DOUBLE_ESC_WINDOW: Duration = Duration::from_millis(1000);

/// Polling interval while a computer-use run is active.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Ignore Esc state briefly after the agent itself sends an Esc keystroke.
const SYNTHETIC_ESC_SUPPRESS: Duration = Duration::from_millis(250);

/// Pure rising-edge detector for pressing Esc twice within [`DOUBLE_ESC_WINDOW`].
#[derive(Debug, Default)]
pub struct DoubleEscDetector {
    prev_pressed: bool,
    first_press_at: Option<Instant>,
    suppress_until: Option<Instant>,
}

impl DoubleEscDetector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.prev_pressed = false;
        self.first_press_at = None;
        self.suppress_until = None;
    }

    pub fn suppress_until(&mut self, until: Instant) {
        self.suppress_until = Some(match self.suppress_until {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }

    /// Observe whether Esc is currently physically pressed at `now`.
    /// Returns `true` on the second rising edge within [`DOUBLE_ESC_WINDOW`].
    pub fn observe(&mut self, pressed: bool, now: Instant) -> bool {
        if let Some(until) = self.suppress_until {
            if now < until {
                self.prev_pressed = pressed;
                return false;
            }
            self.suppress_until = None;
        }
        let rising = pressed && !self.prev_pressed;
        self.prev_pressed = pressed;
        if !rising {
            return false;
        }
        if let Some(first) = self.first_press_at {
            if now.saturating_duration_since(first) <= DOUBLE_ESC_WINDOW {
                self.first_press_at = None;
                return true;
            }
        }
        self.first_press_at = Some(now);
        false
    }
}

struct WatcherControl {
    armed: Mutex<bool>,
    wake: Condvar,
    suppress_until: Mutex<Option<Instant>>,
}

impl WatcherControl {
    fn new() -> Self {
        Self {
            armed: Mutex::new(false),
            wake: Condvar::new(),
            suppress_until: Mutex::new(None),
        }
    }

    fn set_armed(&self, armed: bool) {
        if let Ok(mut guard) = self.armed.lock() {
            if *guard != armed {
                *guard = armed;
                if armed {
                    self.wake.notify_all();
                }
            }
        }
    }

    fn is_armed(&self) -> bool {
        self.armed.lock().map(|g| *g).unwrap_or(false)
    }

    fn wait_until_armed(&self) {
        let Ok(mut guard) = self.armed.lock() else {
            return;
        };
        while !*guard {
            guard = match self.wake.wait(guard) {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
    }

    fn suppress_briefly(&self) {
        let until = Instant::now() + SYNTHETIC_ESC_SUPPRESS;
        if let Ok(mut guard) = self.suppress_until.lock() {
            *guard = Some(match *guard {
                Some(existing) if existing > until => existing,
                _ => until,
            });
        }
    }

    fn take_suppress_until(&self) -> Option<Instant> {
        self.suppress_until.lock().ok().and_then(|mut g| g.take())
    }
}

static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
static CONTROL: OnceLock<WatcherControl> = OnceLock::new();
static STOPPED: AtomicBool = AtomicBool::new(false);

fn control() -> &'static WatcherControl {
    CONTROL.get_or_init(WatcherControl::new)
}

/// Start the background watcher thread once during app setup.
pub fn spawn(app: AppHandle) {
    let _ = APP_HANDLE.set(app);
    let _ = control();
    thread::Builder::new()
        .name("computer-esc-stop".into())
        .spawn(watch_loop)
        .ok();
}

/// Whether the user just triggered the double-Esc emergency stop.
pub fn is_stopped() -> bool {
    STOPPED.load(Ordering::SeqCst)
}

/// Clear the stop latch when a new computer-use prompt run begins.
pub fn on_run_started(computer_use: bool) {
    if computer_use {
        STOPPED.store(false, Ordering::SeqCst);
    }
}

/// Disarm the watcher once no computer-active runs remain.
pub fn on_run_finished(has_remaining_computer_active: bool) {
    if !has_remaining_computer_active {
        control().set_armed(false);
        STOPPED.store(false, Ordering::SeqCst);
    }
}

/// Called by `computer_hand_common::handle_line` before executing any `screen_*` tool.
pub fn note_computer_tool(tool: &str, args: &Value) -> Result<()> {
    if tool == "screen_point" {
        return Ok(());
    }
    if is_stopped() {
        bail!("已连按两次 Esc 停下，不再操作电脑。");
    }
    if tool == "screen_press" {
        if let Some(key) = args.get("key").and_then(Value::as_str) {
            if is_esc_key_spec(key) {
                control().suppress_briefly();
            }
        }
    }
    if let Some(app) = APP_HANDLE.get() {
        if let Some(sessions) = app.try_state::<PromptSessionState>() {
            if sessions.mark_computer_active() {
                control().set_armed(true);
            }
        }
    }
    Ok(())
}

/// Detect whether a `screen_press` key spec sends Escape.
pub fn is_esc_key_spec(spec: &str) -> bool {
    spec.split('+').any(|part| {
        let token = part.trim();
        token.eq_ignore_ascii_case("esc") || token.eq_ignore_ascii_case("escape")
    })
}

fn watch_loop() {
    let ctrl = control();
    let mut detector = DoubleEscDetector::new();
    loop {
        ctrl.wait_until_armed();
        detector.reset();
        // Seed current key state so an already-held Esc at arming time is not a rising edge.
        let _ = detector.observe(escape_key_down(), Instant::now());

        while ctrl.is_armed() {
            if let Some(until) = ctrl.take_suppress_until() {
                detector.suppress_until(until);
            }
            if detector.observe(escape_key_down(), Instant::now()) {
                trigger_stop();
                ctrl.set_armed(false);
                break;
            }
            thread::sleep(POLL_INTERVAL);
        }
    }
}

fn trigger_stop() {
    STOPPED.store(true, Ordering::SeqCst);
    crate::computer_point_overlay::dismiss();
    let Some(app) = APP_HANDLE.get() else {
        return;
    };
    let Some(sessions) = app.try_state::<PromptSessionState>() else {
        return;
    };
    let stopped = sessions.cancel_computer_runs();
    for (owner, client_run_id) in stopped {
        prompt_log::event(
            "computer_esc_stop",
            &[("run", client_run_id.as_str()), ("owner", owner.as_str())],
        );
        let _ = app.emit_to(
            owner.as_str(),
            "computer-esc-stopped",
            json!({ "client_run_id": client_run_id }),
        );
    }
}

#[cfg(target_os = "macos")]
fn escape_key_down() -> bool {
    // kCGEventSourceStateHIDSystemState = 1, kVK_Escape = 53.
    const HID_SYSTEM_STATE: i32 = 1;
    const VK_ESCAPE: u16 = 53;
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    }
    unsafe { CGEventSourceKeyState(HID_SYSTEM_STATE, VK_ESCAPE) }
}

#[cfg(windows)]
fn escape_key_down() -> bool {
    const VK_ESCAPE: i32 = 0x1B;
    #[link(name = "user32")]
    extern "C" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }
    unsafe { (GetAsyncKeyState(VK_ESCAPE) as u16 & 0x8000) != 0 }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn escape_key_down() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_press_and_hold_do_not_trigger() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        assert!(!det.observe(false, t0));
        assert!(!det.observe(true, t0 + Duration::from_millis(20)));
        // Holding the key down across many polls must not trigger.
        for step in 2..20 {
            assert!(!det.observe(true, t0 + Duration::from_millis(step * 20)));
        }
        assert!(!det.observe(false, t0 + Duration::from_millis(500)));
    }

    #[test]
    fn two_presses_within_window_trigger_and_reset() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        assert!(!det.observe(true, t0));
        assert!(!det.observe(false, t0 + Duration::from_millis(60)));
        assert!(det.observe(true, t0 + Duration::from_millis(350)));
        // After firing, a third press starts a fresh window rather than firing again.
        assert!(!det.observe(false, t0 + Duration::from_millis(400)));
        assert!(!det.observe(true, t0 + Duration::from_millis(500)));
    }

    #[test]
    fn presses_beyond_window_do_not_trigger_until_next_pair() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        assert!(!det.observe(true, t0));
        assert!(!det.observe(false, t0 + Duration::from_millis(50)));
        // 1.2s later: expired, counts as the new first press.
        assert!(!det.observe(true, t0 + Duration::from_millis(1200)));
        assert!(!det.observe(false, t0 + Duration::from_millis(1250)));
        // 400ms after the second press: triggers.
        assert!(det.observe(true, t0 + Duration::from_millis(1600)));
    }

    #[test]
    fn synthetic_suppression_ignores_agent_esc() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        det.suppress_until(t0 + Duration::from_millis(250));
        assert!(!det.observe(true, t0 + Duration::from_millis(20)));
        assert!(!det.observe(false, t0 + Duration::from_millis(80)));
        assert!(!det.observe(true, t0 + Duration::from_millis(120)));
        assert!(!det.observe(false, t0 + Duration::from_millis(260)));
        // After suppression expires, a real double-press works normally.
        assert!(!det.observe(true, t0 + Duration::from_millis(300)));
        assert!(!det.observe(false, t0 + Duration::from_millis(350)));
        assert!(det.observe(true, t0 + Duration::from_millis(600)));
    }

    #[test]
    fn esc_key_spec_detection() {
        assert!(is_esc_key_spec("escape"));
        assert!(is_esc_key_spec("Esc"));
        assert!(is_esc_key_spec("command+escape"));
        assert!(!is_esc_key_spec("enter"));
        assert!(!is_esc_key_spec("command+c"));
    }
}
