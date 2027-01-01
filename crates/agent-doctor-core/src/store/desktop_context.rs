//! Rolling local desktop context SQLite + FTS5 store (`desktop-context.db`).
//!
//! Kept separate from `settings.db`, `task-runs.db`, and `chats.db` so users
//! can wipe all recent screen text cleanly without touching any other data.

#[path = "desktop_context_prefs.rs"]
mod prefs;

pub use prefs::*;

use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

const MAX_ROWS_HARD: usize = 600;
const MAX_ROWS_SOFT: usize = 500;
const MAX_DB_SOFT_BYTES: u64 = 18 * 1024 * 1024;
const MAX_SNIPPET_BYTES: usize = 400;
const MAX_HISTORY_RESPONSE_BYTES: usize = 6 * 1024;
const SCHEMA_VERSION: i64 = 1;

const SCHEMA_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS desktop_context (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  captured_at  INTEGER NOT NULL,
  app_id       TEXT NOT NULL CHECK (length(CAST(app_id AS BLOB)) <= 256),
  app_name     TEXT NOT NULL CHECK (length(CAST(app_name AS BLOB)) <= 128),
  title        TEXT NOT NULL CHECK (length(CAST(title AS BLOB)) <= 256),
  url          TEXT NOT NULL DEFAULT '' CHECK (length(CAST(url AS BLOB)) <= 512),
  window_key   TEXT NOT NULL CHECK (length(CAST(window_key AS BLOB)) <= 64),
  text         TEXT NOT NULL CHECK (length(CAST(text AS BLOB)) BETWEEN 1 AND 8192),
  content_hash TEXT NOT NULL,
  truncated    INTEGER NOT NULL DEFAULT 0 CHECK (truncated IN (0, 1))
);
CREATE INDEX IF NOT EXISTS idx_desktop_context_time ON desktop_context(captured_at);
CREATE INDEX IF NOT EXISTS idx_desktop_context_window ON desktop_context(window_key, captured_at);
CREATE VIRTUAL TABLE IF NOT EXISTS desktop_context_fts USING fts5(
  title, text, content = 'desktop_context', content_rowid = 'id', tokenize = 'trigram'
);
CREATE TRIGGER IF NOT EXISTS desktop_context_ai AFTER INSERT ON desktop_context BEGIN
  INSERT INTO desktop_context_fts(rowid, title, text) VALUES (new.id, new.title, new.text);
END;
CREATE TRIGGER IF NOT EXISTS desktop_context_ad AFTER DELETE ON desktop_context BEGIN
  INSERT INTO desktop_context_fts(desktop_context_fts, rowid, title, text)
  VALUES ('delete', old.id, old.title, old.text);
END;
INSERT INTO desktop_context_fts(desktop_context_fts, rank) VALUES ('secure-delete', 1);
PRAGMA user_version = 1;
"#;

pub struct DesktopContextStore {
    conn: Connection,
}

impl DesktopContextStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let is_new = !path.exists();
        if is_new {
            let _ = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(path);
            set_owner_only_permissions(path);
        }
        let conn =
            Connection::open(path).with_context(|| format!("failed to open {}", path.display()))?;
        if is_new {
            conn.execute_batch("PRAGMA page_size = 4096; PRAGMA auto_vacuum = INCREMENTAL;")?;
        }
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 3000; PRAGMA synchronous = NORMAL;
             PRAGMA secure_delete = ON; PRAGMA journal_size_limit = 4194304;
             PRAGMA wal_autocheckpoint = 256; PRAGMA max_page_count = 6144;",
        )?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            bail!("desktop-context.db schema version {version} is newer than supported {SCHEMA_VERSION}");
        }
        if version == 0 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(SCHEMA_DDL)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    pub fn open_default() -> Result<Self> {
        let path = desktop_context_db_path()
            .ok_or_else(|| anyhow::anyhow!("无法定位桌面上下文数据库路径"))?;
        Self::open(&path)
    }

    pub fn prune_expired(&self, now_ms: i64, retention_minutes: u32) -> Result<usize> {
        let ttl_ms = i64::from(normalize_retention_minutes(retention_minutes)) * 60_000;
        let cutoff = now_ms.saturating_sub(ttl_ms);
        Ok(self.conn.execute(
            "DELETE FROM desktop_context WHERE captured_at < ?1",
            params![cutoff],
        )?)
    }

    pub fn insert_or_dedup(
        &self,
        snap: &NewSnapshot,
        retention_minutes: u32,
    ) -> Result<Option<i64>> {
        let (app_id, _) = truncate_utf8_bytes(snap.app_id.trim(), MAX_APP_ID_BYTES);
        let (app_name, _) = truncate_utf8_bytes(snap.app_name.trim(), MAX_APP_NAME_BYTES);
        let (title, _) = truncate_utf8_bytes(snap.title.trim(), MAX_TITLE_BYTES);
        let (url, _) = truncate_utf8_bytes(snap.url.trim(), MAX_URL_BYTES);
        let (window_key, _) = truncate_utf8_bytes(snap.window_key.trim(), MAX_WINDOW_KEY_BYTES);
        let (text, text_cut) = truncate_utf8_bytes(snap.text.trim(), MAX_TEXT_BYTES);
        if text.is_empty() || window_key.is_empty() {
            return Ok(None);
        }
        let truncated = snap.truncated || text_cut;
        let hash = if snap.content_hash.is_empty() {
            compute_content_hash(&title, &url, &text)
        } else {
            snap.content_hash.clone()
        };

        let tx = self.conn.unchecked_transaction()?;
        let ttl_ms = i64::from(normalize_retention_minutes(retention_minutes)) * 60_000;
        let cutoff = snap.captured_at.saturating_sub(ttl_ms);
        tx.execute(
            "DELETE FROM desktop_context WHERE captured_at < ?1",
            params![cutoff],
        )?;

        let prev_hash: Option<String> = tx
            .query_row(
                "SELECT content_hash FROM desktop_context
                 WHERE window_key = ?1 AND captured_at >= ?2
                 ORDER BY captured_at DESC, id DESC LIMIT 1",
                params![window_key, cutoff],
                |row| row.get(0),
            )
            .optional()?;
        if prev_hash.as_deref() == Some(hash.as_str()) {
            tx.commit()?;
            return Ok(None);
        }
        enforce_capacity_budget(&tx)?;
        tx.execute(
            "INSERT INTO desktop_context
             (captured_at, app_id, app_name, title, url, window_key, text, content_hash, truncated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                snap.captured_at,
                app_id,
                app_name,
                title,
                url,
                window_key,
                text,
                hash,
                i32::from(truncated)
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Some(id))
    }

    pub fn latest_for_window(
        &self,
        window_key: &str,
        now_ms: i64,
        retention_minutes: u32,
    ) -> Result<Option<SnapshotRecord>> {
        self.prune_expired(now_ms, retention_minutes)?;
        let cutoff = now_ms
            .saturating_sub(i64::from(normalize_retention_minutes(retention_minutes)) * 60_000);
        Ok(self.conn.query_row(
            "SELECT id, captured_at, app_id, app_name, title, url, window_key, text, content_hash, truncated
             FROM desktop_context WHERE window_key = ?1 AND captured_at >= ?2
             ORDER BY captured_at DESC, id DESC LIMIT 1",
            params![window_key, cutoff],
            row_to_snapshot,
        ).optional()?)
    }

    pub fn get_by_id(
        &self,
        id: i64,
        now_ms: i64,
        retention_minutes: u32,
        excluded_apps: &[String],
    ) -> Result<Option<SnapshotRecord>> {
        self.prune_expired(now_ms, retention_minutes)?;
        let cutoff = now_ms
            .saturating_sub(i64::from(normalize_retention_minutes(retention_minutes)) * 60_000);
        let row = self.conn.query_row(
            "SELECT id, captured_at, app_id, app_name, title, url, window_key, text, content_hash, truncated
             FROM desktop_context WHERE id = ?1 AND captured_at >= ?2",
            params![id, cutoff],
            row_to_snapshot,
        ).optional()?;
        Ok(row.filter(|rec| !is_app_in_list(&rec.app_id, &rec.app_name, excluded_apps)))
    }

    pub fn search(
        &self,
        q: &HistoryQuery,
        now_ms: i64,
        retention_minutes: u32,
    ) -> Result<HistoryPage> {
        self.prune_expired(now_ms, retention_minutes)?;
        let max_minutes = normalize_retention_minutes(retention_minutes);
        let effective_minutes = if q.since_minutes == 0 {
            max_minutes
        } else {
            q.since_minutes.clamp(1, max_minutes)
        };
        let cutoff = now_ms.saturating_sub(i64::from(effective_minutes) * 60_000);
        let limit = q.limit.clamp(1, 10);

        let mut sql = String::from("SELECT id, captured_at, app_id, app_name, title, text FROM desktop_context WHERE captured_at >= ?1");
        let mut values: Vec<rusqlite::types::Value> = vec![cutoff.into()];

        if let Some((cursor_ts, cursor_id)) = q.cursor {
            let (p1, p2) = (values.len() + 1, values.len() + 2);
            sql.push_str(&format!(
                " AND (captured_at < ?{p1} OR (captured_at = ?{p1} AND id < ?{p2}))"
            ));
            values.push(cursor_ts.into());
            values.push(cursor_id.into());
        }
        if let Some(app) = q.app.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let p = values.len() + 1;
            sql.push_str(&format!(
                " AND (lower(app_id) = lower(?{p}) OR lower(app_name) = lower(?{p}))"
            ));
            values.push(app.to_string().into());
        }
        let terms = split_query_terms(q.query.as_deref());
        for term in &terms {
            let p = values.len() + 1;
            if term.chars().count() >= 3 {
                sql.push_str(&format!(" AND id IN (SELECT rowid FROM desktop_context_fts WHERE desktop_context_fts MATCH ?{p})"));
                values.push(fts5_quote_literal(term).into());
            } else {
                sql.push_str(&format!(" AND (instr(lower(title), lower(?{p})) > 0 OR instr(lower(text), lower(?{p})) > 0)"));
                values.push(term.clone().into());
            }
        }
        let fetch_limit = (limit * 4 + 16).min(100) as i64;
        let lp = values.len() + 1;
        sql.push_str(&format!(" ORDER BY captured_at DESC, id DESC LIMIT ?{lp}"));
        values.push(fetch_limit.into());

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;

        let mut results = Vec::new();
        let mut has_more = false;
        let mut truncated = false;
        let mut budget_used = 128usize;
        for item in rows {
            let (id, captured_at, app_id, app_name, title, text) = item?;
            if is_app_in_list(&app_id, &app_name, &q.excluded_apps) {
                continue;
            }
            if results.len() >= limit {
                has_more = true;
                break;
            }
            let (snippet, snippet_cut) = build_snippet(&text, &terms, MAX_SNIPPET_BYTES);
            let entry_bytes = app_name.len() + title.len() + snippet.len() + 96;
            if !results.is_empty() && budget_used + entry_bytes > MAX_HISTORY_RESPONSE_BYTES {
                truncated = true;
                has_more = true;
                break;
            }
            budget_used += entry_bytes;
            if snippet_cut {
                truncated = true;
            }
            results.push(HistoryHit {
                id,
                captured_at,
                app_id,
                app_name,
                title,
                snippet,
            });
        }
        let next_cursor = if has_more {
            results
                .last()
                .map(|last| format_cursor(last.captured_at, last.id))
        } else {
            None
        };
        Ok(HistoryPage {
            results,
            next_cursor,
            truncated,
        })
    }

    pub fn delete_by_app(&self, app_identifier: &str) -> Result<usize> {
        let needle = normalize_app_key(app_identifier);
        if needle.is_empty() {
            return Ok(0);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT id, app_id, app_name FROM desktop_context")?;
        let ids: Vec<i64> = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .filter_map(Result::ok)
            .filter(|(_, aid, aname)| {
                normalize_app_key(aid) == needle || normalize_app_key(aname) == needle
            })
            .map(|(id, _, _)| id)
            .collect();
        drop(stmt);
        let mut deleted = 0;
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            deleted += tx.execute("DELETE FROM desktop_context WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        if deleted > 0 {
            self.reclaim_disk();
        }
        Ok(deleted)
    }

    pub fn delete_range(&self, start_ms: i64, end_ms: i64) -> Result<usize> {
        let deleted = self.conn.execute(
            "DELETE FROM desktop_context WHERE captured_at BETWEEN ?1 AND ?2",
            params![start_ms, end_ms],
        )?;
        if deleted > 0 {
            self.reclaim_disk();
        }
        Ok(deleted)
    }

    pub fn clear_all(&self) -> Result<usize> {
        let deleted = self.conn.execute("DELETE FROM desktop_context", [])?;
        self.reclaim_disk();
        Ok(deleted)
    }

    pub fn count(&self) -> Result<usize> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM desktop_context", [], |row| row.get(0))?;
        Ok(count.max(0) as usize)
    }

    pub fn reclaim_disk(&self) {
        let _ = self
            .conn
            .execute_batch("PRAGMA incremental_vacuum; PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

fn enforce_capacity_budget(tx: &Connection) -> Result<()> {
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM desktop_context", [], |row| row.get(0))?;
    let page_count: i64 = tx.pragma_query_value(None, "page_count", |row| row.get(0))?;
    let page_size: i64 = tx.pragma_query_value(None, "page_size", |row| row.get(0))?;
    let db_bytes = (page_count.max(0) as u64).saturating_mul(page_size.max(0) as u64);
    if (count as usize) >= MAX_ROWS_HARD
        || (count as usize) > MAX_ROWS_SOFT
        || db_bytes > MAX_DB_SOFT_BYTES
    {
        let target = if db_bytes > MAX_DB_SOFT_BYTES {
            (count as usize).saturating_sub(64).min(MAX_ROWS_SOFT)
        } else {
            MAX_ROWS_SOFT.saturating_sub(1)
        };
        let to_delete = (count as usize).saturating_sub(target);
        if to_delete > 0 {
            tx.execute(
                "DELETE FROM desktop_context WHERE id IN (
                    SELECT id FROM desktop_context ORDER BY captured_at ASC, id ASC LIMIT ?1
                 )",
                params![to_delete as i64],
            )?;
        }
    }
    Ok(())
}

fn row_to_snapshot(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnapshotRecord> {
    Ok(SnapshotRecord {
        id: row.get(0)?,
        captured_at: row.get(1)?,
        app_id: row.get(2)?,
        app_name: row.get(3)?,
        title: row.get(4)?,
        url: row.get(5)?,
        window_key: row.get(6)?,
        text: row.get(7)?,
        content_hash: row.get(8)?,
        truncated: row.get::<_, i32>(9)? != 0,
    })
}

fn split_query_terms(raw: Option<&str>) -> Vec<String> {
    raw.map(|s| {
        s.split_whitespace()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .take(5)
            .map(ToString::to_string)
            .collect()
    })
    .unwrap_or_default()
}

fn fts5_quote_literal(term: &str) -> String {
    let escaped = term.replace('"', "\"\"");
    format!("\"{escaped}\"")
}

fn build_snippet(text: &str, terms: &[String], max_bytes: usize) -> (String, bool) {
    let lower = text.to_lowercase();
    for term in terms {
        let needle = term.to_lowercase();
        if let Some(pos) = lower.find(&needle) {
            let mut start = pos.saturating_sub(80);
            while start > 0 && !text.is_char_boundary(start) {
                start -= 1;
            }
            let (body, cut) = truncate_utf8_bytes(&text[start..], max_bytes);
            return (body, start > 0 || cut);
        }
    }
    truncate_utf8_bytes(text, max_bytes)
}

#[cfg(test)]
#[path = "desktop_context_tests.rs"]
mod tests;
