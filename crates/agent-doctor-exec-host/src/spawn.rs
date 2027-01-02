//! Start the execution host detached from the desktop process tree.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};

use crate::discovery::{default_port, fresh_discovery, resolve_live_discovery, write_discovery};
use crate::server::run_server;

/// Path candidates for the host binary beside the desktop or CLI install.
pub fn host_binary_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            #[cfg(windows)]
            {
                out.push(dir.join("agent-doctor-exec-host.exe"));
                out.push(dir.join("resources/agent-doctor-exec-host.exe"));
            }
            #[cfg(not(windows))]
            {
                out.push(dir.join("agent-doctor-exec-host"));
                out.push(dir.join("../Resources/agent-doctor-exec-host"));
                out.push(dir.join("resources/agent-doctor-exec-host"));
            }
        }
    }
    if let Ok(root) = std::env::var("CARGO_MANIFEST_DIR") {
        let workspace = Path::new(&root)
            .ancestors()
            .nth(1)
            .unwrap_or(Path::new(&root));
        out.push(workspace.join("target/debug/agent-doctor-exec-host"));
        out.push(workspace.join("target/release/agent-doctor-exec-host"));
    }
    out
}

pub fn resolve_host_binary() -> Option<PathBuf> {
    host_binary_candidates()
        .into_iter()
        .find(|path| path.is_file())
}

/// Ensure a live host is reachable, spawning one when needed.
pub fn ensure_exec_host() -> Result<crate::discovery::ExecHostDiscovery> {
    if let Some(disc) = resolve_live_discovery() {
        return Ok(disc);
    }
    if let Some(bin) = resolve_host_binary() {
        spawn_detached(&bin)?;
        for _ in 0..40 {
            if let Some(disc) = resolve_live_discovery() {
                return Ok(disc);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    // Dev / tests: run in-process when no binary is bundled.
    let port = default_port();
    let disc = fresh_discovery(port);
    write_discovery(&disc)?;
    let store_path = crate::discovery::turn_db_path().context("turn db path")?;
    let auth = disc.token.clone();
    std::thread::Builder::new()
        .name("ad-exec-host-embedded".into())
        .spawn(move || {
            let _ = run_server(port, &auth, &store_path);
            crate::discovery::remove_discovery();
        })
        .context("spawn embedded exec host")?;
    for _ in 0..40 {
        if let Some(live) = resolve_live_discovery() {
            return Ok(live);
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    Ok(disc)
}

#[cfg(windows)]
pub(crate) fn windows_detached_creation_flags() -> u32 {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
}

pub fn spawn_detached(program: &Path) -> Result<()> {
    let mut cmd = Command::new(program);
    cmd.arg("run")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_detached_creation_flags());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    cmd.spawn()
        .with_context(|| format!("spawn {}", program.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(windows)]
    fn detached_spawn_flags_include_new_process_group() {
        assert_eq!(super::windows_detached_creation_flags(), 0x0800_0200);
    }

    #[test]
    #[cfg(not(windows))]
    fn detached_spawn_flags_are_windows_only() {}
}
