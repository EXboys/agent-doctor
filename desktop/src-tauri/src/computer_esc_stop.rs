//! Emergency stop & move-to-take-over for desktop computer-use runs:
//! - Press Esc twice within 1 second to stop in any mode.
//! - Move the mouse or press a key/mouse button while the agent is acting in
//!   Drive/Dry-run mode to pause and hand control back to the user (suppressed
//!   while the agent itself is executing an input tool plus a brief grace period,
//!   and disabled in Guide mode where the user follows along).
//!
//! Only armed after a live prompt run actually calls a `screen_*` tool through
//! `agent-doctor-computer`, and disarmed as soon as that run finishes. Normal
//! chat and coding turns are never interrupted.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use agent_doctor_core::computer_prefs::{effective_computer_mode, ComputerMode};

use crate::prompt_log;
use crate::state::PromptSessionState;

/// Two physical Esc presses within this window stop active computer-use runs.
pub const DOUBLE_ESC_WINDOW: Duration = Duration::from_millis(1000);

/// Minimum cursor travel (logical points/pixels) counted as intentional user movement.
pub const MOUSE_MOVE_THRESHOLD: f64 = 24.0;

/// Polling interval while a computer-use run is active.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Ignore Esc state briefly after the agent itself sends an Esc keystroke.
const SYNTHETIC_ESC_SUPPRESS: Duration = Duration::from_millis(250);

/// Ignore takeover briefly right after arming (user releasing Enter / Allow click).
const ARM_TAKEOVER_GRACE: Duration = Duration::from_millis(800);

/// Ignore takeover briefly after the agent finishes an input tool so synthetic
/// cursor motion and keystrokes do not trip the detector.
const POST_INPUT_TAKEOVER_SUPPRESS: Duration = Duration::from_millis(450);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StopReason {
    DoubleEsc = 1,
    UserTakeover = 2,
}

impl StopReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::DoubleEsc => "esc",
            Self::UserTakeover => "takeover",
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::DoubleEsc),
            2 => Some(Self::UserTakeover),
            _ => None,
        }
    }
}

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

/// Pure detector for intentional user mouse movement or key/button activity.
#[derive(Debug, Default)]
pub struct UserTakeoverDetector {
    anchor_pos: Option<(f64, f64)>,
    last_counter: Option<u64>,
    suppress_until: Option<Instant>,
}

impl UserTakeoverDetector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self, pos: Option<(f64, f64)>, counter: Option<u64>, grace_until: Instant) {
        self.anchor_pos = pos;
        self.last_counter = counter;
        self.suppress_until = Some(grace_until);
    }

    pub fn suppress_until(&mut self, until: Instant) {
        self.suppress_until = Some(match self.suppress_until {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }

    /// Observe cursor position and input counter at `now`.
    /// While `suppressed` is true (or `now < suppress_until`), baselines are
    /// kept fresh without firing so agent-injected events are ignored.
    pub fn observe(
        &mut self,
        pos: Option<(f64, f64)>,
        counter: Option<u64>,
        esc_down: bool,
        agent_busy: bool,
        now: Instant,
    ) -> bool {
        let in_window = self.suppress_until.is_some_and(|until| now < until);
        if agent_busy || in_window {
            if pos.is_some() {
                self.anchor_pos = pos;
            }
            if counter.is_some() {
                self.last_counter = counter;
            }
            if !in_window {
                self.suppress_until = None;
            }
            return false;
        }
        self.suppress_until = None;

        let mut moved = false;
        if let Some((x, y)) = pos {
            match self.anchor_pos {
                Some((ax, ay)) => {
                    let dx = x - ax;
                    let dy = y - ay;
                    if dx * dx + dy * dy >= MOUSE_MOVE_THRESHOLD * MOUSE_MOVE_THRESHOLD {
                        moved = true;
                        self.anchor_pos = Some((x, y));
                    }
                }
                None => {
                    self.anchor_pos = Some((x, y));
                }
            }
        }

        let mut input_fired = false;
        if let Some(c) = counter {
            if let Some(prev) = self.last_counter {
                // Ignore a bare Esc keystroke so double-Esc still reports `DoubleEsc`.
                if c != prev && !esc_down {
                    input_fired = true;
                }
            }
            self.last_counter = Some(c);
        }

        moved || input_fired
    }
}

struct WatcherControl {
    armed: Mutex<bool>,
    wake: Condvar,
    esc_suppress_until: Mutex<Option<Instant>>,
    takeover_suppress_until: Mutex<Option<Instant>>,
}

impl WatcherControl {
    fn new() -> Self {
        Self {
            armed: Mutex::new(false),
            wake: Condvar::new(),
            esc_suppress_until: Mutex::new(None),
            takeover_suppress_until: Mutex::new(None),
        }
    }

    fn set_armed(&self, armed: bool) {
        let changed = if let Ok(mut guard) = self.armed.lock() {
            if *guard != armed {
                *guard = armed;
                if armed {
                    self.wake.notify_all();
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            if let Some(app) = APP_HANDLE.get() {
                let _ = app.emit("computer-control-armed", json!({ "armed": armed }));
            }
            if armed && APP_HANDLE.get().is_some() {
                let hint = match effective_computer_mode() {
                    ComputerMode::Drive => "动鼠标或连按两次 Esc 停下",
                    ComputerMode::DryRun => "试运行 · 只画圈不点击",
                    ComputerMode::Guide => "只指不点 · 只画圈提示",
                    ComputerMode::Background => "后台操作 · 连按两次 Esc 停下",
                };
                if let Some((x, y)) = current_cursor_pos() {
                    crate::computer_point_overlay::show_status("working", x, y, hint, 3.0);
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

    fn suppress_esc_briefly(&self) {
        let until = Instant::now() + SYNTHETIC_ESC_SUPPRESS;
        if let Ok(mut guard) = self.esc_suppress_until.lock() {
            *guard = Some(match *guard {
                Some(existing) if existing > until => existing,
                _ => until,
            });
        }
    }

    fn suppress_takeover(&self, duration: Duration) {
        let until = Instant::now() + duration;
        if let Ok(mut guard) = self.takeover_suppress_until.lock() {
            *guard = Some(match *guard {
                Some(existing) if existing > until => existing,
                _ => until,
            });
        }
    }

    fn take_esc_suppress_until(&self) -> Option<Instant> {
        self.esc_suppress_until
            .lock()
            .ok()
            .and_then(|mut g| g.take())
    }

    fn take_takeover_suppress_until(&self) -> Option<Instant> {
        self.takeover_suppress_until
            .lock()
            .ok()
            .and_then(|mut g| g.take())
    }
}

static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
static CONTROL: OnceLock<WatcherControl> = OnceLock::new();
static STOPPED: AtomicBool = AtomicBool::new(false);
static STOP_REASON: AtomicU8 = AtomicU8::new(0);
static IN_FLIGHT_INPUT: AtomicUsize = AtomicUsize::new(0);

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

/// Whether the user just triggered double-Esc stop or move-to-take-over.
pub fn is_stopped() -> bool {
    STOPPED.load(Ordering::SeqCst)
}

/// Clear the stop latch when a new computer-use prompt run begins.
pub fn on_run_started(computer_use: bool) {
    if computer_use {
        STOPPED.store(false, Ordering::SeqCst);
        STOP_REASON.store(0, Ordering::SeqCst);
    }
}

/// Disarm the watcher once no computer-active runs remain.
pub fn on_run_finished(has_remaining_computer_active: bool) {
    if !has_remaining_computer_active {
        control().set_armed(false);
        STOPPED.store(false, Ordering::SeqCst);
        STOP_REASON.store(0, Ordering::SeqCst);
        IN_FLIGHT_INPUT.store(0, Ordering::SeqCst);
    }
}

fn mode_skips_takeover(mode: ComputerMode) -> bool {
    matches!(
        mode,
        ComputerMode::Guide | ComputerMode::Background | ComputerMode::DryRun
    )
}

fn is_input_tool(tool: &str) -> bool {
    matches!(
        tool,
        "screen_click"
            | "screen_click_label"
            | "screen_press"
            | "screen_scroll"
            | "screen_type"
            | "screen_set"
            | "screen_menu"
            | "screen_open"
    )
}

/// Called by `agent-doctor-computer` before executing any `screen_*` tool.
pub fn note_computer_tool(tool: &str, args: &Value) -> Result<()> {
    if tool == "screen_point" {
        return Ok(());
    }
    if is_stopped() {
        let msg = match StopReason::from_u8(STOP_REASON.load(Ordering::SeqCst)) {
            Some(StopReason::UserTakeover) => "你接管了鼠标或键盘，已暂停自动操作。",
            _ => "已连按两次 Esc 停下，不再操作电脑。",
        };
        bail!("{msg}");
    }
    if tool == "screen_press" {
        if let Some(key) = args.get("key").and_then(Value::as_str) {
            if is_esc_key_spec(key) {
                control().suppress_esc_briefly();
            }
        }
    }
    if is_input_tool(tool) {
        IN_FLIGHT_INPUT.fetch_add(1, Ordering::SeqCst);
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

/// Called by `agent-doctor-computer` right after a `screen_*` tool completes.
pub fn after_computer_tool(tool: &str) {
    if is_input_tool(tool) {
        let prev = IN_FLIGHT_INPUT.load(Ordering::SeqCst);
        if prev > 0 {
            let _ = IN_FLIGHT_INPUT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                Some(v.saturating_sub(1))
            });
        }
        control().suppress_takeover(POST_INPUT_TAKEOVER_SUPPRESS);
    }
}

/// Detect whether a `screen_press` key spec sends Escape.
pub fn is_esc_key_spec(spec: &str) -> bool {
    spec.split('+').any(|part| {
        let token = part.trim();
        token.eq_ignore_ascii_case("esc") || token.eq_ignore_ascii_case("escape")
    })
}

fn takeover_disabled_by_env() -> bool {
    std::env::var("AGENT_DOCTOR_DISABLE_TAKEOVER")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn watch_loop() {
    let ctrl = control();
    let mut esc_detector = DoubleEscDetector::new();
    let mut takeover_detector = UserTakeoverDetector::new();
    loop {
        ctrl.wait_until_armed();
        let now = Instant::now();
        esc_detector.reset();
        let _ = esc_detector.observe(escape_key_down(), now);
        takeover_detector.reset(
            current_cursor_pos(),
            hid_input_counter(),
            now + ARM_TAKEOVER_GRACE,
        );
        let mut skip_takeover = mode_skips_takeover(effective_computer_mode());
        let mut poll_count: u32 = 0;

        while ctrl.is_armed() {
            let now = Instant::now();
            if let Some(until) = ctrl.take_esc_suppress_until() {
                esc_detector.suppress_until(until);
            }
            if let Some(until) = ctrl.take_takeover_suppress_until() {
                takeover_detector.suppress_until(until);
            }
            let esc_down = escape_key_down();
            if esc_detector.observe(esc_down, now) {
                trigger_stop(StopReason::DoubleEsc);
                ctrl.set_armed(false);
                break;
            }
            // Refresh mode roughly every 250ms rather than reading disk every 20ms.
            poll_count = poll_count.wrapping_add(1);
            #[allow(clippy::manual_is_multiple_of)]
            if poll_count % 12 == 0 {
                let next_skip = mode_skips_takeover(effective_computer_mode());
                if skip_takeover && !next_skip {
                    takeover_detector.reset(
                        current_cursor_pos(),
                        hid_input_counter(),
                        now + POST_INPUT_TAKEOVER_SUPPRESS,
                    );
                }
                skip_takeover = next_skip;
            }
            if !skip_takeover && !takeover_disabled_by_env() {
                let busy = IN_FLIGHT_INPUT.load(Ordering::SeqCst) > 0;
                if takeover_detector.observe(
                    current_cursor_pos(),
                    hid_input_counter(),
                    esc_down,
                    busy,
                    now,
                ) {
                    trigger_stop(StopReason::UserTakeover);
                    ctrl.set_armed(false);
                    break;
                }
            }
            thread::sleep(POLL_INTERVAL);
        }
    }
}

fn trigger_stop(reason: StopReason) {
    STOP_REASON.store(reason as u8, Ordering::SeqCst);
    STOPPED.store(true, Ordering::SeqCst);
    if reason == StopReason::UserTakeover {
        if let Some((x, y)) = current_cursor_pos() {
            crate::computer_point_overlay::show_status("paused", x, y, "你接管了操作，已暂停", 2.2);
        } else {
            crate::computer_point_overlay::dismiss();
        }
    } else {
        crate::computer_point_overlay::dismiss();
    }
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
            &[
                ("run", client_run_id.as_str()),
                ("owner", owner.as_str()),
                ("reason", reason.as_str()),
            ],
        );
        let _ = app.emit_to(
            owner.as_str(),
            "computer-esc-stopped",
            json!({
                "client_run_id": client_run_id,
                "reason": reason.as_str(),
            }),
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

#[cfg(target_os = "macos")]
fn current_cursor_pos() -> Option<(f64, f64)> {
    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *const std::ffi::c_void) -> *const std::ffi::c_void;
        fn CGEventGetLocation(event: *const std::ffi::c_void) -> CGPoint;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(value: *const std::ffi::c_void);
    }
    unsafe {
        let ev = CGEventCreate(std::ptr::null());
        if ev.is_null() {
            return None;
        }
        let pt = CGEventGetLocation(ev);
        CFRelease(ev);
        Some((pt.x, pt.y))
    }
}

#[cfg(target_os = "macos")]
fn hid_input_counter() -> Option<u64> {
    // kCGEventSourceStateHIDSystemState = 1
    // kCGEventLeftMouseDown = 1, kCGEventRightMouseDown = 3, kCGEventKeyDown = 10
    const HID: i32 = 1;
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceCounterForEventType(state_id: i32, event_type: u32) -> u32;
    }
    unsafe {
        let left = u64::from(CGEventSourceCounterForEventType(HID, 1));
        let right = u64::from(CGEventSourceCounterForEventType(HID, 3));
        let key = u64::from(CGEventSourceCounterForEventType(HID, 10));
        Some(left.wrapping_add(right).wrapping_add(key))
    }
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

#[cfg(windows)]
fn current_cursor_pos() -> Option<(f64, f64)> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "C" {
        fn GetCursorPos(lp_point: *mut Point) -> i32;
    }
    let mut pt = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } != 0 {
        Some((f64::from(pt.x), f64::from(pt.y)))
    } else {
        None
    }
}

#[cfg(windows)]
fn hid_input_counter() -> Option<u64> {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    #[link(name = "user32")]
    extern "C" {
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    let mut info = LastInputInfo {
        cb_size: std::mem::size_of::<LastInputInfo>() as u32,
        dw_time: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } != 0 {
        Some(u64::from(info.dw_time))
    } else {
        None
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn escape_key_down() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", windows)))]
fn current_cursor_pos() -> Option<(f64, f64)> {
    None
}

#[cfg(not(any(target_os = "macos", windows)))]
fn hid_input_counter() -> Option<u64> {
    None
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
        assert!(!det.observe(false, t0 + Duration::from_millis(400)));
        assert!(!det.observe(true, t0 + Duration::from_millis(500)));
    }

    #[test]
    fn presses_beyond_window_do_not_trigger_until_next_pair() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        assert!(!det.observe(true, t0));
        assert!(!det.observe(false, t0 + Duration::from_millis(50)));
        assert!(!det.observe(true, t0 + Duration::from_millis(1200)));
        assert!(!det.observe(false, t0 + Duration::from_millis(1250)));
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
        assert!(!det.observe(true, t0 + Duration::from_millis(300)));
        assert!(!det.observe(false, t0 + Duration::from_millis(350)));
        assert!(det.observe(true, t0 + Duration::from_millis(600)));
    }

    #[test]
    fn takeover_ignores_grace_and_agent_busy_then_fires_on_move_or_key() {
        let mut det = UserTakeoverDetector::new();
        let t0 = Instant::now();
        det.reset(
            Some((100.0, 100.0)),
            Some(10),
            t0 + Duration::from_millis(500),
        );
        // Movement inside grace window is ignored and refreshes baseline.
        assert!(!det.observe(
            Some((300.0, 300.0)),
            Some(11),
            false,
            false,
            t0 + Duration::from_millis(100)
        ));
        // After grace, small jitter does not fire.
        assert!(!det.observe(
            Some((305.0, 305.0)),
            Some(11),
            false,
            false,
            t0 + Duration::from_millis(600)
        ));
        // Large jump while agent is busy refreshes baseline without firing.
        assert!(!det.observe(
            Some((600.0, 600.0)),
            Some(12),
            false,
            true,
            t0 + Duration::from_millis(620)
        ));
        // Next poll after agent finishes is steady at (600, 600).
        assert!(!det.observe(
            Some((600.0, 600.0)),
            Some(12),
            false,
            false,
            t0 + Duration::from_millis(640)
        ));
        // Real user movement beyond threshold fires.
        assert!(det.observe(
            Some((630.0, 600.0)),
            Some(12),
            false,
            false,
            t0 + Duration::from_millis(660)
        ));
        // Bare Esc counter bump does not fire takeover (reserved for double-Esc).
        assert!(!det.observe(
            Some((630.0, 600.0)),
            Some(13),
            true,
            false,
            t0 + Duration::from_millis(680)
        ));
        // Non-Esc key/click counter bump fires takeover.
        assert!(det.observe(
            Some((630.0, 600.0)),
            Some(14),
            false,
            false,
            t0 + Duration::from_millis(700)
        ));
    }

    #[test]
    fn takeover_fires_on_slow_cumulative_drag_but_ignores_jitter() {
        let mut det = UserTakeoverDetector::new();
        let t0 = Instant::now();
        det.reset(Some((100.0, 100.0)), Some(0), t0);

        // Jitter back and forth inside the threshold around the anchor never fires.
        for (i, pos) in [(110.0, 100.0), (92.0, 105.0), (105.0, 95.0)]
            .into_iter()
            .enumerate()
        {
            assert!(!det.observe(
                Some(pos),
                Some(0),
                false,
                false,
                t0 + Duration::from_millis(20 * (i as u64 + 1)),
            ));
        }

        // Slow 6pt steps per 20ms tick (~300 pt/s) accumulate from the anchor and fire at 124.0.
        for step in 1..=3 {
            assert!(!det.observe(
                Some((100.0 + (step * 6) as f64, 100.0)),
                Some(0),
                false,
                false,
                t0 + Duration::from_millis(100 + 20 * step),
            ));
        }
        assert!(det.observe(
            Some((124.0, 100.0)),
            Some(0),
            false,
            false,
            t0 + Duration::from_millis(180),
        ));
    }

    #[test]
    fn mode_skips_takeover_for_non_drive_modes() {
        assert!(!mode_skips_takeover(ComputerMode::Drive));
        assert!(mode_skips_takeover(ComputerMode::Background));
        assert!(mode_skips_takeover(ComputerMode::Guide));
        assert!(mode_skips_takeover(ComputerMode::DryRun));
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
