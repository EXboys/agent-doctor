use agent_doctor_launcher::child::{spawn_generation, supervise_until_stable};
use agent_doctor_release::{generation_dir, write_current_atomic, CurrentState};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn fake_desktop_script(root: &Path, gen_id: &str, behavior: &str) -> std::io::Result<()> {
    let dir = generation_dir(root, gen_id);
    fs::create_dir_all(&dir)?;
    let script = dir.join("agent-doctor-desktop");
    let ready = agent_doctor_release::ready_signal_path(root, gen_id);
    let body = match behavior {
        "ready" => format!("#!/bin/sh\n: > \"{}\"\nsleep 20\n", ready.display()),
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
    fake_desktop_script(tmp.path(), gen, "ready").unwrap();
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
    assert!(outcome.promoted_to_lkg);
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
    fake_desktop_script(tmp.path(), lkg, "ready").unwrap();
    fake_desktop_script(tmp.path(), pending, "silent").unwrap();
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
    assert!(!outcome.promoted_to_lkg);
    assert!(outcome.failure_reason.is_some());
    let _ = child.kill();
    std::env::remove_var("AGENT_DOCTOR_LAUNCHER_READY_TIMEOUT_MS");
    std::env::remove_var("AGENT_DOCTOR_RELEASE_ROOT");
}

#[cfg(unix)]
#[test]
fn smoke_test_fake_binary_exits_zero() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("AGENT_DOCTOR_RELEASE_ROOT", tmp.path());
    let gen = "gen-smoke";
    let dir = generation_dir(tmp.path(), gen);
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("agent-doctor-desktop");
    fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let mut cmd = Command::new(&script);
    cmd.arg("--smoke-test");
    let status = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    std::env::remove_var("AGENT_DOCTOR_RELEASE_ROOT");
}
