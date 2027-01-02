use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::current_json_path;

pub const DEFAULT_RETAIN_EXTRA: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationRef {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FailureRecord {
    pub generation: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CurrentState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lkg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure: Option<FailureRecord>,
}

pub fn read_current(root: &Path) -> io::Result<CurrentState> {
    let path = current_json_path(root);
    if !path.is_file() {
        return Ok(CurrentState::default());
    }
    let raw = fs::read_to_string(&path)?;
    serde_json::from_str(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_current_atomic(root: &Path, state: &CurrentState) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let path = current_json_path(root);
    let tmp = tmp_path(&path);
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp, json)?;
    replace_file(&tmp, &path)?;
    Ok(())
}

/// Replace `dest` with the contents of `src` (Windows cannot rename over an existing file).
fn replace_file(src: &Path, dest: &Path) -> io::Result<()> {
    if dest.exists() {
        fs::remove_file(dest)?;
    }
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    fs::copy(src, dest)?;
    fs::remove_file(src)?;
    Ok(())
}

fn tmp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("current.json");
    path.with_file_name(format!("{name}.tmp-{}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let state = CurrentState {
            active: Some("gen-a".into()),
            lkg: Some("gen-a".into()),
            ..Default::default()
        };
        write_current_atomic(root, &state).unwrap();
        let loaded = read_current(root).unwrap();
        assert_eq!(loaded, state);
    }

    #[test]
    fn atomic_write_twice_replaces_previous() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_current_atomic(
            root,
            &CurrentState {
                active: Some("gen-1".into()),
                lkg: Some("gen-1".into()),
                ..Default::default()
            },
        )
        .unwrap();
        write_current_atomic(
            root,
            &CurrentState {
                active: Some("gen-2".into()),
                lkg: Some("gen-2".into()),
                pending: Some("gen-3".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let loaded = read_current(root).unwrap();
        assert_eq!(loaded.active.as_deref(), Some("gen-2"));
        assert_eq!(loaded.pending.as_deref(), Some("gen-3"));
    }

    #[test]
    fn missing_current_is_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_current(dir.path()).unwrap(), CurrentState::default());
    }
}
