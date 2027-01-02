use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use agent_doctor_prompt::{
    ask_steer_capability, run_prompt_session_with_cancel, PromptSessionCancel,
    PromptSessionControl, PromptSessionEvent, PromptSessionOptions, PromptSessionReport,
    SteerCapability, SteerReceipt,
};
use serde_json::json;

use super::socket::HostSocket;
use super::HostState;
use crate::discovery::now_ms;
use crate::protocol::{HostPush, HostResponse, TurnStreamEvent};

#[derive(Default)]
pub struct PromptRuns {
    inner: Mutex<HashMap<String, ActivePrompt>>,
    listeners: Mutex<HashMap<String, Vec<std::sync::mpsc::Sender<TurnStreamEvent>>>>,
}

pub(crate) struct ActivePrompt {
    cancel: PromptSessionCancel,
    control: PromptSessionControl,
    turn_id: String,
    runtime: String,
    backend_session_id: Option<String>,
}

impl PromptRuns {
    pub(crate) fn insert(&self, client_run_id: &str, active: ActivePrompt) {
        let mut guard = self.inner.lock().expect("runs lock");
        guard.insert(client_run_id.to_string(), active);
    }

    pub fn remove(&self, client_run_id: &str) {
        let mut guard = self.inner.lock().expect("runs lock");
        guard.remove(client_run_id);
    }

    pub fn cancel(&self, client_run_id: &str) -> bool {
        let guard = self.inner.lock().expect("runs lock");
        if let Some(active) = guard.get(client_run_id) {
            active.cancel.request();
            return true;
        }
        false
    }

    pub fn note_backend(&self, client_run_id: &str, session_id: &str) {
        let mut guard = self.inner.lock().expect("runs lock");
        if let Some(active) = guard.get_mut(client_run_id) {
            active.backend_session_id = Some(session_id.to_string());
        }
    }

    pub fn resolve_permission(
        &self,
        _session_id: &str,
        request_id: &str,
        allow: bool,
        text: Option<&str>,
        updated_permissions_json: Option<&str>,
    ) -> bool {
        let guard = self.inner.lock().expect("runs lock");
        for active in guard.values() {
            let sent_text = text.map(str::trim).filter(|s| !s.is_empty());
            let outcome = if let Some(line) = sent_text {
                active.control.respond_line(request_id, line)
            } else if let Some(raw) = updated_permissions_json {
                match serde_json::from_str::<serde_json::Value>(raw) {
                    Ok(updated_val) => {
                        active
                            .control
                            .respond_permission_with(request_id, allow, Some(updated_val))
                    }
                    Err(_) => continue,
                }
            } else {
                active.control.respond_permission(request_id, allow)
            };
            if outcome.is_ok() {
                return true;
            }
        }
        false
    }

    pub fn subscribe(&self, key: &str) -> std::sync::mpsc::Receiver<TurnStreamEvent> {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut guard = self.listeners.lock().expect("listeners lock");
        guard.entry(key.to_string()).or_default().push(tx);
        rx
    }

    pub fn broadcast(&self, event: &TurnStreamEvent) {
        let key = format!("{}::{}", event.client_run_id, event.turn_id);
        let mut guard = self.listeners.lock().expect("listeners lock");
        if let Some(subs) = guard.get_mut(&key) {
            subs.retain(|tx| tx.send(event.clone()).is_ok());
        }
    }

    pub fn steer_turn(
        &self,
        client_run_id: &str,
        expected_turn_id: Option<&str>,
        text: &str,
    ) -> SteerReceipt {
        if text.trim().is_empty() {
            return SteerReceipt::unsupported(None, "empty_text");
        }
        let guard = self.inner.lock().expect("runs lock");
        let Some(active) = guard.get(client_run_id) else {
            return SteerReceipt::unsupported(None, "no_active_run");
        };
        if let Some(expected) = expected_turn_id.map(str::trim).filter(|s| !s.is_empty()) {
            if expected != active.turn_id.as_str() {
                return SteerReceipt::unsupported(Some(active.turn_id.clone()), "turn_id_mismatch");
            }
        }
        if ask_steer_capability(active.runtime.as_str()) == SteerCapability::Unsupported {
            return SteerReceipt::unsupported(Some(active.turn_id.clone()), "runtime_unsupported");
        }
        active
            .control
            .steer_turn(text)
            .with_turn_id(Some(active.turn_id.clone()))
    }
}

pub fn start_turn_worker(
    socket: HostSocket,
    state: Arc<HostState>,
    req_id: String,
    params: serde_json::Value,
) {
    let outcome = run_start_turn(socket.clone(), state.clone(), params);
    let response = match outcome {
        Ok(report) => HostResponse {
            id: req_id,
            ok: true,
            result: serde_json::to_value(report).ok(),
            error: None,
        },
        Err(err) => HostResponse {
            id: req_id,
            ok: false,
            result: None,
            error: Some(err.to_string()),
        },
    };
    let _ = socket.send_response(&response);
}

fn run_start_turn(
    socket: HostSocket,
    state: Arc<HostState>,
    params: serde_json::Value,
) -> anyhow::Result<PromptSessionReport> {
    let client_run_id = param_str(&params, "client_run_id")
        .unwrap_or_else(|| format!("run-{}", uuid::Uuid::new_v4()));
    let turn_id = param_str(&params, "turn_id").unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let runtime = param_str(&params, "runtime").unwrap_or_else(|| "claude-code".into());
    let prompt = param_str(&params, "prompt").unwrap_or_default();
    anyhow::ensure!(!prompt.trim().is_empty(), "prompt is empty");

    let cancel = PromptSessionCancel::new();
    let control = PromptSessionControl::new();
    state.runs.insert(
        &client_run_id,
        ActivePrompt {
            cancel: cancel.clone(),
            control: control.clone(),
            turn_id: turn_id.clone(),
            runtime: runtime.clone(),
            backend_session_id: None,
        },
    );
    state
        .store
        .upsert_run(&client_run_id, &turn_id, &runtime, "running", now_ms())?;

    let options = build_options(&params, runtime, prompt);
    let needs_control = needs_control_for(&options);
    let control_for_run = if needs_control { Some(control) } else { None };

    let client_for_events = client_run_id.clone();
    let turn_for_events = turn_id.clone();
    let socket_for_events = socket.clone();
    let state_for_events = state.clone();

    let result = run_prompt_session_with_cancel(
        &options,
        cancel,
        control_for_run,
        move |event: PromptSessionEvent| {
            if let Some(session_id) = event_session_id(&event) {
                state_for_events
                    .runs
                    .note_backend(&client_for_events, session_id);
            }
            let status = run_status_from_event(&event);
            if let Some(status) = status.as_deref() {
                let _ = state_for_events.store.set_run_status(
                    &client_for_events,
                    &turn_for_events,
                    status,
                    now_ms(),
                );
            }
            let mut value = match serde_json::to_value(&event) {
                Ok(v) => v,
                Err(_) => return,
            };
            if let Some(obj) = value.as_object_mut() {
                obj.insert("client_run_id".into(), json!(client_for_events));
                obj.insert("turn_id".into(), json!(turn_for_events));
            }
            if let Ok(event) = state_for_events.store.append_event(
                &client_for_events,
                &turn_for_events,
                status.as_deref(),
                &value,
                now_ms(),
            ) {
                let _ = socket_for_events.send_push(&HostPush::turn_event(
                    serde_json::to_value(&event).unwrap_or(json!({})),
                ));
                state_for_events.runs.broadcast(&event);
            }
        },
    );

    state.runs.remove(&client_run_id);
    let final_status = match &result {
        Ok(rep) => format!("{:?}", rep.status).to_lowercase(),
        Err(_) => "failed".into(),
    };
    let _ = state
        .store
        .set_run_status(&client_run_id, &turn_id, &final_status, now_ms());
    result
}

pub fn subscribe_turn_worker(
    socket: HostSocket,
    state: Arc<HostState>,
    req_id: String,
    params: serde_json::Value,
) {
    let client_run_id = param_str(&params, "client_run_id").unwrap_or_default();
    let turn_id = param_str(&params, "turn_id").unwrap_or_default();
    let after_seq = params
        .get("after_seq")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let key = format!("{client_run_id}::{turn_id}");
    let replay = state
        .store
        .events_after(&client_run_id, &turn_id, after_seq, 10_000)
        .unwrap_or_default();
    for event in replay {
        let _ = socket.send_push(&HostPush::turn_event(
            serde_json::to_value(&event).unwrap_or(json!({})),
        ));
    }
    let live = state.runs.subscribe(&key);
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_flag = done.clone();
    let socket_live = socket.clone();
    thread::spawn(move || {
        while !done_flag.load(std::sync::atomic::Ordering::SeqCst) {
            match live.recv_timeout(std::time::Duration::from_millis(500)) {
                Ok(event) => {
                    let _ = socket_live.send_push(&HostPush::turn_event(
                        serde_json::to_value(&event).unwrap_or(json!({})),
                    ));
                    if event.status.as_deref().is_some_and(|s| {
                        matches!(s, "succeeded" | "failed" | "cancelled" | "timed_out")
                    }) {
                        done_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
        }
    });
    let _ = socket.send_response(&HostResponse {
        id: req_id,
        ok: true,
        result: Some(json!({ "subscribed": true })),
        error: None,
    });
}

fn build_options(
    params: &serde_json::Value,
    runtime: String,
    prompt: String,
) -> PromptSessionOptions {
    PromptSessionOptions {
        runtime,
        prompt,
        cwd: param_str(params, "cwd").map(PathBuf::from),
        timeout_sec: params
            .get("timeout_sec")
            .and_then(|v| v.as_u64())
            .unwrap_or(600),
        dangerously_skip_permissions: params
            .get("dangerously_skip_permissions")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        full_auto: params
            .get("full_auto")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        resume_thread_id: param_str(params, "resume_thread_id"),
        selected_mcps: params
            .get("selected_mcps")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        image_paths: Vec::new(),
        workspace_name: param_str(params, "workspace_name"),
        provider_id: param_str(params, "provider_id"),
        model: param_str(params, "model"),
        browser_tools_enabled: params
            .get("browser_tools_enabled")
            .and_then(|v| v.as_bool()),
        computer_use_enabled: params.get("computer_use_enabled").and_then(|v| v.as_bool()),
        resume_fallback: param_str(params, "resume_fallback"),
        think_level: None,
    }
}

fn needs_control_for(options: &PromptSessionOptions) -> bool {
    let runtime = options.runtime.as_str();
    let claude_ask = runtime == "claude-code" && !options.dangerously_skip_permissions;
    let codex_ask = runtime == "codex" && !options.full_auto;
    let deepseek_ask = runtime == "deepseek-harness";
    let acp_ask = runtime == "acp";
    let doctor_ask = runtime == agent_doctor_repair::OFFICIAL_AGENT_RUNTIME_ID;
    claude_ask || codex_ask || deepseek_ask || acp_ask || doctor_ask
}

fn param_str(params: &serde_json::Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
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
        | PromptSessionEvent::ProviderSwitched { session_id, .. }
        | PromptSessionEvent::WorkingMemory { session_id, .. } => session_id.as_str(),
    })
}

fn run_status_from_event(event: &PromptSessionEvent) -> Option<String> {
    match event {
        PromptSessionEvent::PermissionRequest { .. } => Some("waiting_approval".into()),
        PromptSessionEvent::Completed { status, .. } => Some(format!("{status:?}").to_lowercase()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_prompt::SteerStatus;

    #[test]
    fn steer_turn_validates_active_run_and_turn_id() {
        let runs = PromptRuns::default();
        let control = PromptSessionControl::new();
        runs.insert(
            "chat-1",
            ActivePrompt {
                cancel: PromptSessionCancel::new(),
                control,
                turn_id: "turn-1".into(),
                runtime: "claude-code".into(),
                backend_session_id: None,
            },
        );
        let missing = runs.steer_turn("chat-other", Some("turn-1"), "redirect");
        assert_eq!(missing.status, SteerStatus::Unsupported);
        assert_eq!(missing.reason.as_deref(), Some("no_active_run"));
        let mismatch = runs.steer_turn("chat-1", Some("turn-other"), "redirect");
        assert_eq!(mismatch.status, SteerStatus::Unsupported);
        assert_eq!(mismatch.reason.as_deref(), Some("turn_id_mismatch"));
        let unsupported = runs.steer_turn("chat-1", Some("turn-1"), "redirect");
        assert_eq!(unsupported.status, SteerStatus::Unsupported);
        assert_eq!(unsupported.reason.as_deref(), Some("runtime_unsupported"));
    }
}
