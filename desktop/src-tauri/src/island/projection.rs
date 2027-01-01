//! Structured Island view-model projection from `TaskRunRegistry`.
//!
//! Replaces the legacy Ask-window JSON-in-`detail` channel so the Island is
//! driven directly by backend task truth and remains accurate even when the
//! Ask window is closed.

use agent_doctor_prompt::PlanStep;
use serde::{Deserialize, Serialize};

use crate::island::IslandPending;
use crate::task_runs::{PendingApproval, TaskRun, TaskRunKind, TaskStatus};

pub const ISLAND_MAX_ROWS: usize = 20;
pub const ISLAND_LINGER_MS: u64 = 6_000;
const PREVIEW_MAX_CHARS: usize = 42;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandRowView {
    pub id: String,
    pub agent: String,
    pub badge: String,
    pub runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub preview: String,
    pub sent: String,
    pub spoken: String,
    pub at: u64,
    pub current: bool,
    pub needs_you: bool,
    pub working: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Vec<PlanStep>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandProactiveProposal {
    pub proposal_id: String,
    pub title: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_value: Option<String>,
    pub permission: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_note: Option<String>,
    #[serde(default)]
    pub has_draft: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandProactivePlan {
    pub plan_id: String,
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub proposals: Vec<IslandProactiveProposal>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IslandProjectedState {
    pub active: bool,
    pub lingering: bool,
    pub title: String,
    pub tone: String,
    pub pending: Option<IslandPending>,
    pub rows: Vec<IslandRowView>,
    pub proactive_plan: Option<IslandProactivePlan>,
}

pub fn agent_meta(runtime: &str) -> (&'static str, &'static str) {
    match runtime {
        "claude-code" => ("Claude Code", "Claude"),
        "codex" => ("Codex", "Codex"),
        "hermes" => ("Hermes", "Hermes"),
        "openclaw" => ("OpenClaw", "OpenClaw"),
        "deepseek-harness" => ("DeepSeek", "DeepSeek"),
        "doctor" => ("Agent Doctor", "Doctor"),
        "node-pool" => ("Node Pool", "Pool"),
        "pi" => ("Pi", "Pi"),
        _ => ("Agent", "Agent"),
    }
}

fn agent_labels(runtime: &str) -> (String, String) {
    let (name, badge) = agent_meta(runtime);
    if name == "Agent" && !runtime.trim().is_empty() {
        let trimmed = runtime.trim().to_string();
        (trimmed.clone(), trimmed)
    } else {
        (name.to_string(), badge.to_string())
    }
}

fn clip_preview(text: &str, max: usize) -> String {
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let flat = first.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return String::new();
    }
    if flat.chars().count() <= max {
        flat
    } else {
        let clipped: String = flat.chars().take(max).collect();
        format!("{clipped}…")
    }
}

fn pending_kind(mode: &str) -> &'static str {
    match mode {
        "line" => "line",
        "secret" => "secret",
        "options" => "options",
        _ => "choice",
    }
}

pub fn project_pending(approval: &PendingApproval) -> IslandPending {
    IslandPending {
        kind: pending_kind(&approval.input_mode).to_string(),
        request_id: approval.request_id.clone(),
        session_id: approval.session_id.clone(),
        title: String::new(),
        detail: approval.detail.clone(),
        input_json: approval.input_json.clone(),
        tool: approval.tool_name.clone(),
    }
}

fn row_rank(row: &IslandRowView) -> u8 {
    if row.needs_you {
        2
    } else if row.working {
        1
    } else {
        0
    }
}

/// Project structured island rows, pending approval, and bar status directly
/// from `TaskRunRegistry` runs plus optional Ask-window UI signals.
pub fn project_island_from_runs(
    runs: &[TaskRun],
    active_session_id: Option<&str>,
    proactive_plan: Option<&IslandProactivePlan>,
    proactive_title: &str,
    now_ms: u64,
) -> IslandProjectedState {
    let mut rows: Vec<IslandRowView> = runs
        .iter()
        .filter(|run| run.kind == TaskRunKind::Chat)
        .map(|run| {
            let (agent, badge) = agent_labels(&run.runtime);
            let project = run
                .workspace_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let sent = run
                .prompt_preview
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let spoken = if !run.summary.trim().is_empty() {
                run.summary.trim().to_string()
            } else {
                run.detail.trim().to_string()
            };
            let preview_src = if !spoken.is_empty() {
                spoken.as_str()
            } else if !sent.is_empty() {
                sent.as_str()
            } else if let Some(ref p) = project {
                p.as_str()
            } else {
                agent.as_str()
            };
            let preview = clip_preview(preview_src, PREVIEW_MAX_CHARS);
            let needs_you = run.status == TaskStatus::WaitingApproval;
            let working = run.status == TaskStatus::Running;
            IslandRowView {
                id: run.id.clone(),
                agent,
                badge,
                runtime: run.runtime.clone(),
                project,
                preview,
                sent,
                spoken,
                at: run.updated_at_ms,
                current: active_session_id == Some(run.id.as_str()),
                needs_you,
                working,
                plan: if run.plan.is_empty() {
                    None
                } else {
                    Some(run.plan.clone())
                },
            }
        })
        .collect();

    rows.sort_by(|a, b| row_rank(b).cmp(&row_rank(a)).then_with(|| b.at.cmp(&a.at)));
    rows.truncate(ISLAND_MAX_ROWS);

    let pending = runs
        .iter()
        .find(|run| run.status == TaskStatus::WaitingApproval && !run.pending.is_empty())
        .and_then(|run| run.pending.first())
        .map(project_pending);

    let active = runs.iter().any(|run| run.status.is_active());

    let recent_terminal = if active {
        None
    } else {
        runs.iter()
            .filter(|run| {
                matches!(
                    run.status,
                    TaskStatus::Succeeded
                        | TaskStatus::Failed
                        | TaskStatus::Cancelled
                        | TaskStatus::TimedOut
                )
            })
            .filter(|run| {
                let at = run.finished_at_ms.unwrap_or(run.updated_at_ms);
                at > 0 && now_ms.saturating_sub(at) <= ISLAND_LINGER_MS
            })
            .max_by_key(|run| run.finished_at_ms.unwrap_or(run.updated_at_ms))
    };

    let lingering = recent_terminal.is_some();
    let has_proactive = !active
        && pending.is_none()
        && proactive_plan.is_some_and(|plan| !plan.proposals.is_empty());

    let (tone, title) = if pending.is_some() {
        ("waiting".to_string(), String::new())
    } else if active {
        ("working".to_string(), String::new())
    } else if let Some(done) = recent_terminal {
        let tone = match done.status {
            TaskStatus::Succeeded => "done",
            TaskStatus::Cancelled => "stopped",
            _ => "failed",
        };
        (tone.to_string(), String::new())
    } else if has_proactive {
        ("waiting".to_string(), proactive_title.trim().to_string())
    } else {
        (String::new(), String::new())
    };

    let projected_plan = if has_proactive {
        proactive_plan.cloned()
    } else {
        None
    };

    IslandProjectedState {
        active,
        lingering,
        title,
        tone,
        pending,
        rows,
        proactive_plan: projected_plan,
    }
}

pub(super) fn apply_projected_to_snapshot(
    snapshot: &mut crate::island::Snapshot,
    runs: &[TaskRun],
    now_ms: u64,
) {
    let proj = project_island_from_runs(
        runs,
        snapshot.active_session_id.as_deref(),
        snapshot.proactive_plan.as_ref(),
        &snapshot.proactive_title,
        now_ms,
    );
    snapshot.active = proj.active;
    snapshot.lingering = proj.lingering;
    snapshot.pending = proj.pending;
    snapshot.rows_view = proj.rows;
    snapshot.rows =
        (snapshot.rows_view.len() + usize::from(proj.proactive_plan.is_some())).max(1) as u32;
    snapshot.tone = proj.tone;
    snapshot.title = proj.title;
    snapshot.detail.clear();
}

pub(super) fn view_for(
    chrome: crate::island::Chrome,
    snapshot: &crate::island::Snapshot,
    computer_hud: bool,
) -> crate::island::IslandView {
    let shown = chrome != crate::island::Chrome::Hidden;
    crate::island::IslandView {
        shown,
        expanded: chrome == crate::island::Chrome::Peek,
        title: snapshot.title.clone(),
        detail: snapshot.detail.clone(),
        rows: if shown {
            snapshot.rows_view.clone()
        } else {
            Vec::new()
        },
        proactive_plan: if shown && !snapshot.active && snapshot.pending.is_none() {
            snapshot.proactive_plan.clone()
        } else {
            None
        },
        attention: snapshot.pending.is_some(),
        pending: if shown {
            snapshot.pending.clone()
        } else {
            None
        },
        tone: snapshot.tone.clone(),
        computer_hud: shown && computer_hud,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_runs::TaskSource;

    fn make_run(id: &str, status: TaskStatus, at: u64) -> TaskRun {
        TaskRun {
            id: id.to_string(),
            backend_session_id: None,
            owner: "ask".to_string(),
            kind: TaskRunKind::Chat,
            runtime: "claude-code".to_string(),
            cwd: "/tmp/app".to_string(),
            workspace_name: Some("agent-doctor".to_string()),
            source: TaskSource::Chat,
            status,
            phase: "running".to_string(),
            detail: "Working on refactor".to_string(),
            plan: Vec::new(),
            steps: Vec::new(),
            artifacts: Vec::new(),
            pending: Vec::new(),
            summary: String::new(),
            prompt_preview: Some("Refactor island".to_string()),
            usage: None,
            usage_context_events: 0,
            working_memory: None,
            turn_id: None,
            started_at_ms: at.saturating_sub(100),
            updated_at_ms: at,
            finished_at_ms: if status.is_active() { None } else { Some(at) },
        }
    }

    #[test]
    fn projects_rows_sorted_by_needs_you_then_working_then_recency() {
        let idle = make_run("idle-1", TaskStatus::Succeeded, 900);
        let running = make_run("run-1", TaskStatus::Running, 800);
        let mut waiting = make_run("wait-1", TaskStatus::WaitingApproval, 700);
        waiting.pending.push(PendingApproval {
            session_id: "sess-w".to_string(),
            request_id: "req-1".to_string(),
            tool_name: "Edit".to_string(),
            detail: "Edit lib.rs".to_string(),
            input_json: "{}".to_string(),
            input_mode: "choice".to_string(),
            suggestions_json: None,
        });

        let projected =
            project_island_from_runs(&[idle, running, waiting], Some("idle-1"), None, "", 1000);
        assert!(projected.active);
        assert_eq!(
            projected.tone,
            "working".to_string().replace("working", "waiting")
        );
        assert!(projected.pending.is_some());
        assert_eq!(projected.rows.len(), 3);
        assert_eq!(projected.rows[0].id, "wait-1");
        assert!(projected.rows[0].needs_you);
        assert_eq!(projected.rows[1].id, "run-1");
        assert!(projected.rows[1].working);
        assert_eq!(projected.rows[2].id, "idle-1");
        assert!(projected.rows[2].current);
        assert_eq!(projected.rows[2].project.as_deref(), Some("agent-doctor"));
    }

    #[test]
    fn proactive_plan_shows_only_when_idle_and_lingering_triggers_on_recent_done() {
        let plan = IslandProactivePlan {
            plan_id: "plan-1".to_string(),
            date: "2026-12-31".to_string(),
            project_name: Some("agent-doctor".to_string()),
            proposals: vec![IslandProactiveProposal {
                proposal_id: "p1".to_string(),
                title: "Add tests".to_string(),
                reason: "Coverage".to_string(),
                category: None,
                expected_value: None,
                permission: "readonly".to_string(),
                risk_level: None,
                risk_note: None,
                has_draft: false,
            }],
        };

        let idle_proj = project_island_from_runs(&[], None, Some(&plan), "有 1 条今日建议", 50_000);
        assert!(!idle_proj.active);
        assert_eq!(idle_proj.tone, "waiting");
        assert_eq!(idle_proj.title, "有 1 条今日建议");
        assert_eq!(
            idle_proj
                .proactive_plan
                .as_ref()
                .map(|p| p.plan_id.as_str()),
            Some("plan-1")
        );

        let running = make_run("r1", TaskStatus::Running, 50_000);
        let busy_proj =
            project_island_from_runs(&[running], None, Some(&plan), "有 1 条今日建议", 50_000);
        assert!(busy_proj.active);
        assert_eq!(busy_proj.tone, "working");
        assert!(busy_proj.proactive_plan.is_none());

        let done = make_run("r2", TaskStatus::Succeeded, 48_000);
        let linger_proj =
            project_island_from_runs(&[done], None, Some(&plan), "有 1 条今日建议", 50_000);
        assert!(!linger_proj.active);
        assert!(linger_proj.lingering);
        assert_eq!(linger_proj.tone, "done");
    }
}
