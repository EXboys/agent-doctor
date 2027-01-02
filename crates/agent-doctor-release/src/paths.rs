use std::env;
use std::path::{Path, PathBuf};

/// Cross-platform release root, e.g. `%LOCALAPPDATA%\AgentDoctor` on Windows.
pub fn agent_doctor_release_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        return env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("AgentDoctor"));
    }
    #[cfg(target_os = "macos")]
    {
        return dirs::home_dir().map(|home| {
            home.join("Library")
                .join("Application Support")
                .join("AgentDoctor")
        });
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
            .map(|base| base.join("AgentDoctor"))
    }
}

/// Override release root for tests (`AGENT_DOCTOR_RELEASE_ROOT`).
pub fn effective_release_root() -> Option<PathBuf> {
    env::var_os("AGENT_DOCTOR_RELEASE_ROOT")
        .map(PathBuf::from)
        .or_else(agent_doctor_release_root)
}

pub fn releases_dir(root: &Path) -> PathBuf {
    root.join("releases")
}

pub fn current_json_path(root: &Path) -> PathBuf {
    root.join("current.json")
}

/// Launcher watches this file; publish writes the target generation id to request cutover.
pub fn control_request_path(root: &Path) -> PathBuf {
    root.join("launcher-cutover.request")
}

/// Desktop polls this file and exits gracefully when the launcher needs cutover.
pub fn desktop_quit_request_path(root: &Path) -> PathBuf {
    root.join("desktop-quit.request")
}

pub fn launcher_pid_path(root: &Path) -> PathBuf {
    root.join("launcher.pid")
}

pub fn generation_dir(root: &Path, gen_id: &str) -> PathBuf {
    releases_dir(root).join(gen_id)
}

pub fn ready_signal_path(root: &Path, gen_id: &str) -> PathBuf {
    generation_dir(root, gen_id).join("launcher-ready.signal")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_root_override_wins() {
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("AGENT_DOCTOR_RELEASE_ROOT", tmp.path());
        assert_eq!(effective_release_root().unwrap(), tmp.path().to_path_buf());
        std::env::remove_var("AGENT_DOCTOR_RELEASE_ROOT");
    }
}
