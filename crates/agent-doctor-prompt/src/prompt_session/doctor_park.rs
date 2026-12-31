//! Disk persistence for built-in doctor tool transcripts (DOCTOR_PARK).
//!
//! The in-memory park stays the hot cache (one quiet hour, no disk read).
//! After a restart the memory is empty, so a parked transcript is restored
//! from disk by thread id, but only when its fingerprint still matches and it
//! is younger than 24 hours. Screenshots (base64 data URLs) are replaced by a
//! short placeholder before writing. Every I/O error silently falls back to
//! the previous memory-only behaviour. No API keys are stored: the transcript
//! holds only conversation and tool messages, and the fingerprint holds the
//! provider id, model, cwd and tool switches.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const PARK_DIR_ENV: &str = "AGENT_DOCTOR_PARK_DIR";
pub const DISK_TTL_MS: u64 = 24 * 60 * 60 * 1000;
pub const MAX_FILE_BYTES: usize = 512 * 1024;
pub const MAX_FILES: usize = 30;
const SCREENSHOT_PLACEHOLDER: &str = "[screenshot omitted on disk restore]";

#[derive(Serialize, Deserialize)]
struct ParkFile {
    fingerprint: String,
    saved_at_unix_ms: u64,
    messages: Vec<serde_json::Value>,
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Directory for parked transcripts. `None` disables disk persistence.
pub fn park_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(PARK_DIR_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    // Unit tests never touch the real Application Support directory unless
    // they point AGENT_DOCTOR_PARK_DIR at a temporary directory.
    if cfg!(test) {
        return None;
    }
    #[allow(unreachable_code)]
    agent_doctor_core::store::agent_doctor_config_dir().map(|dir| dir.join("doctor-park"))
}

fn file_name(id: &str) -> String {
    let safe: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    // Suffix with a stable hash so sanitized ids cannot collide.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{safe}-{hash:016x}.json")
}

fn is_image_data_url(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("data:image/") && trimmed.contains(";base64,")
}

/// Replace base64 image payloads anywhere in the message tree.
pub fn strip_images(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            if is_image_data_url(text) {
                *text = SCREENSHOT_PLACEHOLDER.to_string();
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(strip_images),
        serde_json::Value::Object(map) => map.values_mut().for_each(strip_images),
        _ => {}
    }
}

fn park_files(dir: &Path) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .map(|path| {
            let modified = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            (path, modified)
        })
        .collect()
}

fn saved_at(path: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("saved_at_unix_ms").and_then(|v| v.as_u64())
}

/// Drop expired files, then keep only the newest MAX_FILES.
pub fn prune(dir: &Path, now_ms: u64) {
    let mut files = park_files(dir);
    files.retain(|(path, modified)| {
        let stamp = saved_at(path).unwrap_or(*modified);
        let expired = now_ms.saturating_sub(stamp) >= DISK_TTL_MS || saved_at(path).is_none();
        if expired {
            let _ = std::fs::remove_file(path);
        }
        !expired
    });
    if files.len() > MAX_FILES {
        files.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
        for (path, _) in files.into_iter().skip(MAX_FILES) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn encode(fingerprint: &str, messages: &[serde_json::Value], now_ms: u64) -> Option<String> {
    let mut kept: Vec<serde_json::Value> = messages.to_vec();
    for message in &mut kept {
        strip_images(message);
    }
    loop {
        let file = ParkFile {
            fingerprint: fingerprint.to_string(),
            saved_at_unix_ms: now_ms,
            messages: kept.clone(),
        };
        let text = serde_json::to_string(&file).ok()?;
        if text.len() <= MAX_FILE_BYTES {
            return Some(text);
        }
        if kept.len() <= 1 {
            return None;
        }
        // Drop the oldest messages first, but never start on an orphan tool
        // result whose assistant tool call was just dropped.
        kept.remove(0);
        while kept.len() > 1 && kept[0].get("role").and_then(|r| r.as_str()) == Some("tool") {
            kept.remove(0);
        }
    }
}

fn atomic_write(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            Err(err)
        }
    }
}

/// Persist a transcript. Failures are ignored.
pub fn save(id: &str, fingerprint: &str, messages: &[serde_json::Value]) {
    let Some(dir) = park_dir() else {
        return;
    };
    save_in(&dir, id, fingerprint, messages, now_unix_ms());
}

pub fn save_in(
    dir: &Path,
    id: &str,
    fingerprint: &str,
    messages: &[serde_json::Value],
    now_ms: u64,
) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join(file_name(id));
    match encode(fingerprint, messages, now_ms) {
        Some(text) => {
            let _ = atomic_write(&path, &text);
        }
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    prune(dir, now_ms);
}

/// Load a transcript saved by an earlier process, if fingerprint matches and
/// it is younger than 24 hours.
pub fn load(id: &str, fingerprint: &str) -> Option<Vec<serde_json::Value>> {
    let dir = park_dir()?;
    load_in(&dir, id, fingerprint, now_unix_ms())
}

pub fn load_in(
    dir: &Path,
    id: &str,
    fingerprint: &str,
    now_ms: u64,
) -> Option<Vec<serde_json::Value>> {
    let path = dir.join(file_name(id));
    let text = std::fs::read_to_string(&path).ok()?;
    let Ok(file) = serde_json::from_str::<ParkFile>(&text) else {
        let _ = std::fs::remove_file(&path);
        return None;
    };
    if now_ms.saturating_sub(file.saved_at_unix_ms) >= DISK_TTL_MS {
        let _ = std::fs::remove_file(&path);
        prune(dir, now_ms);
        return None;
    }
    if file.fingerprint != fingerprint || file.messages.is_empty() {
        return None;
    }
    Some(file.messages)
}

pub fn forget(id: &str) {
    let Some(dir) = park_dir() else {
        return;
    };
    let _ = std::fs::remove_file(dir.join(file_name(id)));
}

/// Provider or model changed: drop every parked transcript on disk too.
pub fn forget_all() {
    let Some(dir) = park_dir() else {
        return;
    };
    for (path, _) in park_files(&dir) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct ParkEnv {
        _guard: std::sync::MutexGuard<'static, ()>,
        dir: tempfile::TempDir,
    }

    impl ParkEnv {
        fn new() -> Self {
            let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let dir = tempfile::tempdir().unwrap();
            std::env::set_var(PARK_DIR_ENV, dir.path());
            Self { _guard: guard, dir }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }
    }

    impl Drop for ParkEnv {
        fn drop(&mut self) {
            std::env::remove_var(PARK_DIR_ENV);
        }
    }

    fn transcript() -> Vec<serde_json::Value> {
        vec![
            json!({"role": "user", "content": "看看屏幕"}),
            json!({"role": "assistant", "content": null, "tool_calls": [{"id": "c1"}]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "ok"}),
        ]
    }

    #[test]
    fn restores_from_disk_after_restart_when_fingerprint_matches() {
        let env = ParkEnv::new();
        save("ad-doc-a", "fp-1", &transcript());
        // Simulated restart: memory is empty, only the file remains.
        assert_eq!(load("ad-doc-a", "fp-1"), Some(transcript()));
        assert_eq!(load("ad-doc-a", "fp-other"), None);
        assert_eq!(load("ad-doc-missing", "fp-1"), None);
        let files: Vec<_> = std::fs::read_dir(env.path()).unwrap().collect();
        assert_eq!(files.len(), 1);
        // Atomic write leaves no temp files behind.
        assert!(files.iter().all(|f| f
            .as_ref()
            .unwrap()
            .path()
            .extension()
            .and_then(|e| e.to_str())
            == Some("json")));
    }

    #[test]
    fn screenshots_are_stripped_before_writing() {
        let _env = ParkEnv::new();
        let big = "A".repeat(20_000);
        let messages = vec![json!({
            "role": "user",
            "content": [
                {"type": "text", "text": "screen"},
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{big}")}}
            ]
        })];
        save("ad-doc-shot", "fp", &messages);
        let loaded = load("ad-doc-shot", "fp").unwrap();
        let url = loaded[0]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap();
        assert_eq!(url, SCREENSHOT_PLACEHOLDER);
        assert_eq!(loaded[0]["content"][0]["text"], "screen");
    }

    #[test]
    fn expired_files_are_not_restored_and_are_cleaned() {
        let env = ParkEnv::new();
        let old = now_unix_ms() - DISK_TTL_MS - 1000;
        save_in(env.path(), "ad-doc-old", "fp", &transcript(), old);
        assert!(load_in(env.path(), "ad-doc-old", "fp", now_unix_ms()).is_none());
        assert_eq!(std::fs::read_dir(env.path()).unwrap().count(), 0);

        save_in(env.path(), "ad-doc-old2", "fp", &transcript(), old);
        save_in(env.path(), "ad-doc-new", "fp", &transcript(), now_unix_ms());
        // Writing prunes expired files.
        assert!(load_in(env.path(), "ad-doc-old2", "fp", now_unix_ms()).is_none());
        assert!(load_in(env.path(), "ad-doc-new", "fp", now_unix_ms()).is_some());
    }

    #[test]
    fn oversized_transcripts_drop_oldest_messages_and_stay_bounded() {
        let env = ParkEnv::new();
        let mut messages = Vec::new();
        for i in 0..40 {
            messages
                .push(json!({"role": "user", "content": format!("{i}:{}", "x".repeat(30_000))}));
        }
        save("ad-doc-big", "fp", &messages);
        let path = env.path().join(file_name("ad-doc-big"));
        assert!(std::fs::metadata(&path).unwrap().len() as usize <= MAX_FILE_BYTES);
        let loaded = load("ad-doc-big", "fp").unwrap();
        assert!(loaded.len() < 40);
        assert!(loaded.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .starts_with("39:"));
    }

    #[test]
    fn keeps_at_most_thirty_files_and_forget_removes_one() {
        let env = ParkEnv::new();
        for i in 0..(MAX_FILES + 5) {
            save(&format!("ad-doc-{i}"), "fp", &transcript());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(std::fs::read_dir(env.path()).unwrap().count() <= MAX_FILES);
        save("ad-doc-forget", "fp", &transcript());
        assert!(load("ad-doc-forget", "fp").is_some());
        forget("ad-doc-forget");
        assert!(load("ad-doc-forget", "fp").is_none());
        forget_all();
        assert_eq!(std::fs::read_dir(env.path()).unwrap().count(), 0);
    }

    #[test]
    fn new_doctor_threads_use_separate_disk_files_and_saved_threads_resume() {
        use super::super::doctor::doctor_thread_id as new_id;

        let dir = tempfile::tempdir().unwrap();
        let now = now_unix_ms();
        let legacy = "ad-doc-ps-1";
        let previous = vec![json!({"role": "user", "content": "previous chat"})];
        save_in(dir.path(), legacy, "fp", &previous, now);

        let first = new_id(None);
        let second = new_id(None);
        let third = new_id(Some("another-runtime-thread"));
        let ids = [&first, &second, &third];
        let mut names = std::collections::HashSet::new();
        for (i, id) in ids.iter().enumerate() {
            let parts: Vec<&str> = id.split('-').collect();
            assert_eq!(parts.len(), 7, "{id}");
            assert_eq!(&parts[..3], &["ad", "doc", "ps"]);
            let started = u64::from_str_radix(parts[4], 16).unwrap();
            assert!(started > 1_600_000_000_000 && started <= now_unix_ms());
            assert_eq!(
                u32::from_str_radix(parts[5], 16).unwrap(),
                std::process::id()
            );
            assert_eq!(parts[6].len(), 16);
            assert!(u64::from_str_radix(parts[6], 16).is_ok());
            assert!(id.len() <= 80);
            assert!(id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
            assert!(file_name(id).starts_with(&format!("{id}-")));
            assert!(names.insert(file_name(id)));
            assert!(load_in(dir.path(), id, "fp", now).is_none());
            save_in(
                dir.path(),
                id,
                "fp",
                &[json!({"role": "user", "content": format!("chat {i}")})],
                now,
            );
        }
        for (i, id) in ids.iter().enumerate() {
            let resumed = new_id(Some(id.as_str()));
            assert_eq!(&resumed, *id);
            assert_eq!(
                load_in(dir.path(), &resumed, "fp", now).unwrap()[0]["content"],
                format!("chat {i}")
            );
        }
        let resumed_legacy = new_id(Some("  ad-doc-ps-1  "));
        assert_eq!(resumed_legacy, legacy);
        assert_eq!(
            load_in(dir.path(), &resumed_legacy, "fp", now),
            Some(previous)
        );
    }

    #[test]
    fn corrupt_file_is_ignored() {
        let env = ParkEnv::new();
        std::fs::write(env.path().join(file_name("ad-doc-bad")), "{nope").unwrap();
        assert!(load("ad-doc-bad", "fp").is_none());
    }
}
