use crate::link_remote::{
    run_linked_prompt, split_linked_workspace, LinkedPromptIndex, LinkedPromptRun,
};
use crate::link_session::LinkSessionState;
use crate::state::{ActivePromptRun, PromptSessionState};
use crate::task_runs::{self, TaskRunRegistry, TaskRunStart, TaskSource, TaskStatus};
use agent_doctor_prompt::{
    enter_standby_chat, run_prompt_session_with_cancel, turn_wants_computer_use,
    PromptSessionCancel, PromptSessionControl, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport,
};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};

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
        | PromptSessionEvent::ProviderSwitched { session_id, .. }
        | PromptSessionEvent::WorkingMemory { session_id, .. } => session_id.as_str(),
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

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_prompt_session_command(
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
        crate::prompt_log::event(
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
    crate::computer_esc_stop::on_run_started(computer_use_active);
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
                    } => crate::prompt_log::event(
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
                    } => crate::prompt_log::event(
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
    crate::computer_esc_stop::on_run_finished(state.has_computer_active());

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
    crate::prompt_log::event(
        "run_finished",
        &[
            ("run", client_key.as_str()),
            ("runtime", runtime_label.as_str()),
            ("status", finished["status"].as_str().unwrap_or("unknown")),
        ],
    );
    report
}
