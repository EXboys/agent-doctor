use super::super::*;
use super::{start, step};
use crate::task_runs::{TaskRunRegistry, TaskStatus};
use agent_doctor_prompt::PromptSessionEvent;
use rusqlite::{params, Connection};
use std::sync::Arc;

fn memory_sheet() -> serde_json::Value {
    serde_json::json!({
        "goal": "导出报表，不要删除原始文件",
        "constraints": ["不要删除原始文件"],
        "verified": ["write_file /tmp/r.csv"],
        "artifacts": ["/tmp/r.csv"],
        "step_count": 3
    })
}

fn column_names(path: &std::path::Path) -> Vec<String> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn.prepare("PRAGMA table_info(task_runs)").unwrap();
    let names = stmt.query_map([], |row| row.get::<_, String>(1)).unwrap();
    names.filter_map(|n| n.ok()).collect()
}

#[test]
fn working_memory_round_trips_and_survives_restart_as_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("task-runs.db");
    {
        let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
        let reg = TaskRunRegistry::with_store(store.clone());
        reg.begin_run(start("chat-memory"), 100);
        reg.apply_event(
            Some("chat-memory"),
            &PromptSessionEvent::Started {
                session_id: "ps-m".into(),
                runtime: "doctor".into(),
                cwd: "/tmp/demo".into(),
                command: String::new(),
                client_run_id: String::new(),
            },
            105,
        );
        reg.apply_event(
            Some("chat-memory"),
            &PromptSessionEvent::WorkingMemory {
                session_id: "ps-m".into(),
                memory: memory_sheet(),
            },
            110,
        );
        // Memory alone is not written; the next key transition saves it.
        reg.apply_event(
            Some("chat-memory"),
            &PromptSessionEvent::Tool {
                session_id: "ps-m".into(),
                step: Box::new(step("t1", "/tmp/r.csv")),
            },
            120,
        )
        .unwrap();
    }
    assert!(column_names(&path).iter().any(|c| c == "working_memory"));
    let conn = Connection::open(&path).unwrap();
    let column: Option<String> = conn
        .query_row(
            "SELECT working_memory FROM task_runs WHERE id = 'chat-memory'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(column.unwrap().contains("不要删除原始文件"));
    drop(conn);

    let store = Arc::new(SqliteTaskRunStore::open(&path).unwrap());
    store.mark_interrupted_on_boot(200);
    let reg = TaskRunRegistry::with_store(store.clone());
    let snapshot = reg.snapshot();
    let run = snapshot
        .runs
        .iter()
        .find(|r| r.id == "chat-memory")
        .unwrap();
    assert_eq!(run.status, TaskStatus::Interrupted);
    assert_eq!(run.working_memory.as_ref(), Some(&memory_sheet()));
}

#[test]
fn old_database_without_working_memory_column_is_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("task-runs.db");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE task_runs (
                id TEXT PRIMARY KEY,
                status TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                payload_json TEXT NOT NULL
            );",
        )
        .unwrap();
        let legacy = serde_json::json!({
            "id": "legacy", "backend_session_id": null, "owner": "ask", "kind": "chat",
            "runtime": "doctor", "cwd": "/tmp", "workspace_name": null, "source": "chat",
            "status": "succeeded", "phase": "done", "detail": "", "plan": [], "steps": [],
            "artifacts": [], "pending": [], "summary": "ok",
            "started_at_ms": 1, "updated_at_ms": 2, "finished_at_ms": 2
        });
        conn.execute(
            "INSERT INTO task_runs (id, status, updated_at_ms, payload_json) VALUES ('legacy', 'succeeded', 2, ?1)",
            params![legacy.to_string()],
        )
        .unwrap();
    }
    assert!(!column_names(&path).iter().any(|c| c == "working_memory"));
    let store = SqliteTaskRunStore::open(&path).unwrap();
    assert!(column_names(&path).iter().any(|c| c == "working_memory"));
    let runs = store.load_recent(10);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, "legacy");
    assert!(runs[0].working_memory.is_none());
    // Reopening an already migrated database is a no-op.
    drop(store);
    let store = SqliteTaskRunStore::open(&path).unwrap();
    assert_eq!(store.load_recent(10).len(), 1);
}

#[test]
fn working_memory_column_restores_memory_missing_from_payload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("task-runs.db");
    let store = SqliteTaskRunStore::open(&path).unwrap();
    let payload = serde_json::json!({
        "id": "col", "backend_session_id": null, "owner": "ask", "kind": "chat",
        "runtime": "doctor", "cwd": "/tmp", "workspace_name": null, "source": "chat",
        "status": "interrupted", "phase": "interrupted", "detail": "", "plan": [], "steps": [],
        "artifacts": [], "pending": [], "summary": "",
        "started_at_ms": 1, "updated_at_ms": 2, "finished_at_ms": 2
    });
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO task_runs (id, status, updated_at_ms, payload_json, working_memory) VALUES ('col', 'interrupted', 2, ?1, ?2)",
            params![payload.to_string(), memory_sheet().to_string()],
        )
        .unwrap();
    }
    let runs = store.load_recent(10);
    assert_eq!(runs[0].working_memory.as_ref(), Some(&memory_sheet()));
}
