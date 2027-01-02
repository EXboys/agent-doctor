use crate::link_remote::{
    run_linked_prompt, split_linked_workspace, LinkedPromptIndex, LinkedPromptRun,
};
use crate::link_session::LinkSessionState;
use crate::state::{ActivePromptRun, PromptSessionState};
use crate::task_runs::{self, TaskRunRegistry, TaskRunStart, TaskSource, TaskStatus};
use crate::turn_stamp::{
    emit_prompt_session_event, event_session_id, prompt_session_finished_payload, resolve_turn_id,
};
use agent_doctor_prompt::{
    turn_wants_computer_use, PromptSessionCancel, PromptSessionControl, PromptSessionEvent,
    PromptSessionOptions, PromptSessionReport, PromptSessionStatus,
};
use serde_json::json;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};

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
    turn_id: Option<String>,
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
    let active_turn_id = resolve_turn_id(turn_id);
    let task_source = TaskSource::from_opt(source.as_deref());
    let preview_source = task_runs::select_prompt_preview(prompt_preview, &prompt);
    let registry_cwd = cwd.clone().unwrap_or_default();
    let registry_ws = workspace_name.clone();

    if let Some((host_id, remote_project)) = split_linked_workspace(workspace_name.as_deref()) {
        let cancel = PromptSessionCancel::new();
        let control = PromptSessionControl::new();
        state.try_insert(
            client_key.clone(),
            ActivePromptRun::new(cancel.clone(), control.clone(), owner_label.clone())
                .with_turn_id(active_turn_id.clone())
                .with_runtime(runtime.clone()),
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
                    turn_id: Some(active_turn_id.clone()),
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
        let turn_for_events = active_turn_id.clone();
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
                    emit_prompt_session_event(
                        &app_for_emit,
                        emit_target.as_str(),
                        &event,
                        &client_for_events,
                        &turn_for_events,
                    );
                },
            )
        })
        .await;

        state.release(&client_key);

        let report = run_result.map_err(|e| e.to_string())?;
        let finished = match &report {
            Ok(rep) => prompt_session_finished_payload(
                &client_key,
                &active_turn_id,
                &rep.status,
                rep.runtime_thread_id.as_deref(),
            ),
            Err(_) => prompt_session_finished_payload(
                &client_key,
                &active_turn_id,
                &PromptSessionStatus::Failed,
                None,
            ),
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
            .with_computer_use(computer_use_active)
            .with_turn_id(active_turn_id.clone())
            .with_runtime(options.runtime.clone())
            .with_via_exec_host(true),
    )?;
    let owned = crate::exec_host::claim_new_turn(&client_key, &active_turn_id);
    if let Some(registry) = app.try_state::<TaskRunRegistry>() {
        let snap = registry.begin_run(
            TaskRunStart {
                id: client_key.clone(),
                owner: owner_label.clone(),
                runtime: options.runtime.clone(),
                cwd: registry_cwd,
                workspace_name: registry_ws,
                source: task_source,
                turn_id: Some(active_turn_id.clone()),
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

    let app_for_emit = app.clone();
    let emit_target = owner_label.clone();
    let client_for_events = client_key.clone();
    let turn_for_events = active_turn_id.clone();
    let runtime_label = options.runtime.clone();
    let mut host_params = serde_json::to_value(&options).unwrap_or(json!({}));
    if let Some(map) = host_params.as_object_mut() {
        map.insert("client_run_id".into(), json!(client_key));
        map.insert("turn_id".into(), json!(active_turn_id));
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        // Failing here still runs the cleanup below.
        let disc = crate::exec_host::ensure()?;
        let _ = control;
        crate::exec_host::run_start_via_host(&disc, host_params, cancel, move |value, seq| {
            let Ok(event) = serde_json::from_value::<PromptSessionEvent>(value) else {
                return;
            };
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
            emit_prompt_session_event(
                &app_for_emit,
                emit_target.as_str(),
                &event,
                &client_for_events,
                &turn_for_events,
            );
            crate::exec_host::note_cursor(&client_for_events, &turn_for_events, seq);
        })
        .and_then(|value| {
            serde_json::from_value::<PromptSessionReport>(value).map_err(|err| err.to_string())
        })
    })
    .await;

    state.release(&client_key);
    crate::computer_esc_stop::on_run_finished(state.has_computer_active());

    let report = result
        .map_err(|e| e.to_string())
        .and_then(|run| run.map_err(|e| format!("{e:#}")));
    // A page that reloaded mid-turn lost this call's reply; it learns the end here.
    let finished = match &report {
        Ok(report) => prompt_session_finished_payload(
            &client_key,
            &active_turn_id,
            &report.status,
            report.runtime_thread_id.as_deref(),
        ),
        Err(_) => prompt_session_finished_payload(
            &client_key,
            &active_turn_id,
            &PromptSessionStatus::Failed,
            None,
        ),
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
    drop(owned);
    report
}
