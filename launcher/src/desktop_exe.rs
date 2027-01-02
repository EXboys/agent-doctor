use std::path::{Path, PathBuf};

/// Desktop binary name inside each generation directory.
pub fn desktop_exe_name() -> &'static str {
    #[cfg(windows)]
    {
        "agent-doctor-desktop.exe"
    }
    #[cfg(not(windows))]
    {
        "agent-doctor-desktop"
    }
}

pub fn desktop_exe_in_generation(gen_dir: &Path) -> PathBuf {
    gen_dir.join(desktop_exe_name())
}
