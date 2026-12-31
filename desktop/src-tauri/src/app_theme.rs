//! Keep the native toolbox chrome in step with the shared Light / Dark / System
//! theme. The toolbox pins a light macOS appearance at creation so unfocused
//! traffic lights stay visible on its pale header; a dark toolbox needs the
//! dark appearance instead, otherwise those lights turn into pale grey dots.

use tauri::AppHandle;
#[cfg(target_os = "macos")]
use tauri::Manager;

#[tauri::command]
pub fn set_app_theme_command(app: AppHandle, preference: String) -> Result<(), String> {
    if !matches!(preference.as_str(), "light" | "dark" | "system") {
        return Err("unsupported theme".into());
    }
    #[cfg(target_os = "macos")]
    {
        let app_for_ui = app.clone();
        let _ = app.run_on_main_thread(move || apply_main_appearance(&app_for_ui, &preference));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn apply_main_appearance(app: &AppHandle, preference: &str) {
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSWindow,
    };
    let Some(window) = app.get_webview_window("main") else {
        return;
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
