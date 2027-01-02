//! Seed the release layout after NSIS/install copies the stable launcher over the desktop exe.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_doctor_release::{generation_dir, read_current, write_current_atomic};

use crate::desktop_exe::{
    desktop_exe_in_generation, desktop_exe_name, launcher_exe_name, user_entry_exe_name,
};

/// Bundled launcher location: Tauri maps `resources/*` to `$INSTDIR` (empty target),
/// with `$INSTDIR\resources\*` kept for older installers.
pub fn find_bundled_launcher(install_dir: &Path) -> Option<PathBuf> {
    let mut candidates = vec![
        install_dir.join(launcher_exe_name()),
        install_dir.join("resources").join(launcher_exe_name()),
    ];
    if install_dir.extension().and_then(|e| e.to_str()) == Some("app") {
        candidates.push(
            install_dir
                .join("Contents")
                .join("Resources")
                .join(launcher_exe_name()),
        );
        candidates.push(
            install_dir
                .join("Contents")
                .join("MacOS")
                .join(launcher_exe_name()),
        );
    } else if install_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "MacOS")
    {
        if let Some(contents) = install_dir.parent() {
            candidates.push(install_dir.join(launcher_exe_name()));
            candidates.push(contents.join("Resources").join(launcher_exe_name()));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn run_bootstrap(install_dir: &Path) -> io::Result<()> {
    let root = agent_doctor_release::effective_release_root()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "release root unavailable"))?;
    let bundled_launcher = find_bundled_launcher(install_dir).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "bundled launcher not under {} (checked install root and resources/)",
                install_dir.display()
            ),
        )
    })?;

    if let Some(entry) = find_entry_desktop_to_stage(install_dir) {
        if !same_launcher_binary(&entry, &bundled_launcher)? {
            stage_installed_desktop(&root, &entry)?;
        }
    }

    install_launcher_entry(install_dir, &bundled_launcher)
}

fn stage_installed_desktop(root: &Path, desktop_src: &Path) -> io::Result<()> {
    let gen_id = format!(
        "gen-install-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    );
    let gen_dir = generation_dir(root, &gen_id);
    fs::create_dir_all(&gen_dir)?;
    fs::copy(desktop_src, desktop_exe_in_generation(&gen_dir))?;

    let mut state = read_current(root)?;
    if state.active.is_none() {
        state.active = Some(gen_id.clone());
        state.lkg = Some(gen_id);
        state.pending = None;
    } else {
        state.pending = Some(gen_id);
    }
    write_current_atomic(root, &state)?;
    Ok(())
}

/// After bootstrap, replace the user-facing exe in `install_dir` with the launcher.
pub fn install_launcher_entry(install_dir: &Path, launcher_src: &Path) -> io::Result<()> {
    let entry = install_entry_path(install_dir);
    if !launcher_src.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("launcher binary missing: {}", launcher_src.display()),
        ));
    }
    fs::copy(launcher_src, &entry)?;
    Ok(())
}

fn install_entry_path(install_dir: &Path) -> PathBuf {
    let preferred = install_dir.join("Agent Doctor.exe");
    if cfg!(windows) || preferred.is_file() {
        return preferred;
    }
    install_dir.join(user_entry_exe_name())
}

fn find_entry_desktop_to_stage(install_dir: &Path) -> Option<PathBuf> {
    let bundled = find_bundled_launcher(install_dir);
    let mut extra = Vec::new();
    if install_dir.extension().and_then(|e| e.to_str()) == Some("app") {
        extra.push(
            install_dir
                .join("Contents")
                .join("Resources")
                .join(crate::app_bundle::LAUNCHER_PAYLOAD_DIR)
                .join(desktop_exe_name()),
        );
    }
    for path in [
        install_dir.join("Agent Doctor.exe"),
        install_dir.join(desktop_exe_name()),
        install_dir.join(user_entry_exe_name()),
    ]
    .into_iter()
    .chain(extra)
    {
        if !path.is_file() {
            continue;
        }
        if bundled.as_ref() == Some(&path) {
            continue;
        }
        return Some(path);
    }
    None
}

fn same_launcher_binary(entry: &Path, bundled_launcher: &Path) -> io::Result<bool> {
    if entry == bundled_launcher {
        return Ok(true);
    }
    let (a, b) = (fs::metadata(entry)?, fs::metadata(bundled_launcher)?);
    if a.len() != b.len() {
        return Ok(false);
    }
    Ok(fs::read(entry)? == fs::read(bundled_launcher)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_release::{generation_dir, write_current_atomic, CurrentState};

    #[test]
    fn finds_launcher_at_install_root() {
        let dir = tempfile::tempdir().unwrap();
        let launcher = dir.path().join(launcher_exe_name());
        fs::write(&launcher, b"launcher").unwrap();
        assert_eq!(find_bundled_launcher(dir.path()).unwrap(), launcher);
    }

    #[test]
    fn finds_launcher_under_resources_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("resources");
        fs::create_dir_all(&nested).unwrap();
        let launcher = nested.join(launcher_exe_name());
        fs::write(&launcher, b"launcher").unwrap();
        assert_eq!(find_bundled_launcher(dir.path()).unwrap(), launcher);
    }

    #[test]
    fn upgrade_stages_pending_when_active_exists() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("AGENT_DOCTOR_RELEASE_ROOT", dir.path());
        write_current_atomic(
            dir.path(),
            &CurrentState {
                active: Some("gen-old".into()),
                lkg: Some("gen-old".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let install = dir.path().join("install");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join(launcher_exe_name()), b"launcher-bytes").unwrap();
        // Simulate the Windows installer layout where the entry exe is not the launcher name.
        fs::write(install.join("Agent Doctor.exe"), b"desktop-v2").unwrap();

        run_bootstrap(&install).unwrap();
        let state = read_current(dir.path()).unwrap();
        assert_eq!(state.active.as_deref(), Some("gen-old"));
        assert!(state
            .pending
            .as_ref()
            .is_some_and(|p| p.starts_with("gen-install-")));
        let gen = state.pending.unwrap();
        assert!(generation_dir(dir.path(), &gen)
            .join(desktop_exe_name())
            .is_file());
        std::env::remove_var("AGENT_DOCTOR_RELEASE_ROOT");
    }
}
