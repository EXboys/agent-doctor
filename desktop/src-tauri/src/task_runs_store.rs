//! SQLite-backed task run store: keeps recent task runs across app restarts.
//!
//! The database lives next to settings.db in the Agent Doctor data directory
//! (task-runs.db). Only key state transitions are written (start, plan/step
//! changes, approvals, finish); streaming tokens never reach disk. Nothing here
//! ever restarts a task: runs that were still active when the app stopped are
//! marked interrupted on the next boot and wait for the user to continue.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection};

use crate::task_runs::{TaskRun, TaskRunStore, TaskStatus};

/// Keep at most this many rows on disk so the database cannot grow forever.
pub const MAX_STORED_RUNS: usize = 200;

const DB_FILE: &str = "task-runs.db";

pub struct SqliteTaskRunStore {
    conn: Mutex<Connection>,
}

impl SqliteTaskRunStore {
    /// Open (or create) the store at `path`.
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.busy_timeout(std::time::Duration::from_millis(3000))?;
        let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS task_runs (
                id TEXT PRIMARY KEY,
                status TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                payload_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_task_runs_updated
                ON task_runs (updated_at_ms DESC);",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Default location: the Agent Doctor data directory, next to settings.db.
    pub fn default_path() -> Option<PathBuf> {
        agent_doctor_core::settings_db_path()
            .and_then(|path| path.parent().map(|dir| dir.join(DB_FILE)))
    }

    fn write(&self, run: &TaskRun) -> rusqlite::Result<()> {
        let payload = serde_json::to_string(run)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
        let status = status_key(run.status);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO task_runs (id, status, updated_at_ms, payload_json)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
                status = excluded.status,
                updated_at_ms = excluded.updated_at_ms,
                payload_json = excluded.payload_json",
            params![run.id, status, run.updated_at_ms as i64, payload],
        )?;
        conn.execute(
            "DELETE FROM task_runs WHERE id NOT IN (
                SELECT id FROM task_runs ORDER BY updated_at_ms DESC, id ASC LIMIT ?1
            )",
            params![MAX_STORED_RUNS as i64],
        )?;
        Ok(())
    }

    fn upsert_logged(&self, run: &TaskRun) {
        if let Err(err) = self.write(run) {
            eprintln!("[task-runs] persist {} failed: {err}", run.id);
        }
    }

    #[cfg(test)]
    fn count(&self) -> usize {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row("SELECT COUNT(*) FROM task_runs", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0) as usize
    }

    #[cfg(test)]
    fn insert_raw(&self, id: &str, status: &str, updated_at_ms: i64, payload: &str) {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO task_runs (id, status, updated_at_ms, payload_json) VALUES (?1, ?2, ?3, ?4)",
            params![id, status, updated_at_ms, payload],
        )
        .unwrap();
    }
}

fn status_key(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Running => "running",
        TaskStatus::WaitingApproval => "waiting_approval",
        TaskStatus::Interrupted => "interrupted",
        TaskStatus::Succeeded => "succeeded",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "cancelled",
        TaskStatus::TimedOut => "timed_out",
    }
}

impl TaskRunStore for SqliteTaskRunStore {
    fn record_finished(&self, run: &TaskRun) {
        self.upsert_logged(run);
    }

    fn upsert(&self, run: &TaskRun) {
        self.upsert_logged(run);
    }

    fn load_recent(&self, limit: usize) -> Vec<TaskRun> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut stmt) = conn.prepare(
            "SELECT payload_json FROM task_runs ORDER BY updated_at_ms DESC, id ASC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![limit as i64], |row| row.get::<_, String>(0)) else {
            return Vec::new();
        };
        rows.filter_map(|row| row.ok())
            .filter_map(|payload| serde_json::from_str::<TaskRun>(&payload).ok())
            .collect()
    }

    fn mark_interrupted_on_boot(&self, now_ms: u64) -> usize {
        let pending: Vec<(String, String)> = {
            let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(mut stmt) = conn.prepare(
                "SELECT id, payload_json FROM task_runs
                 WHERE status IN ('running', 'waiting_approval')",
            ) else {
                return 0;
            };
            let Ok(rows) = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            }) else {
                return 0;
            };
            rows.filter_map(|row| row.ok()).collect()
        };
        let mut marked = 0;
        for (id, payload) in pending {
            let Ok(mut run) = serde_json::from_str::<TaskRun>(&payload) else {
                // Unreadable row: take it out of the active set without crashing.
                let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
                let _ = conn.execute(
                    "UPDATE task_runs SET status = 'interrupted' WHERE id = ?1",
                    params![id],
                );
                continue;
            };
            run.status = TaskStatus::Interrupted;
            run.phase = "interrupted".to_string();
            run.pending.clear();
            run.updated_at_ms = now_ms;
            run.finished_at_ms = Some(now_ms);
            if self.write(&run).is_ok() {
                marked += 1;
            }
        }
        marked
    }
}

/// Store used by the desktop app: SQLite when it opens, otherwise memory-only.
pub fn open_default_store() -> std::sync::Arc<dyn TaskRunStore> {
    let Some(path) = SqliteTaskRunStore::default_path() else {
        eprintln!("[task-runs] no data directory; task history stays in memory");
        return std::sync::Arc::new(crate::task_runs::NoopTaskRunStore);
    };
    match SqliteTaskRunStore::open(&path) {
        Ok(store) => std::sync::Arc::new(store),
        Err(err) => {
            eprintln!(
                "[task-runs] cannot open {}: {err}; task history stays in memory",
                path.display()
            );
            std::sync::Arc::new(crate::task_runs::NoopTaskRunStore)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_runs::{TaskRunKind, TaskRunRegistry, TaskRunStart, TaskSource};
    use agent_doctor_prompt::prompt_session::ToolStep;
    use agent_doctor_prompt::{PlanStep, PlanStepState, PromptSessionEvent};
    use std::sync::Arc;

    fn start(id: &str) -> TaskRunStart {
        TaskRunStart {
            id: id.into(),
            owner: "ask".into(),
            runtime: "doctor".into(),
            cwd: "/tmp/demo".into(),
            workspace_name: Some("demo".into()),
            source: TaskSource::Chat,
        }
    }

    fn step(id: &str, path: &str) -> ToolStep {
        ToolStep {
            id: id.into(),
            kind: "edit".into(),
            name: "Edit".into(),
            status: "done".into(),
            title: String::new(),
            path: path.into(),
            command: String::new(),
            query: String::new(),
            line_start: None,
            line_end: None,
            additions: 3,
            deletions: 1,
            added_lines: Vec::new(),
            deleted_lines: Vec::new(),
            output: String::new(),
            exit_code: None,
        }
    }

    #[test]
    fn restart_marks_active_runs_interrupted_and_keeps_progress() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("task-runs.db");
        {
            let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
            let reg = TaskRunRegistry::with_store(store.clone());
            reg.begin_run(start("chat-running"), 100);
            reg.set_prompt_preview("chat-running", "修复登录页的样式");
            reg.apply_event(
                Some("chat-running"),
                &PromptSessionEvent::Plan {
                    session_id: "ps-1".into(),
                    items: vec![PlanStep {
                        text: "Inspect".into(),
                        state: PlanStepState::Done,
                    }],
                },
                110,
            )
            .unwrap();
            reg.apply_event(
                Some("chat-running"),
                &PromptSessionEvent::Tool {
                    session_id: "ps-1".into(),
                    step: Box::new(step("t1", "src/login.css")),
                },
                120,
            )
            .unwrap();

            reg.begin_run(start("chat-waiting"), 130);
            reg.apply_event(
                Some("chat-waiting"),
                &PromptSessionEvent::PermissionRequest {
                    session_id: "ps-2".into(),
                    request_id: "r1".into(),
                    tool_name: "Bash".into(),
                    detail: "rm -rf build".into(),
                    input_json: "{}".into(),
                    input_mode: "choice".into(),
                    suggestions_json: None,
                },
                140,
            )
            .unwrap();

            reg.begin_run(start("chat-done"), 150);
            reg.finish_run("chat-done", TaskStatus::Succeeded, Some("ok"), 160);
            assert_eq!(store.count(), 3);
        }

        // "Restart": reopen the same database through a fresh registry.
        let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
        let reg = TaskRunRegistry::with_store(store.clone());
        let snap = reg.snapshot();
        let by_id = |id: &str| snap.runs.iter().find(|r| r.id == id).cloned().unwrap();

        let running = by_id("chat-running");
        assert_eq!(running.status, TaskStatus::Interrupted);
        assert!(!running.status.is_active());
        assert_eq!(running.phase, "interrupted");
        assert_eq!(running.plan.len(), 1);
        assert_eq!(running.steps.len(), 1);
        assert_eq!(running.artifacts.len(), 1);
        assert_eq!(running.artifacts[0].path, "src/login.css");
        assert_eq!(running.prompt_preview.as_deref(), Some("修复登录页的样式"));
        assert_eq!(running.finished_at_ms, Some(running.updated_at_ms));

        let waiting = by_id("chat-waiting");
        assert_eq!(waiting.status, TaskStatus::Interrupted);
        assert!(waiting.pending.is_empty());

        let done = by_id("chat-done");
        assert_eq!(done.status, TaskStatus::Succeeded);
        assert_eq!(done.summary, "ok");

        let json = serde_json::to_value(&running).unwrap();
        assert_eq!(json["status"], "interrupted");

        // A second boot does not touch already interrupted or finished runs.
        assert_eq!(store.mark_interrupted_on_boot(999), 0);
    }

    #[test]
    fn streaming_tokens_are_not_persisted_but_key_transitions_are() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("task-runs.db");
        let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
        let reg = TaskRunRegistry::with_store(store.clone());
        reg.begin_run(start("chat-1"), 100);
        let before = store.load_recent(10);
        assert_eq!(before.len(), 1);
        let started_updated = before[0].updated_at_ms;

        for event in [
            PromptSessionEvent::Delta {
                session_id: "ps".into(),
                text: "tok".into(),
            },
            PromptSessionEvent::Thinking {
                session_id: "ps".into(),
                text: "hmm".into(),
            },
            PromptSessionEvent::StdoutLine {
                session_id: "ps".into(),
                line: "out".into(),
            },
        ] {
            assert!(reg.apply_event(Some("chat-1"), &event, 500).is_none());
        }
        let after = store.load_recent(10);
        assert_eq!(after[0].updated_at_ms, started_updated);

        reg.apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Tool {
                session_id: "ps".into(),
                step: Box::new(step("t1", "a.rs")),
            },
            600,
        )
        .unwrap();
        let after_tool = store.load_recent(10);
        assert_eq!(after_tool[0].updated_at_ms, 600);
        assert_eq!(after_tool[0].steps.len(), 1);

        reg.finish_run("chat-1", TaskStatus::Succeeded, None, 700);
        let finished = store.load_recent(10);
        assert_eq!(finished[0].status, TaskStatus::Succeeded);
    }

    #[test]
    fn cold_start_and_corrupt_rows_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("task-runs.db");
        let store = SqliteTaskRunStore::open(&path).unwrap();
        assert!(store.load_recent(20).is_empty());
        assert_eq!(store.mark_interrupted_on_boot(1), 0);

        store.insert_raw("broken", "running", 50, "{not json");
        store.insert_raw("broken-done", "succeeded", 40, "garbage");
        let reg = TaskRunRegistry::with_store(Arc::new(SqliteTaskRunStore::open(&path).unwrap()));
        assert!(reg.snapshot().runs.is_empty());
        let reopened = SqliteTaskRunStore::open(&path).unwrap();
        assert_eq!(reopened.mark_interrupted_on_boot(2), 0);
    }

    #[test]
    fn disk_keeps_only_the_most_recent_rows() {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteTaskRunStore::open(&dir.path().join("task-runs.db")).unwrap();
        let reg = TaskRunRegistry::with_store(Arc::new(NoopForTest));
        reg.begin_run(start("template"), 1);
        let template = reg.snapshot().runs[0].clone();
        for i in 0..(MAX_STORED_RUNS + 15) {
            let mut run = template.clone();
            run.id = format!("run-{i:04}");
            run.status = TaskStatus::Succeeded;
            run.updated_at_ms = 1000 + i as u64;
            run.kind = TaskRunKind::Chat;
            store.upsert(&run);
        }
        assert_eq!(store.count(), MAX_STORED_RUNS);
        let recent = store.load_recent(MAX_STORED_RUNS);
        assert!(recent
            .iter()
            .any(|r| r.id == format!("run-{:04}", MAX_STORED_RUNS + 14)));
        assert!(!recent.iter().any(|r| r.id == "run-0000"));
    }

    #[test]
    fn prompt_preview_is_trimmed_and_bounded() {
        assert_eq!(crate::task_runs::prompt_preview("   "), None);
        let long = "字".repeat(300);
        assert_eq!(
            crate::task_runs::prompt_preview(&long)
                .unwrap()
                .chars()
                .count(),
            crate::task_runs::PROMPT_PREVIEW_CHARS
        );
    }

    #[test]
    fn original_user_prompt_survives_restart_as_preview() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("task-runs.db");
        let assembled = "Response style: answer briefly\n\n修复登录页";
        {
            let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
            let reg = TaskRunRegistry::with_store(store);
            reg.begin_run(start("chat-original"), 100);
            let selected = crate::task_runs::select_prompt_preview(
                Some("  修复登录页\n\n并运行测试  ".into()),
                assembled,
            );
            reg.set_prompt_preview("chat-original", &selected);

            let mut pool = start("pool-chat");
            pool.runtime = "node-pool".into();
            reg.begin_run(pool, 110);
            reg.set_prompt_preview("pool-chat", "在节点上运行测试");
        }
        let reg = TaskRunRegistry::with_store(Arc::new(SqliteTaskRunStore::open(&path).unwrap()));
        let runs = reg.snapshot().runs;
        let chat = runs.iter().find(|r| r.id == "chat-original").unwrap();
        assert_eq!(chat.status, TaskStatus::Interrupted);
        assert_eq!(
            chat.prompt_preview.as_deref(),
            Some("修复登录页 并运行测试")
        );
        let pool = runs.iter().find(|r| r.id == "pool-chat").unwrap();
        assert_eq!(pool.status, TaskStatus::Interrupted);
        assert_eq!(pool.kind, TaskRunKind::Chat);
        assert_eq!(pool.runtime, "node-pool");

        for missing in [None, Some(String::new()), Some("   ".into())] {
            let selected = crate::task_runs::select_prompt_preview(missing, "  legacy   prompt ");
            assert_eq!(
                crate::task_runs::prompt_preview(&selected).as_deref(),
                Some("legacy prompt")
            );
        }
        let long = crate::task_runs::select_prompt_preview(Some("字".repeat(300)), assembled);
        assert_eq!(
            crate::task_runs::prompt_preview(&long)
                .unwrap()
                .chars()
                .count(),
            crate::task_runs::PROMPT_PREVIEW_CHARS
        );
    }

    fn completed(status: agent_doctor_prompt::PromptSessionStatus) -> PromptSessionEvent {
        PromptSessionEvent::Completed {
            session_id: "ps-test".into(),
            status,
            exit_code: Some(1),
            summary: "stopped".into(),
            timeout: None,
        }
    }

    #[test]
    fn manual_cancellation_remains_cancelled_after_shutdown_and_restart() {
        use agent_doctor_prompt::PromptSessionStatus;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("task-runs.db");
        {
            let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
            let reg = TaskRunRegistry::with_store(store.clone());
            reg.begin_run(start("manual-event"), 100);
            reg.begin_run(start("manual-finish"), 110);
            reg.apply_event(
                Some("manual-event"),
                &completed(PromptSessionStatus::Cancelled),
                120,
            )
            .unwrap();
            reg.finish_run("manual-finish", TaskStatus::Cancelled, None, 130)
                .unwrap();

            let check = || {
                let memory = reg.snapshot().runs;
                let disk = store.load_recent(10);
                assert_eq!(memory.len(), 2);
                assert_eq!(disk.len(), 2);
                for run in memory.iter().chain(disk.iter()) {
                    assert_eq!(run.status, TaskStatus::Cancelled);
                }
            };
            check();
            reg.mark_active_interrupted_for_shutdown();
            check();
        }
        let reg = TaskRunRegistry::with_store(Arc::new(SqliteTaskRunStore::open(&path).unwrap()));
        let runs = reg.snapshot().runs;
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|run| run.status == TaskStatus::Cancelled));
    }

    #[test]
    fn shutdown_preserves_interrupted_tasks_despite_late_cleanup_events() {
        use agent_doctor_prompt::PromptSessionStatus;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("task-runs.db");
        let before = {
            let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
            let reg = TaskRunRegistry::with_store(store.clone());
            reg.begin_run(start("running"), 100);
            reg.set_prompt_preview("running", "读取项目文件并总结");
            reg.apply_event(
                Some("running"),
                &PromptSessionEvent::Plan {
                    session_id: "ps-1".into(),
                    items: vec![PlanStep {
                        text: "Inspect".into(),
                        state: PlanStepState::Done,
                    }],
                },
                110,
            )
            .unwrap();
            reg.apply_event(
                Some("running"),
                &PromptSessionEvent::Tool {
                    session_id: "ps-1".into(),
                    step: Box::new(step("t1", "src/login.css")),
                },
                120,
            )
            .unwrap();

            reg.begin_run(start("waiting"), 130);
            reg.set_prompt_preview("waiting", "等待审批的任务");
            reg.apply_event(
                Some("waiting"),
                &PromptSessionEvent::PermissionRequest {
                    session_id: "ps-2".into(),
                    request_id: "r1".into(),
                    tool_name: "Bash".into(),
                    detail: "approve".into(),
                    input_json: "{}".into(),
                    input_mode: "choice".into(),
                    suggestions_json: None,
                },
                140,
            )
            .unwrap();
            assert_eq!(
                store
                    .load_recent(10)
                    .iter()
                    .find(|run| run.id == "waiting")
                    .unwrap()
                    .pending
                    .len(),
                1
            );

            reg.mark_active_interrupted_for_shutdown();
            let before = reg.snapshot().runs;
            let disk = store.load_recent(10);
            assert_eq!(before.len(), 2);
            assert_eq!(disk.len(), 2);
            for run in before.iter().chain(disk.iter()) {
                assert_eq!(run.status, TaskStatus::Interrupted);
                assert_eq!(run.phase, "interrupted");
                assert!(run.pending.is_empty());
                assert!(run.finished_at_ms.is_some());
            }

            for id in ["running", "waiting"] {
                let late_events = [
                    PromptSessionEvent::TurnError {
                        session_id: "ps-test".into(),
                        message: "process stopped".into(),
                        plain: true,
                    },
                    completed(PromptSessionStatus::Cancelled),
                    completed(PromptSessionStatus::Failed),
                    PromptSessionEvent::Plan {
                        session_id: "ps-test".into(),
                        items: Vec::new(),
                    },
                ];
                for event in late_events {
                    assert!(reg.apply_event(Some(id), &event, 500).is_none());
                }
                for status in [TaskStatus::Cancelled, TaskStatus::Failed] {
                    assert!(reg.finish_run(id, status, Some("late"), 510).is_none());
                }
            }
            reg.mark_active_interrupted_for_shutdown();

            let memory = reg.snapshot().runs;
            let disk = store.load_recent(10);
            assert_eq!(memory.len(), 2);
            assert_eq!(disk.len(), 2);
            for run in memory.iter().chain(disk.iter()) {
                let original = before.iter().find(|old| old.id == run.id).unwrap();
                assert_eq!(
                    serde_json::to_value(run).unwrap(),
                    serde_json::to_value(original).unwrap()
                );
            }
            before
        };

        for _ in 0..2 {
            let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
            let reg = TaskRunRegistry::with_store(store.clone());
            for runs in [reg.snapshot().runs, store.load_recent(10)] {
                assert_eq!(runs.len(), 2);
                for run in &runs {
                    assert_eq!(run.status, TaskStatus::Interrupted);
                    assert!(run.pending.is_empty());
                    let original = before.iter().find(|old| old.id == run.id).unwrap();
                    assert_eq!(
                        serde_json::to_value(run).unwrap(),
                        serde_json::to_value(original).unwrap()
                    );
                }
                let running = runs.iter().find(|run| run.id == "running").unwrap();
                assert_eq!(running.plan.len(), 1);
                assert_eq!(running.plan[0].text, "Inspect");
                assert_eq!(running.steps.len(), 1);
                assert_eq!(running.artifacts.len(), 1);
                assert_eq!(
                    running.prompt_preview.as_deref(),
                    Some("读取项目文件并总结")
                );
                let waiting = runs.iter().find(|run| run.id == "waiting").unwrap();
                assert_eq!(waiting.prompt_preview.as_deref(), Some("等待审批的任务"));
            }
        }
    }

    struct NoopForTest;
    impl TaskRunStore for NoopForTest {
        fn record_finished(&self, _run: &TaskRun) {}
    }
}
