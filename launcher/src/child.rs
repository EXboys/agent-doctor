use std::io;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agent_doctor_release::{generation_dir, ready_signal_path};

use crate::desktop_exe::desktop_exe_in_generation;
use crate::timing::{ready_timeout, stability_window};

/// Set on the supervised desktop child so a misconfigured launcher payload cannot recurse.
pub const LAUNCHER_SPAWNED_DESKTOP_ENV: &str = "AGENT_DOCTOR_LAUNCHER_SPAWNED_DESKTOP";

pub fn refuse_if_misconfigured_desktop_payload() -> io::Result<()> {
    match std::env::var(LAUNCHER_SPAWNED_DESKTOP_ENV) {
        Ok(value) if !value.is_empty() && value != "0" => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing recursive launcher invocation (misconfigured desktop payload?)",
        )),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchKind {
    Failed,
    /// User closed the app before the ready handshake finished.
    UserQuitDuringHandshake,
    /// Ready succeeded; user quit during the stability window (not a failed startup).
    UserQuitAfterReady,
    /// Ready handshake and stability window completed.
    ReadyStable,
}

pub struct LaunchOutcome {
    pub launch_kind: LaunchKind,
    pub exit_code: Option<i32>,
    pub failure_reason: Option<String>,
}

impl LaunchOutcome {
    pub fn promoted_to_lkg(&self) -> bool {
        matches!(
            self.launch_kind,
            LaunchKind::ReadyStable | LaunchKind::UserQuitAfterReady
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SpawnIo {
    pub capture_output: bool,
    pub managed: bool,
}

impl SpawnIo {
    pub fn normal_managed() -> Self {
        Self {
            capture_output: false,
            managed: true,
        }
    }

    pub fn smoke_capture() -> Self {
        Self {
            capture_output: true,
            managed: false,
        }
    }
}

pub fn spawn_generation(root: &Path, gen_id: &str, smoke_test_only: bool) -> io::Result<Child> {
    let io = if smoke_test_only {
        SpawnIo::smoke_capture()
    } else {
        SpawnIo::normal_managed()
    };
    spawn_generation_with_io(root, gen_id, smoke_test_only, io)
}

fn spawn_generation_with_io(
    root: &Path,
    gen_id: &str,
    smoke_test_only: bool,
    io: SpawnIo,
) -> io::Result<Child> {
    let exe = desktop_exe_in_generation(&generation_dir(root, gen_id));
    if !exe.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("missing desktop binary: {}", exe.display()),
        ));
    }
    let ready = ready_signal_path(root, gen_id);
    let _ = std::fs::remove_file(&ready);
    let mut cmd = Command::new(&exe);
    cmd.stdin(Stdio::null());
    if smoke_test_only {
        cmd.arg("--smoke-test");
        cmd.env_remove("AGENT_DOCTOR_SKIP_SINGLE_INSTANCE");
    } else {
        cmd.arg("--launcher-ready-signal");
        cmd.arg(&ready);
        cmd.env_remove("AGENT_DOCTOR_SMOKE_TEST");
    }
    if io.managed {
        cmd.env("AGENT_DOCTOR_LAUNCHER_MANAGED", "1");
        cmd.env(LAUNCHER_SPAWNED_DESKTOP_ENV, "1");
    }
    cmd.env("AGENT_DOCTOR_RELEASE_GENERATION", gen_id);
    if io.capture_output {
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
    } else {
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::null());
    }
    cmd.spawn()
}

/// Wait for ready file, stability window, and return whether promotion succeeded.
pub fn supervise_until_stable(root: &Path, gen_id: &str, child: &mut Child) -> LaunchOutcome {
    let ready = ready_signal_path(root, gen_id);
    let started = Instant::now();
    while started.elapsed() < ready_timeout() {
        if crate::shutdown::requested() {
            let _ = crate::cutover::graceful_stop_child(root, child, Duration::from_secs(45));
            return LaunchOutcome {
                launch_kind: LaunchKind::UserQuitDuringHandshake,
                exit_code: None,
                failure_reason: Some("launcher shutdown signal".into()),
            };
        }
        if let Some(code) = poll_exit(child) {
            return LaunchOutcome {
                launch_kind: LaunchKind::UserQuitDuringHandshake,
                exit_code: Some(code),
                failure_reason: None,
            };
        }
        if ready.is_file() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !ready.is_file() {
        let _ = child.kill();
        let _ = child.wait();
        return LaunchOutcome {
            launch_kind: LaunchKind::Failed,
            exit_code: Some(-1),
            failure_reason: Some("ready handshake timeout".into()),
        };
    }
    let stable_start = Instant::now();
    while stable_start.elapsed() < stability_window() {
        if crate::shutdown::requested() {
            let _ = crate::cutover::graceful_stop_child(root, child, Duration::from_secs(45));
            return LaunchOutcome {
                launch_kind: LaunchKind::UserQuitDuringHandshake,
                exit_code: None,
                failure_reason: Some("launcher shutdown signal".into()),
            };
        }
        if let Some(code) = poll_exit(child) {
            if normal_user_exit(code) {
                return LaunchOutcome {
                    launch_kind: LaunchKind::UserQuitAfterReady,
                    exit_code: Some(code),
                    failure_reason: None,
                };
            }
            return LaunchOutcome {
                launch_kind: LaunchKind::Failed,
                exit_code: Some(code),
                failure_reason: Some("crashed during stability window".into()),
            };
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    LaunchOutcome {
        launch_kind: LaunchKind::ReadyStable,
        exit_code: None,
        failure_reason: None,
    }
}

fn normal_user_exit(code: i32) -> bool {
    code == 0
}

pub fn wait_child(child: &mut Child) -> Option<i32> {
    match child.wait() {
        Ok(status) => status.code(),
        Err(_) => Some(-1),
    }
}

fn poll_exit(child: &mut Child) -> Option<i32> {
    match child.try_wait() {
        Ok(Some(status)) => status.code(),
        Ok(None) => None,
        Err(_) => Some(-1),
    }
}

pub fn run_smoke_test(root: &Path, gen_id: &str) -> io::Result<i32> {
    let mut child = spawn_generation_with_io(root, gen_id, true, SpawnIo::smoke_capture())?;
    let stderr = child.stderr.take();
    let stdout = child.stdout.take();
    let code = wait_child(&mut child).unwrap_or(-1);
    if code != 0 {
        let mut detail = String::new();
        if let Some(mut err) = stderr {
            let _ = err.read_to_string(&mut detail);
        }
        if detail.trim().is_empty() {
            if let Some(mut out) = stdout {
                let _ = out.read_to_string(&mut detail);
            }
        }
        if !detail.trim().is_empty() {
            let _ = writeln!(io::stderr(), "--- smoke-test output ---\n{detail}");
        }
    }
    Ok(code)
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    #[test]
    fn refuses_when_spawned_as_desktop_child() {
        unsafe { std::env::set_var(LAUNCHER_SPAWNED_DESKTOP_ENV, "1") };
        assert!(refuse_if_misconfigured_desktop_payload().is_err());
        unsafe { std::env::remove_var(LAUNCHER_SPAWNED_DESKTOP_ENV) };
        assert!(refuse_if_misconfigured_desktop_payload().is_ok());
    }
}
