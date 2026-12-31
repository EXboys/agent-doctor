//! Single source of truth for active and recent prompt/task runs across all
//! desktop windows (home, island, chat).
//!
//! All state transitions happen through pure event reduction and bump a
//! monotonically increasing `version`. Windows subscribe to `task-runs-changed`
//! and fetch `list_task_runs_command`, ignoring any snapshot with a version
//! older than or equal to the one they already applied.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_doctor_prompt::prompt_session::ToolStep;
use agent_doctor_prompt::{PlanStep, PromptSessionEvent, PromptSessionStatus};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

/// All active runs are kept; at most this many finished runs remain in memory.
pub const MAX_FINISHED_RUNS: usize = 20;
/// Cap per-run tool step history to bound snapshot payload size.
pub const MAX_STEPS_PER_RUN: usize = 200;
/// Characters of the original prompt kept in `prompt_preview`.
pub const PROMPT_PREVIEW_CHARS: usize = 240;

/// Collapse whitespace and cut a prompt to at most `PROMPT_PREVIEW_CHARS` characters.
pub fn prompt_preview(prompt: &str) -> Option<String> {
    let normalized = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    Some(normalized.chars().take(PROMPT_PREVIEW_CHARS).collect())
}

/// Prefer the user's original text over the assembled prompt sent to the model.
pub fn select_prompt_preview(original: Option<String>, prompt: &str) -> String {
    original
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| prompt.to_string())
}

pub const TASK_RUNS_CHANGED_EVENT: &str = "task-runs-changed";
const KNOWLEDGE_RUN_PREFIX: &str = "knowledge:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRunKind {
    Chat,
    Knowledge,
}

impl TaskRunKind {
    pub fn from_id(id: &str) -> Self {
        if id.starts_with(KNOWLEDGE_RUN_PREFIX) {
            Self::Knowledge
        } else {
            Self::Chat
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskSource {
    Chat,
    Voice,
    Phone,
    Schedule,
    Island,
    Unknown,
}

impl TaskSource {
    pub fn from_opt(raw: Option<&str>) -> Self {
        match raw.map(str::trim).unwrap_or("") {
            "chat" => Self::Chat,
            "voice" => Self::Voice,
            "phone" => Self::Phone,
            "schedule" => Self::Schedule,
            "island" => Self::Island,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Running,
    WaitingApproval,
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
    /// Was still running when the app stopped. Never restarted automatically;
    /// the user decides whether to continue.
    Interrupted,
}

impl TaskStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::WaitingApproval)
    }

    pub fn from_prompt_status(status: &PromptSessionStatus) -> Self {
        match status {
            PromptSessionStatus::Succeeded => Self::Succeeded,
            PromptSessionStatus::Failed => Self::Failed,
            PromptSessionStatus::Cancelled => Self::Cancelled,
            PromptSessionStatus::TimedOut => Self::TimedOut,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskArtifact {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingApproval {
    pub session_id: String,
    pub request_id: String,
    pub tool_name: String,
    pub detail: String,
    pub input_json: String,
    pub input_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestions_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRun {
    pub id: String,
    pub backend_session_id: Option<String>,
    pub owner: String,
    pub kind: TaskRunKind,
    pub runtime: String,
    pub cwd: String,
    pub workspace_name: Option<String>,
    pub source: TaskSource,
    pub status: TaskStatus,
    pub phase: String,
    pub detail: String,
    pub plan: Vec<PlanStep>,
    pub steps: Vec<ToolStep>,
    pub artifacts: Vec<TaskArtifact>,
    pub pending: Vec<PendingApproval>,
    pub summary: String,
    /// First characters of the task prompt, for display and resume after restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_preview: Option<String>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    pub finished_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRunSnapshot {
    pub version: u64,
    pub runs: Vec<TaskRun>,
}

/// Durable task persistence boundary. The desktop app backs it with
/// `SqliteTaskRunStore`; `NoopTaskRunStore` keeps everything in memory.
/// Implementations must never panic: a failed write is logged and ignored.
pub trait TaskRunStore: Send + Sync {
    fn record_finished(&self, run: &TaskRun);

    /// Persist a key state transition (start, plan/step change, approval, finish).
    fn upsert(&self, _run: &TaskRun) {}

    /// Most recently updated runs, newest first.
    fn load_recent(&self, _limit: usize) -> Vec<TaskRun> {
        Vec::new()
    }

    /// Mark runs left `running` / `waiting_approval` by a previous process as
    /// `interrupted`. Returns how many rows changed. Never restarts anything.
    fn mark_interrupted_on_boot(&self, _now_ms: u64) -> usize {
        0
    }
}

#[derive(Debug, Default)]
pub struct NoopTaskRunStore;

impl TaskRunStore for NoopTaskRunStore {
    fn record_finished(&self, _run: &TaskRun) {}
}

#[derive(Debug, Clone)]
pub struct TaskRunStart {
    pub id: String,
    pub owner: String,
    pub runtime: String,
    pub cwd: String,
    pub workspace_name: Option<String>,
    pub source: TaskSource,
}

#[derive(Default)]
struct RegistryInner {
    version: u64,
    runs: HashMap<String, TaskRun>,
    by_backend: HashMap<String, String>,
    shutting_down: bool,
}

pub struct TaskRunRegistry {
    inner: Mutex<RegistryInner>,
    /// Serializes writes without holding the state lock, so a write prepared
    /// before shutdown cannot overwrite the interrupted state saved on exit.
    persistence: Mutex<()>,
    store: Arc<dyn TaskRunStore>,
}

impl Default for TaskRunRegistry {
    fn default() -> Self {
        Self::with_store(Arc::new(NoopTaskRunStore))
    }
}

impl TaskRunRegistry {
    /// Build a registry on `store`, mark runs the previous process left active
    /// as `interrupted`, and preload recent runs so every window sees them on
    /// its first `list_task_runs_command`. Nothing is restarted.
    pub fn with_store(store: Arc<dyn TaskRunStore>) -> Self {
        store.mark_interrupted_on_boot(now_ms());
        let registry = Self {
            inner: Mutex::new(RegistryInner::default()),
            persistence: Mutex::new(()),
            store,
        };
        registry.restore_recent();
        registry
    }

    pub fn snapshot(&self) -> TaskRunSnapshot {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        build_snapshot(&guard)
    }

    pub fn begin_run(&self, start: TaskRunStart, now_ms: u64) -> TaskRunSnapshot {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let id = start.id.trim().to_string();
        if let Some(prev_backend) = guard
            .runs
            .get(&id)
            .and_then(|run| run.backend_session_id.clone())
        {
            guard.by_backend.remove(&prev_backend);
        }
        let run = TaskRun {
            kind: TaskRunKind::from_id(&id),
            id: id.clone(),
            backend_session_id: None,
            owner: start.owner,
            runtime: start.runtime,
            cwd: start.cwd,
            workspace_name: start
                .workspace_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            source: start.source,
            status: TaskStatus::Running,
            phase: "requesting".to_string(),
            detail: String::new(),
            plan: Vec::new(),
            steps: Vec::new(),
            artifacts: Vec::new(),
            pending: Vec::new(),
            summary: String::new(),
            prompt_preview: None,
            started_at_ms: now_ms,
            updated_at_ms: now_ms,
            finished_at_ms: None,
        };
        let started = run.clone();
        guard.runs.insert(id, run);
        guard.version = guard.version.saturating_add(1);
        let snapshot = build_snapshot(&guard);
        drop(guard);
        self.persist(&started, false);
        snapshot
    }

    /// Remember the beginning of the task prompt (bounded).
    pub fn set_prompt_preview(&self, id: &str, prompt: &str) {
        let Some(preview) = prompt_preview(prompt) else {
            return;
        };
        let updated = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let Some(run) = guard.runs.get_mut(id.trim()) else {
                return;
            };
            if run.prompt_preview.as_deref() == Some(preview.as_str()) {
                return;
            }
            run.prompt_preview = Some(preview);
            run.clone()
        };
        self.persist(&updated, false);
    }

    /// Persist outside the state lock. Lock order: persistence, then inner.
    fn persist(&self, run: &TaskRun, finished: bool) {
        let _write = self.persistence.lock().unwrap_or_else(|e| e.into_inner());
        let interrupted = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.shutting_down {
                guard
                    .runs
                    .get(&run.id)
                    .filter(|current| current.status == TaskStatus::Interrupted)
                    .cloned()
            } else {
                None
            }
        };
        if let Some(current) = interrupted {
            self.store.upsert(&current);
        } else if finished {
            self.store.record_finished(run);
        } else {
            self.store.upsert(run);
        }
    }

    /// Save active tasks as interrupted before quitting stops their processes.
    /// Already finished tasks, including tasks the user stopped, are unchanged.
    pub fn mark_active_interrupted_for_shutdown(&self) {
        let _write = self.persistence.lock().unwrap_or_else(|e| e.into_inner());
        let interrupted = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.shutting_down = true;
            let now = now_ms();
            let mut interrupted = Vec::new();
            for run in guard.runs.values_mut() {
                if run.status.is_active() {
                    run.status = TaskStatus::Interrupted;
                    run.phase = "interrupted".to_string();
                    run.pending.clear();
                    run.updated_at_ms = now;
                    run.finished_at_ms = Some(now);
                    interrupted.push(run.clone());
                }
            }
            if !interrupted.is_empty() {
                prune_finished(&mut guard);
                guard.version = guard.version.saturating_add(1);
            }
            interrupted
        };
        for run in &interrupted {
            self.store.upsert(run);
        }
    }

    /// Load runs persisted by a previous process. Existing in-memory runs win.
    fn restore_recent(&self) {
        let loaded = self.store.load_recent(MAX_FINISHED_RUNS);
        if loaded.is_empty() {
            return;
        }
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for mut run in loaded {
            if run.id.trim().is_empty() || guard.runs.contains_key(&run.id) {
                continue;
            }
            // Defensive: never surface a phantom "running" task from a dead process.
            if run.status.is_active() {
                run.status = TaskStatus::Interrupted;
                run.phase = "interrupted".to_string();
                run.pending.clear();
            }
            guard.runs.insert(run.id.clone(), run);
        }
        prune_finished(&mut guard);
    }

    /// Reduce one `PromptSessionEvent` into registry state.
    /// High-frequency streaming events (`Delta`, `Thinking`, raw stdout/stderr,
    /// `Usage`, `ProviderSwitched`) return `None` so they never trigger a
    /// cross-window broadcast.
    pub fn apply_event(
        &self,
        client_run_id: Option<&str>,
        event: &PromptSessionEvent,
        now_ms: u64,
    ) -> Option<TaskRunSnapshot> {
        match event {
            PromptSessionEvent::Delta { .. }
            | PromptSessionEvent::Thinking { .. }
            | PromptSessionEvent::StdoutLine { .. }
            | PromptSessionEvent::StderrLine { .. }
            | PromptSessionEvent::Usage { .. }
            | PromptSessionEvent::ProviderSwitched { .. } => return None,
            _ => {}
        }

        let mut finished_to_record: Option<TaskRun> = None;
        let mut changed_to_persist: Option<TaskRun> = None;
        let persist_transition = matches!(
            event,
            PromptSessionEvent::Started { .. }
                | PromptSessionEvent::Plan { .. }
                | PromptSessionEvent::Tool { .. }
                | PromptSessionEvent::PermissionRequest { .. }
                | PromptSessionEvent::PermissionResolved { .. }
        );
        let snapshot = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let run_id = resolve_run_id(&guard, client_run_id, event)?;
            // Cleanup events from quitting must not turn interrupted tasks into
            // cancelled or failed tasks, or change the snapshot used to resume.
            if guard.shutting_down
                && guard
                    .runs
                    .get(&run_id)
                    .is_some_and(|run| run.status == TaskStatus::Interrupted)
            {
                return None;
            }

            match event {
                PromptSessionEvent::Started {
                    session_id,
                    runtime,
                    cwd,
                    ..
                } => {
                    if !session_id.is_empty() {
                        guard.by_backend.insert(session_id.clone(), run_id.clone());
                    }
                    let run = guard.runs.entry(run_id.clone()).or_insert_with(|| TaskRun {
                        kind: TaskRunKind::from_id(&run_id),
                        id: run_id.clone(),
                        backend_session_id: None,
                        owner: String::new(),
                        runtime: runtime.clone(),
                        cwd: cwd.clone(),
                        workspace_name: None,
                        source: TaskSource::Unknown,
                        status: TaskStatus::Running,
                        phase: "requesting".to_string(),
                        detail: String::new(),
                        plan: Vec::new(),
                        steps: Vec::new(),
                        artifacts: Vec::new(),
                        pending: Vec::new(),
                        summary: String::new(),
                        prompt_preview: None,
                        started_at_ms: now_ms,
                        updated_at_ms: now_ms,
                        finished_at_ms: None,
                    });
                    if !session_id.is_empty() {
                        run.backend_session_id = Some(session_id.clone());
                    }
                    if !runtime.is_empty() {
                        run.runtime = runtime.clone();
                    }
                    if !cwd.is_empty() {
                        run.cwd = cwd.clone();
                    }
                    if run.pending.is_empty() {
                        run.status = TaskStatus::Running;
                    }
                    run.finished_at_ms = None;
                    run.updated_at_ms = now_ms;
                }
                PromptSessionEvent::Status { phase, message, .. } => {
                    let run = guard.runs.get_mut(&run_id)?;
                    if !phase.is_empty() {
                        run.phase = phase.clone();
                    }
                    let trimmed = message.trim();
                    if !trimmed.is_empty() {
                        run.detail = trimmed.to_string();
                    }
                    run.updated_at_ms = now_ms;
                }
                PromptSessionEvent::TurnError { message, .. } => {
                    let run = guard.runs.get_mut(&run_id)?;
                    let trimmed = message.trim();
                    if !trimmed.is_empty() {
                        run.detail = trimmed.to_string();
                    }
                    run.updated_at_ms = now_ms;
                }
                PromptSessionEvent::Plan { items, .. } => {
                    let run = guard.runs.get_mut(&run_id)?;
                    run.plan = items.clone();
                    run.updated_at_ms = now_ms;
                }
                PromptSessionEvent::Tool { step, .. } => {
                    let run = guard.runs.get_mut(&run_id)?;
                    merge_tool_step(&mut run.steps, step);
                    run.artifacts = derive_artifacts(&run.steps);
                    run.updated_at_ms = now_ms;
                }
                PromptSessionEvent::PermissionRequest {
                    session_id,
                    request_id,
                    tool_name,
                    detail,
                    input_json,
                    input_mode,
                    suggestions_json,
                } => {
                    let run = guard.runs.get_mut(&run_id)?;
                    run.pending.retain(|item| item.request_id != *request_id);
                    run.pending.push(PendingApproval {
                        session_id: session_id.clone(),
                        request_id: request_id.clone(),
                        tool_name: tool_name.clone(),
                        detail: detail.clone(),
                        input_json: input_json.clone(),
                        input_mode: input_mode.clone(),
                        suggestions_json: suggestions_json.clone(),
                    });
                    if run.status.is_active() {
                        run.status = TaskStatus::WaitingApproval;
                    }
                    let trimmed = detail.trim();
                    if !trimmed.is_empty() {
                        run.detail = trimmed.to_string();
                    }
                    run.updated_at_ms = now_ms;
                }
                PromptSessionEvent::PermissionResolved { request_id, .. } => {
                    let run = guard.runs.get_mut(&run_id)?;
                    let before = run.pending.len();
                    run.pending.retain(|item| item.request_id != *request_id);
                    if run.pending.is_empty() && run.status == TaskStatus::WaitingApproval {
                        run.status = TaskStatus::Running;
                    } else if before == run.pending.len() {
                        return None;
                    }
                    run.updated_at_ms = now_ms;
                }
                PromptSessionEvent::Completed {
                    session_id,
                    status,
                    summary,
                    ..
                } => {
                    let run = guard.runs.get_mut(&run_id)?;
                    run.pending.clear();
                    run.status = TaskStatus::from_prompt_status(status);
                    let trimmed = summary.trim();
                    if !trimmed.is_empty() {
                        run.summary = trimmed.to_string();
                    }
                    run.finished_at_ms = Some(now_ms);
                    run.updated_at_ms = now_ms;
                    let completed_clone = run.clone();
                    if !session_id.is_empty() {
                        guard.by_backend.remove(session_id);
                    }
                    if let Some(ref bid) = completed_clone.backend_session_id {
                        guard.by_backend.remove(bid);
                    }
                    prune_finished(&mut guard);
                    finished_to_record = Some(completed_clone);
                }
                PromptSessionEvent::Delta { .. }
                | PromptSessionEvent::Thinking { .. }
                | PromptSessionEvent::StdoutLine { .. }
                | PromptSessionEvent::StderrLine { .. }
                | PromptSessionEvent::Usage { .. }
                | PromptSessionEvent::ProviderSwitched { .. } => return None,
            }

            if persist_transition {
                changed_to_persist = guard.runs.get(&run_id).cloned();
            }
            guard.version = guard.version.saturating_add(1);
            build_snapshot(&guard)
        };

        if let Some(run) = changed_to_persist {
            self.persist(&run, false);
        }
        if let Some(run) = finished_to_record {
            self.persist(&run, true);
        }
        Some(snapshot)
    }

    /// Idempotent fallback called when a command finishes (for example if the
    /// worker failed before emitting `Completed`).
    pub fn finish_run(
        &self,
        client_run_id: &str,
        status: TaskStatus,
        summary: Option<&str>,
        now_ms: u64,
    ) -> Option<TaskRunSnapshot> {
        let (snapshot, completed_clone) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let key = client_run_id.trim();
            let run = guard.runs.get_mut(key)?;
            if !run.status.is_active() {
                return None;
            }
            run.pending.clear();
            run.status = status;
            if let Some(text) = summary.map(str::trim).filter(|s| !s.is_empty()) {
                run.summary = text.to_string();
            }
            run.finished_at_ms = Some(now_ms);
            run.updated_at_ms = now_ms;
            let completed_clone = run.clone();
            if let Some(ref bid) = completed_clone.backend_session_id {
                guard.by_backend.remove(bid);
            }
            prune_finished(&mut guard);
            guard.version = guard.version.saturating_add(1);
            (build_snapshot(&guard), completed_clone)
        };

        self.persist(&completed_clone, true);
        Some(snapshot)
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn emit_changed(app: &AppHandle, snapshot: &TaskRunSnapshot) {
    let _ = app.emit(TASK_RUNS_CHANGED_EVENT, snapshot);
}

fn resolve_run_id(
    guard: &RegistryInner,
    explicit_client_id: Option<&str>,
    event: &PromptSessionEvent,
) -> Option<String> {
    if let Some(id) = explicit_client_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(id.to_string());
    }
    if let PromptSessionEvent::Started { client_run_id, .. } = event {
        let trimmed = client_run_id.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let backend_id = event_backend_session_id(event);
    if !backend_id.is_empty() {
        if let Some(mapped) = guard.by_backend.get(backend_id) {
            return Some(mapped.clone());
        }
    }
    None
}

fn event_backend_session_id(event: &PromptSessionEvent) -> &str {
    match event {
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
        | PromptSessionEvent::ProviderSwitched { session_id, .. } => session_id.as_str(),
    }
}

fn merge_tool_step(steps: &mut Vec<ToolStep>, incoming: &ToolStep) {
    if !incoming.id.is_empty() {
        if let Some(existing) = steps.iter_mut().find(|s| s.id == incoming.id) {
            if !incoming.kind.is_empty() {
                existing.kind = incoming.kind.clone();
            }
            if !incoming.name.is_empty() {
                existing.name = incoming.name.clone();
            }
            if !incoming.status.is_empty() {
                existing.status = incoming.status.clone();
            }
            if !incoming.title.is_empty() {
                existing.title = incoming.title.clone();
            }
            if !incoming.path.is_empty() {
                existing.path = incoming.path.clone();
            }
            if !incoming.command.is_empty() {
                existing.command = incoming.command.clone();
            }
            if !incoming.query.is_empty() {
                existing.query = incoming.query.clone();
            }
            if incoming.line_start.is_some() {
                existing.line_start = incoming.line_start;
            }
            if incoming.line_end.is_some() {
                existing.line_end = incoming.line_end;
            }
            if incoming.additions > 0 {
                existing.additions = incoming.additions;
            }
            if incoming.deletions > 0 {
                existing.deletions = incoming.deletions;
            }
            if !incoming.added_lines.is_empty() {
                existing.added_lines = incoming.added_lines.clone();
            }
            if !incoming.deleted_lines.is_empty() {
                existing.deleted_lines = incoming.deleted_lines.clone();
            }
            if !incoming.output.is_empty() {
                existing.output = incoming.output.clone();
            }
            if incoming.exit_code.is_some() {
                existing.exit_code = incoming.exit_code;
            }
            return;
        }
    }
    steps.push(incoming.clone());
    if steps.len() > MAX_STEPS_PER_RUN {
        let drop_count = steps.len() - MAX_STEPS_PER_RUN;
        steps.drain(0..drop_count);
    }
}

fn derive_artifacts(steps: &[ToolStep]) -> Vec<TaskArtifact> {
    let mut order: Vec<String> = Vec::new();
    let mut by_path: HashMap<String, (u64, u64)> = HashMap::new();
    for step in steps {
        if step.kind != "write" && step.kind != "edit" {
            continue;
        }
        let path = step.path.trim();
        if path.is_empty() {
            continue;
        }
        let entry = by_path.entry(path.to_string()).or_insert_with(|| {
            order.push(path.to_string());
            (0, 0)
        });
        entry.0 = entry.0.saturating_add(step.additions);
        entry.1 = entry.1.saturating_add(step.deletions);
    }
    order
        .into_iter()
        .filter_map(|path| {
            by_path
                .remove(&path)
                .map(|(additions, deletions)| TaskArtifact {
                    path,
                    additions,
                    deletions,
                })
        })
        .collect()
}

fn prune_finished(guard: &mut RegistryInner) {
    let mut finished: Vec<(String, u64)> = guard
        .runs
        .iter()
        .filter(|(_, run)| !run.status.is_active())
        .map(|(id, run)| (id.clone(), run.finished_at_ms.unwrap_or(run.updated_at_ms)))
        .collect();
    if finished.len() <= MAX_FINISHED_RUNS {
        return;
    }
    finished.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (id, _) in finished.into_iter().skip(MAX_FINISHED_RUNS) {
        if let Some(removed) = guard.runs.remove(&id) {
            if let Some(bid) = removed.backend_session_id {
                guard.by_backend.remove(&bid);
            }
        }
    }
}

fn build_snapshot(guard: &RegistryInner) -> TaskRunSnapshot {
    let mut runs: Vec<TaskRun> = guard.runs.values().cloned().collect();
    runs.sort_by(|a, b| {
        b.status
            .is_active()
            .cmp(&a.status.is_active())
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    TaskRunSnapshot {
        version: guard.version,
        runs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_prompt::PlanStepState;

    #[derive(Default)]
    struct RecordingStore {
        finished: Mutex<Vec<String>>,
    }

    impl TaskRunStore for RecordingStore {
        fn record_finished(&self, run: &TaskRun) {
            self.finished.lock().unwrap().push(run.id.clone());
        }
    }

    fn make_step(id: &str, kind: &str, status: &str, path: &str, add: u64, del: u64) -> ToolStep {
        ToolStep {
            id: id.into(),
            kind: kind.into(),
            name: "Edit".into(),
            status: status.into(),
            title: String::new(),
            path: path.into(),
            command: String::new(),
            query: String::new(),
            line_start: None,
            line_end: None,
            additions: add,
            deletions: del,
            added_lines: Vec::new(),
            deleted_lines: Vec::new(),
            output: String::new(),
            exit_code: None,
        }
    }

    #[test]
    fn lifecycle_reduction_tracks_plan_steps_artifacts_approvals_and_version() {
        let store = Arc::new(RecordingStore::default());
        let reg = TaskRunRegistry::with_store(store.clone());

        let s1 = reg.begin_run(
            TaskRunStart {
                id: "chat-1".into(),
                owner: "ask".into(),
                runtime: "claude-code".into(),
                cwd: "/tmp/demo".into(),
                workspace_name: Some("demo".into()),
                source: TaskSource::Chat,
            },
            100,
        );
        assert_eq!(s1.version, 1);
        assert_eq!(s1.runs.len(), 1);
        assert_eq!(s1.runs[0].status, TaskStatus::Running);

        let s2 = reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::Started {
                    session_id: "ps-1".into(),
                    runtime: "claude-code".into(),
                    cwd: "/tmp/demo".into(),
                    command: "claude".into(),
                    client_run_id: "chat-1".into(),
                },
                110,
            )
            .unwrap();
        assert_eq!(s2.version, 2);
        assert_eq!(s2.runs[0].backend_session_id.as_deref(), Some("ps-1"));

        // Delta and Thinking must not bump version or emit snapshots.
        assert!(reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::Delta {
                    session_id: "ps-1".into(),
                    text: "hi".into(),
                },
                115,
            )
            .is_none());
        assert!(reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::Thinking {
                    session_id: "ps-1".into(),
                    text: "hmm".into(),
                },
                116,
            )
            .is_none());
        assert_eq!(reg.snapshot().version, 2);

        // Plan
        let s3 = reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::Plan {
                    session_id: "ps-1".into(),
                    items: vec![
                        PlanStep {
                            text: "Inspect".into(),
                            state: PlanStepState::Done,
                        },
                        PlanStep {
                            text: "Patch".into(),
                            state: PlanStepState::Doing,
                        },
                    ],
                },
                120,
            )
            .unwrap();
        assert_eq!(s3.version, 3);
        assert_eq!(s3.runs[0].plan.len(), 2);

        // Tool start + done merge into one step and aggregate artifacts.
        let s4 = reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::Tool {
                    session_id: "ps-1".into(),
                    step: Box::new(make_step("t1", "edit", "running", "src/a.rs", 0, 0)),
                },
                130,
            )
            .unwrap();
        assert_eq!(s4.version, 4);
        assert_eq!(s4.runs[0].steps.len(), 1);
        assert_eq!(s4.runs[0].steps[0].status, "running");

        let s5 = reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::Tool {
                    session_id: "ps-1".into(),
                    step: Box::new(make_step("t1", "", "done", "", 12, 3)),
                },
                140,
            )
            .unwrap();
        assert_eq!(s5.version, 5);
        assert_eq!(s5.runs[0].steps.len(), 1);
        assert_eq!(s5.runs[0].steps[0].status, "done");
        assert_eq!(s5.runs[0].steps[0].path, "src/a.rs");
        assert_eq!(s5.runs[0].artifacts.len(), 1);
        assert_eq!(s5.runs[0].artifacts[0].additions, 12);
        assert_eq!(s5.runs[0].artifacts[0].deletions, 3);

        // PermissionRequest -> WaitingApproval -> PermissionResolved -> Running
        let s6 = reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::PermissionRequest {
                    session_id: "ps-1".into(),
                    request_id: "req-1".into(),
                    tool_name: "Bash".into(),
                    detail: "cargo test".into(),
                    input_json: "{}".into(),
                    input_mode: "choice".into(),
                    suggestions_json: None,
                },
                150,
            )
            .unwrap();
        assert_eq!(s6.version, 6);
        assert_eq!(s6.runs[0].status, TaskStatus::WaitingApproval);
        assert_eq!(s6.runs[0].pending.len(), 1);

        // Resolving via backend session_id alone (no explicit client_run_id) works.
        let s7 = reg
            .apply_event(
                None,
                &PromptSessionEvent::PermissionResolved {
                    session_id: "ps-1".into(),
                    request_id: "req-1".into(),
                    allowed: true,
                },
                160,
            )
            .unwrap();
        assert_eq!(s7.version, 7);
        assert_eq!(s7.runs[0].status, TaskStatus::Running);
        assert!(s7.runs[0].pending.is_empty());

        // Completed
        let s8 = reg
            .apply_event(
                Some("chat-1"),
                &PromptSessionEvent::Completed {
                    session_id: "ps-1".into(),
                    status: PromptSessionStatus::Succeeded,
                    exit_code: Some(0),
                    summary: "All tests passed".into(),
                    timeout: None,
                },
                170,
            )
            .unwrap();
        assert_eq!(s8.version, 8);
        assert_eq!(s8.runs[0].status, TaskStatus::Succeeded);
        assert_eq!(s8.runs[0].summary, "All tests passed");
        assert_eq!(s8.runs[0].finished_at_ms, Some(170));
        assert_eq!(*store.finished.lock().unwrap(), vec!["chat-1".to_string()]);

        // Idempotent finish_run after Completed returns None.
        assert!(reg
            .finish_run("chat-1", TaskStatus::Failed, None, 180)
            .is_none());
    }

    #[test]
    fn retention_keeps_all_active_and_at_most_twenty_finished() {
        let store = Arc::new(RecordingStore::default());
        let reg = TaskRunRegistry::with_store(store.clone());

        for i in 0..25u64 {
            let id = format!("done-{i:02}");
            reg.begin_run(
                TaskRunStart {
                    id: id.clone(),
                    owner: "ask".into(),
                    runtime: "codex".into(),
                    cwd: String::new(),
                    workspace_name: None,
                    source: TaskSource::Chat,
                },
                1000 + i * 10,
            );
            reg.finish_run(&id, TaskStatus::Succeeded, None, 2000 + i * 10);
        }

        for active_id in ["active-1", "knowledge:wiki:1"] {
            reg.begin_run(
                TaskRunStart {
                    id: active_id.into(),
                    owner: "ask".into(),
                    runtime: "doctor".into(),
                    cwd: String::new(),
                    workspace_name: None,
                    source: TaskSource::Schedule,
                },
                5000,
            );
        }

        let snap = reg.snapshot();
        let active: Vec<&TaskRun> = snap.runs.iter().filter(|r| r.status.is_active()).collect();
        let finished: Vec<&TaskRun> = snap.runs.iter().filter(|r| !r.status.is_active()).collect();
        assert_eq!(active.len(), 2);
        assert_eq!(finished.len(), MAX_FINISHED_RUNS);
        assert_eq!(snap.runs.len(), 22);
        assert!(snap.runs.iter().any(|r| r.id == "done-24"));
        assert!(!snap.runs.iter().any(|r| r.id == "done-00"));
        assert_eq!(
            snap.runs
                .iter()
                .find(|r| r.id == "knowledge:wiki:1")
                .unwrap()
                .kind,
            TaskRunKind::Knowledge
        );
        assert_eq!(store.finished.lock().unwrap().len(), 25);
    }
}
