//! Unix-only integration tests (shell-based fake desktop binaries).

#![cfg(unix)]

use agent_doctor_launcher::child::{spawn_generation, supervise_until_stable};
use agent_doctor_launcher::desktop_exe::desktop_exe_name;
use agent_doctor_release::{generation_dir, write_current_atomic, CurrentState};
use std::fs;
use std::io::Write;
use std::path::Path;

fn fake_desktop_binary(root: &Path, gen_id: &str, behavior: &str) -> std::io::Result<()> {
    let dir = generation_dir(root, gen_id);
    fs::create_dir_all(&dir)?;
    let script = dir.join(desktop_exe_name());
    let body = match behavior {
        "ready" => "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--launcher-ready-signal\" ]; then\n    shift\n    echo ready > \"$1\"\n    break\n  fi\n  shift\n done\nsleep 20\n".to_string(),
        "crash" => "#!/bin/sh\nexit 1\n".to_string(),
        _ => "#!/bin/sh\nsleep 60\n".to_string(),
    };
    let mut file = fs::File::create(&script)?;
    file.write_all(body.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[test]
fn promotes_generation_when_ready_signal_arrives() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("AGENT_DOCTOR_RELEASE_ROOT", tmp.path());
    std::env::set_var("AGENT_DOCTOR_LAUNCHER_STABILITY_MS", "200");
    let gen = "gen-test-ready";
    fake_desktop_binary(tmp.path(), gen, "ready").unwrap();
    write_current_atomic(
        tmp.path(),
        &CurrentState {
            active: Some(gen.into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut child = spawn_generation(tmp.path(), gen, false).unwrap();
    let outcome = supervise_until_stable(tmp.path(), gen, &mut child);
    assert!(outcome.promoted_to_lkg());
    let _ = child.kill();
    std::env::remove_var("AGENT_DOCTOR_LAUNCHER_STABILITY_MS");
    std::env::remove_var("AGENT_DOCTOR_RELEASE_ROOT");
}

#[test]
fn rolls_back_state_when_handshake_times_out() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("AGENT_DOCTOR_RELEASE_ROOT", tmp.path());
    std::env::set_var("AGENT_DOCTOR_LAUNCHER_READY_TIMEOUT_MS", "400");
    let lkg = "gen-lkg";
    let pending = "gen-pending";
    fake_desktop_binary(tmp.path(), lkg, "ready").unwrap();
    fake_desktop_binary(tmp.path(), pending, "silent").unwrap();
    write_current_atomic(
        tmp.path(),
        &CurrentState {
            active: Some(lkg.into()),
            lkg: Some(lkg.into()),
            pending: Some(pending.into()),
            last_failure: None,
        },
    )
    .unwrap();
    let mut child = spawn_generation(tmp.path(), pending, false).unwrap();
    let outcome = supervise_until_stable(tmp.path(), pending, &mut child);
    assert!(!outcome.promoted_to_lkg());
    assert!(outcome.failure_reason.is_some());
    let _ = child.kill();
    std::env::remove_var("AGENT_DOCTOR_LAUNCHER_READY_TIMEOUT_MS");
    std::env::remove_var("AGENT_DOCTOR_RELEASE_ROOT");
}
