use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::paths::frontend_current_path;

pub const DEFAULT_FRONTEND_RETAIN_EXTRA: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FrontendCurrentState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lkg: Option<String>,
}

pub fn read_frontend_current(home: &Path) -> io::Result<FrontendCurrentState> {
    let path = frontend_current_path(home);
    if !path.is_file() {
        return Ok(FrontendCurrentState::default());
    }
    let raw = fs::read_to_string(&path)?;
    serde_json::from_str(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_frontend_current_atomic(home: &Path, state: &FrontendCurrentState) -> io::Result<()> {
    fs::create_dir_all(home)?;
    let path = frontend_current_path(home);
    let tmp = tmp_path(&path);
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp, json)?;
    replace_file(&tmp, &path)?;
    Ok(())
}

fn replace_file(src: &Path, dest: &Path) -> io::Result<()> {
    fs::copy(src, dest)?;
    fs::remove_file(src)?;
    Ok(())
}

fn tmp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("frontend-current.json");
    path.with_file_name(format!("{name}.tmp-{}", std::process::id()))
}
