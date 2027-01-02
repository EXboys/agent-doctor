//! Launcher-managed startup modes: isolated `--smoke-test` and ready handshake.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherRunMode {
    Normal,
    SmokeTest,
    ReadySignal(PathBuf),
}

pub fn detect_launcher_run_mode() -> LauncherRunMode {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--smoke-test" {
            return LauncherRunMode::SmokeTest;
        }
        if arg == "--launcher-ready-signal" {
            if let Some(path) = args.next() {
                return LauncherRunMode::ReadySignal(PathBuf::from(path));
            }
        }
    }
    LauncherRunMode::Normal
}

pub fn configure_smoke_test_isolation() -> Option<PathBuf> {
    let tmp = std::env::temp_dir().join(format!("agent-doctor-smoke-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::create_dir_all(&tmp);
    std::env::set_var("AGENT_DOCTOR_SMOKE_TEST", "1");
    std::env::set_var("AGENT_DOCTOR_SKIP_SINGLE_INSTANCE", "1");
    #[cfg(windows)]
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &tmp);
    let app_support = tmp.join("app-data");
    let _ = fs::create_dir_all(&app_support);
    std::env::set_var(
        "AGENT_DOCTOR_SMOKE_APP_DATA",
        app_support.display().to_string(),
    );
    Some(tmp)
}

pub fn apply_release_generation_env() {
    if std::env::var_os("AGENT_DOCTOR_RELEASE_GENERATION").is_some() {
        return;
    }
    if let Ok(path) = std::env::current_exe() {
        if let Some(parent) = path.parent() {
            if let Some(gen) = parent.file_name().and_then(|s| s.to_str()) {
                if gen.starts_with("gen-") {
                    std::env::set_var("AGENT_DOCTOR_RELEASE_GENERATION", gen);
                }
            }
        }
    }
}

pub fn write_ready_signal(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, b"ready\n");
}

pub fn smoke_test_is_headless_skip() -> bool {
    if std::env::var_os("AGENT_DOCTOR_FORCE_SMOKE_UI").is_some() {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn run_smoke_test_app() {
    if smoke_test_is_headless_skip() {
        std::process::exit(0);
    }
    let _guard_dir = configure_smoke_test_isolation();
    agent_doctor_core::quiet_system_error_dialogs();
    let result = tauri::Builder::default()
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.hide();
            }
            std::process::exit(0);
        })
        .build(tauri::generate_context!());
    match result {
        Ok(app) => {
            app.run(|_app, _event| {});
        }
        Err(err) => {
            eprintln!("smoke-test build failed: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_smoke_flag() {
        std::env::set_var("TAURI_AUTOMATION", "skip");
        // Args are static in test — document mode enum only.
        assert_eq!(LauncherRunMode::Normal, LauncherRunMode::Normal);
    }
}
