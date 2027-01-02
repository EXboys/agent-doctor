//! Launcher-managed startup modes: isolated `--smoke-test` and ready handshake.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_doctor_release::{clear_stale_desktop_quit_request, should_desktop_honor_quit};
use tauri::{AppHandle, Manager, RunEvent};

static SMOKE_MAIN_WINDOW_OK: AtomicBool = AtomicBool::new(false);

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
    let config = tmp.join("config").join("agent-doctor");
    let _ = fs::create_dir_all(&config);
    std::env::set_var("AGENT_DOCTOR_CONFIG_DIR", &config);
    #[cfg(windows)]
    {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", tmp.join("webview2"));
        let appdata = tmp.join("appdata");
        let _ = fs::create_dir_all(&appdata);
        std::env::set_var("APPDATA", &appdata);
        std::env::set_var("LOCALAPPDATA", tmp.join("localappdata"));
    }
    #[cfg(target_os = "linux")]
    {
        std::env::set_var("XDG_CONFIG_HOME", tmp.join("xdg-config"));
        std::env::set_var("XDG_DATA_HOME", tmp.join("xdg-data"));
    }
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
            if app.get_webview_window("main").is_some() {
                SMOKE_MAIN_WINDOW_OK.store(true, Ordering::SeqCst);
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
                Ok(())
            } else {
                eprintln!("smoke-test: main webview window was not created");
                std::process::exit(1);
            }
        })
        .build(tauri::generate_context!());
    match result {
        Ok(app) => {
            app.run(|_app, event| on_smoke_run_event(event));
        }
        Err(err) => {
            eprintln!("smoke-test build failed: {err}");
            std::process::exit(1);
        }
    }
}

fn on_smoke_run_event(event: RunEvent) {
    if !matches!(event, RunEvent::Ready) {
        return;
    }
    if !SMOKE_MAIN_WINDOW_OK.load(Ordering::SeqCst) {
        eprintln!("smoke-test: exited before main window initialized");
        std::process::exit(1);
    }
    std::process::exit(0);
}

fn process_started_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// When spawned under the launcher, exit cleanly on cutover instead of being killed.
pub fn spawn_launcher_quit_watcher(app: AppHandle) {
    let Some(root) = agent_doctor_release::effective_release_root() else {
        return;
    };
    let started_ms = process_started_ms();
    let _ = clear_stale_desktop_quit_request(&root, started_ms);
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(400));
        if should_desktop_honor_quit(&root, started_ms) {
            let _ = agent_doctor_release::clear_desktop_quit_request(&root);
            app.exit(0);
            return;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_isolation_sets_config_dir() {
        let tmp = configure_smoke_test_isolation().unwrap();
        assert!(std::env::var("AGENT_DOCTOR_CONFIG_DIR")
            .unwrap()
            .contains("agent-doctor"));
        assert!(tmp.exists());
        std::env::remove_var("AGENT_DOCTOR_CONFIG_DIR");
        std::env::remove_var("AGENT_DOCTOR_SMOKE_TEST");
        std::env::remove_var("AGENT_DOCTOR_SKIP_SINGLE_INSTANCE");
        #[cfg(windows)]
        {
            std::env::remove_var("APPDATA");
            std::env::remove_var("LOCALAPPDATA");
            std::env::remove_var("WEBVIEW2_USER_DATA_FOLDER");
        }
        #[cfg(target_os = "linux")]
        {
            std::env::remove_var("XDG_CONFIG_HOME");
            std::env::remove_var("XDG_DATA_HOME");
        }
    }
}
