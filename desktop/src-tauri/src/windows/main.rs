//! Main window lifecycle, window chrome, and shared native window helpers.

use std::time::Duration;

use serde::Serialize;
#[cfg(target_os = "macos")]
use tauri::LogicalPosition;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use super::layout::{
    layout_main_and_diagnose_side_by_side, layout_main_and_resources_side_by_side,
    monitor_work_area, position_main_window_left, secondary_is_visible,
};
use super::{ASK_WINDOW_LABEL, DIAGNOSE_WINDOW_LABEL, RESOURCES_WINDOW_LABEL};

pub(crate) fn show_main_window(app: &tauri::AppHandle) {
    crate::dock_main_autofold::disarm();
    let Some(window) = ensure_main_window(app) else {
        return;
    };
    // The config-created window still has a system frame on Windows until this
    // runs. Do it before show so the first frame is already the custom chrome.
    apply_content_window_chrome(&window);
    let ask_visible = secondary_is_visible(app, ASK_WINDOW_LABEL);
    let resources_visible = secondary_is_visible(app, RESOURCES_WINDOW_LABEL);
    let diagnose_visible = secondary_is_visible(app, DIAGNOSE_WINDOW_LABEL);
    let layout = || {
        if ask_visible {
            position_main_window_left(&window);
        } else if resources_visible {
            layout_main_and_resources_side_by_side(app);
        } else if diagnose_visible {
            layout_main_and_diagnose_side_by_side(app);
        } else {
            position_main_window_left(&window);
        }
    };
    let had_monitor = monitor_work_area(&window).is_some();
    if had_monitor {
        // Size & place before show() so the toolbox opens at its final geometry without a resize flash.
        layout();
    }
    let _ = window.unminimize();
    // Windows/Linux capsule opens keep the toolbox hidden until the overlay
    // animation finishes, so the full window never flashes first.
    #[cfg(not(target_os = "macos"))]
    let defer_show = crate::dock_anchor::main_show_deferred();
    #[cfg(target_os = "macos")]
    let defer_show = false;
    if !defer_show {
        let _ = window.show();
    }
    if !had_monitor {
        layout();
    }
    #[cfg(target_os = "macos")]
    crate::macos_activation::allow(|| {
        let _ = window.set_focus();
    });
    #[cfg(not(target_os = "macos"))]
    if !defer_show {
        let _ = window.set_focus();
    }
    // Showing the window can put the system title back on the transparent bar.
    apply_content_window_chrome(&window);
    // WebView2 / undecorated windows on Windows sometimes stay behind after
    // restore; a brief always-on-top pulse pulls them to the foreground.
    #[cfg(target_os = "windows")]
    {
        let _ = window.set_always_on_top(true);
        let _ = window.set_always_on_top(false);
    }
    crate::dock::main_shown(app);
}

/// Bring the window that started a login back in front of the browser.
pub(crate) fn focus_named_window(app: &AppHandle, label: &str) {
    activate_current_app();
    let Some(window) = app.get_webview_window(label) else {
        show_main_window(app);
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    #[cfg(target_os = "macos")]
    crate::macos_activation::allow(|| {
        let _ = window.set_focus();
    });
    #[cfg(not(target_os = "macos"))]
    let _ = window.set_focus();
    #[cfg(target_os = "windows")]
    {
        let _ = window.set_always_on_top(true);
        let _ = window.set_always_on_top(false);
    }
}

fn activate_current_app() {
    #[cfg(target_os = "macos")]
    crate::macos_activation::activate_ignoring_other_apps();
}

pub(crate) fn attach_main_window_close_behavior(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    crate::dock_anchor::prepare_main_surface(window);
    let hide = window.clone();
    window.on_window_event(move |event| {
        crate::dock_main_autofold::on_main_event(&hide, event);
        crate::dock::close_main_event(&hide, event);
    });
}

/// macOS keeps the system traffic lights on an overlay title bar.
/// Windows drops the system frame; the page draws caption buttons.
/// Linux keeps the system frame.
///
/// Edition configs replace the whole `windows` array (JSON merge patch), so a
/// Windows-only `decorations: false` in `tauri.windows.conf.json` does not
/// survive `--config tauri.personal.conf.json`. Call
/// [`apply_content_window_chrome`] on the config-created main window before
/// it is shown. Windows created here already go through [`with_content_chrome`].
pub(super) fn with_content_chrome<'a, M: Manager<tauri::Wry>>(
    builder: WebviewWindowBuilder<'a, tauri::Wry, M>,
) -> WebviewWindowBuilder<'a, tauri::Wry, M> {
    #[cfg(target_os = "macos")]
    {
        builder
            .decorations(true)
            .shadow(true)
            .hidden_title(true)
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .traffic_light_position(LogicalPosition::new(16.0, 14.0))
    }
    #[cfg(target_os = "windows")]
    {
        builder.decorations(false).shadow(true)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        builder.decorations(true).shadow(true)
    }
}

/// The overlay title bar is transparent, so macOS still draws the window title
/// in the center. On a narrow home window that text sits on top of the brand.
/// Light-background windows also pin an Aqua appearance so an unfocused
/// window under macOS Dark Mode keeps visible grey traffic lights instead of
/// translucent dark-mode circles that disappear into the pale header.
#[cfg(target_os = "macos")]
fn style_macos_content_window(window: &tauri::WebviewWindow, always_light: bool) {
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSWindow,
        NSWindowTitleVisibility,
    };
    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    // Do not call set_title: on macOS that snaps the traffic lights back to
    // the system corner. Hiding visibility leaves the title for the menu and
    // removes the faint text drawn over the brand.
    unsafe {
        let ns: &NSWindow = &*ptr.cast();
        ns.setTitlebarAppearsTransparent(true);
        ns.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        if always_light {
            let aqua = NSAppearance::appearanceNamed(NSAppearanceNameAqua);
            ns.setAppearance(aqua.as_deref());
        }
    }
}

pub(crate) fn apply_content_window_chrome(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        let _ = window.set_title_bar_style(tauri::TitleBarStyle::Overlay);
        // Ask (chat.html) has its own dark theme; the other three windows are light.
        style_macos_content_window(window, window.label() != ASK_WINDOW_LABEL);
    }
    #[cfg(target_os = "windows")]
    {
        let _ = window.set_decorations(false);
        let _ = window.set_shadow(true);
    }
}

fn ensure_main_window(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    if let Some(window) = app.get_webview_window("main") {
        return Some(window);
    }

    let builder = with_content_chrome(
        WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
            .title("Agent Doctor")
            .inner_size(420.0, 800.0)
            .min_inner_size(360.0, 520.0)
            .transparent(false)
            .resizable(true)
            .visible(false),
    );

    match builder.build() {
        Ok(window) => {
            attach_main_window_close_behavior(&window);
            Some(window)
        }
        Err(err) => {
            eprintln!("failed to recreate main window: {err}");
            None
        }
    }
}

/// Window create/resize must run on the UI thread. WebView2 on Windows
/// otherwise yields a titled shell with a permanently blank page.
///
/// Callers must be `async` commands: a sync invoke can land inside WebView2's
/// `WebResourceRequested` COM stack, and blocking there for `run_on_main_thread`
/// deadlocks the same UI thread that would run `f`.
pub(crate) async fn run_on_main_thread<T, F>(app: &AppHandle, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .map_err(|err| format!("failed to run on UI thread: {err}"))?;
    match tokio::time::timeout(Duration::from_secs(12), rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("UI thread dropped the window operation".into()),
        Err(_) => Err(
            "UI thread did not finish the window operation in time. If a blank Ask window is stuck, end Agent Doctor.exe in Task Manager, then reopen.".into(),
        ),
    }
}

/// Leave fullscreen before dismissing. Otherwise macOS keeps an empty Space
/// in Mission Control (a black "Agent Doctor — Ask" thumbnail) after maximize.
pub(super) fn dismiss_secondary_window(window: &tauri::WebviewWindow, destroy: bool) {
    let _ = window.set_fullscreen(false);
    if window.is_maximized().unwrap_or(false) {
        let _ = window.unmaximize();
    }
    // On macOS, hide-after-maximize still leaves a Mission Control Space.
    // Destroy so the independent window is really gone; the next open recreates it.
    if destroy || cfg!(target_os = "macos") {
        let _ = window.destroy();
        return;
    }
    // Windows: keep the WebView2 shell so the next open does not rebuild it.
    let _ = window.set_skip_taskbar(true);
    let _ = window.hide();
}

/// Where the home window was before the island brought the conversation forward.
#[derive(Clone, Copy)]
pub(crate) enum MainWindowRest {
    Absent,
    /// Closed into the menu bar. `orderBack` would show it again.
    Hidden,
    Minimized,
    Open,
}

pub(crate) fn main_window_rest(app: &AppHandle) -> MainWindowRest {
    let Some(main) = app.get_webview_window("main") else {
        return MainWindowRest::Absent;
    };
    if main.is_minimized().unwrap_or(false) {
        return MainWindowRest::Minimized;
    }
    if !main.is_visible().unwrap_or(false) {
        return MainWindowRest::Hidden;
    }
    MainWindowRest::Open
}

/// Put the home window back after the app is activated. Activation can unhide
/// or unminimize it; the island only asked for the conversation.
pub(crate) fn settle_main_window(app: &AppHandle, rest: MainWindowRest) {
    apply_main_window_rest(app, rest);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        let again = app.clone();
        let _ = app.run_on_main_thread(move || apply_main_window_rest(&again, rest));
    });
}

fn apply_main_window_rest(app: &AppHandle, rest: MainWindowRest) {
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    match rest {
        MainWindowRest::Absent => {}
        MainWindowRest::Hidden => {
            let _ = main.hide();
        }
        MainWindowRest::Minimized => {
            let _ = main.minimize();
        }
        MainWindowRest::Open => {
            #[cfg(target_os = "macos")]
            order_window_back(&main);
        }
    }
}

#[cfg(target_os = "macos")]
fn order_window_back(window: &tauri::WebviewWindow) {
    use objc2_app_kit::NSWindow;
    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    unsafe {
        let ns: &NSWindow = &*ptr.cast();
        ns.orderBack(None);
    }
}

#[derive(Serialize)]
pub struct CompanionWindowsState {
    pub main: bool,
    pub resources: bool,
    pub ask: bool,
}

#[tauri::command]
pub async fn companion_windows_state_command(
    app: AppHandle,
) -> Result<CompanionWindowsState, String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        Ok(CompanionWindowsState {
            main: app_for_ui
                .get_webview_window("main")
                .and_then(|window| window.is_visible().ok())
                .unwrap_or(false),
            resources: app_for_ui
                .get_webview_window(RESOURCES_WINDOW_LABEL)
                .and_then(|window| window.is_visible().ok())
                .unwrap_or(false),
            ask: app_for_ui
                .get_webview_window("ask")
                .and_then(|window| window.is_visible().ok())
                .unwrap_or(false),
        })
    })
    .await
}

#[tauri::command]
pub async fn hide_main_window_command(app: AppHandle) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        if let Some(window) = app_for_ui.get_webview_window("main") {
            crate::dock_anchor::AnchorTarget::Main.close(&window);
        }
        Ok(())
    })
    .await
}

/// Focus the main window and ask it to open a tab (e.g. `resources`).
#[tauri::command]
pub async fn focus_main_tab_command(app: AppHandle, tab: Option<String>) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        show_main_window(&app_for_ui);
        if let Some(window) = app_for_ui.get_webview_window("main") {
            let tab = tab
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("resources");
            let _ = window.emit("main-navigate", serde_json::json!({ "tab": tab }));
        }
        Ok(())
    })
    .await
}
