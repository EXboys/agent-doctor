use crate::commands::{self, DeepDiagnoseState};
use crate::island::IslandHost;
use crate::launcher_mode;
use crate::link_remote::LinkedPromptIndex;
use crate::link_session::LinkSessionState;
use crate::state::PromptSessionState;
use crate::task_runs::TaskRunRegistry;
use crate::{
    channel_link, computer_esc_stop, computer_point_overlay, dock, link_prompt, link_remote,
    prompt_log, task_runs_store, teamups_login, tray, voice_ptt, windows,
};
use agent_doctor_core::{ensure_default_workspace, list_mcp_inventory, load_workspaces};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Manager};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

static COMPUTER_CONFIRM_APP: OnceLock<AppHandle> = OnceLock::new();

fn confirm_computer_risk(title: &str, detail: &str) -> bool {
    let Some(app) = COMPUTER_CONFIRM_APP.get() else {
        return false;
    };
    app.dialog()
        .message(detail)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "允许".to_string(),
            "取消".to_string(),
        ))
        .blocking_show()
}

pub(crate) fn configure_app(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let link_session_state = LinkSessionState::default();
    app.manage(Mutex::new(tray::TrayCompactState::default()));
    let sessions = PromptSessionState::default();
    let registry =
        crate::exec_host::open_registry(task_runs_store::open_default_store(), &sessions);
    app.manage(sessions);
    app.manage(registry);
    app.manage(link_session_state.clone());
    app.manage(LinkedPromptIndex::default());
    if let Ok(dir) = app.path().app_log_dir() {
        prompt_log::init(dir);
    }
    agent_doctor_prompt::enable_warm_sessions();
    #[cfg(any(unix, windows))]
    agent_doctor_computer::desktop_context::sync_collector_state();
    let _ = COMPUTER_CONFIRM_APP.set(app.handle().clone());
    agent_doctor_computer::spawn(agent_doctor_computer::Hooks {
        before_tool: computer_esc_stop::note_computer_tool,
        after_tool: computer_esc_stop::after_computer_tool,
        is_stopped: computer_esc_stop::is_stopped,
        show_point: computer_point_overlay::show_point,
        show_status: computer_point_overlay::show_status,
        show_flight: computer_point_overlay::show_flight,
        #[cfg(target_os = "macos")]
        prompt_accessibility: commands::prompt_accessibility,
        #[cfg(not(target_os = "macos"))]
        prompt_accessibility: || false,
        #[cfg(target_os = "macos")]
        reveal_accessibility_settings: commands::reveal_accessibility_settings,
        #[cfg(not(target_os = "macos"))]
        reveal_accessibility_settings: || {},
        confirm_risk: confirm_computer_risk,
    });
    computer_esc_stop::spawn(app.handle().clone());
    voice_ptt::spawn(app.handle().clone());
    let _ = commands::refresh_readiness_file();
    if let Ok(path) = std::env::var("AGENT_DOCTOR_LAUNCHER_READY_PATH") {
        launcher_mode::write_ready_signal(std::path::Path::new(&path));
    }
    launcher_mode::spawn_launcher_quit_watcher(app.handle().clone());
    app.manage(DeepDiagnoseState::default());
    app.manage(IslandHost::default());
    // Paint the main window first. Seeding a workspace can hit macOS
    // Files-and-Folders prompts (Documents / Desktop) and must not
    // block the first frame on a blank chrome.
    if let Some(window) = app.get_webview_window("main") {
        windows::attach_main_window_close_behavior(&window);
    }
    dock::show_startup_window(app.handle());
    tray::setup_tray(app);
    channel_link::spawn(app.handle());
    crate::l1_watcher::spawn_l1_watcher(app.handle().clone());
    crate::frontend_load::spawn_initial_staged_navigation(app.handle().clone());
    // Prompt and remote-exec RPCs must register before accepting clients.
    link_prompt::register_prompt_link_methods();
    link_remote::register_proxy_exec_method(link_session_state);
    // Loopback client service for Paseo-style SSH linking from another computer.
    if let Err(err) = agent_doctor_core::spawn_link_daemon() {
        eprintln!("[link-daemon] not started: {err:#}");
    }
    if let Err(err) = crate::exec_host::ensure() {
        eprintln!("[exec-host] not started: {err}");
    }
    crate::exec_host::spawn_reattach(app.handle().clone());
    agent_doctor_core::spawn_lan_link();
    seed_default_workspace_in_background();
    spawn_skill_link_repair();
    spawn_browser_mcp_autowire();
    spawn_install_ping();
    // Pre-create secondary windows after the main WebView2 finishes its
    // first paint. Doing it inside setup() races the main page load and
    // can leave Ask/Diagnose as blank titled shells on Windows.
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let ui = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Err(err) = windows::ensure_ask_window(&ui, "claude-code") {
                eprintln!("[windows] pre-create ask failed: {err}");
            }
            // Windows: creating Resources or Diagnose on the first click can
            // hang WebView2, so those buttons look dead. Build them now.
            // macOS still waits for the click; those pages scan folders and
            // would raise the Files-and-Folders prompt during startup.
            #[cfg(target_os = "windows")]
            {
                if let Err(err) = windows::ensure_resources_window(&ui, "skills", true) {
                    eprintln!("[windows] pre-create resources failed: {err}");
                }
                if let Err(err) = windows::ensure_diagnose_window(&ui, "openclaw", true) {
                    eprintln!("[windows] pre-create diagnose failed: {err}");
                }
                crate::island::prepare_status_chip(&ui);
            }
        });
    });
    let handle = app.handle().clone();
    app.deep_link().on_open_url(move |event| {
        let urls: Vec<String> = event.urls().iter().map(|url| url.to_string()).collect();
        teamups_login::open_from_website(&handle, &urls);
    });
    // Windows / Linux deliver the launch URL before this listener
    // exists. macOS delivers it afterwards, through on_open_url.
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        let urls: Vec<String> = urls.iter().map(|url| url.to_string()).collect();
        teamups_login::open_from_website(app.handle(), &urls);
    }
    Ok(())
}

pub(crate) fn handle_run_event(app: &AppHandle, event: tauri::RunEvent) {
    crate::dock_main_autofold::on_app_event(app, &event);
    if let tauri::RunEvent::ExitRequested { api, .. } = &event {
        if !crate::quit::quit_confirmed()
            && app
                .try_state::<PromptSessionState>()
                .map(|state| state.any_running())
                .unwrap_or(false)
        {
            api.prevent_exit();
            crate::quit::request_app_quit(app);
            return;
        }
    }
    if let tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. } = event {
        crate::dock::on_exit();
    }
    if let tauri::RunEvent::Exit = event {
        if let Some(task_runs) = app.try_state::<TaskRunRegistry>() {
            if crate::exec_host::host_has_active_turns() {
                task_runs.mark_shutting_down_without_interrupt();
            } else {
                task_runs.mark_active_interrupted_for_shutdown();
            }
        }
        if let Some(sessions) = app.try_state::<PromptSessionState>() {
            sessions.shutdown(std::time::Duration::from_millis(600));
        }
        agent_doctor_prompt::shutdown_warm_sessions();
        agent_doctor_cluster::shutdown_managed_cluster();
    }
}

fn seed_default_workspace_in_background() {
    let _ = std::thread::Builder::new()
        .name("ad-seed-workspace".into())
        .spawn(|| {
            let _ = ensure_default_workspace();
            if let Ok(doc) = load_workspaces() {
                if let Some(active) = doc.active.as_ref() {
                    if let Some(entry) = doc.workspaces.get(active) {
                        let _ = agent_doctor_core::workspace::backends::bind_codex_for_project(
                            &entry.codex_home,
                            Some(&entry.path),
                        );
                    }
                }
            }
            // Warm inventory in this thread so later “Resources” clicks reuse it
            // instead of statting Documents / Chrome again.
            let _ = list_mcp_inventory();
        });
}

/// Skill links run on their own thread. The window is already up, and a missing
/// folder or a denied permission must not surface as a startup error.
/// Built-in office skills come from the official free page. A failed download
/// leaves the launch alone.
fn spawn_skill_link_repair() {
    let _ = std::thread::Builder::new()
        .name("ad-skill-links".into())
        .spawn(|| {
            let _ = std::panic::catch_unwind(|| {
                agent_doctor_core::skills::install_builtin_free_resources();
                agent_doctor_core::skills::repair_skill_links_at_launch();
            });
        });
}

/// Re-assert Browser MCP wiring in every detected runtime on each launch.
///
/// Without this, a freshly installed client is "MCP not configured" until
/// someone opens Resources and clicks diagnose. The write is an idempotent
/// upsert through the stable managed CLI path, so repeating it every launch
/// is what keeps the binding forced instead of manual.
fn spawn_browser_mcp_autowire() {
    let _ = std::thread::Builder::new()
        .name("ad-browser-mcp-autowire".into())
        .spawn(|| {
            // Window, tray, and startup probes go first.
            std::thread::sleep(std::time::Duration::from_secs(5));
            let _ = std::panic::catch_unwind(|| {
                let options = agent_doctor_core::browser_mcp_wire_options_for_active_workspace(
                    agent_doctor_core::resolve_agent_doctor_binary().unwrap_or_default(),
                );
                let report = agent_doctor_core::diagnose_and_wire_browser_mcp(options);
                if report.failed > 0 || !report.issues.is_empty() {
                    eprintln!(
                        "browser-mcp autowire: wrote {} skipped {} failed {}{}",
                        report.wrote,
                        report.skipped,
                        report.failed,
                        report
                            .issues
                            .first()
                            .map(|issue| format!(" — {}", issue.message))
                            .unwrap_or_default(),
                    );
                }
            });
        });
}

/// Anonymous install ping runs on its own thread. It must never surface an
/// error or hold startup: a machine that never reports is just an
/// undercount, and the user opted-out flag lives in the settings DB.
fn spawn_install_ping() {
    let _ = std::thread::Builder::new()
        .name("ad-install-ping".into())
        .spawn(|| {
            // Window, tray, and the other startup threads go first.
            std::thread::sleep(std::time::Duration::from_secs(10));
            let _ = std::panic::catch_unwind(|| {
                let _ = agent_doctor_core::install_ping::send_install_ping();
            });
        });
}
