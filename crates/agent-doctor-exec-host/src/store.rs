//! SQLite-backed monotonic turn event log with cursor replay.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result};
use rusqlite::{params, Connection};

use crate::protocol::{ActiveTurnRow, TurnStreamEvent};

pub struct TurnEventStore {
    conn: Mutex<Connection>,
}

impl TurnEventStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS turn_runs (
                client_run_id TEXT NOT NULL,
                turn_id TEXT NOT NULL,
                runtime TEXT NOT NULL,
                status TEXT NOT NULL,
                started_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (client_run_id, turn_id)
             );
             CREATE TABLE IF NOT EXISTS turn_events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                client_run_id TEXT NOT NULL,
                turn_id TEXT NOT NULL,
                status TEXT,
                payload_json TEXT NOT NULL,
                at_ms INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_turn_events_run
                ON turn_events (client_run_id, turn_id, seq);",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert_run(
        &self,
        client_run_id: &str,
        turn_id: &str,
        runtime: &str,
        status: &str,
        at_ms: u64,
    ) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("store lock"))?;
        guard.execute(
            "INSERT INTO turn_runs (client_run_id, turn_id, runtime, status, started_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT(client_run_id, turn_id) DO UPDATE SET
                runtime = excluded.runtime,
                status = excluded.status,
                updated_at_ms = excluded.updated_at_ms",
            params![client_run_id, turn_id, runtime, status, at_ms as i64],
        )?;
        Ok(())
    }

    pub fn set_run_status(
        &self,
        client_run_id: &str,
        turn_id: &str,
        status: &str,
        at_ms: u64,
    ) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("store lock"))?;
        guard.execute(
            "UPDATE turn_runs SET status = ?3, updated_at_ms = ?4
             WHERE client_run_id = ?1 AND turn_id = ?2",
            params![client_run_id, turn_id, status, at_ms as i64],
        )?;
        Ok(())
    }

    pub fn append_event(
        &self,
        client_run_id: &str,
        turn_id: &str,
        status: Option<&str>,
        payload: &serde_json::Value,
        at_ms: u64,
    ) -> Result<TurnStreamEvent> {
        let payload_json = serde_json::to_string(payload).context("encode turn event payload")?;
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("store lock"))?;
        guard.execute(
            "INSERT INTO turn_events (client_run_id, turn_id, status, payload_json, at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![client_run_id, turn_id, status, payload_json, at_ms as i64],
        )?;
        let seq = guard.last_insert_rowid() as u64;
        Ok(TurnStreamEvent {
            seq,
            client_run_id: client_run_id.to_string(),
            turn_id: turn_id.to_string(),
            status: status.map(str::to_string),
            payload: payload.clone(),
            at_ms,
        })
    }

    pub fn events_after(
        &self,
        client_run_id: &str,
        turn_id: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<Vec<TurnStreamEvent>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("store lock"))?;
        let mut stmt = guard.prepare(
            "SELECT seq, client_run_id, turn_id, status, payload_json, at_ms
             FROM turn_events
             WHERE client_run_id = ?1 AND turn_id = ?2 AND seq > ?3
             ORDER BY seq ASC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![client_run_id, turn_id, after_seq as i64, limit as i64],
            |row| {
                let payload_json: String = row.get(4)?;
                let payload =
                    serde_json::from_str(&payload_json).unwrap_or(serde_json::Value::Null);
                Ok(TurnStreamEvent {
                    seq: row.get::<_, i64>(0)? as u64,
                    client_run_id: row.get(1)?,
                    turn_id: row.get(2)?,
                    status: row.get(3)?,
                    payload,
                    at_ms: row.get::<_, i64>(5)? as u64,
                })
            },
        )?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn list_active(&self) -> Result<Vec<ActiveTurnRow>> {
        self.query_runs("r.status IN ('running', 'waiting_approval')", &[])
    }

    /// One turn, whether it is still running or already over.
    pub fn find_run(&self, client_run_id: &str, turn_id: &str) -> Result<Option<ActiveTurnRow>> {
        let rows = self.query_runs(
            "r.client_run_id = ?1 AND r.turn_id = ?2",
            &[client_run_id, turn_id],
        )?;
        Ok(rows.into_iter().next())
    }

    fn query_runs(&self, filter: &str, args: &[&str]) -> Result<Vec<ActiveTurnRow>> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("store lock"))?;
        let mut stmt = guard.prepare(&format!(
            "SELECT r.client_run_id, r.turn_id, r.runtime, r.status, r.started_at_ms, r.updated_at_ms,
                    COALESCE((SELECT MAX(seq) FROM turn_events e
                              WHERE e.client_run_id = r.client_run_id AND e.turn_id = r.turn_id), 0)
             FROM turn_runs r
             WHERE {filter}
             ORDER BY r.updated_at_ms DESC",
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |row| {
            Ok(ActiveTurnRow {
                client_run_id: row.get(0)?,
                turn_id: row.get(1)?,
                runtime: row.get(2)?,
                status: row.get(3)?,
                started_at_ms: row.get::<_, i64>(4)? as u64,
                updated_at_ms: row.get::<_, i64>(5)? as u64,
                last_seq: row.get::<_, i64>(6)? as u64,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    /// Mark in-flight turns from a previous host process as failed orphans.
    pub fn recover_stale_active(&self, now_ms: u64, except: &[(&str, &str)]) -> Result<usize> {
        let active = self.list_active()?;
        let mut changed = 0usize;
        for row in active {
            if except.iter().any(|(id, turn)| {
                *id == row.client_run_id.as_str() && *turn == row.turn_id.as_str()
            }) {
                continue;
            }
            self.set_run_status(&row.client_run_id, &row.turn_id, "failed", now_ms)?;
            let payload = serde_json::json!({
                "type": "host_recovered",
                "reason": "exec_host_restarted",
                "client_run_id": row.client_run_id,
                "turn_id": row.turn_id,
            });
            self.append_event(
                &row.client_run_id,
                &row.turn_id,
                Some("failed"),
                &payload,
                now_ms,
            )?;
            changed += 1;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn replay_is_strictly_after_cursor_without_duplicates() {
        let _guard = crate::test_env_lock();
        let dir = tempdir().unwrap();
        let db = dir.path().join("turns.db");
        let store = TurnEventStore::open(&db).unwrap();
        store
            .upsert_run("chat-1", "turn-a", "claude-code", "running", 100)
            .unwrap();
        for (at_ms, text) in [(1_u64, "hello"), (2, "world")] {
            store
                .append_event(
                    "chat-1",
                    "turn-a",
                    None,
                    &serde_json::json!({ "type": "delta", "text": text }),
                    at_ms,
                )
                .unwrap();
        }
        let first = store.events_after("chat-1", "turn-a", 0, 10).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].seq + 1, first[1].seq);
        let tail = store
            .events_after("chat-1", "turn-a", first[0].seq, 10)
            .unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].payload["text"], "world");
        let none = store
            .events_after("chat-1", "turn-a", first[1].seq, 10)
            .unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn stale_active_marked_failed_on_recovery() {
        let _guard = crate::test_env_lock();
        let dir = tempdir().unwrap();
        let store = TurnEventStore::open(&dir.path().join("t.db")).unwrap();
        store.upsert_run("r1", "t1", "codex", "running", 1).unwrap();
        store
            .upsert_run("r2", "t2", "codex", "waiting_approval", 2)
            .unwrap();
        let n = store.recover_stale_active(99, &[]).unwrap();
        assert_eq!(n, 2);
        let active = store.list_active().unwrap();
        assert!(active.is_empty());
    }
}
