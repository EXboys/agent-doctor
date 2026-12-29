//! Tauri commands for resident brain configuration and specialist dispatch.

use std::collections::{BTreeMap, HashSet};

use agent_doctor_core::open_settings_store;
use agent_doctor_core::proactive::{
    load_brain_config, load_proactive_local_state, resolve_dispatch, save_brain_config,
    save_dispatch_ledger, save_schedule_bindings, BrainConfig, DispatchDecision,
    DispatchLedgerEntry, DispatchOutcome, DispatchRequest, ProactiveLocalState,
    ScheduleBindingRecord, DEFAULT_BRAIN_RUNTIME,
};
use agent_doctor_prompt::{execute_dispatch, installed_ask_agents};

/// Read the saved resident brain & specialist roster (defaults to built-in `doctor`).
#[tauri::command]
pub async fn proactive_brain_config_get_command() -> Result<BrainConfig, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let store = open_settings_store().map_err(|e| e.to_string())?;
        load_brain_config(&store).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Persist the resident brain & specialist roster and return the normalized config.
#[tauri::command]
pub async fn proactive_brain_config_save_command(
    config: BrainConfig,
) -> Result<BrainConfig, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_settings_store().map_err(|e| e.to_string())?;
        save_brain_config(&store, &config).map_err(|e| e.to_string())?;
        load_brain_config(&store).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Preview which runtime/specialist will handle a request without executing it.
#[tauri::command]
pub async fn proactive_dispatch_preview_command(
    request: DispatchRequest,
) -> Result<DispatchDecision, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_settings_store().map_err(|e| e.to_string())?;
        let config = load_brain_config(&store).map_err(|e| e.to_string())?;
        let available: HashSet<String> = installed_ask_agents()
            .into_iter()
            .map(|agent| agent.id)
            .collect();
        Ok(resolve_dispatch(&config, &request, |runtime| {
            runtime == DEFAULT_BRAIN_RUNTIME || available.contains(runtime)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Route and execute one dispatched task through the shared prompt session layer,
/// writing the summary back to `proactive-log.md` when `remember_outcomes` is on.
#[tauri::command]
pub async fn proactive_dispatch_run_command(
    request: DispatchRequest,
) -> Result<DispatchOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_settings_store().map_err(|e| e.to_string())?;
        let config = load_brain_config(&store).map_err(|e| e.to_string())?;
        execute_dispatch(&config, &request, |_| {}).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Read persisted proactive local state (dispatch ledger + schedule bindings) from settings.db.
#[tauri::command]
pub async fn proactive_local_state_get_command() -> Result<ProactiveLocalState, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let store = open_settings_store().map_err(|e| e.to_string())?;
        load_proactive_local_state(&store).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Persist the proactive dispatch ledger to settings.db and return the normalized entries.
#[tauri::command]
pub async fn proactive_dispatch_ledger_save_command(
    entries: Vec<DispatchLedgerEntry>,
) -> Result<Vec<DispatchLedgerEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_settings_store().map_err(|e| e.to_string())?;
        save_dispatch_ledger(&store, &entries).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Persist per-schedule project/runtime bindings to settings.db and return the normalized map.
#[tauri::command]
pub async fn proactive_schedule_bindings_save_command(
    bindings: BTreeMap<String, ScheduleBindingRecord>,
) -> Result<BTreeMap<String, ScheduleBindingRecord>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_settings_store().map_err(|e| e.to_string())?;
        save_schedule_bindings(&store, &bindings).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}
