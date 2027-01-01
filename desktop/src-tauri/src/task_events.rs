//! Unified task event reducer beside `TaskRunRegistry`.
//!
//! Produces deduplicated, stable-ID facts (`completed`, `failed`,
//! `waiting_approval`, `interrupted`) capped at `MAX_TASK_EVENTS` so the
//! island, desktop notifications, and home task strip all subscribe to one
//! authoritative event stream.

use std::collections::{HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::task_runs::{PendingApproval, TaskRun, TaskStatus};

/// Maximum number of recent task events retained in snapshots.
pub const MAX_TASK_EVENTS: usize = 32;
/// Bounded dedup history so evicted events still avoid duplicate re-emission.
const MAX_SEEN_IDS: usize = 256;
const SUMMARY_CHARS: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEventKind {
    Completed,
    Failed,
    WaitingApproval,
    Interrupted,
}

impl TaskEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::WaitingApproval => "waiting_approval",
            Self::Interrupted => "interrupted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskEvent {
    pub id: String,
    pub kind: TaskEventKind,
    pub run_id: String,
    pub runtime: String,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub at_ms: u64,
}

#[derive(Debug, Default)]
pub struct TaskEventLog {
    events: VecDeque<TaskEvent>,
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
}

fn compact_summary(raw: &str) -> String {
    let first = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let flat = first.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= SUMMARY_CHARS {
        flat
    } else {
        let clipped: String = flat.chars().take(SUMMARY_CHARS.saturating_sub(1)).collect();
        format!("{clipped}…")
    }
}

fn pick_run_summary(run: &TaskRun) -> String {
    for candidate in [
        run.summary.as_str(),
        run.detail.as_str(),
        run.prompt_preview.as_deref().unwrap_or(""),
    ] {
        let text = compact_summary(candidate);
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

fn clean_workspace(run: &TaskRun) -> Option<String> {
    run.workspace_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl TaskEventLog {
    pub fn record(&mut self, event: TaskEvent) -> bool {
        if self.seen.contains(&event.id) {
            return false;
        }
        self.seen.insert(event.id.clone());
        self.seen_order.push_back(event.id.clone());
        while self.seen_order.len() > MAX_SEEN_IDS {
            if let Some(oldest) = self.seen_order.pop_front() {
                self.seen.remove(&oldest);
            }
        }
        self.events.push_front(event);
        while self.events.len() > MAX_TASK_EVENTS {
            self.events.pop_back();
        }
        true
    }

    pub fn record_completed(&mut self, run: &TaskRun, at_ms: u64) -> bool {
        let kind = match run.status {
            TaskStatus::Succeeded => TaskEventKind::Completed,
            TaskStatus::Failed | TaskStatus::TimedOut => TaskEventKind::Failed,
            _ => return false,
        };
        let stamp = run.finished_at_ms.unwrap_or(at_ms);
        let id = format!("{}:{}:{}", kind.as_str(), run.id, stamp);
        self.record(TaskEvent {
            id,
            kind,
            run_id: run.id.clone(),
            runtime: run.runtime.clone(),
            status: run.status,
            workspace_name: clean_workspace(run),
            summary: pick_run_summary(run),
            request_id: None,
            at_ms: stamp,
        })
    }

    pub fn record_waiting_approval(
        &mut self,
        run: &TaskRun,
        approval: &PendingApproval,
        at_ms: u64,
    ) -> bool {
        let req_id = approval.request_id.trim();
        if req_id.is_empty() {
            return false;
        }
        let id = format!("waiting_approval:{}:{}", run.id, req_id);
        let summary = {
            let detail = compact_summary(&approval.detail);
            if !detail.is_empty() {
                detail
            } else {
                compact_summary(&approval.tool_name)
            }
        };
        self.record(TaskEvent {
            id,
            kind: TaskEventKind::WaitingApproval,
            run_id: run.id.clone(),
            runtime: run.runtime.clone(),
            status: TaskStatus::WaitingApproval,
            workspace_name: clean_workspace(run),
            summary,
            request_id: Some(req_id.to_string()),
            at_ms,
        })
    }

    pub fn record_interrupted(&mut self, run: &TaskRun, at_ms: u64) -> bool {
        if run.status != TaskStatus::Interrupted {
            return false;
        }
        let stamp = run.finished_at_ms.unwrap_or(if run.updated_at_ms > 0 {
            run.updated_at_ms
        } else {
            at_ms
        });
        let id = format!("interrupted:{}:{}", run.id, stamp);
        self.record(TaskEvent {
            id,
            kind: TaskEventKind::Interrupted,
            run_id: run.id.clone(),
            runtime: run.runtime.clone(),
            status: TaskStatus::Interrupted,
            workspace_name: clean_workspace(run),
            summary: pick_run_summary(run),
            request_id: None,
            at_ms: stamp,
        })
    }

    pub fn snapshot(&self) -> Vec<TaskEvent> {
        self.events.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_runs::{TaskRunKind, TaskSource};

    fn sample_run(id: &str, status: TaskStatus) -> TaskRun {
        TaskRun {
            id: id.to_string(),
            backend_session_id: None,
            owner: "ask".to_string(),
            kind: TaskRunKind::Chat,
            runtime: "claude-code".to_string(),
            cwd: "/tmp/proj".to_string(),
            workspace_name: Some("agent-doctor".to_string()),
            source: TaskSource::Chat,
            status,
            phase: "done".to_string(),
            detail: "Fixed the bug".to_string(),
            plan: Vec::new(),
            steps: Vec::new(),
            artifacts: Vec::new(),
            pending: Vec::new(),
            summary: "Fixed login styling
Second line"
                .to_string(),
            prompt_preview: Some("Fix login".to_string()),
            usage: None,
            usage_context_events: 0,
            working_memory: None,
            turn_id: None,
            started_at_ms: 100,
            updated_at_ms: 200,
            finished_at_ms: Some(200),
        }
    }

    #[test]
    fn records_and_deduplicates_completed_failed_approval_interrupted() {
        let mut log = TaskEventLog::default();
        let done = sample_run("r1", TaskStatus::Succeeded);
        assert!(log.record_completed(&done, 200));
        assert!(
            !log.record_completed(&done, 200),
            "duplicate stable id ignored"
        );

        let failed = sample_run("r2", TaskStatus::TimedOut);
        assert!(log.record_completed(&failed, 300));

        let cancelled = sample_run("r3", TaskStatus::Cancelled);
        assert!(!log.record_completed(&cancelled, 400));

        let waiting = sample_run("r4", TaskStatus::WaitingApproval);
        let approval = PendingApproval {
            session_id: "s4".to_string(),
            request_id: "req-1".to_string(),
            tool_name: "Bash".to_string(),
            detail: "Run cargo test".to_string(),
            input_json: "{}".to_string(),
            input_mode: "choice".to_string(),
            suggestions_json: None,
        };
        assert!(log.record_waiting_approval(&waiting, &approval, 500));
        assert!(!log.record_waiting_approval(&waiting, &approval, 501));

        let interrupted = sample_run("r5", TaskStatus::Interrupted);
        assert!(log.record_interrupted(&interrupted, 600));
        assert!(!log.record_interrupted(&interrupted, 600));

        let snap = log.snapshot();
        assert_eq!(snap.len(), 4);
        assert_eq!(snap[0].kind, TaskEventKind::Interrupted);
        assert_eq!(snap[1].kind, TaskEventKind::WaitingApproval);
        assert_eq!(snap[1].request_id.as_deref(), Some("req-1"));
        assert_eq!(snap[2].kind, TaskEventKind::Failed);
        assert_eq!(snap[2].status, TaskStatus::TimedOut);
        assert_eq!(snap[3].kind, TaskEventKind::Completed);
        assert_eq!(snap[3].summary, "Fixed login styling");
    }

    #[test]
    fn caps_events_at_max_task_events() {
        let mut log = TaskEventLog::default();
        for i in 0..(MAX_TASK_EVENTS + 10) {
            let mut run = sample_run(&format!("run-{i}"), TaskStatus::Succeeded);
            run.finished_at_ms = Some(1000 + i as u64);
            assert!(log.record_completed(&run, 1000 + i as u64));
        }
        let snap = log.snapshot();
        assert_eq!(snap.len(), MAX_TASK_EVENTS);
        assert_eq!(snap[0].run_id, format!("run-{}", MAX_TASK_EVENTS + 9));
        assert_eq!(snap[MAX_TASK_EVENTS - 1].run_id, "run-10");
    }
}
