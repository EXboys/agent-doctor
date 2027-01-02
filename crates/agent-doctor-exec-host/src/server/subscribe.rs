//! Ordered event recording and subscriptions that last until the turn ends.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

use agent_doctor_prompt::PromptSessionEvent;
use serde_json::json;

use super::prompt::{status_name, PromptRuns};
use super::socket::HostSocket;
use super::HostState;
use crate::discovery::now_ms;
use crate::protocol::{HostPush, HostResponse, TurnStreamEvent, ANSWERED_BY_CLIENT};

const REPLAY_PAGE: usize = 2_000;

fn turn_key(client_run_id: &str, turn_id: &str) -> String {
    format!("{client_run_id}::{turn_id}")
}

impl PromptRuns {
    pub fn subscribe(&self, key: &str) -> Receiver<TurnStreamEvent> {
        let (tx, rx) = mpsc::channel();
        let mut guard = self.listeners.lock().expect("listeners lock");
        guard.entry(key.to_string()).or_default().push(tx);
        rx
    }
}

pub(crate) fn record_event(
    state: &HostState,
    origin: Option<&HostSocket>,
    client_run_id: &str,
    turn_id: &str,
    event: &PromptSessionEvent,
) {
    record(state, origin, client_run_id, turn_id, event, false);
}

/// An answer the UI sent. The UI already shows it, so only followers and the
/// stored log get it.
pub(crate) fn record_answer(
    state: &HostState,
    client_run_id: &str,
    turn_id: &str,
    event: &PromptSessionEvent,
) {
    record(state, None, client_run_id, turn_id, event, true);
}

fn record(
    state: &HostState,
    origin: Option<&HostSocket>,
    client_run_id: &str,
    turn_id: &str,
    event: &PromptSessionEvent,
    answered: bool,
) {
    let status = match event {
        PromptSessionEvent::PermissionRequest { .. } => Some("waiting_approval"),
        PromptSessionEvent::PermissionResolved { .. } => Some("running"),
        PromptSessionEvent::Completed { status, .. } => Some(status_name(status)),
        _ => None,
    };
    let Ok(mut value) = serde_json::to_value(event) else {
        return;
    };
    if let Some(obj) = value.as_object_mut() {
        obj.insert("client_run_id".into(), json!(client_run_id));
        obj.insert("turn_id".into(), json!(turn_id));
        if answered {
            obj.insert(ANSWERED_BY_CLIENT.into(), json!(true));
        }
    }
    // Append and fan out under one lock so followers see events in seq order.
    let key = turn_key(client_run_id, turn_id);
    let mut listeners = state.runs.listeners.lock().expect("listeners lock");
    if let Some(status) = status {
        let _ = state
            .store
            .set_run_status(client_run_id, turn_id, status, now_ms());
    }
    let Ok(stored) = state
        .store
        .append_event(client_run_id, turn_id, status, &value, now_ms())
    else {
        return;
    };
    if let Some(origin) = origin {
        let _ = push(origin, &stored);
    }
    if let Some(subs) = listeners.get_mut(&key) {
        subs.retain(|tx| tx.send(stored.clone()).is_ok());
        if subs.is_empty() {
            listeners.remove(&key);
        }
    }
}

fn push(socket: &HostSocket, event: &TurnStreamEvent) -> anyhow::Result<()> {
    socket.send_push(&HostPush::turn_event(
        serde_json::to_value(event).unwrap_or(json!({})),
    ))
}

/// Replay stored events, then follow live ones. The response is sent only
/// after the turn has ended, because the client stops reading there.
pub fn subscribe_turn_worker(
    socket: HostSocket,
    state: Arc<HostState>,
    req_id: String,
    params: serde_json::Value,
) {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let client_run_id = text("client_run_id");
    let turn_id = text("turn_id");
    let mut seen = params
        .get("after_seq")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    // Subscribe before replaying so nothing falls between the two.
    let live = state.runs.subscribe(&turn_key(&client_run_id, &turn_id));
    loop {
        let page = state
            .store
            .events_after(&client_run_id, &turn_id, seen, REPLAY_PAGE)
            .unwrap_or_default();
        for event in &page {
            if push(&socket, event).is_err() {
                return;
            }
            seen = event.seq;
        }
        if page.len() < REPLAY_PAGE {
            break;
        }
    }
    loop {
        // Checked before draining: once false, every event is already queued.
        let running = state.runs.is_live(&client_run_id, &turn_id);
        let next = if running {
            live.recv_timeout(Duration::from_millis(250))
        } else {
            live.try_recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match next {
            Ok(event) if event.seq > seen => {
                if push(&socket, &event).is_err() {
                    return;
                }
                seen = event.seq;
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = state
        .store
        .find_run(&client_run_id, &turn_id)
        .ok()
        .flatten()
        .map(|row| row.status);
    let _ = socket.send_response(&HostResponse {
        id: req_id,
        ok: true,
        result: Some(json!({ "subscribed": true, "finished": true, "status": status })),
        error: None,
    });
}

#[cfg(test)]
mod tests {
    use super::super::prompt::build_options;
    use super::*;

    #[test]
    fn options_keep_pictures_and_thinking_level() {
        let sent: agent_doctor_prompt::PromptSessionOptions = serde_json::from_value(json!({
            "runtime": "codex",
            "prompt": "look",
            "cwd": "/tmp",
            "timeout_sec": 90,
            "image_paths": ["/tmp/a.png"],
            "think_level": "deep",
            "selected_mcps": ["browser"],
            "computer_use_enabled": true,
        }))
        .unwrap();
        let mut params = serde_json::to_value(&sent).unwrap();
        params["client_run_id"] = json!("chat-1");
        params["turn_id"] = json!("turn-1");
        let got = build_options(&params, "codex".into(), "look".into()).unwrap();
        assert_eq!(got.image_paths, sent.image_paths);
        assert_eq!(got.think_level, Some(agent_doctor_prompt::ThinkLevel::Deep));
        assert_eq!(
            serde_json::to_value(&got).unwrap(),
            serde_json::to_value(&sent).unwrap()
        );
    }
}
