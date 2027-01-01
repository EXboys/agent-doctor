//! Fold the capsule-opened toolbox back into the Dock when focus leaves the app.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow, WindowEvent};

const GRACE: Duration = Duration::from_millis(400);
const DEBOUNCE: Duration = Duration::from_millis(140);
const DRAG_TOLERANCE: f64 = 16.0;

type Point = (f64, f64);

#[derive(Default)]
struct AutoFold {
    armed: bool,
    dragged_away: bool,
    held: bool,
    anchor: Option<Point>,
    grace_until: Option<Instant>,
    layout_until: Option<Instant>,
    generation: u64,
    pending: Option<u64>,
    internal_transfer: bool,
}

#[derive(Default, Clone, Copy)]
struct Context {
    visible: bool,
    focused: bool,
    folding: bool,
    sibling_focused: bool,
    app_active: bool,
}

fn before(now: Instant, until: Option<Instant>) -> bool {
    until.is_some_and(|until| now < until)
}

impl AutoFold {
    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
    }

    fn disarm(&mut self) {
        self.armed = false;
        self.internal_transfer = false;
        self.cancel();
    }

    fn open(&mut self, from_capsule: bool, anchor: Option<Point>, now: Instant) {
        self.disarm();
        self.armed = from_capsule;
        self.dragged_away = false;
        self.anchor = anchor;
        self.grace_until = Some(now + GRACE);
        self.layout_until = None;
    }

    fn relocated(&mut self, position: Point, now: Instant) {
        if self.armed {
            self.anchor = Some(position);
            self.layout_until = Some(now + GRACE);
        }
    }

    fn moved(&mut self, current: Point, now: Instant, active: bool) {
        if !self.armed || !active {
            return;
        }
        if before(now, self.grace_until) || before(now, self.layout_until) {
            self.anchor = Some(current);
            return;
        }
        match self.anchor {
            Some((x, y))
                if (current.0 - x).abs() > DRAG_TOLERANCE
                    || (current.1 - y).abs() > DRAG_TOLERANCE =>
            {
                self.dragged_away = true;
                self.disarm();
            }
            None => self.anchor = Some(current),
            _ => {}
        }
    }

    fn focused(&mut self) {
        self.internal_transfer = false;
        self.cancel();
    }

    fn blurred(&mut self, now: Instant) -> Option<u64> {
        if !self.armed || before(now, self.grace_until) {
            return None;
        }
        self.cancel();
        self.pending = Some(self.generation);
        self.pending
    }

    fn decide(&mut self, ticket: u64, now: Instant, context: Context) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        self.pending = None;
        if !self.armed || self.dragged_away || !context.visible {
            return false;
        }
        if context.focused || context.folding || before(now, self.grace_until) {
            self.internal_transfer = false;
            return false;
        }
        self.internal_transfer = context.sibling_focused || context.app_active;
        !self.internal_transfer && !self.held
    }
}

fn state() -> MutexGuard<'static, AutoFold> {
    static STATE: std::sync::OnceLock<Mutex<AutoFold>> = std::sync::OnceLock::new();
    STATE
        .get_or_init(|| Mutex::new(AutoFold::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn position(window: &WebviewWindow) -> Option<Point> {
    let scale = window.scale_factor().ok()?;
    let pos = window.outer_position().ok()?;
    (scale > 0.0).then(|| (pos.x as f64 / scale, pos.y as f64 / scale))
}

fn visible(window: &WebviewWindow) -> bool {
    window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
}

pub(crate) fn disarm() {
    state().disarm();
}

/// Arm only after the capsule has placed the toolbox.
pub(crate) fn arm(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(window) => {
            let current = position(&window);
            state().open(true, current, Instant::now());
        }
        None => disarm(),
    }
}

/// The application moved the toolbox itself (companion layout or resize).
/// Call before moving so synchronous move events see the new anchor.
pub(crate) fn relocating(x: f64, y: f64) {
    state().relocated((x, y), Instant::now());
}

/// Windows/Linux show the real toolbox only after the overlay animation.
#[cfg(not(target_os = "macos"))]
pub(crate) fn overlay_shown(window: &WebviewWindow) {
    let current = position(window);
    let mut s = state();
    if s.armed {
        s.cancel();
        s.grace_until = Some(Instant::now() + GRACE);
        if current.is_some() {
            s.anchor = current;
        }
    }
}

#[tauri::command]
pub fn dock_set_main_autofold_hold_command(window: WebviewWindow, held: bool) {
    if window.label() == "main" {
        state().held = held;
    }
}

#[cfg(target_os = "macos")]
fn native_app_active(window: &WebviewWindow) -> bool {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    if objc2::MainThreadMarker::new().is_none() {
        return true;
    }
    let ns = window.ns_window().unwrap_or(std::ptr::null_mut());
    unsafe {
        let Some(cls) = AnyClass::get(c"NSApplication") else {
            return true;
        };
        let app: *mut AnyObject = msg_send![cls, sharedApplication];
        if app.is_null() {
            return true;
        }
        let active: Bool = msg_send![app, isActive];
        let key: *mut AnyObject = msg_send![app, keyWindow];
        let modal: *mut AnyObject = msg_send![app, modalWindow];
        let sheet: *mut AnyObject = if ns.is_null() {
            std::ptr::null_mut()
        } else {
            msg_send![ns.cast::<AnyObject>(), attachedSheet]
        };
        let key_visible = if key.is_null() {
            false
        } else {
            let v: Bool = msg_send![key, isVisible];
            let k: Bool = msg_send![key, isKeyWindow];
            v.as_bool() && k.as_bool()
        };
        active.as_bool() || key_visible || !modal.is_null() || !sheet.is_null()
    }
}

#[cfg(target_os = "windows")]
fn native_app_active(_window: &WebviewWindow) -> bool {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(foreground, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn native_app_active(_window: &WebviewWindow) -> bool {
    false
}

fn schedule(window: &WebviewWindow, ticket: u64) {
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(DEBOUNCE);
        if state().pending != Some(ticket) {
            return;
        }
        let again = window.clone();
        let _ = window.run_on_main_thread(move || evaluate(&again, ticket));
    });
}

fn evaluate(window: &WebviewWindow, ticket: u64) {
    if state().pending != Some(ticket) {
        return;
    }
    let app = window.app_handle();
    let context = Context {
        visible: visible(window),
        // If focus cannot be read, leave the toolbox open.
        focused: window.is_focused().unwrap_or(true),
        folding: crate::dock_anchor::AnchorTarget::Main.is_folding(),
        sibling_focused: app
            .webview_windows()
            .iter()
            .any(|(label, other)| label != "main" && matches!(other.is_focused(), Ok(true))),
        app_active: native_app_active(window),
    };
    let current = position(window);
    let now = Instant::now();
    let fold = {
        let mut s = state();
        if let Some(current) = current {
            s.moved(current, now, context.visible && !context.folding);
        }
        s.decide(ticket, now, context)
    };
    if fold {
        crate::dock_anchor::AnchorTarget::Main.close(window);
    }
}

pub(crate) fn on_main_event(window: &WebviewWindow, event: &WindowEvent) {
    match event {
        WindowEvent::Focused(true) => state().focused(),
        WindowEvent::Focused(false) => {
            let ticket = state().blurred(Instant::now());
            if let Some(ticket) = ticket {
                schedule(window, ticket);
            }
        }
        WindowEvent::Moved(pos) => {
            if !state().armed {
                return;
            }
            let active = visible(window) && !crate::dock_anchor::AnchorTarget::Main.is_folding();
            if let Ok(scale) = window.scale_factor() {
                if scale > 0.0 {
                    state().moved(
                        (pos.x as f64 / scale, pos.y as f64 / scale),
                        Instant::now(),
                        active,
                    );
                }
            }
        }
        _ => {}
    }
}

/// If focus went to another Agent Doctor window and later leaves that window
/// for an external app, apply the same guarded decision.
pub(crate) fn on_app_event(app: &AppHandle, event: &tauri::RunEvent) {
    let tauri::RunEvent::WindowEvent { label, event, .. } = event else {
        return;
    };
    if label == "main" || label == crate::dock::DOCK_WINDOW_LABEL || label == "toolbox-overlay" {
        return;
    }
    if !matches!(event, WindowEvent::Focused(false) | WindowEvent::Destroyed) {
        return;
    }
    let ticket = {
        let mut s = state();
        if !s.armed || !s.internal_transfer {
            return;
        }
        s.blurred(Instant::now())
    };
    if let (Some(ticket), Some(main)) = (ticket, app.get_webview_window("main")) {
        schedule(&main, ticket);
    }
}

#[cfg(test)]
#[path = "dock_main_autofold_tests.rs"]
mod tests;
