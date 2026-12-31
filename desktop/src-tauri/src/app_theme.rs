//! Keep the native toolbox chrome in step with the shared Light / Dark / System
//! theme. The toolbox pins a light macOS appearance at creation so unfocused
//! traffic lights stay visible on its pale header; a dark toolbox needs the
//! dark appearance instead, otherwise those lights turn into pale grey dots.
//! The Resources window pins the same light appearance at creation and follows
//! the shared preference the same way.

use tauri::AppHandle;
#[cfg(target_os = "macos")]
use tauri::Manager;

/// Last preference any window reported, so a Resources window created later
/// (macOS destroys it on close) starts with the matching native appearance.
#[cfg(target_os = "macos")]
static LAST_PREFERENCE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(target_os = "macos")]
const THEMED_WINDOW_LABELS: [&str; 2] = ["main", "resources"];

#[tauri::command]
pub fn set_app_theme_command(app: AppHandle, preference: String) -> Result<(), String> {
    if !matches!(preference.as_str(), "light" | "dark" | "system") {
        return Err("unsupported theme".into());
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(mut last) = LAST_PREFERENCE.lock() {
            *last = Some(preference.clone());
        }
        let app_for_ui = app.clone();
        let _ = app.run_on_main_thread(move || apply_main_appearance(&app_for_ui, &preference));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
    }
    Ok(())
}

/// Apply the last reported preference to a freshly created Resources window.
/// Before any window has reported one, the creation-time light appearance stays.
#[cfg(target_os = "macos")]
pub(crate) fn apply_saved_appearance(window: &tauri::WebviewWindow) {
    let saved = LAST_PREFERENCE.lock().ok().and_then(|last| last.clone());
    if let Some(preference) = saved {
        apply_window_appearance(window, &preference);
    }
}

#[cfg(target_os = "macos")]
fn apply_main_appearance(app: &AppHandle, preference: &str) {
    for label in THEMED_WINDOW_LABELS {
        if let Some(window) = app.get_webview_window(label) {
            apply_window_appearance(&window, preference);
        }
    }
}

#[cfg(target_os = "macos")]
fn apply_window_appearance(window: &tauri::WebviewWindow, preference: &str) {
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSWindow,
    };
    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    unsafe {
        let ns: &NSWindow = &*ptr.cast();
        match preference {
            "dark" => {
                let dark = NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua);
                ns.setAppearance(dark.as_deref());
            }
            // Follow macOS: a light system keeps light traffic lights, a dark
            // system pairs dark lights with the dark toolbox header.
            "system" => ns.setAppearance(None),
            _ => {
                let aqua = NSAppearance::appearanceNamed(NSAppearanceNameAqua);
                ns.setAppearance(aqua.as_deref());
            }
        }
    }
}
