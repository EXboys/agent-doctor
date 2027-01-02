use crate::link_remote::{
    cancel_linked_prompt, resolve_linked_permission, split_linked_workspace, LinkedPromptIndex,
};
use crate::link_session::LinkSessionState;
use crate::state::{LivePromptRun, PromptSessionState};
use crate::task_runs::{self, TaskRunRegistry, TaskRunSnapshot};
use agent_doctor_core::{open_interactive_session, OpenSessionOptions, OpenSessionReport};
use agent_doctor_prompt::{prewarm_prompt_session, PromptSessionEvent, PromptSessionOptions};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};

#[tauri::command]
pub async fn open_session_command(
    runtime: String,
    cwd: Option<String>,
    prompt: Option<String>,
    terminal: Option<bool>,
    app: Option<bool>,
    fallback_to_active_workspace: Option<bool>,
) -> Result<OpenSessionReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        open_interactive_session(&OpenSessionOptions {
            runtime,
            cwd: cwd.map(std::path::PathBuf::from),
            prompt,
            prefer_deep_link: !terminal.unwrap_or(false),
            prefer_app: app.unwrap_or(false),
            fallback_to_active_workspace: fallback_to_active_workspace.unwrap_or(true),
        })
        .map_err(|err| format!("{err:#}"))
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Thinking levels this chat's route offers. A chat on another computer gets none.
#[tauri::command]
pub async fn ask_think_levels_command(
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
pub async fn prewarm_prompt_session_command(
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

/// Runs this window started that are still going, so a reloaded page can follow them.
#[tauri::command]
pub fn list_prompt_runs_command(
    window: tauri::Window,
    state: State<'_, PromptSessionState>,
) -> Vec<LivePromptRun> {
    state.live_runs(window.label())
}

/// Global snapshot of all active and recent task runs across desktop windows.
#[tauri::command]
pub fn list_task_runs_command(registry: State<'_, TaskRunRegistry>) -> TaskRunSnapshot {
    registry.snapshot()
}

/// Stop any active task run by \`client_run_id\`, regardless of which window
/// started it (for home task list and island stop controls).
#[tauri::command]
pub async fn cancel_task_run_command(
    state: State<'_, PromptSessionState>,
    link_sessions: State<'_, LinkSessionState>,
    linked_index: State<'_, LinkedPromptIndex>,
    client_run_id: String,
) -> Result<bool, String> {
    let key = client_run_id.trim().to_string();
    if key.is_empty() {
        return Ok(false);
    }
    if crate::pool_dispatch::cancel_pool_run(&key) {
        return Ok(true);
    }
    if !state.contains(&key) && crate::exec_host::cancel_on_host(&key).unwrap_or(false) {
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
pub fn replay_prompt_asks_command(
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
pub async fn steer_prompt_session_command(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, PromptSessionState>,
    client_run_id: String,
    text: String,
    turn_id: Option<String>,
) -> Result<agent_doctor_prompt::SteerReceipt, String> {
    use agent_doctor_prompt::SteerReceipt;

    let key = client_run_id.trim().to_string();
    match state.prepare_steer(window.label(), &key, turn_id.as_deref(), &text) {
        Ok(target) => {
            let body = text.clone();
            return tauri::async_runtime::spawn_blocking(move || target.execute(&body))
                .await
                .map_err(|err| err.to_string());
        }
        Err(receipt) => {
            if receipt.reason.as_deref() != Some("no_active_run") {
                return Ok(receipt);
            }
        }
    }
    if let Some(registry) = app.try_state::<TaskRunRegistry>() {
        let snap = registry.snapshot();
        if let Some(run) = snap.runs.iter().find(|r| r.id == key) {
            if run.owner != window.label() {
                return Ok(SteerReceipt::unsupported(
                    turn_id.or(run.turn_id.clone()),
                    "owner_mismatch",
                ));
            }
            if !run.status.is_active() {
                return Ok(SteerReceipt::unsupported(
                    turn_id.or(run.turn_id.clone()),
                    "no_active_run",
                ));
            }
            if let Some(expected) = turn_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(active) = run.turn_id.as_deref() {
                    if expected != active {
                        return Ok(SteerReceipt::unsupported(
                            Some(active.to_string()),
                            "turn_id_mismatch",
                        ));
                    }
                }
            }
            let body = text.clone();
            return tauri::async_runtime::spawn_blocking(move || {
                crate::exec_host::steer_on_host(&key, turn_id.as_deref(), &body)
            })
            .await
            .map_err(|err| err.to_string())?;
        }
    }
    Ok(SteerReceipt::unsupported(turn_id, "no_active_run"))
}

#[tauri::command]
pub async fn cancel_prompt_session_command(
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
    if crate::pool_dispatch::cancel_pool_run(&key) {
        return Ok(true);
    }
    if !state.contains(&key) && crate::exec_host::cancel_on_host(&key).unwrap_or(false) {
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
pub async fn resolve_permission_session_command(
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
    if crate::exec_host::resolve_on_host(
        &session_id,
        &request_id,
        allow,
        text.as_deref(),
        updated_permissions_json.as_deref(),
    )
    .unwrap_or(false)
    {
        let sent_text = text.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let allowed = sent_text.is_some() || allow;
        let resolved = PromptSessionEvent::PermissionResolved {
            session_id: session_id.clone(),
            request_id: request_id.clone(),
            allowed,
        };
        state.forget_ask(&session_id, &request_id);
        if let Some(registry) = app.try_state::<TaskRunRegistry>() {
            if let Some(snap) = registry.apply_event(None, &resolved, task_runs::now_ms()) {
                task_runs::emit_changed(&app, &snap);
            }
        }
        let _ = app.emit("prompt-session-event", &resolved);
        return Ok(true);
    }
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
        Ok(_) => crate::prompt_log::event(
            "resolve_ok",
            &[
                ("session", session_id.as_str()),
                ("request", request_id.as_str()),
                ("ms", elapsed_ms.as_str()),
            ],
        ),
        Err(err) => crate::prompt_log::event(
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
