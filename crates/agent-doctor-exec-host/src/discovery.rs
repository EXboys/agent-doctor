//! Per-user discovery: loopback port, pid, and auth token on disk.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::protocol::EXEC_HOST_DEFAULT_PORT;

pub const DISCOVERY_FILE: &str = "exec-host.json";
pub const TURN_DB_FILE: &str = "exec-host-turns.db";
pub const CURSORS_FILE: &str = "exec-host-cursors.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecHostDiscovery {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub started_at_ms: u64,
}

pub fn config_root() -> Option<PathBuf> {
    std::env::var_os("AGENT_DOCTOR_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(agent_doctor_core::store::agent_doctor_config_dir)
}

pub fn discovery_path() -> Option<PathBuf> {
    config_root().map(|dir| dir.join(DISCOVERY_FILE))
}

pub fn turn_db_path() -> Option<PathBuf> {
    config_root().map(|dir| dir.join(TURN_DB_FILE))
}

pub fn cursors_path() -> Option<PathBuf> {
    config_root().map(|dir| dir.join(CURSORS_FILE))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn write_discovery(discovery: &ExecHostDiscovery) -> Result<()> {
    let path = discovery_path().context("exec host config dir missing")?;
    write_json_atomic(&path, discovery)
}

pub fn read_discovery() -> Option<ExecHostDiscovery> {
    let path = discovery_path()?;
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn remove_discovery() {
    if let Some(path) = discovery_path() {
        let _ = fs::remove_file(path);
    }
}

pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let _ = CloseHandle(handle);
                true
            } else {
                false
            }
        }
    }
}

pub fn probe_port(port: u16) -> bool {
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
}

pub fn resolve_live_discovery() -> Option<ExecHostDiscovery> {
    let disc = read_discovery()?;
    if !process_alive(disc.pid) {
        remove_discovery();
        return None;
    }
    if !probe_port(disc.port) {
        return None;
    }
    Some(disc)
}

pub fn fresh_discovery(port: u16) -> ExecHostDiscovery {
    ExecHostDiscovery {
        pid: std::process::id(),
        port,
        token: uuid::Uuid::new_v4().to_string(),
        started_at_ms: now_ms(),
    }
}

pub fn default_port() -> u16 {
    std::env::var("AGENT_DOCTOR_EXEC_HOST_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(EXEC_HOST_DEFAULT_PORT)
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(value)?;
    {
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp)
            .with_context(|| format!("write {}", tmp.display()))?;
        file.write_all(body.as_bytes())?;
        file.sync_all().ok();
    }
    if path.exists() {
        fs::remove_file(path).ok();
    }
    fs::rename(&tmp, path).with_context(|| format!("rename {}", path.display()))?;
    Ok(())
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct CursorFile {
    #[serde(default)]
    pub by_turn: std::collections::HashMap<String, u64>,
}

impl CursorFile {
    pub fn key(client_run_id: &str, turn_id: &str) -> String {
        format!("{client_run_id}::{turn_id}")
    }

    pub fn load() -> Self {
        let Some(path) = cursors_path() else {
            return Self::default();
        };
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = cursors_path().context("cursor path")?;
        write_json_atomic(&path, self)
    }

    pub fn note(&mut self, client_run_id: &str, turn_id: &str, seq: u64) {
        if seq == 0 {
            return;
        }
        let key = Self::key(client_run_id, turn_id);
        let entry = self.by_turn.entry(key).or_insert(0);
        if seq > *entry {
            *entry = seq;
        }
    }

    pub fn get(&self, client_run_id: &str, turn_id: &str) -> u64 {
        self.by_turn
            .get(&Self::key(client_run_id, turn_id))
            .copied()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_file_tracks_monotonic_seq() {
        let _guard = crate::test_env_lock();
        let dir = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("AGENT_DOCTOR_CONFIG_DIR");
        std::env::set_var("AGENT_DOCTOR_CONFIG_DIR", dir.path());
        let mut file = CursorFile::default();
        file.note("c1", "t1", 3);
        file.note("c1", "t1", 2);
        assert_eq!(file.get("c1", "t1"), 3);
        file.save().unwrap();
        let loaded = CursorFile::load();
        assert_eq!(loaded.get("c1", "t1"), 3);
        match prev {
            Some(value) => std::env::set_var("AGENT_DOCTOR_CONFIG_DIR", value),
            None => std::env::remove_var("AGENT_DOCTOR_CONFIG_DIR"),
        }
    }
}
