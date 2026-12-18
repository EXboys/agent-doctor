//! Six-clock per-action latency ledger for computer-use turns.
//!
//! Records strictly numeric stage timings plus the tool name and outcome into
//! `agent_doctor_config_dir()/computer-clocks.jsonl`. Never writes prompt text,
//! screenshots, file paths, app text, or secrets.
//!
//! Idea reference: `walidboulanouar/freefall` (`src/freefall/clock.py`, MIT).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::store::agent_doctor_config_dir;

const CLOCK_FILE: &str = "computer-clocks.jsonl";
const MAX_FILE_BYTES: u64 = 512 * 1024;
const KEEP_RECENT_LINES: usize = 200;

static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// One timing entry covering the six pipeline stages (in milliseconds).
/// Omitted stages are serialized as `null` when not applicable to a source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockRecord {
    pub ts_ms: u64,
    /// Origin of the record, e.g. `"hand"`, `"instant"`, `"agent"`.
    pub source: String,
    pub tool: String,
    pub mode: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observe_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub infer_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dispatch_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback_ms: Option<u64>,
    pub total_ms: u64,
}

impl ClockRecord {
    pub fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

fn clock_path() -> Option<PathBuf> {
    Some(agent_doctor_config_dir()?.join(CLOCK_FILE))
}

/// Append one timing record to `computer-clocks.jsonl`. Errors are ignored so
/// telemetry can never break or slow down a live action.
pub fn record_clock(record: &ClockRecord) {
    let Some(path) = clock_path() else {
        return;
    };
    let Ok(line) = serde_json::to_string(record) else {
        return;
    };
    let Ok(_guard) = WRITE_LOCK.lock() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{line}");
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_FILE_BYTES {
            trim_file(&path);
        }
    }
}

fn trim_file(path: &PathBuf) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(KEEP_RECENT_LINES);
    let mut trimmed = lines[start..].join("\n");
    if !trimmed.is_empty() {
        trimmed.push('\n');
    }
    let _ = fs::write(path, trimmed);
}

/// Read up to `limit` most recent clock records (newest last).
pub fn recent_clocks(limit: usize) -> Vec<ClockRecord> {
    let Some(path) = clock_path() else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let parsed: Vec<ClockRecord> = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<ClockRecord>(line).ok())
        .collect();
    let cap = limit.clamp(1, 500);
    let start = parsed.len().saturating_sub(cap);
    parsed[start..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_record_round_trips_without_empty_fields() {
        let rec = ClockRecord {
            ts_ms: 1_700_000_000_000,
            source: "hand".into(),
            tool: "screen_scroll".into(),
            mode: "drive".into(),
            ok: true,
            dispatch_ms: Some(3),
            total_ms: 4,
            ..Default::default()
        };
        let json = serde_json::to_string(&rec).unwrap();
        assert!(!json.contains("infer_ms"));
        assert!(json.contains("\"dispatch_ms\":3"));
        let back: ClockRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rec);
    }
}
