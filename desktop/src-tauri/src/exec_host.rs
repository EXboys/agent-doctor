//! Bridge the desktop UI to the out-of-process execution host.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::thread;

use agent_doctor_exec_host::protocol::methods;
use agent_doctor_exec_host::{
    ensure_exec_host, resolve_live_discovery, ActiveTurnRow, CursorFile, ExecHostClient,
    ExecHostDiscovery,
};
use agent_doctor_prompt::{PromptSessionCancel, SteerReceipt};
use serde_json::json;
use tauri::{AppHandle, Window};

#[path = "exec_host_resume.rs"]
mod resume;
pub use resume::{open_registry, spawn_reattach};

/// Turns this process already follows, so a second window cannot double them.
fn followed() -> &'static Mutex<HashSet<String>> {
    static FOLLOWED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    FOLLOWED.get_or_init(Default::default)
}

/// Host-backed runs started here that have not produced an event yet, mapped
/// to whether a stop arrived in that gap.
fn starting() -> &'static Mutex<HashMap<String, bool>> {
    static STARTING: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    STARTING.get_or_init(Default::default)
}

pub struct TurnClaim(String, String);

impl Drop for TurnClaim {
    fn drop(&mut self) {
        starting()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.1);
        followed()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

pub fn claim_turn(client_run_id: &str, turn_id: &str) -> Option<TurnClaim> {
    let key = CursorFile::key(client_run_id, turn_id);
    followed()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key.clone())
        .then(|| TurnClaim(key, client_run_id.to_string()))
}

/// Claim a turn about to start here and hold early stops until it is live.
pub fn claim_new_turn(client_run_id: &str, turn_id: &str) -> Option<TurnClaim> {
    starting()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(client_run_id.to_string(), false);
    claim_turn(client_run_id, turn_id)
}

pub fn note_cursor(client_run_id: &str, turn_id: &str, seq: u64) {
    static WRITE: Mutex<()> = Mutex::new(());
    let _write = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut cursors = CursorFile::load();
    cursors.note(client_run_id, turn_id, seq);
    let _ = cursors.save();
}

pub fn ensure() -> Result<ExecHostDiscovery, String> {
    if let Some(disc) = resolve_live_discovery() {
        return Ok(disc);
    }
    ensure_exec_host().map_err(|err| err.to_string())
}

fn active_turns(disc: &ExecHostDiscovery) -> Result<Vec<ActiveTurnRow>, String> {
    let value = ExecHostClient::call_on(disc, methods::LIST_ACTIVE_TURNS, json!({}))
        .map_err(|err| err.to_string())?;
    serde_json::from_value(value.get("turns").cloned().unwrap_or(json!([])))
        .map_err(|err| err.to_string())
}

pub fn host_has_active_turns() -> bool {
    resolve_live_discovery()
        .and_then(|disc| active_turns(&disc).ok())
        .is_some_and(|rows| !rows.is_empty())
}

/// `ready` means the calling window now listens for prompt events, so the
/// ones it missed can be delivered.
#[tauri::command]
pub fn reattach_exec_host_turns_command(app: AppHandle, window: Window, ready: Option<bool>) {
    if ready.unwrap_or(false) {
        resume::mark_ready(window.label());
    }
    spawn_reattach(app);
}

/// Stop a run this process tracks. A stop that lands before the host has
/// registered the turn is sent again with the turn's first event.
pub fn forward_cancel(client_run_id: &str) -> bool {
    {
        let mut gap = starting().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pending) = gap.get_mut(client_run_id) {
            *pending = true;
            return true;
        }
    }
    cancel_on_host(client_run_id).unwrap_or(false)
}

pub fn run_start_via_host(
    disc: &ExecHostDiscovery,
    params: serde_json::Value,
    cancel: PromptSessionCancel,
    on_event: impl FnMut(serde_json::Value, u64) + Send + 'static,
) -> Result<serde_json::Value, String> {
    let mut client = ExecHostClient::connect(disc).map_err(|err| err.to_string())?;
    let mut handler = on_event;
    let key = params
        .get("client_run_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let gap = || starting().lock().unwrap_or_else(|e| e.into_inner());
    let mut in_gap = true;
    let mut leave_gap = |key: &str| {
        if std::mem::take(&mut in_gap) {
            let pending = gap().remove(key).unwrap_or(false);
            if pending || cancel.is_requested() {
                let key = key.to_string();
                thread::spawn(move || cancel_on_host(&key));
            }
        }
    };
    client
        .call_with_push(
            agent_doctor_exec_host::protocol::methods::START_TURN,
            params,
            move |push| {
                if push.channel == "turn" {
                    leave_gap(&key);
                    if let Some(seq) = push.payload.get("seq").and_then(|v| v.as_u64()) {
                        handler(
                            push.payload.get("payload").cloned().unwrap_or(json!({})),
                            seq,
                        );
                    }
                }
            },
        )
        .map_err(|err| err.to_string())
}

pub fn cancel_on_host(client_run_id: &str) -> Result<bool, String> {
    let Some(disc) = resolve_live_discovery() else {
        return Ok(false);
    };
    ExecHostClient::call_on(
        &disc,
        agent_doctor_exec_host::protocol::methods::CANCEL_TURN,
        json!({ "client_run_id": client_run_id }),
    )
    .map(|value| {
        value
            .get("cancelled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    })
    .map_err(|err| err.to_string())
}

pub fn steer_on_host(
    client_run_id: &str,
    turn_id: Option<&str>,
    text: &str,
) -> Result<SteerReceipt, String> {
    let Some(disc) = resolve_live_discovery() else {
        return Ok(SteerReceipt::unsupported(
            turn_id.map(str::to_string),
            "no_exec_host",
        ));
    };
    let value = ExecHostClient::call_on(
        &disc,
        agent_doctor_exec_host::protocol::methods::STEER_TURN,
        json!({
            "client_run_id": client_run_id.trim(),
            "turn_id": turn_id,
            "text": text,
        }),
    )
    .map_err(|err| err.to_string())?;
    serde_json::from_value(
        value
            .get("receipt")
            .cloned()
            .ok_or_else(|| "exec host steer missing receipt".to_string())?,
    )
    .map_err(|err| err.to_string())
}

pub fn resolve_on_host(
    session_id: &str,
    request_id: &str,
    allow: bool,
    text: Option<&str>,
    updated_permissions_json: Option<&str>,
) -> Result<bool, String> {
    let Some(disc) = resolve_live_discovery() else {
        return Ok(false);
    };
    ExecHostClient::call_on(
        &disc,
        agent_doctor_exec_host::protocol::methods::RESOLVE_PERMISSION,
        json!({
            "session_id": session_id,
            "request_id": request_id,
            "allow": allow,
            "text": text,
            "updated_permissions_json": updated_permissions_json,
        }),
    )
    .map(|value| value.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
    .map_err(|err| err.to_string())
}
