use std::env;
use std::path::{Path, PathBuf};

use crate::adapters::util::home_join;

/// `~/.agent-doctor` (user-owned customization and staged frontends).
pub fn default_agent_doctor_home() -> PathBuf {
    home_join(".agent-doctor")
}

/// Override for tests (`AGENT_DOCTOR_HOME`).
pub fn effective_agent_doctor_home() -> PathBuf {
    env::var_os("AGENT_DOCTOR_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(default_agent_doctor_home)
}

pub fn frontend_releases_dir(home: &Path) -> PathBuf {
    home.join("frontend-releases")
}

pub fn frontend_current_path(home: &Path) -> PathBuf {
    home.join("frontend-current.json")
}

pub fn frontend_generation_dir(home: &Path, gen_id: &str) -> PathBuf {
    frontend_releases_dir(home).join(gen_id)
}
