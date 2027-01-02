//! Seed the release layout after NSIS/install copies the stable launcher over the desktop exe.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use agent_doctor_release::{generation_dir, read_current, write_current_atomic, CurrentState};

use crate::desktop_exe::{desktop_exe_in_generation, desktop_exe_name, user_entry_exe_name};

pub fn run_bootstrap(install_dir: &Path) -> io::Result<()> {
    let root = agent_doctor_release::effective_release_root()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "release root unavailable"))?;
    if read_current(&root)?.active.is_some() {
        return Ok(());
    }
    let desktop_src = find_installed_desktop(install_dir)?;
    let gen_id = format!(
        "gen-install-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    );
    let gen_dir = generation_dir(&root, &gen_id);
    fs::create_dir_all(&gen_dir)?;
    fs::copy(&desktop_src, desktop_exe_in_generation(&gen_dir))?;
    let state = CurrentState {
        active: Some(gen_id.clone()),
        lkg: Some(gen_id),
        pending: None,
        last_failure: None,
    };
    write_current_atomic(&root, &state)?;
    Ok(())
}

/// After bootstrap, replace the user-facing exe in `install_dir` with the launcher.
pub fn install_launcher_entry(install_dir: &Path, launcher_src: &Path) -> io::Result<()> {
    let entry = install_dir.join(user_entry_exe_name());
    if !launcher_src.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("launcher binary missing: {}", launcher_src.display()),
        ));
    }
    fs::copy(launcher_src, &entry)?;
    Ok(())
}

fn find_installed_desktop(install_dir: &Path) -> io::Result<std::path::PathBuf> {
    let candidates = [
        install_dir.join(user_entry_exe_name()),
        install_dir.join(desktop_exe_name()),
    ];
    for path in candidates {
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("no desktop binary under {}", install_dir.display()),
    ))
}
