//! Load staged L2 frontend bundles via the Tauri asset protocol.

use agent_doctor_core::frontend_release::{
    clear_staged_frontend, effective_agent_doctor_home, effective_staged_frontend_dir,
    read_frontend_current, rollback_frontend_to_lkg,
};
use std::path::{Path, PathBuf};
use tauri::webview::WebviewWindow;
use tauri::{AppHandle, Emitter, Manager, Url};

pub const FRONTEND_BUNDLE_RELOAD_EVENT: &str = "frontend-bundle-reload";

/// `(window_label, html file name)`
const WINDOW_PAGES: &[(&str, &str)] = &[
    ("main", "index.html"),
    ("ask", "chat.html"),
    ("resources", "resources.html"),
    ("diagnose", "diagnose.html"),
    ("dock", "dock.html"),
    ("island", "island.html"),
    ("llama-board", "llama-board.html"),
];

pub fn l2_frontend_enabled() -> bool {
    cfg!(feature = "custom-protocol")
}

pub fn staged_dist_root() -> Option<PathBuf> {
    if !l2_frontend_enabled() {
        return None;
    }
    effective_staged_frontend_dir(&effective_agent_doctor_home())
}

pub fn navigate_open_windows_to_staged_bundle(app: &AppHandle) -> Result<(), String> {
    if !l2_frontend_enabled() {
        return Ok(());
    }
    let Some(dist) = staged_dist_root() else {
        return Ok(());
    };
    for (label, page) in WINDOW_PAGES {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        navigate_window_to_page(&window, &dist, page)?;
    }
    let _ = app.emit(
        FRONTEND_BUNDLE_RELOAD_EVENT,
        serde_json::json!({ "generation": active_generation_id() }),
    );
    Ok(())
}

pub fn navigate_window_to_page(
    window: &WebviewWindow,
    dist: &Path,
    page: &str,
) -> Result<(), String> {
    let path = dist.join(page);
    if !path.is_file() {
        return Err(format!("missing staged page {}", path.display()));
    }
    let url = asset_url_for_path(window, &path)?;
    window
        .navigate(url)
        .map_err(|e| format!("navigate {page}: {e}"))
}

fn asset_url_for_path(window: &WebviewWindow, path: &Path) -> Result<Url, String> {
    let src = window
        .convert_file_src(path, None)
        .map_err(|e| format!("convert_file_src: {e}"))?;
    Url::parse(&src).map_err(|e| format!("url parse: {e}"))
}

pub fn active_generation_id() -> Option<String> {
    read_frontend_current(&effective_agent_doctor_home())
        .ok()
        .and_then(|s| s.active)
}

pub fn rollback_lkg_and_reload(app: &AppHandle) -> Result<(), String> {
    let home = effective_agent_doctor_home();
    rollback_frontend_to_lkg(&home).map_err(|e| e.to_string())?;
    navigate_open_windows_to_staged_bundle(app)
}

pub fn clear_staged_and_reload(app: &AppHandle) -> Result<(), String> {
    let home = effective_agent_doctor_home();
    clear_staged_frontend(&home).map_err(|e| e.to_string())?;
    reload_windows_to_bundled(app)
}

fn reload_windows_to_bundled(app: &AppHandle) -> Result<(), String> {
    for (label, page) in WINDOW_PAGES {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        let url = bundled_page_url(page)?;
        window
            .navigate(url)
            .map_err(|e| format!("navigate bundled {page}: {e}"))?;
    }
    let _ = app.emit(
        FRONTEND_BUNDLE_RELOAD_EVENT,
        serde_json::json!({ "bundled": true }),
    );
    Ok(())
}

pub fn spawn_initial_staged_navigation(app: AppHandle) {
    if !l2_frontend_enabled() {
        return;
    }
    let home = effective_agent_doctor_home();
    if read_frontend_current(&home)
        .ok()
        .and_then(|s| s.active)
        .is_some()
        && effective_staged_frontend_dir(&home).is_none()
    {
        let _ = agent_doctor_core::frontend_release::rollback_frontend_to_lkg(&home);
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(80));
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(err) = navigate_open_windows_to_staged_bundle(&handle) {
                eprintln!("[frontend-load] staged navigate failed: {err}");
            }
        });
    });
}

fn bundled_page_url(page: &str) -> Result<Url, String> {
    let origin = if cfg!(windows) {
        "http://tauri.localhost/"
    } else {
        "tauri://localhost/"
    };
    Url::parse(&format!("{origin}{page}")).map_err(|e| format!("bundled url: {e}"))
}
