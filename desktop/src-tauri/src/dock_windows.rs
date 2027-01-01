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
    // Windows/Linux overlay unfold: the toolbox is open but still hidden.
    #[cfg(not(target_os = "macos"))]
    if crate::dock_anchor::overlay_unfold_pending() {
        return true;
    }
    window_on_screen(app, "main")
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
    publish_companion_state(app);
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
    crate::dock_main_autofold::disarm();
    MAIN_ACTIVE.store(false, Ordering::SeqCst);
    if !stopping() && !app_hidden() {
        restore_dock(app);
    }
    publish_companion_state(app);
}

pub(crate) fn close_main_event(window: &tauri::WebviewWindow, event: &WindowEvent) {
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            // Keep the process alive for tray + Ask; recreate is expensive on WebView2.
            api.prevent_close();
            crate::dock_anchor::AnchorTarget::Main.close(window);
        }
        WindowEvent::Destroyed => main_hidden(window.app_handle()),
        WindowEvent::Focused(true) => main_shown(window.app_handle()),
        _ => {}
    }
}

pub(super) fn toggle_from_tray(app: &AppHandle) -> bool {
    if main_is_open(app) {
        if let Some(main) = app.get_webview_window("main") {
            crate::dock_anchor::AnchorTarget::Main.close(&main);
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
    publish_companion_state(app);
}

#[path = "dock_chrome.rs"]
mod chrome;
pub(super) use chrome::clear_native;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DockCompanionState {
    pub active_runtime: Option<String>,
    pub ask_visible: bool,
    pub main_visible: bool,
}

#[derive(Default)]
struct AskState {
    runtime: Option<String>,
    published: Option<DockCompanionState>,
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

impl AskState {
    fn set_runtime(&mut self, runtime: &str) {
        if !runtime.is_empty() {
            self.runtime = Some(runtime.to_string());
        }
    }

    fn snapshot(&self, ask_visible: bool, main_visible: bool) -> DockCompanionState {
        let active_runtime = self.runtime.clone();
        DockCompanionState {
            active_runtime,
            ask_visible,
            main_visible,
        }
    }

    fn take_changed(&mut self, next: DockCompanionState) -> Option<DockCompanionState> {
        let changed = self.published.as_ref() != Some(&next);
        self.published = Some(next.clone());
        changed.then_some(next)
    }
}

pub(super) fn snapshot(app: &AppHandle) -> DockCompanionState {
    let (ask, main) = (ask_on_screen(app), main_is_open(app));
    ask_state().snapshot(ask, main)
}

pub(crate) fn publish_companion_state(app: &AppHandle) {
    let next = snapshot(app);
    let changed = ask_state().take_changed(next);
    if let Some(state) = changed {
        let _ = tauri::Emitter::emit(app, "dock-companion-state", state);
    }
}

pub(crate) fn record_ask_runtime(app: &AppHandle, runtime: &str) {
    ask_state().set_runtime(runtime);
    publish_companion_state(app);
}

pub(crate) fn show_window(window: &tauri::WebviewWindow) {
    let _ = window.show();
    publish_companion_state(window.app_handle());
}

pub(super) fn listen_runtime(app: &AppHandle) {
    LISTENING.get_or_init(|| {
        let handle = app.clone();
        app.listen("ask-active-runtime", move |event| {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(event.payload()) {
                if let Some(runtime) = value.get("runtime").and_then(|v| v.as_str()) {
                    record_ask_runtime(&handle, runtime);
                }
            }
        });
        #[cfg(not(target_os = "macos"))]
        {
            let app_ready = app.clone();
            app.listen("dock-ask-ready", move |_| {
                crate::dock_anchor::replay_ask_unfold_if_pending(&app_ready);
            });
        }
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
    publish_companion_state(app);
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

/// Hide rather than destroy, so the conversation and draft survive.
pub(crate) fn hide_ask_window(ask: &tauri::WebviewWindow) {
    let _ = ask.hide();
    let _ = ask.set_skip_taskbar(true);
    {
        let mut state = ask_state();
        state.focused = false;
        state.blurred = None;
    }
    crate::island::on_ask_closed(ask.app_handle());
}

fn ask_on_screen(app: &AppHandle) -> bool {
    window_on_screen(app, "ask")
}

fn window_on_screen(app: &AppHandle, label: &str) -> bool {
    app.get_webview_window(label)
        .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
}

/// Always open/focus Ask for a Dock handoff (context ask or file drop),
/// never toggling it closed if it is already visible and focused.
pub(crate) fn open_ask_for_handoff(app: &AppHandle, runtime: Option<&str>) -> Result<(), String> {
    let requested = runtime
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .or_else(|| ask_state().runtime.clone())
        .unwrap_or_else(crate::windows::default_ask_runtime);
    let unfold = !ask_on_screen(app) || crate::dock_anchor::AnchorTarget::Ask.is_folding();
    if unfold {
        crate::dock_anchor::AnchorTarget::Ask.prepare(app);
    }
    crate::windows::open_or_focus_ask_window(app, Some(&requested))?;
    if !unfold {
        if let Some(ask) = app.get_webview_window("ask") {
            crate::dock_anchor::ensure_visible_alpha(&ask);
        }
    }
    if unfold {
        let side = crate::dock_anchor::AnchorTarget::Ask.place(app);
        crate::dock_anchor::AnchorTarget::Ask.unfold(app, side);
    }
    Ok(())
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
        // A click while Ask is still folding shut reopens it instead.
        if hide && !crate::dock_anchor::AnchorTarget::Ask.is_folding() {
            crate::dock_anchor::AnchorTarget::Ask.close(&ask);
            return Ok(());
        }
    }
    // Only a hidden (or folding) Ask unfolds from the capsule; switching
    // agents while it is open just focuses it and changes the runtime.
    let unfold = !ask_on_screen(app) || crate::dock_anchor::AnchorTarget::Ask.is_folding();
    if unfold {
        crate::dock_anchor::AnchorTarget::Ask.prepare(app);
    }
    crate::windows::open_or_focus_ask_window(app, Some(requested))?;
    if !unfold {
        if let Some(ask) = app.get_webview_window("ask") {
            crate::dock_anchor::ensure_visible_alpha(&ask);
        }
    }
    if unfold {
        let side = crate::dock_anchor::AnchorTarget::Ask.place(app);
        crate::dock_anchor::AnchorTarget::Ask.unfold(app, side);
    }
    Ok(())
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

    #[test]
    fn companion_snapshot_follows_runtime_and_visibility_transitions() {
        let mut state = super::AskState::default();
        let initial = state.snapshot(false, false);
        assert_eq!(initial.active_runtime, None);
        assert_eq!(state.take_changed(initial.clone()), Some(initial));
        assert_eq!(state.take_changed(state.snapshot(false, false)), None);

        state.set_runtime("claude-code");
        state.set_runtime("codex");
        state.set_runtime("");
        let opened = state.take_changed(state.snapshot(true, false)).unwrap();
        assert_eq!(opened.active_runtime.as_deref(), Some("codex"));
        assert!(opened.ask_visible && !opened.main_visible);

        let both = state.take_changed(state.snapshot(true, true)).unwrap();
        assert!(both.ask_visible && both.main_visible);

        let hidden = state.take_changed(state.snapshot(false, false)).unwrap();
        assert!(!hidden.ask_visible && !hidden.main_visible);
        assert_eq!(hidden.active_runtime.as_deref(), Some("codex"));
        assert_eq!(
            state.take_changed(state.snapshot(true, false)),
            Some(opened)
        );
    }

    #[test]
    fn companion_snapshot_serializes_for_frontend() {
        let mut state = super::AskState::default();
        state.set_runtime("pi");
        assert_eq!(
            serde_json::to_value(state.snapshot(true, false)).unwrap(),
            serde_json::json!({ "activeRuntime": "pi", "askVisible": true, "mainVisible": false })
        );
    }
}
