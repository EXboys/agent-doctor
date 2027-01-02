//! Reconnect a freshly started UI to turns the execution host kept running.

use std::collections::HashSet;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use agent_doctor_exec_host::protocol::{methods, ANSWERED_BY_CLIENT};
use agent_doctor_exec_host::{
    resolve_live_discovery, turn_db_path, ActiveTurnRow, CursorFile, ExecHostClient,
    ExecHostDiscovery, TurnEventStore, TurnStreamEvent,
};
use agent_doctor_prompt::{
    PromptSessionCancel, PromptSessionControl, PromptSessionEvent, PromptSessionStatus,
};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use super::{active_turns, claim_turn, note_cursor, TurnClaim};
use crate::state::{ActivePromptRun, PromptSessionState};
use crate::task_runs::{self, HostTurn, TaskRunRegistry, TaskRunStore, TaskStatus};
use crate::turn_stamp::{
    emit_prompt_session_event, event_session_id, prompt_session_finished_payload,
};

const PAGE: usize = 2_000;
/// Windows other than the chat page never say they are ready.
const READY_WAIT: Duration = Duration::from_secs(15);

fn open_store() -> Option<TurnEventStore> {
    let path = turn_db_path().filter(|path| path.exists())?;
    TurnEventStore::open(&path).ok()
}

fn all_events(store: &TurnEventStore, id: &str, turn: &str) -> Vec<TurnStreamEvent> {
    let mut out: Vec<TurnStreamEvent> = Vec::new();
    loop {
        let after = out.last().map_or(0, |e| e.seq);
        let page = store
            .events_after(id, turn, after, PAGE)
            .unwrap_or_default();
        let full = page.len() == PAGE;
        out.extend(page);
        if !full {
            return out;
        }
    }
}

fn parse(event: &TurnStreamEvent) -> Option<PromptSessionEvent> {
    serde_json::from_value(event.payload.clone()).ok()
}

fn is_active(status: &str) -> bool {
    matches!(status, "running" | "waiting_approval")
}

fn final_status(status: &str) -> PromptSessionStatus {
    match status {
        "succeeded" => PromptSessionStatus::Succeeded,
        "cancelled" => PromptSessionStatus::Cancelled,
        "timed_out" | "timedout" => PromptSessionStatus::TimedOut,
        _ => PromptSessionStatus::Failed,
    }
}

fn host_turn(row: ActiveTurnRow, events: &[TurnStreamEvent], host_alive: bool) -> Option<HostTurn> {
    let active = is_active(&row.status);
    // A turn that died with its host stays "interrupted" for the person to resume.
    let lost = events
        .last()
        .is_some_and(|e| e.payload["type"] == "host_recovered");
    if lost || (active && !host_alive) {
        return None;
    }
    Some(HostTurn {
        finished: (!active).then(|| TaskStatus::from_prompt_status(&final_status(&row.status))),
        events: events
            .iter()
            .filter_map(|e| parse(e).map(|parsed| (parsed, e.at_ms)))
            .collect(),
        client_run_id: row.client_run_id,
        turn_id: row.turn_id,
        runtime: row.runtime,
        started_at_ms: row.started_at_ms,
        updated_at_ms: row.updated_at_ms,
    })
}

/// Build the task list at boot, keeping turns the host carried on with.
pub fn open_registry(
    store: Arc<dyn TaskRunStore>,
    sessions: &PromptSessionState,
) -> TaskRunRegistry {
    let Some(log) = open_store() else {
        return TaskRunRegistry::with_store(store);
    };
    let live = resolve_live_discovery()
        .and_then(|disc| active_turns(&disc).ok())
        .unwrap_or_default();
    let is_live = |id: &str, turn: &str| {
        live.iter()
            .any(|row| row.client_run_id == id && row.turn_id == turn)
    };
    let lookup = |id: &str, turn: &str| {
        let row = log.find_run(id, turn).ok().flatten()?;
        host_turn(row, &all_events(&log, id, turn), is_live(id, turn))
    };
    let orphans = live
        .iter()
        .filter_map(|row| {
            let events = all_events(&log, &row.client_run_id, &row.turn_id);
            host_turn(row.clone(), &events, true)
        })
        .collect();
    let registry = TaskRunRegistry::with_store_resuming(store, &lookup, orphans);
    for row in &live {
        adopt(&registry, sessions, &log, row);
    }
    registry
}

/// Track a host turn like one started here, so stop, Esc, steering, and
/// unanswered questions all work after the restart.
fn adopt(
    registry: &TaskRunRegistry,
    sessions: &PromptSessionState,
    log: &TurnEventStore,
    row: &ActiveTurnRow,
) -> Option<String> {
    let id = row.client_run_id.as_str();
    let owner = registry
        .snapshot()
        .runs
        .into_iter()
        .find(|run| run.id == id)
        .map(|run| run.owner)
        .filter(|owner| !owner.is_empty())
        .unwrap_or_else(|| "ask".into());
    let run = ActivePromptRun::new(
        PromptSessionCancel::new(),
        PromptSessionControl::new(),
        owner.clone(),
    )
    .with_turn_id(row.turn_id.clone())
    .with_runtime(row.runtime.clone())
    .with_via_exec_host(true);
    sessions.try_insert(id.to_string(), run).ok()?;
    for event in all_events(log, id, &row.turn_id).iter().filter_map(parse) {
        note_session(sessions, id, &event);
    }
    Some(owner)
}

fn note_session(sessions: &PromptSessionState, id: &str, event: &PromptSessionEvent) {
    if let Some(backend) = event_session_id(event) {
        sessions.note_backend(backend, id);
    }
    sessions.note_event(id, event);
}

fn ready_windows() -> &'static Mutex<HashSet<String>> {
    static READY: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    READY.get_or_init(Default::default)
}

pub fn mark_ready(label: &str) {
    ready_windows()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(label.to_string());
}

fn wait_until_ready(label: &str) {
    let started = Instant::now();
    while started.elapsed() < READY_WAIT {
        let ready = ready_windows()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(label);
        if ready {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn spawn_reattach(app: AppHandle) {
    let _ = thread::Builder::new()
        .name("ad-exec-reattach".into())
        .spawn(move || {
            let Some(disc) = resolve_live_discovery() else {
                return;
            };
            let rows = match active_turns(&disc) {
                Ok(rows) => rows,
                Err(err) => {
                    eprintln!("[exec-host] reattach failed: {err}");
                    return;
                }
            };
            let Some(log) = open_store() else {
                return;
            };
            settle_finished(&app, &log, &rows);
            for row in rows {
                let Some(claim) = claim_turn(&row.client_run_id, &row.turn_id) else {
                    continue;
                };
                let (app, disc) = (app.clone(), disc.clone());
                let _ = thread::Builder::new()
                    .name("ad-exec-live".into())
                    .spawn(move || follow(&app, &disc, &row, claim));
            }
        });
}

/// Turns adopted at boot that ended before anyone followed them.
fn settle_finished(app: &AppHandle, log: &TurnEventStore, live: &[ActiveTurnRow]) {
    let (Some(registry), Some(sessions)) = (
        app.try_state::<TaskRunRegistry>(),
        app.try_state::<PromptSessionState>(),
    ) else {
        return;
    };
    for run in registry.snapshot().runs {
        let Some(turn) = run.turn_id.as_deref() else {
            continue;
        };
        if !run.status.is_active() || !sessions.contains(&run.id) {
            continue;
        }
        if live.iter().any(|row| row.client_run_id == run.id) {
            continue;
        }
        let Some(row) = log.find_run(&run.id, turn).ok().flatten() else {
            continue;
        };
        if is_active(&row.status) {
            continue;
        }
        if let Some(_claim) = claim_turn(&run.id, turn) {
            for event in all_events(log, &run.id, turn).iter().filter_map(parse) {
                if matches!(event, PromptSessionEvent::Completed { .. }) {
                    registry.apply_event(Some(&run.id), &event, task_runs::now_ms());
                }
            }
            finish(app, &run.owner, &row, &final_status(&row.status));
        }
    }
}

fn follow(app: &AppHandle, disc: &ExecHostDiscovery, row: &ActiveTurnRow, _claim: TurnClaim) {
    let (Some(registry), Some(sessions), Some(log)) = (
        app.try_state::<TaskRunRegistry>(),
        app.try_state::<PromptSessionState>(),
        open_store(),
    ) else {
        return;
    };
    let (id, turn) = (row.client_run_id.as_str(), row.turn_id.as_str());
    let owner = match adopt(&registry, &sessions, &log, row) {
        Some(owner) => owner,
        None => registry
            .snapshot()
            .runs
            .into_iter()
            .find(|run| run.id == id)
            .map(|run| run.owner)
            .filter(|owner| !owner.is_empty())
            .unwrap_or_else(|| "ask".into()),
    };
    // Fold in what happened since boot. Usage adds up, so it is not repeated.
    let history = all_events(&log, id, turn);
    let mut applied = history.last().map_or(0, |e| e.seq);
    let mut answered = HashSet::new();
    for stored in &history {
        let Some(event) = parse(stored) else {
            continue;
        };
        note_session(&sessions, id, &event);
        if let PromptSessionEvent::PermissionResolved { request_id, .. } = &event {
            answered.insert(request_id.clone());
        }
        if !matches!(event, PromptSessionEvent::Usage { .. }) {
            registry.apply_event(Some(id), &event, stored.at_ms);
        }
    }
    task_runs::emit_changed(app, &registry.snapshot());

    // The page gets its events once it listens; the task list never waits.
    let (outbox, inbox) = mpsc::channel::<(u64, Option<PromptSessionEvent>)>();
    let courier = {
        let (app, owner, id, turn) = (app.clone(), owner.clone(), id.to_string(), turn.to_string());
        thread::spawn(move || {
            wait_until_ready(&owner);
            for (seq, event) in inbox {
                if let Some(event) = event {
                    emit_prompt_session_event(&app, &owner, &event, &id, &turn);
                }
                note_cursor(&id, &turn, seq);
            }
        })
    };

    let mut from = CursorFile::load().get(id, turn);
    let mut handle = |stored: TurnStreamEvent| -> u64 {
        let seq = stored.seq;
        let Some(event) = parse(&stored) else {
            return seq;
        };
        let replayed = seq <= applied;
        if !replayed {
            applied = seq;
            note_session(&sessions, id, &event);
            if let Some(snap) = registry.apply_event(Some(id), &event, task_runs::now_ms()) {
                task_runs::emit_changed(app, &snap);
            }
        }
        let stale = replayed
            && matches!(&event, PromptSessionEvent::PermissionRequest { request_id, .. }
                if answered.contains(request_id));
        let shown = stale || stored.payload[ANSWERED_BY_CLIENT] == true;
        let _ = outbox.send((seq, (!shown).then_some(event)));
        seq
    };

    let status = loop {
        let reply = ExecHostClient::connect(disc).and_then(|mut client| {
            client.call_with_push(
                methods::SUBSCRIBE_TURN,
                json!({ "client_run_id": id, "turn_id": turn, "after_seq": from }),
                |push| {
                    if let Ok(stored) = serde_json::from_value::<TurnStreamEvent>(push.payload) {
                        from = from.max(handle(stored));
                    }
                },
            )
        });
        match log.find_run(id, turn).ok().flatten() {
            Some(now) if !is_active(&now.status) => {
                for stored in log.events_after(id, turn, from, PAGE).unwrap_or_default() {
                    handle(stored);
                }
                break final_status(&now.status);
            }
            // A host from an older build answers at once; keep asking it.
            Some(_) if reply.is_ok() => thread::sleep(Duration::from_millis(500)),
            _ => break PromptSessionStatus::Failed,
        }
    };
    drop(outbox);
    let _ = courier.join();
    finish(app, &owner, row, &status);
}

fn finish(app: &AppHandle, owner: &str, row: &ActiveTurnRow, status: &PromptSessionStatus) {
    let id = row.client_run_id.as_str();
    if let Some(sessions) = app.try_state::<PromptSessionState>() {
        sessions.release(id);
        crate::computer_esc_stop::on_run_finished(sessions.has_computer_active());
    }
    if let Some(registry) = app.try_state::<TaskRunRegistry>() {
        let done = TaskStatus::from_prompt_status(status);
        registry.finish_run(id, done, None, task_runs::now_ms());
        task_runs::emit_changed(app, &registry.snapshot());
    }
    let payload = prompt_session_finished_payload(id, &row.turn_id, status, None);
    let _ = app.emit_to(owner, "prompt-session-finished", &payload);
}
