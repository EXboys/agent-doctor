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

/// Stable launcher shipped beside resources / used as the installed entry on Windows.
pub fn launcher_exe_name() -> &'static str {
    #[cfg(windows)]
    {
        "agent-doctor-launcher.exe"
    }
    #[cfg(not(windows))]
    {
        "agent-doctor-launcher"
    }
}

/// User-facing installed entry binary (launcher replaces this path after bootstrap).
pub fn user_entry_exe_name() -> &'static str {
    #[cfg(windows)]
    {
        "Agent Doctor.exe"
    }
    #[cfg(target_os = "macos")]
    {
        "agent-doctor-launcher"
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        "agent-doctor-launcher"
    }
}

pub fn desktop_exe_in_generation(gen_dir: &Path) -> PathBuf {
    gen_dir.join(desktop_exe_name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_exe_name_platform_suffix() {
        let name = desktop_exe_name();
        #[cfg(windows)]
        assert!(name.ends_with(".exe"));
        #[cfg(not(windows))]
        assert!(!name.ends_with(".exe"));
    }
}
