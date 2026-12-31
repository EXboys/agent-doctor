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
        // Backwards-compatible migration: older databases have no working_memory column.
        let columns: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(task_runs)")?;
            let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
            names.filter_map(|n| n.ok()).collect()
        };
        let has_memory = columns.iter().any(|n| n == "working_memory");
        if !has_memory {
            conn.execute_batch("ALTER TABLE task_runs ADD COLUMN working_memory TEXT;")?;
        }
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
        let memory = run
            .working_memory
            .as_ref()
            .and_then(|m| serde_json::to_string(m).ok());
        let payload = serde_json::to_string(run)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
        let status = status_key(run.status);
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO task_runs (id, status, updated_at_ms, payload_json, working_memory)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                status = excluded.status,
                updated_at_ms = excluded.updated_at_ms,
                payload_json = excluded.payload_json,
                working_memory = COALESCE(excluded.working_memory, task_runs.working_memory)",
            params![run.id, status, run.updated_at_ms as i64, payload, memory],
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
            "SELECT payload_json, working_memory FROM task_runs ORDER BY updated_at_ms DESC, id ASC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![limit as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        }) else {
            return Vec::new();
        };
        rows.filter_map(|row| row.ok())
            .filter_map(|(payload, memory)| {
                let mut run = serde_json::from_str::<TaskRun>(&payload).ok()?;
                if run.working_memory.is_none() {
                    run.working_memory = memory.and_then(|m| serde_json::from_str(&m).ok());
                }
                Some(run)
            })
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
#[path = "task_runs_store_tests.rs"]
mod tests;
