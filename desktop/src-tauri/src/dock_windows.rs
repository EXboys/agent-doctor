//! Mutual exclusion between the toolbox and the side dock, transparent native
//! chrome, and toggling the conversation window.

use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, OnceLock,
};
use std::time::{Duration, Instant};
use tauri::Listener;

static MAIN_ACTIVE: AtomicBool = AtomicBool::new(false);
static EXITING: AtomicBool = AtomicBool::new(false);
static WATCHING: OnceLock<()> = OnceLock::new();
static LISTENING: OnceLock<()> = OnceLock::new();

fn stopping() -> bool {
    EXITING.load(Ordering::SeqCst) || crate::quit::quit_confirmed()
}

pub(crate) fn on_exit() {
    EXITING.store(true, Ordering::SeqCst);
}

fn main_is_open(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn app_hidden() -> bool {
    use objc2::{msg_send, runtime::AnyClass};
    if objc2::MainThreadMarker::new().is_none() {
        return false;
    }
    unsafe {
        let Some(cls) = AnyClass::get(c"NSApplication") else {
            return false;
        };
        let app: *mut objc2::runtime::AnyObject = msg_send![cls, sharedApplication];
        if app.is_null() {
            return false;
        }
        let hidden: objc2::runtime::Bool = msg_send![app, isHidden];
        hidden.as_bool()
    }
}

#[cfg(not(target_os = "macos"))]
fn app_hidden() -> bool {
    false
}

pub(super) fn can_show_dock(app: &AppHandle) -> bool {
    !stopping() && !main_is_open(app)
}

pub(crate) fn main_shown(app: &AppHandle) {
    if stopping() {
        return;
    }
    MAIN_ACTIVE.store(true, Ordering::SeqCst);
    if let Some(dock) = app.get_webview_window(DOCK_WINDOW_LABEL) {
        let _ = dock.hide();
    }
    watch(app);
}

fn restore_dock(app: &AppHandle) {
    if !can_show_dock(app) {
        return;
    }
    if app.get_webview_window(DOCK_WINDOW_LABEL).is_some() {
        show_dock_window(app);
        return;
    }
    // First-run starts without a dock. Create it after the close event returns.
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        let again = app.clone();
        let _ = app.run_on_main_thread(move || {
            if can_show_dock(&again) {
                show_dock_window(&again);
            }
        });
    });
}

pub(crate) fn close_main(window: &tauri::WebviewWindow) {
    let _ = window.hide();
    main_hidden(window.app_handle());
}

fn main_hidden(app: &AppHandle) {
    MAIN_ACTIVE.store(false, Ordering::SeqCst);
    if !stopping() && !app_hidden() {
        restore_dock(app);
    }
}

pub(crate) fn close_main_event(window: &tauri::WebviewWindow, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            // Keep the process alive for tray + Ask; recreate is expensive on WebView2.
            api.prevent_close();
            crate::dock_anchor::close_main_animated(window);
        }
        WindowEvent::Destroyed => main_hidden(window.app_handle()),
        WindowEvent::Focused(true) => main_shown(window.app_handle()),
        _ => {}
    }
}

pub(super) fn toggle_from_tray(app: &AppHandle) -> bool {
    if main_is_open(app) {
        if let Some(main) = app.get_webview_window("main") {
            crate::dock_anchor::close_main_animated(&main);
            return true;
        }
    }
    false
}

pub(super) fn main_open(app: &AppHandle) -> bool {
    main_is_open(app)
}

/// Catch visibility changes made outside the dedicated show/hide paths,
/// including minimizing and restoring the toolbox.
pub(super) fn watch(app: &AppHandle) {
    if WATCHING.set(()).is_err() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(300));
        if stopping() {
            break;
        }
        let again = app.clone();
        if app.run_on_main_thread(move || reconcile(&again)).is_err() {
            break;
        }
    });
}

fn reconcile(app: &AppHandle) {
    if stopping() || app_hidden() {
        return;
    }
    let open = main_is_open(app);
    let previous = MAIN_ACTIVE.load(Ordering::SeqCst);
    if open {
        if !previous
            || app
                .get_webview_window(DOCK_WINDOW_LABEL)
                .and_then(|d| d.is_visible().ok())
                .unwrap_or(false)
        {
            main_shown(app);
        }
    } else if previous {
        main_hidden(app);
    }
}

#[cfg(target_os = "macos")]
pub(super) fn clear_native(window: &tauri::WebviewWindow) {
    use objc2::{
        msg_send,
        runtime::{AnyClass, AnyObject, Bool},
        sel,
    };

    unsafe fn clear_layer(view: *mut AnyObject, clear: *mut AnyObject) {
        if view.is_null() || clear.is_null() {
            return;
        }
        let cg: *mut std::ffi::c_void = msg_send![clear, CGColor];
        let layer: *mut AnyObject = msg_send![view, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setBackgroundColor: cg];
        }
    }

    let _ = window.set_shadow(false);
    unsafe {
        let clear: *mut AnyObject = match AnyClass::get(c"NSColor") {
            Some(cls) => msg_send![cls, clearColor],
            None => std::ptr::null_mut(),
        };
        if let Ok(ptr) = window.ns_window() {
            if !ptr.is_null() {
                let ns: &objc2_app_kit::NSWindow = &*ptr.cast();
                ns.setOpaque(false);
                ns.setHasShadow(false);
                if !clear.is_null() {
                    let _: () = msg_send![ns, setBackgroundColor: clear];
                }
                if let Some(view) = ns.contentView() {
                    let ptr = objc2::rc::Retained::as_ptr(&view) as *mut AnyObject;
                    clear_layer(ptr, clear);
                }
                let _: () = msg_send![ns, invalidateShadow];
            }
        }
    }

    let _ = window.with_webview(|platform| unsafe {
        let web = platform.inner() as *mut AnyObject;
        if web.is_null() {
            return;
        }
        let clear: *mut AnyObject = match AnyClass::get(c"NSColor") {
            Some(cls) => msg_send![cls, clearColor],
            None => std::ptr::null_mut(),
        };
        let responds: Bool = msg_send![web, respondsToSelector: sel!(setDrawsBackground:)];
        if responds.as_bool() {
            let _: () = msg_send![web, setDrawsBackground: Bool::NO];
        }
        let under: Bool = msg_send![web, respondsToSelector: sel!(setUnderPageBackgroundColor:)];
        if under.as_bool() && !clear.is_null() {
            let _: () = msg_send![web, setUnderPageBackgroundColor: clear];
        }
        clear_layer(web, clear);
    });
}

#[cfg(not(target_os = "macos"))]
pub(super) fn clear_native(window: &tauri::WebviewWindow) {
    let _ = window.set_shadow(false);
}

#[derive(Default)]
struct AskState {
    runtime: Option<String>,
    focused: bool,
    blurred: Option<Instant>,
    transferred_to_dock: bool,
}

fn ask_state() -> std::sync::MutexGuard<'static, AskState> {
    static STATE: OnceLock<Mutex<AskState>> = OnceLock::new();
    STATE
        .get_or_init(|| Mutex::new(AskState::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn record_ask_runtime(runtime: &str) {
    ask_state().runtime = Some(runtime.to_string());
}

pub(super) fn listen_runtime(app: &AppHandle) {
    LISTENING.get_or_init(|| {
        app.listen("ask-active-runtime", |event| {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(event.payload()) {
                if let Some(runtime) = value.get("runtime").and_then(|v| v.as_str()) {
                    record_ask_runtime(runtime);
                }
            }
        });
    });
}

pub(crate) fn ask_focus_changed(app: &AppHandle) {
    let focused = app
        .get_webview_window("ask")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    {
        let mut state = ask_state();
        if focused {
            state.focused = true;
            state.transferred_to_dock = false;
        } else if state.focused {
            state.focused = false;
            state.blurred = Some(Instant::now());
        }
    }
    crate::island::on_ask_focus_changed(app);
}

pub(super) fn dock_event(app: &AppHandle, event: &WindowEvent) {
    match event {
        WindowEvent::Focused(true) => {
            let ask_focused = app
                .get_webview_window("ask")
                .and_then(|w| w.is_focused().ok())
                .unwrap_or(false);
            let mut state = ask_state();
            state.transferred_to_dock = ask_focused
                || state.focused
                || state
                    .blurred
                    .map(|t| t.elapsed() <= Duration::from_millis(700))
                    .unwrap_or(false);
        }
        WindowEvent::Focused(false) => {
            // Keep a short-lived transfer only until the click is handled.
            // If focus moved elsewhere, the next decision checks the dock focus.
        }
        WindowEvent::Destroyed => {}
        _ => {}
    }
}

fn should_hide_ask(
    visible: bool,
    minimized: bool,
    focused: bool,
    current: Option<&str>,
    requested: &str,
) -> bool {
    visible && !minimized && focused && current == Some(requested)
}

pub(super) fn toggle_ask(app: &AppHandle, runtime: Option<&str>) -> Result<(), String> {
    let requested = runtime
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("claude-code");
    if let Some(ask) = app.get_webview_window("ask") {
        let dock_focused = app
            .get_webview_window(DOCK_WINDOW_LABEL)
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false);
        let hide = {
            let mut state = ask_state();
            let inherited = std::mem::take(&mut state.transferred_to_dock);
            let focused = ask.is_focused().unwrap_or(false) || (dock_focused && inherited);
            should_hide_ask(
                ask.is_visible().unwrap_or(false),
                ask.is_minimized().unwrap_or(false),
                focused,
                state.runtime.as_deref(),
                requested,
            )
        };
        if hide {
            // Hide rather than destroy, so the conversation and draft survive.
            ask.hide().map_err(|e| e.to_string())?;
            let _ = ask.set_skip_taskbar(true);
            {
                let mut state = ask_state();
                state.focused = false;
                state.blurred = None;
            }
            crate::island::on_ask_closed(app);
            return Ok(());
        }
    }
    crate::windows::open_or_focus_ask_window(app, Some(requested))
}

#[cfg(test)]
mod tests {
    use super::should_hide_ask;

    #[test]
    fn only_visible_focused_matching_conversation_toggles_closed() {
        assert!(should_hide_ask(true, false, true, Some("codex"), "codex"));
        assert!(!should_hide_ask(true, false, false, Some("codex"), "codex"));
        assert!(!should_hide_ask(
            true,
            false,
            true,
            Some("claude-code"),
            "codex"
        ));
        assert!(!should_hide_ask(false, false, true, Some("codex"), "codex"));
        assert!(!should_hide_ask(true, true, true, Some("codex"), "codex"));
        assert!(!should_hide_ask(true, false, true, None, "codex"));
    }
}
