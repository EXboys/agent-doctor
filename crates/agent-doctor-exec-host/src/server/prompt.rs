use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use agent_doctor_prompt::{
    ask_steer_capability, run_prompt_session_with_cancel, PromptSessionCancel,
    PromptSessionControl, PromptSessionEvent, PromptSessionOptions, PromptSessionReport,
    PromptSessionStatus, SteerCapability, SteerReceipt,
};
use serde_json::json;

use super::socket::HostSocket;
use super::subscribe::record_event;
use super::HostState;
use crate::discovery::now_ms;
use crate::protocol::{HostResponse, TurnStreamEvent};

#[derive(Default)]
pub struct PromptRuns {
    inner: Mutex<HashMap<String, ActivePrompt>>,
    pub(crate) listeners: Mutex<HashMap<String, Vec<std::sync::mpsc::Sender<TurnStreamEvent>>>>,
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

    pub fn is_live(&self, client_run_id: &str, turn_id: &str) -> bool {
        let guard = self.inner.lock().expect("runs lock");
        guard
            .get(client_run_id)
            .is_some_and(|active| active.turn_id == turn_id)
    }

    pub fn note_backend(&self, client_run_id: &str, session_id: &str) {
        let mut guard = self.inner.lock().expect("runs lock");
        if let Some(active) = guard.get_mut(client_run_id) {
            active.backend_session_id = Some(session_id.to_string());
        }
    }

    /// Returns the turn that took the answer.
    pub fn resolve_permission(
        &self,
        session_id: &str,
        request_id: &str,
        allow: bool,
        text: Option<&str>,
        updated_permissions_json: Option<&str>,
    ) -> Option<(String, String)> {
        let guard = self.inner.lock().expect("runs lock");
        let mut candidates: Vec<_> = guard.iter().collect();
        // Request ids repeat across turns, so the addressed session goes first.
        candidates.sort_by_key(|(_, a)| a.backend_session_id.as_deref() != Some(session_id));
        for (client_run_id, active) in candidates {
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
                return Some((client_run_id.clone(), active.turn_id.clone()));
            }
        }
        None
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

    let options = build_options(&params, runtime.clone(), prompt)?;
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
            record_event(
                &state_for_events,
                Some(&socket_for_events),
                &client_for_events,
                &turn_for_events,
                &event,
            );
        },
    );

    let final_status = match &result {
        Ok(rep) => status_name(&rep.status),
        Err(_) => "failed",
    };
    let _ = state
        .store
        .set_run_status(&client_run_id, &turn_id, final_status, now_ms());
    // Followers stop once the turn leaves this map, so the status goes first.
    state.runs.remove(&client_run_id);
    result
}

/// Read the whole option set, so pictures, thinking level, and any field
/// added later reach the backend unchanged.
pub(crate) fn build_options(
    params: &serde_json::Value,
    runtime: String,
    prompt: String,
) -> anyhow::Result<PromptSessionOptions> {
    let mut value = params.clone();
    if let Some(map) = value.as_object_mut() {
        map.insert("runtime".into(), json!(runtime));
        map.insert("prompt".into(), json!(prompt));
    }
    serde_json::from_value(value).map_err(|err| anyhow::anyhow!("bad turn options: {err}"))
}

pub(crate) fn status_name(status: &PromptSessionStatus) -> &'static str {
    match status {
        PromptSessionStatus::Succeeded => "succeeded",
        PromptSessionStatus::Failed => "failed",
        PromptSessionStatus::Cancelled => "cancelled",
        PromptSessionStatus::TimedOut => "timed_out",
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
