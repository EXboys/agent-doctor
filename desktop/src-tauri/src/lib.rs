use agent_doctor_core::{
    apply_profile_model, ensure_default_workspace, execute_skills_sync, list_mcp_inventory,
    load_profiles, load_workspaces, open_interactive_session, run_doctor, runtime_catalog,
    set_runtime_model, use_profile, ApplyReport, DoctorReport, HermesAdapter, HermesProfilePreset,
    HermesSettings, OpenSessionOptions, OpenSessionReport, ProfilesDocument, RuntimeModelPreset,
    SkillsSyncOptions, SyncReport, UseProfileReport,
};
use agent_doctor_prompt::{
    enter_standby_chat, prewarm_prompt_session, run_prompt_session_with_cancel,
    turn_wants_computer_use, PromptSessionCancel, PromptSessionControl, PromptSessionEvent,
    PromptSessionOptions, PromptSessionReport,
};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;
// Rebuild this crate (and re-embed Info.plist via generate_context!) whenever
// desktop/src-tauri/Info.plist changes. Without this, `tauri:dev` can keep a
// stale binary that lacks NSSpeechRecognitionUsageDescription and TCC-aborts.
#[cfg(target_os = "macos")]
const _: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/info_plist.stamp"));
mod ask_place;
mod channel_link;
mod commands;
mod computer_esc_stop;
mod computer_point_overlay;
#[cfg(target_os = "macos")]
mod drag_pasteboard;
mod island;
mod link_mirror;
mod link_place;
mod link_prompt;
mod link_remote;
mod link_session;
mod live_duplex;
mod live_instant;
mod live_tasks;
#[cfg(target_os = "macos")]
mod macos_activation;
mod pool_dispatch;
mod prompt_log;
mod quit;
mod speech;
mod state;
mod task_events;
mod task_runs;
mod task_runs_store;
mod teamups_login;
mod tray;
mod voice_ptt;
mod windows;
pub(crate) use tray::{rebuild_tray_menu, remember_tray_health, update_tray_tooltip};

use commands::*;
use island::{
    current_island_shot_command, current_island_view_command, island_claim_keyboard_command,
    island_clear_shot_command, island_enabled_command, island_forget_shot_command,
    island_hide_when_idle_command, island_open_session_command, island_pin_command,
    island_place_chip_command, island_restore_command, island_send_text_command,
    island_set_content_height_command, island_set_enabled_command,
    island_set_hide_when_idle_command, island_set_hover_command, island_set_reading_command,
    island_shot_preview_command, publish_island_snapshot_command, IslandHost,
};
use link_remote::{
    cancel_linked_prompt, resolve_linked_permission, run_linked_prompt, split_linked_workspace,
    LinkedPromptIndex, LinkedPromptRun,
};
use link_session::LinkSessionState;
use quit::{confirm_app_quit_command, dismiss_quit_prompt_command, quit_prompt_pending_command};
use state::{ActivePromptRun, LivePromptRun, PromptSessionState};
use task_runs::{TaskRunRegistry, TaskRunSnapshot, TaskRunStart, TaskSource, TaskStatus};
use windows::{
    close_ask_window_command, close_diagnose_window_command, close_resources_window_command,
    companion_windows_state_command, focus_main_tab_command, hide_main_window_command,
    open_ask_window_command, open_cluster_board_window_command, open_diagnose_window_command,
    open_llama_board_window_command, open_resources_window_command, resize_main_window_command,
};

#[tauri::command]
async fn run_sync_command() -> Result<SyncReport, String> {
    tauri::async_runtime::spawn_blocking(|| {
        execute_skills_sync(&SkillsSyncOptions {
            dry_run: false,
            only_skills: Vec::new(),
            runtime_target: None,
            pack_or_bundle_id: None,
            source_override: None,
        })
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn list_installed_ask_agents_command() -> Vec<agent_doctor_core::InstalledAgent> {
    // Resolves every runtime binary across PATH (hundreds of stats, plus a
    // one-shot `npm prefix -g`). A sync command runs on the UI thread and
    // stalls the window on every focus.
    tauri::async_runtime::spawn_blocking(agent_doctor_prompt::installed_ask_agents)
        .await
        .unwrap_or_default()
}

#[tauri::command]
async fn run_doctor_command(app: tauri::AppHandle) -> Result<DoctorReport, String> {
    let report = tauri::async_runtime::spawn_blocking(run_doctor)
        .await
        .map_err(|error| error.to_string())?;
    tray::remember_tray_health(&app, &report);
    tray::update_tray_tooltip(&app);
    // The resources window scans on its own. Push that result to the home so a
    // newly installed agent shows up without another click on 扫描.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.emit("doctor-report", &report);
    }
    Ok(report)
}

#[tauri::command]
fn list_profiles_command() -> ProfilesDocument {
    load_profiles().unwrap_or(ProfilesDocument {
        active: None,
        profiles: Default::default(),
    })
}

#[tauri::command]
fn use_profile_command(name: String) -> Result<UseProfileReport, String> {
    use_profile(&name).map_err(|error| error.to_string())
}

#[tauri::command]
fn get_hermes_model_command() -> Result<HermesSettings, String> {
    HermesAdapter
        .read_settings()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn set_hermes_model_command(
    provider: String,
    model: String,
    base_url: String,
    api_key: Option<String>,
) -> Result<ApplyReport, String> {
    set_runtime_model(
        "hermes",
        RuntimeModelPreset {
            provider,
            model,
            base_url,
        },
        api_key.as_deref(),
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn apply_profile_model_command(
    profile: String,
    provider: String,
    model: String,
    base_url: String,
) -> Result<ApplyReport, String> {
    apply_profile_model(
        &profile,
        HermesProfilePreset {
            provider,
            model,
            base_url,
        },
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
async fn open_browser_url_command(url: String, app: tauri::AppHandle) -> Result<(), String> {
    let trimmed = url.trim().to_string();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("仅支持打开 http/https 链接".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if agent_doctor_core::open_url(&trimmed).is_ok() {
            return Ok(());
        }
        app.opener()
            .open_url(&trimmed, None::<&str>)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn open_path_command(path: String, app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let candidate = std::path::Path::new(&path);
        // The webview can only ask for paths this app printed itself, but an
        // injected page would ride the same invoke. Only folders and plain
        // documents open, so "reveal this file" can never turn into launching
        // an executable container.
        let meta = std::fs::metadata(candidate).map_err(|err| format!("{path} 不存在（{err}）"))?;
        if !meta.is_dir() && !is_document_path(candidate) {
            return Err(format!("出于安全考虑，不打开 {path}"));
        }
        app.opener()
            .open_path(path, None::<&str>)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn is_document_path(path: &std::path::Path) -> bool {
    if path.file_name().and_then(|name| name.to_str()) == Some(".env") {
        return true;
    }
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "svg"
                | "txt"
                | "md"
                | "json"
                | "yaml"
                | "yml"
                | "toml"
                | "log"
                | "env"
                | "pdf"
        )
    )
}

/// Catalog entry as the UI expects it: core's catalog plus the ask flag,
/// which only `agent-doctor-prompt` knows (the core registry is ask-agnostic).
#[derive(Clone, Debug, serde::Serialize)]
struct RuntimeCatalogEntryDto {
    id: &'static str,
    label: &'static str,
    ask: bool,
    opens_app: bool,
    browser_mcp: bool,
    skill_mount: bool,
}

#[tauri::command]
fn runtime_catalog_command() -> Vec<RuntimeCatalogEntryDto> {
    let ask_ids = agent_doctor_prompt::ask_runtime_ids();
    runtime_catalog()
        .into_iter()
        .map(|entry| RuntimeCatalogEntryDto {
            id: entry.id,
            label: entry.label,
            ask: ask_ids.contains(&entry.id),
            opens_app: entry.opens_app,
            browser_mcp: entry.browser_mcp,
            skill_mount: entry.skill_mount,
        })
        .collect()
}

#[tauri::command]
async fn open_session_command(
    runtime: String,
    cwd: Option<String>,
    prompt: Option<String>,
    terminal: Option<bool>,
    app: Option<bool>,
) -> Result<OpenSessionReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        open_interactive_session(&OpenSessionOptions {
            runtime,
            cwd: cwd.map(std::path::PathBuf::from),
            prompt,
            prefer_deep_link: !terminal.unwrap_or(false),
            prefer_app: app.unwrap_or(false),
        })
        .map_err(|err| format!("{err:#}"))
    })
    .await
    .map_err(|err| err.to_string())?
}

fn event_session_id(event: &PromptSessionEvent) -> Option<&str> {
    Some(match event {
        PromptSessionEvent::Started { session_id, .. }
        | PromptSessionEvent::Status { session_id, .. }
        | PromptSessionEvent::Delta { session_id, .. }
        | PromptSessionEvent::Thinking { session_id, .. }
        | PromptSessionEvent::StdoutLine { session_id, .. }
        | PromptSessionEvent::StderrLine { session_id, .. }
        | PromptSessionEvent::TurnError { session_id, .. }
        | PromptSessionEvent::PermissionRequest { session_id, .. }
        | PromptSessionEvent::PermissionResolved { session_id, .. }
        | PromptSessionEvent::Plan { session_id, .. }
        | PromptSessionEvent::Tool { session_id, .. }
        | PromptSessionEvent::Usage { session_id, .. }
        | PromptSessionEvent::Completed { session_id, .. }
        | PromptSessionEvent::ProviderSwitched { session_id, .. } => session_id.as_str(),
    })
}

fn stamp_client_run(event: PromptSessionEvent, client_run_id: &str) -> PromptSessionEvent {
    match event {
        PromptSessionEvent::Started {
            session_id,
            runtime,
            cwd,
            command,
            ..
        } => PromptSessionEvent::Started {
            session_id,
            runtime,
            cwd,
            command,
            client_run_id: client_run_id.to_string(),
        },
        other => other,
    }
}

/// Thinking levels this chat's route offers. A chat on another computer gets none.
#[tauri::command]
async fn ask_think_levels_command(
    runtime: String,
    provider_id: Option<String>,
    model: Option<String>,
    workspace_name: Option<String>,
) -> Result<Vec<agent_doctor_prompt::ThinkLevel>, String> {
    if split_linked_workspace(workspace_name.as_deref()).is_some() {
        return Ok(Vec::new());
    }
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_prompt::ask_think_levels(
            &runtime,
            provider_id.as_deref(),
            model.as_deref(),
            workspace_name.as_deref(),
        )
    })
    .await
    .map_err(|err| err.to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn prewarm_prompt_session_command(
    runtime: String,
    cwd: Option<String>,
    workspace_name: Option<String>,
    dangerously_skip_permissions: Option<bool>,
    full_auto: Option<bool>,
    resume_thread_id: Option<String>,
    client_run_id: Option<String>,
    provider_id: Option<String>,
    model: Option<String>,
    browser_tools_enabled: Option<bool>,
    computer_use_enabled: Option<bool>,
    think_level: Option<agent_doctor_prompt::ThinkLevel>,
) -> Result<(), String> {
    if split_linked_workspace(workspace_name.as_deref()).is_some() {
        return Ok(());
    }
    let chat_id = client_run_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .unwrap_or_default();
    if chat_id.is_empty() {
        return Ok(());
    }
    let options = PromptSessionOptions {
        runtime,
        prompt: String::new(),
        cwd: cwd.map(PathBuf::from),
        timeout_sec: 600,
        dangerously_skip_permissions: dangerously_skip_permissions.unwrap_or(false),
        full_auto: full_auto.unwrap_or(false),
        resume_thread_id: resume_thread_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        selected_mcps: Vec::new(),
        image_paths: Vec::new(),
        workspace_name: workspace_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        provider_id: provider_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        model: model
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        browser_tools_enabled,
        computer_use_enabled,
        resume_fallback: None,
        think_level,
    };
    tauri::async_runtime::spawn_blocking(move || prewarm_prompt_session(&chat_id, &options))
        .await
        .map_err(|err| err.to_string())?
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn start_prompt_session_command(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, PromptSessionState>,
    link_sessions: State<'_, LinkSessionState>,
    linked_index: State<'_, LinkedPromptIndex>,
    runtime: String,
    prompt: String,
    cwd: Option<String>,
    timeout_sec: Option<u64>,
    dangerously_skip_permissions: Option<bool>,
    full_auto: Option<bool>,
    resume_thread_id: Option<String>,
    selected_mcps: Option<Vec<String>>,
    image_paths: Option<Vec<String>>,
    workspace_name: Option<String>,
    client_run_id: Option<String>,
    provider_id: Option<String>,
    model: Option<String>,
    browser_tools_enabled: Option<bool>,
    computer_use_enabled: Option<bool>,
    resume_fallback: Option<String>,
    think_level: Option<agent_doctor_prompt::ThinkLevel>,
    source: Option<String>,
    prompt_preview: Option<String>,
) -> Result<PromptSessionReport, String> {
    let owner_label = window.label().to_string();
    // Chat sessions pass their own id so several can run together. Callers
    // that omit it keep one slot for that window.
    let client_key = client_run_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| owner_label.clone());
    let task_source = TaskSource::from_opt(source.as_deref());
    let preview_source = task_runs::select_prompt_preview(prompt_preview, &prompt);
    let registry_cwd = cwd.clone().unwrap_or_default();
    let registry_ws = workspace_name.clone();

    if let Some((host_id, remote_project)) = split_linked_workspace(workspace_name.as_deref()) {
        let cancel = PromptSessionCancel::new();
        let control = PromptSessionControl::new();
        state.try_insert(
            client_key.clone(),
            ActivePromptRun::new(cancel.clone(), control.clone(), owner_label.clone()),
        )?;
        if let Some(registry) = app.try_state::<TaskRunRegistry>() {
            let snap = registry.begin_run(
                TaskRunStart {
                    id: client_key.clone(),
                    owner: owner_label.clone(),
                    runtime: runtime.clone(),
                    cwd: registry_cwd.clone(),
                    workspace_name: registry_ws.clone(),
                    source: task_source,
                },
                task_runs::now_ms(),
            );
            task_runs::emit_changed(&app, &snap);
            registry.set_prompt_preview(&client_key, &preview_source);
        }

        let link_sessions = (*link_sessions).clone();
        let linked_index = (*linked_index).clone();
        let app_for_emit = app.clone();
        let emit_target = owner_label.clone();
        let client_for_events = client_key.clone();
        let runtime_label = runtime.clone();
        let workspace_key = workspace_name.clone().unwrap_or_default();
        let options = PromptSessionOptions {
            runtime,
            prompt,
            cwd: cwd.map(PathBuf::from),
            timeout_sec: timeout_sec.unwrap_or(86_400),
            dangerously_skip_permissions: dangerously_skip_permissions.unwrap_or(false),
            full_auto: full_auto.unwrap_or(false),
            resume_thread_id: resume_thread_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            selected_mcps: selected_mcps
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            image_paths: image_paths
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect(),
            workspace_name: workspace_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            provider_id: provider_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            model: model
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            browser_tools_enabled,
            computer_use_enabled,
            resume_fallback: resume_fallback
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            think_level,
        };

        let run_result = tauri::async_runtime::spawn_blocking(move || {
            run_linked_prompt(
                LinkedPromptRun {
                    link_sessions: &link_sessions,
                    linked_index: &linked_index,
                    client_key: &client_for_events,
                    host_id: &host_id,
                    remote_workspace_name: &remote_project,
                    workspace_key: &workspace_key,
                    options: &options,
                    cancel,
                    control,
                },
                |event: PromptSessionEvent| {
                    let event = stamp_client_run(event, &client_for_events);
                    if let Some(sessions) = app_for_emit.try_state::<PromptSessionState>() {
                        if let Some(backend_id) = event_session_id(&event) {
                            sessions.note_backend(backend_id, &client_for_events);
                        }
                        sessions.note_event(&client_for_events, &event);
                    }
                    if let Some(backend_id) = event_session_id(&event) {
                        linked_index.note_backend(backend_id, &client_for_events);
                    }
                    if let Some(registry) = app_for_emit.try_state::<TaskRunRegistry>() {
                        if let Some(snap) = registry.apply_event(
                            Some(&client_for_events),
                            &event,
                            task_runs::now_ms(),
                        ) {
                            task_runs::emit_changed(&app_for_emit, &snap);
                        }
                    }
                    let _ =
                        app_for_emit.emit_to(emit_target.as_str(), "prompt-session-event", &event);
                },
            )
        })
        .await;

        state.release(&client_key);

        let report = run_result.map_err(|e| e.to_string())?;
        let finished = match &report {
            Ok(rep) => serde_json::json!({
                "client_run_id": client_key,
                "status": rep.status,
                "runtime_thread_id": rep.runtime_thread_id,
            }),
            Err(_) => serde_json::json!({
                "client_run_id": client_key,
                "status": "failed",
                "runtime_thread_id": null,
            }),
        };
        if let Some(registry) = app.try_state::<TaskRunRegistry>() {
            let final_status = match &report {
                Ok(rep) => TaskStatus::from_prompt_status(&rep.status),
                Err(_) => TaskStatus::Failed,
            };
            let final_summary = report.as_ref().ok().map(|rep| rep.summary.as_str());
            if let Some(snap) = registry.finish_run(
                &client_key,
                final_status,
                final_summary,
                task_runs::now_ms(),
            ) {
                task_runs::emit_changed(&app, &snap);
            }
        }
        let _ = app.emit_to(owner_label.as_str(), "prompt-session-finished", &finished);
        prompt_log::event(
            "run_finished",
            &[
                ("run", client_key.as_str()),
                ("runtime", runtime_label.as_str()),
                ("status", finished["status"].as_str().unwrap_or("unknown")),
                ("via", "local-brain-linked"),
            ],
        );
        return report;
    }

    let cancel = PromptSessionCancel::new();
    let control = PromptSessionControl::new();
    let options = PromptSessionOptions {
        runtime,
        prompt,
        cwd: cwd.map(PathBuf::from),
        timeout_sec: timeout_sec.unwrap_or(600),
        dangerously_skip_permissions: dangerously_skip_permissions.unwrap_or(false),
        full_auto: full_auto.unwrap_or(false),
        resume_thread_id: resume_thread_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        selected_mcps: selected_mcps
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        image_paths: image_paths
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect(),
        workspace_name: workspace_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        provider_id: provider_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        model: model
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        browser_tools_enabled,
        computer_use_enabled,
        resume_fallback: resume_fallback
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        think_level,
    };
    let computer_use_active = turn_wants_computer_use(&options);
    state.try_insert(
        client_key.clone(),
        ActivePromptRun::new(cancel.clone(), control.clone(), owner_label.clone())
            .with_computer_use(computer_use_active),
    )?;
    if let Some(registry) = app.try_state::<TaskRunRegistry>() {
        let snap = registry.begin_run(
            TaskRunStart {
                id: client_key.clone(),
                owner: owner_label.clone(),
                runtime: options.runtime.clone(),
                cwd: registry_cwd,
                workspace_name: registry_ws,
                source: task_source,
            },
            task_runs::now_ms(),
        );
        task_runs::emit_changed(&app, &snap);
        registry.set_prompt_preview(&client_key, &preview_source);
    }
    computer_esc_stop::on_run_started(computer_use_active);
    if computer_use_active {
        agent_doctor_computer::warm_watch("");
    }

    // The window's Allow button writes through this control. DeepSeek always
    // needs it: auto-approve can be turned on after the reply has started.
    let control_for_run = {
        let runtime = options.runtime.as_str();
        let claude_ask = runtime == "claude-code" && !options.dangerously_skip_permissions;
        // Codex full-auto gets no control, so Codex asks for nothing and
        // rejects what needs approval. That is for headless runs such as the
        // wiki ingest. Chat auto-approve must not send it: the chat answers
        // Allow itself.
        let codex_ask = runtime == "codex" && !options.full_auto;
        let deepseek_ask = runtime == "deepseek-harness";
        // Generic ACP agents answer permission requests through the same cards.
        let acp_ask = runtime == "acp";
        // The built-in doctor agent confirms writes through the same cards.
        let doctor_ask = runtime == agent_doctor_repair::OFFICIAL_AGENT_RUNTIME_ID;
        if claude_ask || codex_ask || deepseek_ask || acp_ask || doctor_ask {
            Some(control)
        } else {
            None
        }
    };

    let app_for_emit = app.clone();
    let emit_target = owner_label.clone();
    let client_for_events = client_key.clone();
    let runtime_label = options.runtime.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _standby = enter_standby_chat(&client_for_events);
        run_prompt_session_with_cancel(
            &options,
            cancel,
            control_for_run,
            |event: PromptSessionEvent| {
                let event = stamp_client_run(event, &client_for_events);
                match &event {
                    PromptSessionEvent::PermissionRequest {
                        session_id,
                        request_id,
                        tool_name,
                        ..
                    } => prompt_log::event(
                        "ask_arrived",
                        &[
                            ("session", session_id.as_str()),
                            ("request", request_id.as_str()),
                            ("tool", tool_name.as_str()),
                        ],
                    ),
                    PromptSessionEvent::PermissionResolved {
                        session_id,
                        request_id,
                        ..
                    } => prompt_log::event(
                        "ask_resolved",
                        &[
                            ("session", session_id.as_str()),
                            ("request", request_id.as_str()),
                        ],
                    ),
                    _ => {}
                }
                if let Some(sessions) = app_for_emit.try_state::<PromptSessionState>() {
                    if let Some(backend_id) = event_session_id(&event) {
                        sessions.note_backend(backend_id, &client_for_events);
                    }
                    sessions.note_event(&client_for_events, &event);
                }
                if let Some(registry) = app_for_emit.try_state::<TaskRunRegistry>() {
                    if let Some(snap) =
                        registry.apply_event(Some(&client_for_events), &event, task_runs::now_ms())
                    {
                        task_runs::emit_changed(&app_for_emit, &snap);
                    }
                }
                // Only the window that started this run: Ask and Diagnose share the
                // event name, and a broadcast made each one render the other's reply.
                let _ = app_for_emit.emit_to(emit_target.as_str(), "prompt-session-event", &event);
            },
        )
    })
    .await;

    state.release(&client_key);
    computer_esc_stop::on_run_finished(state.has_computer_active());

    let report = result
        .map_err(|e| e.to_string())
        .and_then(|run| run.map_err(|e| format!("{e:#}")));
    // A page that reloaded mid-turn lost this call's reply; it learns the end here.
    let finished = match &report {
        Ok(report) => serde_json::json!({
            "client_run_id": client_key,
            "status": report.status,
            "runtime_thread_id": report.runtime_thread_id,
        }),
        Err(_) => serde_json::json!({
            "client_run_id": client_key,
            "status": "failed",
            "runtime_thread_id": null,
        }),
    };
    if let Some(registry) = app.try_state::<TaskRunRegistry>() {
        let final_status = match &report {
            Ok(rep) => TaskStatus::from_prompt_status(&rep.status),
            Err(_) => TaskStatus::Failed,
        };
        let final_summary = report.as_ref().ok().map(|rep| rep.summary.as_str());
        if let Some(snap) = registry.finish_run(
            &client_key,
            final_status,
            final_summary,
            task_runs::now_ms(),
        ) {
            task_runs::emit_changed(&app, &snap);
        }
    }
    let _ = app.emit_to(owner_label.as_str(), "prompt-session-finished", &finished);
    prompt_log::event(
        "run_finished",
        &[
            ("run", client_key.as_str()),
            ("runtime", runtime_label.as_str()),
            ("status", finished["status"].as_str().unwrap_or("unknown")),
        ],
    );
    report
}

/// Runs this window started that are still going, so a reloaded page can follow them.
#[tauri::command]
fn list_prompt_runs_command(
    window: tauri::Window,
    state: State<'_, PromptSessionState>,
) -> Vec<LivePromptRun> {
    state.live_runs(window.label())
}

/// Global snapshot of all active and recent task runs across desktop windows.
#[tauri::command]
fn list_task_runs_command(registry: State<'_, TaskRunRegistry>) -> TaskRunSnapshot {
    registry.snapshot()
}

/// Stop any active task run by \`client_run_id\`, regardless of which window
/// started it (for home task list and island stop controls).
#[tauri::command]
async fn cancel_task_run_command(
    state: State<'_, PromptSessionState>,
    link_sessions: State<'_, LinkSessionState>,
    linked_index: State<'_, LinkedPromptIndex>,
    client_run_id: String,
) -> Result<bool, String> {
    let key = client_run_id.trim().to_string();
    if key.is_empty() {
        return Ok(false);
    }
    if pool_dispatch::cancel_pool_run(&key) {
        return Ok(true);
    }
    if linked_index.is_remote_client(&key) {
        let link_sessions = (*link_sessions).clone();
        let linked_index = (*linked_index).clone();
        return tauri::async_runtime::spawn_blocking(move || {
            cancel_linked_prompt(&link_sessions, &linked_index, &key)
        })
        .await
        .map_err(|err| err.to_string())?;
    }
    state.cancel_any(&key)
}

/// Send the questions a reloaded page never saw. Returns how many.
#[tauri::command]
fn replay_prompt_asks_command(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, PromptSessionState>,
    client_run_id: String,
) -> usize {
    let owner = window.label().to_string();
    let asks = state.pending_asks(&owner, client_run_id.trim());
    for ask in &asks {
        let _ = app.emit_to(owner.as_str(), "prompt-session-event", ask);
    }
    asks.len()
}

/// Hand more words to a turn that is still going, without stopping it.
/// `false` means this turn cannot take them.
#[tauri::command]
fn steer_prompt_session_command(
    window: tauri::Window,
    state: State<'_, PromptSessionState>,
    client_run_id: String,
    text: String,
) -> bool {
    state.add_note(window.label(), &client_run_id, &text)
}

#[tauri::command]
async fn cancel_prompt_session_command(
    window: tauri::Window,
    state: State<'_, PromptSessionState>,
    link_sessions: State<'_, LinkSessionState>,
    linked_index: State<'_, LinkedPromptIndex>,
    client_run_id: Option<String>,
) -> Result<bool, String> {
    let key = client_run_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(window.label())
        .to_string();
    if pool_dispatch::cancel_pool_run(&key) {
        return Ok(true);
    }
    if linked_index.is_remote_client(&key) {
        let link_sessions = (*link_sessions).clone();
        let linked_index = (*linked_index).clone();
        return tauri::async_runtime::spawn_blocking(move || {
            cancel_linked_prompt(&link_sessions, &linked_index, &key)
        })
        .await
        .map_err(|err| err.to_string())?;
    }
    state.cancel_owned(window.label(), client_run_id)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn resolve_permission_session_command(
    app: AppHandle,
    state: State<'_, PromptSessionState>,
    link_sessions: State<'_, LinkSessionState>,
    linked_index: State<'_, LinkedPromptIndex>,
    session_id: String,
    request_id: String,
    allow: bool,
    text: Option<String>,
    updated_permissions_json: Option<String>,
) -> Result<bool, String> {
    if linked_index.host_for_backend(&session_id).is_some() {
        let link_sessions = (*link_sessions).clone();
        let linked_index = (*linked_index).clone();
        let sid = session_id.clone();
        let rid = request_id.clone();
        let txt = text.clone();
        let upd = updated_permissions_json.clone();
        let ok = tauri::async_runtime::spawn_blocking(move || {
            resolve_linked_permission(
                &link_sessions,
                &linked_index,
                &sid,
                &rid,
                allow,
                txt.as_deref(),
                upd.as_deref(),
            )
        })
        .await
        .map_err(|err| err.to_string())??;
        let sent_text = text.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let allowed = sent_text.is_some() || allow;
        let resolved = PromptSessionEvent::PermissionResolved {
            session_id: session_id.clone(),
            request_id: request_id.clone(),
            allowed,
        };
        if let Some(registry) = app.try_state::<TaskRunRegistry>() {
            if let Some(snap) = registry.apply_event(None, &resolved, task_runs::now_ms()) {
                task_runs::emit_changed(&app, &snap);
            }
        }
        // Emit on every ask window; the stream controller filters by chat id.
        let _ = app.emit("prompt-session-event", &resolved);
        return Ok(ok);
    }

    let started = std::time::Instant::now();
    let sent = send_permission_reply(
        &state,
        &session_id,
        &request_id,
        allow,
        text.as_deref(),
        updated_permissions_json.as_deref(),
    );
    let elapsed_ms = started.elapsed().as_millis().to_string();
    match &sent {
        Ok(_) => prompt_log::event(
            "resolve_ok",
            &[
                ("session", session_id.as_str()),
                ("request", request_id.as_str()),
                ("ms", elapsed_ms.as_str()),
            ],
        ),
        Err(err) => prompt_log::event(
            "resolve_err",
            &[
                ("session", session_id.as_str()),
                ("request", request_id.as_str()),
                ("class", agent_doctor_prompt::send_error_class(err)),
                ("ms", elapsed_ms.as_str()),
            ],
        ),
    }
    let owner = sent.map_err(|err| format!("{err:#}"))?;
    let sent_text = text.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let allowed = sent_text.is_some() || allow;
    state.forget_ask(&session_id, &request_id);
    let resolved = PromptSessionEvent::PermissionResolved {
        session_id,
        request_id,
        allowed,
    };
    if let Some(registry) = app.try_state::<TaskRunRegistry>() {
        if let Some(snap) = registry.apply_event(None, &resolved, task_runs::now_ms()) {
            task_runs::emit_changed(&app, &snap);
        }
    }
    let _ = app.emit_to(owner.as_str(), "prompt-session-event", &resolved);
    Ok(true)
}

/// Deliver one allow/deny/typed reply to the backend process. Returns the
/// owner window label so the caller can emit the resolved event. Errors carry
/// an `[ad-send=<class>]` marker — see `send_error_class`.
fn send_permission_reply(
    state: &PromptSessionState,
    session_id: &str,
    request_id: &str,
    allow: bool,
    text: Option<&str>,
    updated_permissions_json: Option<&str>,
) -> anyhow::Result<String> {
    let (control, owner) = state
        .control_for_backend(session_id)
        .map_err(|err| anyhow::anyhow!("{err}"))?;
    let sent_text = text.map(str::trim).filter(|s| !s.is_empty());
    if let Some(text) = sent_text {
        control.respond_line(request_id, text)?;
    } else if let Some(raw) = updated_permissions_json
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        // "Always allow" variants carry the chosen PermissionUpdate[] so
        // Claude Code records the rule.
        let updated: serde_json::Value = serde_json::from_str(raw)
            .map_err(|error| anyhow::anyhow!("bad updatedPermissions: {error}"))?;
        control.respond_permission_with(request_id, allow, Some(updated))?;
    } else {
        control.respond_permission(request_id, allow)?;
    }
    Ok(owner)
}

/// The user pressed "上报日志" on a missed-allow card. The click is the
/// consent — nothing reports automatically — and the payload is anonymous:
/// ids, tool names, error classes, timings; never chat content.
#[tauri::command]
async fn report_prompt_log_command() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let log = prompt_log::read_log()
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| "no prompt log yet".to_string())?;
        let store =
            agent_doctor_core::store::open_settings_store().map_err(|e| format!("{e:#}"))?;
        let install_id =
            agent_doctor_core::install_ping::install_id(&store).map_err(|e| format!("{e:#}"))?;
        let report = agent_doctor_core::client_log::ClientLogReport {
            install_id,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            client: "desktop",
            reason: agent_doctor_core::client_log::REASON_ALLOW_MISSED.into(),
            log,
            note: None,
            runtime: None,
            turn_status: None,
        };
        agent_doctor_core::client_log::send_client_log(&report).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A rating click or a feedback-form submit. Same anonymous payload as the
/// missed-allow report; the empty log simply travels empty instead of
/// failing the report, because a fresh install has nothing to attach.
#[tauri::command]
async fn report_feedback_command(
    reason: String,
    note: Option<String>,
    runtime: Option<String>,
    turn_status: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let log = prompt_log::read_log().unwrap_or_default();
        let store =
            agent_doctor_core::store::open_settings_store().map_err(|e| format!("{e:#}"))?;
        let install_id =
            agent_doctor_core::install_ping::install_id(&store).map_err(|e| format!("{e:#}"))?;
        let report = agent_doctor_core::client_log::ClientLogReport {
            install_id,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            client: "desktop",
            reason,
            log,
            note: agent_doctor_core::client_log::clean_note(&note.unwrap_or_default()),
            runtime: runtime
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            turn_status: turn_status
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
        };
        agent_doctor_core::client_log::send_client_log(&report).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

pub fn run() {
    if link_remote::maybe_run_remote_exec_cli() {
        return;
    }
    // File drags reach the window library before our page. A missing or
    // odd filenames list used to abort the process on the main thread.
    #[cfg(target_os = "macos")]
    drag_pasteboard::keep_file_drags_from_aborting();
    #[cfg(target_os = "macos")]
    macos_activation::install();
    agent_doctor_core::quiet_system_error_dialogs();
    // Opened from the Dock, the app has none of the proxy variables in the
    // user's shell rc. Read them now so the first ask already has them.
    agent_doctor_core::proxy::warm();
    agent_doctor_mcp::register_browser_mcp_wire_backend();
    agent_doctor_repair::register();
    let mut builder = tauri::Builder::default()
        // Single-instance stays first so a second launch (shortcut or
        // agent-doctor://) reaches this process. Deep-link must follow it
        // so that URL is turned into the login handoff.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            windows::show_main_window(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init());

    #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    builder
        .setup(|app| {
            let link_session_state = LinkSessionState::default();
            app.manage(Mutex::new(tray::TrayCompactState::default()));
            app.manage(PromptSessionState::default());
            app.manage(TaskRunRegistry::with_store(
                task_runs_store::open_default_store(),
            ));
            app.manage(link_session_state.clone());
            app.manage(LinkedPromptIndex::default());
            if let Ok(dir) = app.path().app_log_dir() {
                prompt_log::init(dir);
            }
            agent_doctor_prompt::enable_warm_sessions();
            #[cfg(any(unix, windows))]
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
            });
            computer_esc_stop::spawn(app.handle().clone());
            voice_ptt::spawn(app.handle().clone());
            let _ = commands::refresh_readiness_file();
            app.manage(DeepDiagnoseState::default());
            app.manage(IslandHost::default());
            // Paint the main window first. Seeding a workspace can hit macOS
            // Files-and-Folders prompts (Documents / Desktop) and must not
            // block the first frame on a blank chrome.
            if let Some(window) = app.get_webview_window("main") {
                windows::attach_main_window_close_behavior(&window);
            }
            windows::show_main_window(app.handle());
            tray::setup_tray(app);
            channel_link::spawn(app.handle());
            // Prompt and remote-exec RPCs must register before accepting clients.
            link_prompt::register_prompt_link_methods();
            link_remote::register_proxy_exec_method(link_session_state);
            // Loopback client service for Paseo-style SSH linking from another computer.
            if let Err(err) = agent_doctor_core::spawn_link_daemon() {
                eprintln!("[link-daemon] not started: {err:#}");
            }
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
                        island::prepare_status_chip(&ui);
                    }
                });
            });
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_focus();
            }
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
        })
        .invoke_handler(tauri::generate_handler![
            run_sync_command,
            list_subscription_pool_command,
            set_subscription_disabled_command,
            reclaim_subscription_command,
            set_subscription_cap_command,
            set_subscription_proxy_command,
            save_gemini_key_command,
            sandbox_config_command,
            set_sandbox_account_command,
            set_sandbox_enabled_command,
            start_subscription_login_command,
            list_skills_inventory_command,
            skill_mount_runtime_ids_command,
            list_teamups_mall_catalog_command,
            start_teamups_login_command,
            poll_teamups_login_command,
            teamups_account_status_command,
            teamups_schedules_command,
            teamups_clock_offset_ms_command,
            teamups_create_schedule_command,
            teamups_update_schedule_command,
            teamups_toggle_schedule_command,
            teamups_delete_schedule_command,
            teamups_run_schedule_command,
            teamups_proactive_plans_command,
            teamups_upsert_proactive_plan_command,
            teamups_decide_proactive_plan_command,
            proactive_gate_check_command,
            proactive_brain_config_get_command,
            proactive_brain_config_save_command,
            proactive_dispatch_preview_command,
            proactive_dispatch_run_command,
            proactive_local_state_get_command,
            proactive_dispatch_ledger_save_command,
            proactive_schedule_bindings_save_command,
            teamups_computers_command,
            teamups_dispatch_pool_command,
            teamups_channel_client_id_command,
            polish_schedule_prompt_command,
            task_backup_create_command,
            task_backup_finish_command,
            task_backup_info_command,
            task_backup_restore_command,
            ui_custom_load_command,
            ui_custom_save_command,
            ui_custom_apply_prompt_command,
            ui_custom_agent_merge_command,
            ui_custom_resolve_update_command,
            ui_custom_undo_command,
            ui_custom_reset_command,
            sign_out_teamups_command,
            install_teamups_mall_item_command,
            install_teamups_resource_command,
            computer_use_access_command,
            computer_use_prompt_command,
            list_mcp_inventory_command,
            mcp_status_command,
            mcp_configure_command,
            mcp_diagnose_wire_command,
            mount_synced_skills_command,
            unmount_synced_skills_command,
            get_personal_provider_status_command,
            list_personal_providers_command,
            get_video_config_command,
            select_video_provider_command,
            set_video_model_command,
            verify_video_key_command,
            upsert_personal_provider_command,
            delete_personal_provider_command,
            activate_personal_provider_command,
            verify_personal_provider_command,
            token_usage_by_day_command,
            apply_personal_provider_command,
            get_cluster_status_command,
            start_local_cluster_command,
            cancel_cluster_install_command,
            stop_cluster_command,
            activate_cluster_model_command,
            scan_lan_clusters_command,
            scan_llama_peers_command,
            connect_remote_cluster_command,
            heal_local_cluster_command,
            set_cluster_pairing_code_command,
            set_cluster_backend_command,
            set_cluster_model_source_command,
            set_llama_peer_hosts_command,
            native_account_status_command,
            refresh_subscription_models_command,
            use_native_subscription_command,
            resign_native_subscription_command,
            sign_out_native_subscription_command,
            open_browser_url_command,
            use_current_service_command,
            get_mode_status_command,
            get_product_edition_command,
            switch_to_personal_mode_command,
            switch_to_team_mode_command,
            wire_browser_mcp_command,
            wire_computer_mcp_command,
            rewire_current_mode_command,
            run_doctor_command,
            list_installed_ask_agents_command,
            check_runtime_versions_command,
            list_profiles_command,
            list_workspaces_command,
            list_agent_memory_command,
            init_workspace_command,
            use_workspace_command,
            set_workspace_title_command,
            remove_workspace_command,
            workspace_status_command,
            workspace_doctor_command,
            workspace_fix_command,
            list_workspace_dir_command,
            find_workspace_path_command,
            read_workspace_file_command,
            write_workspace_file_command,
            knowledge_pages_command,
            knowledge_save_order_command,
            knowledge_read_page_command,
            knowledge_read_rules_command,
            knowledge_prepare_command,
            knowledge_import_command,
            skill_install_command,
            skill_remove_command,
            read_skill_doc_command,
            list_project_subagents_command,
            save_project_subagent_command,
            delete_project_subagent_command,
            knowledge_add_source_command,
            knowledge_save_page_command,
            knowledge_delete_page_command,
            knowledge_clear_command,
            knowledge_context_command,
            knowledge_sync_command,
            list_remote_hosts_command,
            list_remote_host_rows_command,
            list_remote_projects_command,
            bootstrap_remote_host_command,
            add_remote_host_command,
            add_remote_project_command,
            remove_remote_host_command,
            remove_remote_project_command,
            probe_remote_host_command,
            run_remote_doctor_command,
            nearby_sharing_command,
            set_nearby_sharing_command,
            this_computer_name_command,
            list_nearby_computers_command,
            pending_nearby_asks_command,
            answer_nearby_ask_command,
            use_nearby_computer_command,
            set_wan_share_command,
            account_link_status_command,
            connect_account_computer_command,
            connect_linked_host_command,
            disconnect_linked_host_command,
            list_linked_host_status_command,
            linked_list_workspaces_command,
            linked_init_workspace_command,
            linked_list_dir_command,
            linked_list_project_dir_command,
            linked_read_file_command,
            linked_write_file_command,
            linked_workspace_doctor_command,
            linked_workspace_fix_command,
            linked_ping_command,
            linked_agent_places_command,
            set_linked_agent_place_command,
            use_profile_command,
            get_hermes_model_command,
            set_hermes_model_command,
            apply_profile_model_command,
            run_repair_preview_command,
            probe_runtime_live_command,
            probe_current_service_command,
            run_repair_execute_command,
            deep_diagnose_chat_command,
            cancel_deep_diagnose_command,
            ad_debug_dump_command,
            ad_debug_write_command,
            deep_repair_command,
            run_browser_smoke_command,
            run_repair_rollback_command,
            install_runtime_command,
            submit_install_input_command,
            uninstall_runtime_command,
            open_path_command,
            runtime_catalog_command,
            open_session_command,
            open_ask_window_command,
            close_ask_window_command,
            open_resources_window_command,
            close_resources_window_command,
            hide_main_window_command,
            companion_windows_state_command,
            open_diagnose_window_command,
            close_diagnose_window_command,
            open_cluster_board_window_command,
            open_llama_board_window_command,
            focus_main_tab_command,
            resize_main_window_command,
            prewarm_prompt_session_command,
            start_prompt_session_command,
            cancel_prompt_session_command,
            steer_prompt_session_command,
            list_prompt_runs_command,
            list_task_runs_command,
            live_instant::try_instant_live_task_command,
            cancel_task_run_command,
            replay_prompt_asks_command,
            resolve_permission_session_command,
            report_prompt_log_command,
            report_feedback_command,
            speech_capability_command,
            voice_cloud_ready_command,
            speech_dictate_command,
            speech_cancel_dictation_command,
            voice_listen_start_command,
            voice_listen_stop_command,
            voice_speak_command,
            voice_speak_stop_command,
            computer_get_mode,
            computer_set_mode,
            computer_get_companion,
            computer_set_companion,
            computer_live_state,
            computer_stop_runs,
            voice_ptt_toggle,
            voice_ptt_cancel,
            voice_ptt_set_route,
            voice_ptt_state,
            live_duplex_get_prefs,
            live_duplex_set_prefs,
            live_duplex_state,
            live_duplex_start,
            live_duplex_stop,
            live_task_reply,
            live_task_report,
            live_duplex_set_muted,
            live_duplex_test_aec,
            live_duplex_key_status,
            live_duplex_save_key,
            computer_get_privacy,
            computer_set_privacy,
            computer_get_app_notes,
            computer_add_app_note,
            computer_remove_app_note,
            computer_clear_app_notes,
            computer_clear_app_hints,
            computer_list_skill_drafts,
            computer_save_skill_draft,
            computer_list_saved_skills,
            computer_delete_saved_skill,
            computer_set_app_notes_enabled,
            computer_get_whisper_local,
            computer_set_whisper_local,
            computer_probe_whisper_local,
            computer_recent_clocks,
            computer_get_readiness,
            voice_hosted_reduce_command,
            voice_turn_end_command,
            read_image_texts_command,
            ask_image_support_command,
            ask_think_levels_command,
            start_region_capture_command,
            complete_region_capture_command,
            cancel_region_capture_command,
            take_pending_screenshot_command,
            pin_picker_command,
            publish_island_snapshot_command,
            island_set_hover_command,
            island_place_chip_command,
            island_restore_command,
            island_pin_command,
            island_open_session_command,
            current_island_shot_command,
            island_shot_preview_command,
            island_clear_shot_command,
            island_forget_shot_command,
            island_send_text_command,
            island_claim_keyboard_command,
            island_set_reading_command,
            island_set_content_height_command,
            island_set_hide_when_idle_command,
            island_hide_when_idle_command,
            island_set_enabled_command,
            island_enabled_command,
            current_island_view_command,
            get_app_locale_command,
            set_app_locale_command,
            load_chat_store_command,
            list_chat_store_command,
            load_chat_session_command,
            search_chat_store_command,
            list_import_sessions_command,
            import_session_command,
            save_chat_store_command,
            save_pasted_image_command,
            save_pasted_text_command,
            read_pasted_text_command,
            clipboard_file_paths_command,
            existing_local_paths_command,
            resolve_chat_image_command,
            reveal_chat_file_command,
            open_chat_file_command,
            copy_chat_file_command,
            notify_chat_done_command,
            quit_prompt_pending_command,
            dismiss_quit_prompt_command,
            confirm_app_quit_command,
            channel_link::teamups_channel_connected_command,
            channel_link::teamups_channel_pref_command,
            channel_link::teamups_channel_set_enabled_command,
            channel_link::teamups_channel_set_node_enabled_command,
            channel_link::teamups_channel_set_node_relax_command,
            channel_link::teamups_channel_set_transcript_enabled_command,
            channel_link::teamups_channel_transcript_command,
            channel_link::teamups_channel_since_command,
            channel_link::teamups_channel_ask_command,
            channel_link::teamups_channel_reply_command,
            channel_link::teamups_channel_chats_command,
            channel_link::teamups_channel_inventory_command,
            channel_link::teamups_channel_image_command,
            channel_link::teamups_channel_note_command
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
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
            if let tauri::RunEvent::Exit = event {
                if let Some(task_runs) = app.try_state::<TaskRunRegistry>() {
                    task_runs.mark_active_interrupted_for_shutdown();
                }
                if let Some(sessions) = app.try_state::<PromptSessionState>() {
                    sessions.shutdown(std::time::Duration::from_millis(600));
                }
                agent_doctor_prompt::shutdown_warm_sessions();
                agent_doctor_cluster::shutdown_managed_cluster();
            }
        });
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use crate::tray::format_tray_tooltip;

    fn command_names(text: &str) -> Vec<String> {
        let mut names = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'"' {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'"' {
                    end += 1;
                }
                let token = &text[start..end];
                if token.ends_with("_command")
                    && token.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                {
                    names.push(token.to_string());
                }
                i = end + 1;
                continue;
            }
            i += 1;
        }
        names.sort();
        names.dedup();
        names
    }

    fn handler_idents(lib_rs: &str) -> Vec<String> {
        let start = lib_rs
            .find("tauri::generate_handler!")
            .expect("generate_handler");
        let rest = &lib_rs[start..];
        let end = rest.find("])").expect("handler list end");
        let mut names: Vec<String> = rest[..end]
            .split(|c: char| !c.is_ascii_lowercase() && c != '_')
            .filter(|token| token.ends_with("_command"))
            .map(str::to_string)
            .collect();
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn open_path_only_allows_documents_and_folders() {
        use crate::is_document_path;
        use std::path::PathBuf;
        let ok = [
            "guide.md",
            "config.json",
            "install-hermes-2026.log",
            "screenshot.png",
            "settings.yaml",
            "profile.env",
            ".env",
        ]
        .iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
        let refused = [
            "Hermes.app",
            "setup.sh",
            "run.cmd",
            "script.ps1",
            "installer.exe",
            "archive.zip",
            "note.txt.app",
        ]
        .iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
        for path in ok {
            assert!(is_document_path(&path), "expected {path:?} to open");
        }
        for path in refused {
            assert!(!is_document_path(&path), "expected {path:?} to be refused");
        }
    }

    fn read_ipc_sources(frontend: &Path) -> String {
        let mut combined = fs::read_to_string(frontend.join("ipc.ts")).expect("ipc.ts");
        let ipc_dir = frontend.join("ipc");
        if ipc_dir.is_dir() {
            let mut files: Vec<_> = fs::read_dir(&ipc_dir)
                .expect("read src/ipc")
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("ts"))
                .collect();
            files.sort();
            for file in files {
                combined.push('\n');
                combined.push_str(&fs::read_to_string(&file).expect("read src/ipc/*.ts"));
            }
        }
        combined
    }

    #[test]
    fn ipc_contract_matches_registered_commands() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let lib_rs = fs::read_to_string(manifest.join("src/lib.rs")).expect("lib.rs");
        let frontend = manifest.join("../src");
        let ipc = read_ipc_sources(&frontend);
        let registered = handler_idents(&lib_rs);
        let declared = command_names(&ipc);
        assert_eq!(
            declared, registered,
            "desktop/src/ipc.ts and desktop/src/ipc/*.ts must name every Tauri command and no others"
        );

        let mut stray = Vec::new();
        visit_ts(&frontend, &frontend, &mut stray);
        assert!(
            stray.is_empty(),
            "command names belong in ipc.ts or src/ipc/*.ts, found {stray:?}"
        );
    }

    fn ts_object_field_names(ipc_ts: &str, type_name: &str) -> Vec<String> {
        let needles = [
            format!("export interface {type_name} {{"),
            format!("export type {type_name} = {{"),
        ];
        let start = needles
            .iter()
            .find_map(|needle| ipc_ts.find(needle).map(|pos| pos + needle.len()))
            .unwrap_or_else(|| {
                panic!("missing TS declaration for {type_name} in desktop/src/ipc.ts")
            });
        let rest = &ipc_ts[start..];
        let end = rest
            .find("\n}")
            .unwrap_or_else(|| panic!("unterminated TS block for {type_name}"));
        let mut fields = Vec::new();
        for line in rest[..end].lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('*') {
                continue;
            }
            if let Some(colon) = trimmed.find(':') {
                let raw_key = trimmed[..colon].trim().trim_end_matches('?').trim();
                if !raw_key.is_empty()
                    && raw_key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    fields.push(raw_key.to_string());
                }
            }
        }
        fields.sort();
        fields
    }

    fn json_object_keys(value: &serde_json::Value) -> Vec<String> {
        let mut keys: Vec<String> = value
            .as_object()
            .expect("expected serialized JSON object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn ipc_serde_payload_contracts_match_typescript() {
        use agent_doctor_core::proactive::{
            BrainConfig, ChangeSignal, DispatchDecision, DispatchLedgerEntry, DispatchOutcome,
            DispatchPermission, DispatchRequest, ProactiveLocalState, ScheduleBindingRecord,
            SpecialistSlot, TaskKind,
        };
        use std::collections::BTreeMap;

        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ipc = read_ipc_sources(&manifest.join("../src"));

        let slot = SpecialistSlot {
            id: "coding-slot".into(),
            label: "写代码".into(),
            kinds: vec![TaskKind::Coding],
            runtime: "claude-code".into(),
            model: Some("sonnet".into()),
            fallback_runtime: Some("doctor".into()),
            enabled: true,
        };
        let brain = BrainConfig {
            brain_runtime: "doctor".into(),
            brain_model: Some("gpt-5".into()),
            default_worker_runtime: Some("claude-code".into()),
            specialists: vec![slot.clone()],
            remember_outcomes: true,
        };
        let req = DispatchRequest {
            task_id: "t-1".into(),
            title: "check".into(),
            kind: TaskKind::Coding,
            prompt: "run tests".into(),
            project_path: Some("/tmp/demo".into()),
            workspace_name: Some("demo".into()),
            preferred_runtime: Some("claude-code".into()),
            permission: DispatchPermission::ConfirmWrite,
            context_notes: vec!["note".into()],
            browser_tools_enabled: false,
            computer_use_enabled: false,
        };
        let decision = DispatchDecision {
            runtime: "claude-code".into(),
            model: Some("sonnet".into()),
            slot_id: Some("coding-slot".into()),
            fell_back: false,
            reason: "specialist".into(),
        };
        let outcome = DispatchOutcome {
            task_id: "t-1".into(),
            title: "check".into(),
            decision: decision.clone(),
            succeeded: true,
            summary: "ok".into(),
            error: Some("none".into()),
            memory_entry_written: true,
        };
        let signal = ChangeSignal {
            changed: true,
            fingerprint: "abc".into(),
            reason: "mtime".into(),
            delta_summary: "1 file".into(),
        };

        let ledger_entry = DispatchLedgerEntry {
            session_id: "sess-1".into(),
            task_kind: TaskKind::Coding,
            runtime: "claude-code".into(),
            slot_id: Some("coding-slot".into()),
            role_label: Some("写代码".into()),
            reason: "specialist".into(),
            fell_back: false,
            decided_at_ms: 1_700_000_000_000,
        };
        let binding_record = ScheduleBindingRecord {
            project_name: "demo".into(),
            runtime: "claude-code".into(),
        };
        let mut bindings_map = BTreeMap::new();
        bindings_map.insert("job-1".into(), binding_record.clone());
        let local_state = ProactiveLocalState {
            dispatch_ledger: vec![ledger_entry.clone()],
            schedule_bindings: bindings_map,
        };

        let pairs: [(&str, serde_json::Value); 9] = [
            (
                "ProactiveGateSignal",
                serde_json::to_value(&signal).unwrap(),
            ),
            ("SpecialistSlot", serde_json::to_value(&slot).unwrap()),
            ("BrainConfig", serde_json::to_value(&brain).unwrap()),
            ("DispatchRequest", serde_json::to_value(&req).unwrap()),
            ("DispatchDecision", serde_json::to_value(&decision).unwrap()),
            ("DispatchOutcome", serde_json::to_value(&outcome).unwrap()),
            (
                "DispatchLedgerEntry",
                serde_json::to_value(&ledger_entry).unwrap(),
            ),
            (
                "ScheduleBindingRecord",
                serde_json::to_value(&binding_record).unwrap(),
            ),
            (
                "ProactiveLocalState",
                serde_json::to_value(&local_state).unwrap(),
            ),
        ];

        for (ts_name, json_val) in pairs {
            assert_eq!(
                json_object_keys(&json_val),
                ts_object_field_names(&ipc, ts_name),
                "Rust serde JSON keys for {ts_name} drifted from desktop/src/ipc.ts"
            );
        }
    }

    fn visit_ts(frontend_root: &Path, dir: &Path, stray: &mut Vec<String>) {
        let ipc_dir = frontend_root.join("ipc");
        let ipc_barrel = frontend_root.join("ipc.ts");
        let entries = fs::read_dir(dir).expect("read frontend");
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path == ipc_dir {
                    continue;
                }
                visit_ts(frontend_root, &path, stray);
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("ts") {
                continue;
            }
            if path == ipc_barrel {
                continue;
            }
            let text = fs::read_to_string(&path).expect("read ts");
            let found = command_names(&text);
            if !found.is_empty() {
                stray.push(format!("{}: {}", path.display(), found.join(", ")));
            }
        }
    }

    #[test]
    fn tooltip_shows_busy_over_status() {
        assert_eq!(
            format_tray_tooltip(
                Some((2, 4)),
                Some("demo"),
                "personal",
                Some("Doctor…"),
                false
            ),
            "Agent Doctor · Busy · Doctor…"
        );
    }

    #[test]
    fn tooltip_compact_status_ok_partial_attention() {
        assert_eq!(
            format_tray_tooltip(Some((4, 4)), Some("demo"), "team", None, false),
            "Agent Doctor · OK 4/4 · ws:demo · team"
        );
        assert_eq!(
            format_tray_tooltip(Some((1, 4)), None, "personal", None, false),
            "Agent Doctor · Partial 1/4 · ws:— · personal"
        );
        assert_eq!(
            format_tray_tooltip(Some((0, 4)), Some("x"), "unset", None, false),
            "Agent Doctor · Attention · ws:x · unset"
        );
        assert_eq!(
            format_tray_tooltip(None, None, "personal", None, false),
            "Agent Doctor · Health — · ws:— · personal"
        );
    }

    #[test]
    fn tooltip_uses_chinese_when_locale_is_zh() {
        assert_eq!(
            format_tray_tooltip(
                Some((2, 4)),
                Some("demo"),
                "personal",
                Some("正在诊断…"),
                true
            ),
            "Agent Doctor · 忙碌 · 正在诊断…"
        );
        assert_eq!(
            format_tray_tooltip(Some((4, 4)), Some("demo"), "team", None, true),
            "Agent Doctor · 正常 4/4 · 项目:demo · 团队"
        );
        assert_eq!(
            format_tray_tooltip(Some((1, 4)), None, "personal", None, true),
            "Agent Doctor · 部分 1/4 · 项目:— · 个人"
        );
        assert_eq!(
            format_tray_tooltip(Some((0, 4)), Some("x"), "unset", None, true),
            "Agent Doctor · 需要处理 · 项目:x · 未设置"
        );
        assert_eq!(
            format_tray_tooltip(None, None, "personal", None, true),
            "Agent Doctor · 还没检查 · 项目:— · 个人"
        );
    }
}
