//! Bridge the desktop UI to the out-of-process execution host.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use agent_doctor_exec_host::{
    ensure_exec_host, resolve_live_discovery, turn_db_path, CursorFile, ExecHostClient,
    ExecHostDiscovery, TurnEventStore,
};
use agent_doctor_prompt::{PromptSessionEvent, SteerReceipt};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::task_runs::{self, TaskRunRegistry};
use crate::turn_stamp::{emit_prompt_session_event, prompt_session_finished_payload};

static LIVE_WATCH: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn live_watch_keys() -> &'static Mutex<HashSet<String>> {
    LIVE_WATCH.get_or_init(|| Mutex::new(HashSet::new()))
}

fn turn_key(client_run_id: &str, turn_id: &str) -> String {
    format!("{client_run_id}::{turn_id}")
}

pub fn ensure() -> Result<ExecHostDiscovery, String> {
    if let Some(disc) = resolve_live_discovery() {
        return Ok(disc);
    }
    ensure_exec_host().map_err(|err| err.to_string())
}

pub fn host_has_active_turns() -> bool {
    let Some(disc) = resolve_live_discovery() else {
        return false;
    };
    ExecHostClient::connect(&disc)
        .ok()
        .and_then(|mut client| {
            client
                .call(
                    agent_doctor_exec_host::protocol::methods::LIST_ACTIVE_TURNS,
                    json!({}),
                )
                .ok()
        })
        .and_then(|value| {
            value
                .get("turns")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
        })
        .unwrap_or(false)
}

/// Replay persisted events, then attach concurrent live subscribers per active turn.
/// Call once the frontend has registered its Tauri event listeners.
#[tauri::command]
pub fn reattach_exec_host_turns_command(app: AppHandle) {
    spawn_reattach(app);
}

pub fn spawn_reattach(app: AppHandle) {
    thread::Builder::new()
        .name("ad-exec-reattach".into())
        .spawn(move || {
            if let Err(err) = reattach_all_turns(&app) {
                eprintln!("[exec-host] reattach failed: {err}");
            }
        })
        .ok();
}

fn reattach_all_turns(app: &AppHandle) -> Result<(), String> {
    let _ = ensure()?;
    let mut cursors = CursorFile::load();
    replay_persisted_turns(app, &mut cursors)?;
    let _ = cursors.save();

    let Some(disc) = resolve_live_discovery() else {
        return Ok(());
    };
    let rows = active_turn_rows(&disc)?;
    let cursors = Arc::new(Mutex::new(CursorFile::load()));
    for row in rows {
        let client_run_id = row
            .get("client_run_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let turn_id = row
            .get("turn_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if client_run_id.is_empty() || turn_id.is_empty() {
            continue;
        }
        let key = turn_key(&client_run_id, &turn_id);
        {
            let mut guard = live_watch_keys()
                .lock()
                .map_err(|_| "watch lock".to_string())?;
            if !guard.insert(key.clone()) {
                continue;
            }
        }
        let app = app.clone();
        let disc = disc.clone();
        let cursors = cursors.clone();
        thread::Builder::new()
            .name(format!(
                "ad-exec-live-{}",
                &client_run_id[..client_run_id.len().min(8)]
            ))
            .spawn(move || {
                let after = cursors
                    .lock()
                    .map(|c| c.get(&client_run_id, &turn_id))
                    .unwrap_or(0);
                live_watch_turn(app, &disc, &client_run_id, &turn_id, after, cursors);
                if let Ok(mut guard) = live_watch_keys().lock() {
                    guard.remove(&key);
                }
            })
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn replay_persisted_turns(app: &AppHandle, cursors: &mut CursorFile) -> Result<(), String> {
    let path = turn_db_path().ok_or_else(|| "turn db path".to_string())?;
    let store = TurnEventStore::open(&path).map_err(|err| err.to_string())?;
    let rows = store.list_active().map_err(|err| err.to_string())?;
    for row in rows {
        let after = cursors.get(&row.client_run_id, &row.turn_id);
        let events = store
            .events_after(&row.client_run_id, &row.turn_id, after, 10_000)
            .map_err(|err| err.to_string())?;
        for event in events {
            let payload = serde_json::to_value(&event).map_err(|err| err.to_string())?;
            apply_turn_push(app, &payload, cursors);
        }
    }
    Ok(())
}

fn active_turn_rows(disc: &ExecHostDiscovery) -> Result<Vec<serde_json::Value>, String> {
    let mut client = ExecHostClient::connect(disc).map_err(|err| err.to_string())?;
    let value = client
        .call(
            agent_doctor_exec_host::protocol::methods::LIST_ACTIVE_TURNS,
            json!({}),
        )
        .map_err(|err| err.to_string())?;
    Ok(value
        .get("turns")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default())
}

fn live_watch_turn(
    app: AppHandle,
    disc: &ExecHostDiscovery,
    client_run_id: &str,
    turn_id: &str,
    after_seq: u64,
    cursors: Arc<Mutex<CursorFile>>,
) {
    let Ok(mut sub) = ExecHostClient::connect(disc) else {
        return;
    };
    let app_for_push = app.clone();
    let client_run = client_run_id.to_string();
    let turn = turn_id.to_string();
    let _ = sub.call_with_push(
        agent_doctor_exec_host::protocol::methods::SUBSCRIBE_TURN,
        json!({
            "client_run_id": client_run,
            "turn_id": turn,
            "after_seq": after_seq,
        }),
        move |push| {
            let Ok(mut file) = cursors.lock() else {
                return;
            };
            apply_turn_push(&app_for_push, &push.payload, &mut file);
            let _ = file.save();
        },
    );
}

pub fn apply_turn_push(app: &AppHandle, payload: &serde_json::Value, cursors: &mut CursorFile) {
    let Some(seq) = payload.get("seq").and_then(|v| v.as_u64()) else {
        return;
    };
    let client_run_id = payload
        .get("client_run_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let turn_id = payload
        .get("turn_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if client_run_id.is_empty() || turn_id.is_empty() {
        return;
    }
    if seq <= cursors.get(client_run_id, turn_id) {
        return;
    }
    cursors.note(client_run_id, turn_id, seq);
    let inner = payload.get("payload").cloned().unwrap_or(json!({}));
    if let Ok(event) = serde_json::from_value::<PromptSessionEvent>(inner.clone()) {
        if let Some(registry) = app.try_state::<TaskRunRegistry>() {
            if let Some(snap) =
                registry.apply_event(Some(client_run_id), &event, task_runs::now_ms())
            {
                task_runs::emit_changed(app, &snap);
            }
        }
        let owner = registry_owner(app, client_run_id);
        emit_prompt_session_event(app, owner.as_str(), &event, client_run_id, turn_id);
        if let PromptSessionEvent::Completed { status, .. } = &event {
            let finished = prompt_session_finished_payload(client_run_id, turn_id, status, None);
            let _ = app.emit_to(owner.as_str(), "prompt-session-finished", &finished);
        }
    }
}

fn registry_owner(app: &AppHandle, client_run_id: &str) -> String {
    app.try_state::<TaskRunRegistry>()
        .and_then(|reg| {
            reg.snapshot()
                .runs
                .into_iter()
                .find(|run| run.id == client_run_id)
                .map(|run| run.owner)
        })
        .unwrap_or_else(|| "main".to_string())
}

pub fn run_start_via_host(
    disc: &ExecHostDiscovery,
    params: serde_json::Value,
    on_event: impl FnMut(serde_json::Value, u64) + Send + 'static,
) -> Result<serde_json::Value, String> {
    let mut client = ExecHostClient::connect(disc).map_err(|err| err.to_string())?;
    let mut handler = on_event;
    client
        .call_with_push(
            agent_doctor_exec_host::protocol::methods::START_TURN,
            params,
            move |push| {
                if push.channel == "turn" {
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
