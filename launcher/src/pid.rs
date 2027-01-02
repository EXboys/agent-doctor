use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use agent_doctor_release::launcher_pid_path;

pub fn record_launcher_pid(root: &Path) -> io::Result<()> {
    fs::write(launcher_pid_path(root), format!("{}\n", std::process::id()))
}

pub fn clear_launcher_pid(root: &Path) {
    let _ = fs::remove_file(launcher_pid_path(root));
}

pub fn launcher_is_running(root: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(launcher_pid_path(root)) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        return false;
    };
    process_alive(pid)
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    let pid_arg = pid.to_string();
    Command::new("kill")
        .args(["-0", &pid_arg])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}")])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .any(|line| line.contains(&pid.to_string()))
        })
        .unwrap_or(false)
}
