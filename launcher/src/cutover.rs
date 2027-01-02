use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use agent_doctor_release::{control_request_path, desktop_quit_request_path};

pub fn read_cutover_request(root: &Path) -> io::Result<Option<String>> {
    let path = control_request_path(root);
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)?.trim().to_string();
    if text.is_empty() {
        return Ok(None);
    }
    Ok(Some(text))
}

pub fn clear_cutover_request(root: &Path) -> io::Result<()> {
    let path = control_request_path(root);
    if path.is_file() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn write_cutover_request(root: &Path, gen_id: &str) -> io::Result<()> {
    fs::create_dir_all(root)?;
    fs::write(control_request_path(root), gen_id)
}

/// Ask the desktop to exit, wait until `deadline`, then force-kill if needed.
pub fn graceful_stop_child(
    root: &Path,
    child: &mut std::process::Child,
    deadline: Duration,
) -> io::Result<()> {
    let quit = desktop_quit_request_path(root);
    let _ = fs::remove_file(&quit);
    let _ = fs::write(&quit, b"quit\n");
    let started = std::time::Instant::now();
    while started.elapsed() < deadline {
        if child.try_wait()?.is_some() {
            let _ = fs::remove_file(&quit);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_file(&quit);
    Ok(())
}
