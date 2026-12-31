//! Shared task database and task tool implementation.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Map, Value};

use super::worker::{finish_task, TaskLauncher};
use super::{DEFAULT_LIMIT, MAX_LIMIT};

pub const TASK_DB_ENV: &str = "AGENT_DOCTOR_TASK_DB";
pub(super) const DB_FILE: &str = "task-runs.db";

pub(super) const DEFAULT_RUNTIME: &str = "doctor";
pub(super) const PROMPT_PREVIEW_CHARS: usize = 240;
pub(super) const SUMMARY_CHARS: usize = 4_000;
pub(super) const MAX_STORED_RUNS: usize = 200;

/// `AGENT_DOCTOR_TASK_DB`, else `task-runs.db` next to `settings.db`.
pub fn task_db_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(TASK_DB_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    agent_doctor_core::settings_db_path()
        .and_then(|path| path.parent().map(|dir| dir.join(DB_FILE)))
}

pub(super) fn open_existing(db: &Path) -> Result<Option<Connection>> {
    if !db.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("open {}", db.display()))?;
    conn.busy_timeout(std::time::Duration::from_millis(3000))?;
    if !has_task_table(&conn)? {
        return Ok(None);
    }
    Ok(Some(conn))
}

pub(super) fn has_task_table(conn: &Connection) -> Result<bool> {
    let found: Option<String> = conn
        .query_row(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'task_runs'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

pub(super) fn open_writable(db: &Path) -> Result<Connection> {
    if let Some(parent) = db.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let conn = Connection::open(db).with_context(|| format!("open {}", db.display()))?;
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
            ON task_runs (updated_at_ms DESC);
        CREATE TABLE IF NOT EXISTS mcp_task_keys (
            idempotency_key TEXT PRIMARY KEY,
            task_id TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS mcp_task_jobs (
            task_id TEXT PRIMARY KEY,
            prompt TEXT NOT NULL
        );",
    )?;
    Ok(conn)
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(super) fn prompt_preview(prompt: &str) -> Option<String> {
    let normalized = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    Some(normalized.chars().take(PROMPT_PREVIEW_CHARS).collect())
}

pub(super) fn clip(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

pub(super) fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn load_payload(conn: &Connection, id: &str) -> Result<Option<Value>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT payload_json FROM task_runs WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw.and_then(|text| serde_json::from_str::<Value>(&text).ok()))
}

pub(super) fn write_payload(conn: &Connection, payload: &Value) -> Result<()> {
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
    let status = payload
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("running");
    let updated = payload
        .get("updated_at_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    conn.execute(
        "INSERT INTO task_runs (id, status, updated_at_ms, payload_json)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET
            status = excluded.status,
            updated_at_ms = excluded.updated_at_ms,
            payload_json = excluded.payload_json",
        params![id, status, updated as i64, serde_json::to_string(payload)?],
    )?;
    conn.execute(
        "DELETE FROM task_runs WHERE id NOT IN (
            SELECT id FROM task_runs ORDER BY updated_at_ms DESC, id ASC LIMIT ?1
        )",
        params![MAX_STORED_RUNS as i64],
    )?;
    Ok(())
}

pub(super) fn task_list(db: &Path, args: &Value) -> Result<Value> {
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(DEFAULT_LIMIT)
        .clamp(1, MAX_LIMIT);
    let status = str_arg(args, "status");
    let Some(conn) = open_existing(db)? else {
        return Ok(json!({ "tasks": [] }));
    };
    let mut stmt = conn.prepare(
        "SELECT payload_json FROM task_runs
         WHERE (?1 IS NULL OR status = ?1)
         ORDER BY updated_at_ms DESC, id ASC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![status, limit as i64], |row| row.get::<_, String>(0))?;
    let mut tasks = Vec::new();
    for row in rows {
        let Ok(run) = serde_json::from_str::<Value>(&row?) else {
            continue;
        };
        let count = |key: &str| run.get(key).and_then(Value::as_array).map_or(0, Vec::len);
        tasks.push(json!({
            "id": run.get("id").cloned().unwrap_or(Value::Null),
            "status": run.get("status").cloned().unwrap_or(Value::Null),
            "runtime": run.get("runtime").cloned().unwrap_or(Value::Null),
            "cwd": run.get("cwd").cloned().unwrap_or(Value::Null),
            "prompt_preview": run.get("prompt_preview").cloned().unwrap_or(Value::Null),
            "updated_at_ms": run.get("updated_at_ms").cloned().unwrap_or(Value::Null),
            "steps_count": count("steps"),
            "artifacts_count": count("artifacts"),
        }));
    }
    Ok(json!({ "tasks": tasks }))
}

pub(super) fn task_get(db: &Path, args: &Value) -> Result<Value> {
    let id = str_arg(args, "id").ok_or_else(|| anyhow!("task_get requires id"))?;
    let found = match open_existing(db)? {
        Some(conn) => load_payload(&conn, id)?,
        None => None,
    };
    let Some(run) = found else {
        bail!("task not found: {id}");
    };
    let status = run.get("status").and_then(Value::as_str).unwrap_or("");
    let field = |key: &str| run.get(key).cloned().unwrap_or(Value::Null);
    let error = if matches!(status, "failed" | "timed_out" | "cancelled") {
        let detail = run.get("detail").and_then(Value::as_str).unwrap_or("");
        let summary = run.get("summary").and_then(Value::as_str).unwrap_or("");
        let text = if detail.is_empty() { summary } else { detail };
        if text.is_empty() {
            Value::Null
        } else {
            Value::String(text.to_string())
        }
    } else {
        Value::Null
    };
    let mut out = Map::new();
    out.insert("found".into(), Value::Bool(true));
    for key in [
        "id",
        "status",
        "phase",
        "detail",
        "runtime",
        "cwd",
        "prompt_preview",
        "plan",
        "steps",
        "artifacts",
        "summary",
        "started_at_ms",
        "updated_at_ms",
        "finished_at_ms",
    ] {
        out.insert(key.into(), field(key));
    }
    out.insert("error".into(), error);
    out.insert(
        "active".into(),
        Value::Bool(matches!(status, "running" | "waiting_approval")),
    );
    Ok(Value::Object(out))
}

pub(super) fn new_task_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    format!(
        "mcp-{}-{}-{:x}",
        now_ms(),
        std::process::id(),
        (nanos ^ SEQ.fetch_add(1, Ordering::Relaxed)) & 0xffff_ffff
    )
}

pub(super) fn task_start(db: &Path, args: &Value, launcher: &dyn TaskLauncher) -> Result<Value> {
    let prompt = args
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("task_start requires prompt"))?
        .to_string();
    let runtime = str_arg(args, "runtime")
        .unwrap_or(DEFAULT_RUNTIME)
        .to_string();
    let cwd = match str_arg(args, "cwd") {
        Some(cwd) => PathBuf::from(cwd),
        None => std::env::current_dir().context("current directory")?,
    };
    if !cwd.is_dir() {
        bail!("cwd is not a directory: {}", cwd.display());
    }
    let cwd = cwd.to_string_lossy().to_string();
    let key = str_arg(args, "idempotency_key").map(str::to_string);

    let mut conn = open_writable(db)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if let Some(key) = key.as_deref() {
        let existing: Option<String> = tx
            .query_row(
                "SELECT task_id FROM mcp_task_keys WHERE idempotency_key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(task_id) = existing {
            if let Some(run) = load_payload(&tx, &task_id)? {
                tx.commit()?;
                return Ok(json!({
                    "task_id": task_id,
                    "status": run.get("status").cloned().unwrap_or(Value::Null),
                    "deduplicated": true,
                }));
            }
        }
    }

    let id = new_task_id();
    let now = now_ms();
    let payload = json!({
        "id": id,
        "backend_session_id": null,
        "owner": "mcp",
        "kind": "chat",
        "runtime": runtime,
        "cwd": cwd,
        "workspace_name": null,
        "source": "unknown",
        "status": "running",
        "phase": "requesting",
        "detail": "",
        "plan": [],
        "steps": [],
        "artifacts": [],
        "pending": [],
        "summary": "",
        "prompt_preview": prompt_preview(&prompt),
        "started_at_ms": now,
        "updated_at_ms": now,
        "finished_at_ms": null,
    });
    write_payload(&tx, &payload)?;
    tx.execute(
        "INSERT OR REPLACE INTO mcp_task_jobs (task_id, prompt) VALUES (?1, ?2)",
        params![id, prompt],
    )?;
    if let Some(key) = key.as_deref() {
        tx.execute(
            "INSERT OR REPLACE INTO mcp_task_keys (idempotency_key, task_id) VALUES (?1, ?2)",
            params![key, id],
        )?;
    }
    tx.commit()?;

    if let Err(err) = launcher.launch(&id, db) {
        let message = format!("failed to start task worker: {err:#}");
        finish_task(db, &id, "failed", "", &message)?;
        bail!("{message} (task_id {id})");
    }
    Ok(json!({ "task_id": id, "status": "running", "deduplicated": false }))
}
