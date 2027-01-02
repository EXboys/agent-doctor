use std::collections::HashMap;
use std::sync::Mutex;

use crate::steer_state::{prepare_run_steer, SteerTarget};
use agent_doctor_prompt::{
    PromptSessionCancel, PromptSessionControl, PromptSessionEvent, SteerReceipt,
};
use serde::Serialize;

pub struct ActivePromptRun {
    pub cancel: PromptSessionCancel,
    pub control: PromptSessionControl,
    /// Webview that started this run. Events go only there, and only that
    /// window may cancel it.
    pub owner: String,
    /// Questions still waiting for an answer. A reloaded page has lost its cards
    /// and the turn would wait on them forever.
    pub asks: Vec<PromptSessionEvent>,
    /// Whether this run was started with desktop computer-use enabled.
    pub computer_use: bool,
    /// Whether this run has actually invoked a `screen_*` desktop tool.
    pub computer_active: bool,
    /// App-assigned turn id for validating mid-turn steer requests.
    pub turn_id: Option<String>,
    /// Runtime id for capability checks without hardcoding agent names.
    pub runtime: Option<String>,
    /// Prompt control lives in the out-of-process execution host.
    pub via_exec_host: bool,
}

impl ActivePromptRun {
    pub fn new(cancel: PromptSessionCancel, control: PromptSessionControl, owner: String) -> Self {
        Self {
            cancel,
            control,
            owner,
            asks: Vec::new(),
            computer_use: false,
            computer_active: false,
            turn_id: None,
            runtime: None,
            via_exec_host: false,
        }
    }

    /// Stop this run wherever it executes. False when the host refused.
    fn stop(&self, key: &str) -> bool {
        self.cancel.request();
        !self.via_exec_host || crate::exec_host::forward_cancel(key)
    }

    pub fn with_via_exec_host(mut self, enabled: bool) -> Self {
        self.via_exec_host = enabled;
        self
    }

    pub fn with_computer_use(mut self, enabled: bool) -> Self {
        self.computer_use = enabled;
        self
    }

    pub fn with_turn_id(mut self, turn_id: impl Into<String>) -> Self {
        let trimmed = turn_id.into().trim().to_string();
        if !trimmed.is_empty() {
            self.turn_id = Some(trimmed);
        }
        self
    }

    pub fn with_runtime(mut self, runtime: impl Into<String>) -> Self {
        let trimmed = runtime.into().trim().to_string();
        if !trimmed.is_empty() {
            self.runtime = Some(trimmed);
        }
        self
    }
}

/// A run still going, as a reloaded page needs it to pick the run back up.
#[derive(Debug, Clone, Serialize)]
pub struct LivePromptRun {
    pub client_run_id: String,
    pub session_id: Option<String>,
}

/// Several ask runs can proceed at once. Each chat session has its own slot,
/// so one project can keep working while another chat is sent.
pub struct PromptSessionState {
    runs: Mutex<HashMap<String, ActivePromptRun>>,
    /// Backend prompt-session id → client run key (chat session id, or window label).
    by_backend: Mutex<HashMap<String, String>>,
}

impl Default for PromptSessionState {
    fn default() -> Self {
        Self {
            runs: Mutex::new(HashMap::new()),
            by_backend: Mutex::new(HashMap::new()),
        }
    }
}

impl PromptSessionState {
    pub fn try_insert(&self, key: String, run: ActivePromptRun) -> Result<(), String> {
        let mut runs = self.runs.lock().map_err(|e| e.to_string())?;
        if runs.contains_key(&key) {
            return Err("another ask session is already running".into());
        }
        runs.insert(key, run);
        Ok(())
    }

    pub fn release(&self, key: &str) {
        if let Ok(mut runs) = self.runs.lock() {
            runs.remove(key);
        }
        if let Ok(mut index) = self.by_backend.lock() {
            index.retain(|_, client| client != key);
        }
    }

    pub fn note_backend(&self, backend_id: &str, client_key: &str) {
        if backend_id.is_empty() || client_key.is_empty() {
            return;
        }
        if let Ok(mut index) = self.by_backend.lock() {
            index.insert(backend_id.to_string(), client_key.to_string());
        }
    }

    /// Keep unanswered questions so a reloaded page can show them again.
    pub fn note_event(&self, client_key: &str, event: &PromptSessionEvent) {
        let Ok(mut runs) = self.runs.lock() else {
            return;
        };
        let Some(run) = runs.get_mut(client_key) else {
            return;
        };
        match event {
            PromptSessionEvent::PermissionRequest { request_id, .. } => {
                run.asks
                    .retain(|ask| ask_id(ask) != Some(request_id.as_str()));
                run.asks.push(event.clone());
            }
            PromptSessionEvent::PermissionResolved { request_id, .. } => {
                run.asks
                    .retain(|ask| ask_id(ask) != Some(request_id.as_str()));
            }
            PromptSessionEvent::Completed { .. } => run.asks.clear(),
            _ => {}
        }
    }

    pub fn forget_ask(&self, backend_id: &str, request_id: &str) {
        let client = self
            .by_backend
            .lock()
            .ok()
            .and_then(|index| index.get(backend_id).cloned());
        let Some(client) = client else {
            return;
        };
        if let Ok(mut runs) = self.runs.lock() {
            if let Some(run) = runs.get_mut(&client) {
                run.asks.retain(|ask| ask_id(ask) != Some(request_id));
            }
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.runs.lock().is_ok_and(|runs| runs.contains_key(key))
    }

    pub fn any_running(&self) -> bool {
        self.runs
            .lock()
            .map(|runs| !runs.is_empty())
            .unwrap_or(false)
    }

    /// Runs this window started that are still going.
    pub fn live_runs(&self, owner: &str) -> Vec<LivePromptRun> {
        let backends: HashMap<String, String> = self
            .by_backend
            .lock()
            .map(|index| {
                index
                    .iter()
                    .map(|(backend, client)| (client.clone(), backend.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let Ok(runs) = self.runs.lock() else {
            return Vec::new();
        };
        runs.iter()
            .filter(|(_, run)| run.owner == owner)
            .map(|(client, _)| LivePromptRun {
                client_run_id: client.clone(),
                session_id: backends.get(client).cloned(),
            })
            .collect()
    }

    pub fn pending_asks(&self, owner: &str, client_key: &str) -> Vec<PromptSessionEvent> {
        let Ok(runs) = self.runs.lock() else {
            return Vec::new();
        };
        runs.get(client_key)
            .filter(|run| run.owner == owner)
            .map(|run| run.asks.clone())
            .unwrap_or_default()
    }

    pub fn control_for_backend(
        &self,
        backend_id: &str,
    ) -> Result<(PromptSessionControl, String), String> {
        let client = {
            let index = self.by_backend.lock().map_err(|e| e.to_string())?;
            index
                .get(backend_id)
                .cloned()
                .ok_or_else(|| "no active ask session for permission reply".to_string())?
        };
        let runs = self.runs.lock().map_err(|e| e.to_string())?;
        let run = runs
            .get(&client)
            .ok_or_else(|| "no active ask session for permission reply".to_string())?;
        Ok((run.control.clone(), run.owner.clone()))
    }

    /// Cancel one run. `client_run_id` empty cancels the legacy window-scoped slot.
    pub fn cancel_owned(&self, owner: &str, client_run_id: Option<String>) -> Result<bool, String> {
        let key = client_run_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| owner.to_string());
        let runs = self.runs.lock().map_err(|e| e.to_string())?;
        let Some(run) = runs.get(&key) else {
            return Ok(false);
        };
        if run.owner != owner {
            return Ok(false);
        }
        Ok(run.stop(&key))
    }

    /// Cancel one run by `client_run_id` regardless of which window started it.
    /// Used by cross-window controls (home task list, island stop button).
    pub fn cancel_any(&self, client_run_id: &str) -> Result<bool, String> {
        let key = client_run_id.trim();
        if key.is_empty() {
            return Ok(false);
        }
        let runs = self.runs.lock().map_err(|e| e.to_string())?;
        let Some(run) = runs.get(key) else {
            return Ok(false);
        };
        Ok(run.stop(key))
    }

    /// Validate ownership and optional `expected_turn_id`, returning a detached target.
    pub fn prepare_steer(
        &self,
        owner: &str,
        client_run_id: &str,
        expected_turn_id: Option<&str>,
        text: &str,
    ) -> Result<SteerTarget, SteerReceipt> {
        let Ok(runs) = self.runs.lock() else {
            return Err(SteerReceipt::unsupported(None, "state_lock_poisoned"));
        };
        prepare_run_steer(
            runs.get(client_run_id.trim()),
            owner,
            client_run_id.trim(),
            expected_turn_id,
            text,
        )
    }

    /// Steer an active turn synchronously (used by unit tests).
    #[cfg(test)]
    pub fn steer(
        &self,
        owner: &str,
        client_run_id: &str,
        expected_turn_id: Option<&str>,
        text: &str,
    ) -> SteerReceipt {
        match self.prepare_steer(owner, client_run_id, expected_turn_id, text) {
            Ok(target) => target.execute(text),
            Err(receipt) => receipt,
        }
    }

    /// Mark active computer-use run(s) as having touched the desktop so the
    /// double-Esc emergency stop watcher arms only for turns driving the screen.
    pub fn mark_computer_active(&self) -> bool {
        let Ok(mut runs) = self.runs.lock() else {
            return false;
        };
        if runs.is_empty() {
            return false;
        }
        let has_explicit = runs.values().any(|run| run.computer_use);
        let mut marked = false;
        for run in runs.values_mut() {
            if run.computer_use || !has_explicit {
                run.computer_active = true;
                marked = true;
            }
        }
        marked
    }

    pub fn has_computer_active(&self) -> bool {
        self.runs
            .lock()
            .map(|runs| runs.values().any(|run| run.computer_active))
            .unwrap_or(false)
    }

    /// Cancel every run currently operating the desktop and return `(owner, client_run_id)`.
    pub fn cancel_computer_runs(&self) -> Vec<(String, String)> {
        let Ok(runs) = self.runs.lock() else {
            return Vec::new();
        };
        let mut cancelled = Vec::new();
        for (client_key, run) in runs.iter() {
            if run.computer_active {
                run.control.close();
                run.stop(client_key);
                cancelled.push((run.owner.clone(), client_key.clone()));
            }
        }
        cancelled
    }

    /// Cancel every in-flight prompt session and wait briefly for its worker
    /// loop (`40ms` cadence) to reap its process tree before the app exits.
    pub fn shutdown(&self, budget: std::time::Duration) {
        // Runs in the execution host outlive this process on purpose.
        let had_active = match self.runs.lock() {
            Ok(runs) if runs.values().any(|run| !run.via_exec_host) => {
                for run in runs.values().filter(|run| !run.via_exec_host) {
                    run.control.close();
                    run.cancel.request();
                }
                true
            }
            _ => false,
        };
        if !had_active {
            return;
        }
        let started = std::time::Instant::now();
        while started.elapsed() < budget {
            let empty = self
                .runs
                .lock()
                .map(|runs| runs.values().all(|run| run.via_exec_host))
                .unwrap_or(true);
            if empty {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
}

fn ask_id(event: &PromptSessionEvent) -> Option<&str> {
    match event {
        PromptSessionEvent::PermissionRequest { request_id, .. } => Some(request_id.as_str()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(id: &str) -> PromptSessionEvent {
        PromptSessionEvent::PermissionRequest {
            session_id: "ps-1".into(),
            request_id: id.into(),
            tool_name: "Bash".into(),
            detail: "ls".into(),
            input_json: "{}".into(),
            input_mode: "choice".into(),
            suggestions_json: None,
        }
    }

    #[test]
    fn a_reloaded_window_finds_its_run_and_open_questions() {
        let state = PromptSessionState::default();
        state
            .try_insert(
                "chat-1".into(),
                ActivePromptRun::new(
                    PromptSessionCancel::new(),
                    PromptSessionControl::new(),
                    "ask".into(),
                ),
            )
            .unwrap();
        state.note_backend("ps-1", "chat-1");
        state.note_event("chat-1", &ask("r1"));
        state.note_event("chat-1", &ask("r2"));
        state.forget_ask("ps-1", "r1");

        let live = state.live_runs("ask");
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].client_run_id, "chat-1");
        assert_eq!(live[0].session_id.as_deref(), Some("ps-1"));
        assert!(state.live_runs("diagnose").is_empty());

        let asks = state.pending_asks("ask", "chat-1");
        assert_eq!(asks.len(), 1);
        assert_eq!(ask_id(&asks[0]), Some("r2"));

        state.release("chat-1");
        assert!(state.live_runs("ask").is_empty());
    }

    #[test]
    fn double_esc_cancel_targets_only_computer_active_runs() {
        let state = PromptSessionState::default();
        let normal_cancel = PromptSessionCancel::new();
        let computer_cancel = PromptSessionCancel::new();
        state
            .try_insert(
                "chat-normal".into(),
                ActivePromptRun::new(
                    normal_cancel.clone(),
                    PromptSessionControl::new(),
                    "ask".into(),
                ),
            )
            .unwrap();
        state
            .try_insert(
                "chat-screen".into(),
                ActivePromptRun::new(
                    computer_cancel.clone(),
                    PromptSessionControl::new(),
                    "ask".into(),
                )
                .with_computer_use(true),
            )
            .unwrap();

        assert!(!state.has_computer_active());
        assert!(state.mark_computer_active());
        assert!(state.has_computer_active());

        let stopped = state.cancel_computer_runs();
        assert_eq!(
            stopped,
            vec![("ask".to_string(), "chat-screen".to_string())]
        );
        assert!(computer_cancel.is_requested());
        assert!(!normal_cancel.is_requested());

        state.release("chat-screen");
        assert!(!state.has_computer_active());
    }

    #[test]
    fn cross_window_cancel_stops_run_owned_by_another_window() {
        let state = PromptSessionState::default();
        let cancel = PromptSessionCancel::new();
        state
            .try_insert(
                "chat-42".into(),
                ActivePromptRun::new(cancel.clone(), PromptSessionControl::new(), "ask".into()),
            )
            .unwrap();

        // Owner-scoped cancel from another window refuses.
        assert!(!state.cancel_owned("main", Some("chat-42".into())).unwrap());
        assert!(!cancel.is_requested());

        // Global cancel_any stops the run regardless of owner.
        assert!(state.cancel_any("chat-42").unwrap());
        assert!(cancel.is_requested());
        assert!(!state.cancel_any("missing-run").unwrap());
    }
}
