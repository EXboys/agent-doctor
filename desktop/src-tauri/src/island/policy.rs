//! Which request the card shows, when it folds, and what wakes the idle chip.

use std::collections::HashSet;

use super::*;
use crate::task_runs::{TaskRun, TaskStatus};

/// How long a new suggestion or interrupted task keeps the idle chip up.
const NOTICE_MS: u64 = 60_000;

/// A question that needs the card wins over Allow/Deny, which only marks the
/// chip. The question already on screen stays while it is still open.
pub(super) fn pick_pending(runs: &[TaskRun], shown: Option<&str>) -> Option<IslandPending> {
    let mut all = runs
        .iter()
        .filter(|run| run.status == TaskStatus::WaitingApproval)
        .flat_map(|run| run.pending.iter())
        .map(project_pending)
        .peekable();
    let first = all.peek()?.clone();
    let mut question = None;
    for item in all.filter(|item| pending_opens_card(Some(item))) {
        if shown == Some(item.request_id.as_str()) {
            return Some(item);
        }
        question.get_or_insert(item);
    }
    Some(question.unwrap_or(first))
}

pub(super) fn fold_card(inner: &mut Inner) {
    inner.hovering = false;
    inner.opened = false;
    inner.reading = false;
    inner.folded = true;
}

/// The screenshot is gone. Fold unless a question is waiting behind it.
pub(super) fn fold_after_shot(inner: &mut Inner) {
    if pending_opens_card(inner.snapshot.pending.as_ref()) {
        inner.folded = false;
    } else {
        fold_card(inner);
    }
}

#[derive(Default)]
pub(super) struct Notices {
    seen: HashSet<String>,
    until: u64,
    opened: bool,
}

impl Notices {
    /// Each notice wakes the chip once, for a limited time or until the
    /// person has opened the card and closed it again.
    pub(super) fn awake(&mut self, keys: Vec<String>, opened: bool, now: u64) -> bool {
        let mut fresh = false;
        for key in &keys {
            fresh |= self.seen.insert(key.clone());
        }
        if fresh {
            self.until = now + NOTICE_MS;
        } else if keys.is_empty() || (self.opened && !opened) {
            self.until = 0;
        }
        self.opened = opened;
        now < self.until
    }
}

fn notice_keys(snapshot: &Snapshot, runs: &[TaskRun], now: u64) -> Vec<String> {
    let mut keys: Vec<String> = runs
        .iter()
        .filter(|run| run.status == TaskStatus::Interrupted)
        .filter(|run| now.saturating_sub(run.updated_at_ms) <= NOTICE_MS)
        .map(|run| format!("run:{}", run.id))
        .collect();
    if let Some(plan) = snapshot.proactive_plan.as_ref() {
        keys.extend(
            plan.proposals
                .iter()
                .map(|p| format!("plan:{}:{}", plan.plan_id, p.proposal_id)),
        );
    }
    keys
}

pub(super) fn notice_awake(app: &AppHandle, inner: &Inner, runs: &[TaskRun]) -> bool {
    static NOTICES: Mutex<Option<Notices>> = Mutex::new(None);
    let now = crate::task_runs::now_ms();
    let mut slot = NOTICES.lock().unwrap_or_else(|e| e.into_inner());
    let notices = slot.get_or_insert_with(Notices::default);
    let before = notices.until;
    let awake = notices.awake(
        notice_keys(&inner.snapshot, runs, now),
        inner.opened || inner.hovering,
        now,
    );
    if awake && notices.until != before {
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(NOTICE_MS + 200));
            schedule_apply(&app);
        });
    }
    awake
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_runs::{PendingApproval, TaskRunKind, TaskSource};

    fn run(id: &str, status: TaskStatus, asks: &[(&str, &str)]) -> TaskRun {
        TaskRun {
            id: id.into(),
            backend_session_id: None,
            owner: "ask".into(),
            kind: TaskRunKind::Chat,
            runtime: "codex".into(),
            cwd: String::new(),
            workspace_name: None,
            source: TaskSource::Chat,
            status,
            phase: String::new(),
            detail: String::new(),
            plan: Vec::new(),
            steps: Vec::new(),
            artifacts: Vec::new(),
            pending: asks
                .iter()
                .map(|(req, mode)| PendingApproval {
                    session_id: id.into(),
                    request_id: (*req).into(),
                    tool_name: "tool".into(),
                    detail: String::new(),
                    input_json: "{}".into(),
                    input_mode: (*mode).into(),
                    suggestions_json: None,
                })
                .collect(),
            summary: String::new(),
            prompt_preview: None,
            usage: None,
            usage_context_events: 0,
            working_memory: None,
            turn_id: None,
            started_at_ms: 0,
            updated_at_ms: 1_000,
            finished_at_ms: None,
        }
    }

    fn picked(runs: &[TaskRun], shown: Option<&str>) -> String {
        pick_pending(runs, shown).unwrap().request_id
    }

    #[test]
    fn questions_outrank_allow_deny_and_the_shown_one_stays() {
        let wait = TaskStatus::WaitingApproval;
        let confirm = run("a", wait, &[("c1", "choice")]);
        let newer = run("b", wait, &[("q2", "options")]);
        let older = run("c", wait, &[("c2", "choice"), ("q1", "line")]);
        assert_eq!(picked(std::slice::from_ref(&confirm), None), "c1");
        let runs = [confirm, newer, older];
        assert_eq!(picked(&runs, None), "q2");
        assert_eq!(picked(&runs, Some("c1")), "q2");
        assert_eq!(picked(&runs, Some("q1")), "q1");
        assert!(pick_pending(&[], None).is_none());
    }

    #[test]
    fn dropping_a_screenshot_folds_unless_a_question_waits() {
        let mut inner = Inner {
            opened: true,
            hovering: true,
            ..Inner::default()
        };
        fold_after_shot(&mut inner);
        assert!(!inner.opened && !inner.hovering && inner.folded);

        inner.opened = true;
        inner.snapshot.pending = pick_pending(
            &[run("a", TaskStatus::WaitingApproval, &[("q", "line")])],
            None,
        );
        fold_after_shot(&mut inner);
        assert!(inner.opened && !inner.folded);
    }

    #[test]
    fn a_notice_wakes_the_chip_once() {
        let keys = || vec!["k".to_string()];
        let mut n = Notices::default();
        assert!(!n.awake(Vec::new(), false, 0));
        assert!(n.awake(keys(), false, 10));
        assert!(!n.awake(keys(), false, 10 + NOTICE_MS));
        assert!(!n.awake(keys(), false, 20 + NOTICE_MS));

        let mut n = Notices::default();
        assert!(n.awake(keys(), false, 10));
        assert!(n.awake(keys(), true, 20));
        assert!(!n.awake(keys(), false, 30));
    }

    #[test]
    fn only_fresh_interruptions_count() {
        let runs = [run("a", TaskStatus::Interrupted, &[])];
        let snapshot = Snapshot::default();
        assert_eq!(notice_keys(&snapshot, &runs, 2_000).len(), 1);
        assert!(notice_keys(&snapshot, &runs, 2_000 + NOTICE_MS).is_empty());
    }
}
