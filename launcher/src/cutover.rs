use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use agent_doctor_release::{
    clear_desktop_quit_request, control_request_path, read_desktop_quit_request_ms,
    write_desktop_quit_request,
};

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

/// True when a cutover was requested (including if the desktop already exited).
pub fn cutover_requested(root: &Path) -> io::Result<bool> {
    Ok(read_cutover_request(root)?.is_some())
}

/// After the supervised child exits, decide whether this is cutover or user quit.
pub fn supervised_exit_after_child_gone(root: &Path) -> io::Result<SupervisedRunExit> {
    if cutover_requested(root)? {
        clear_cutover_request(root)?;
        let _ = clear_desktop_quit_request(root);
        return Ok(SupervisedRunExit::Cutover);
    }
    if read_desktop_quit_request_ms(root).is_some() {
        // Quit was written for cutover but cutover file was already consumed or reordered.
        let _ = clear_desktop_quit_request(root);
        return Ok(SupervisedRunExit::Cutover);
    }
    Ok(SupervisedRunExit::UserQuit)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupervisedRunExit {
    Cutover,
    UserQuit,
}

/// Ask the desktop to exit, wait until `deadline`, then force-kill if needed.
pub fn graceful_stop_child(
    root: &Path,
    child: &mut std::process::Child,
    deadline: Duration,
) -> io::Result<()> {
    let _ = write_desktop_quit_request(root)?;
    let started = std::time::Instant::now();
    while started.elapsed() < deadline {
        if child.try_wait()?.is_some() {
            let _ = clear_desktop_quit_request(root);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = clear_desktop_quit_request(root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_release::write_desktop_quit_request;

    #[test]
    fn child_exit_with_cutover_file_is_cutover_not_user_quit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_cutover_request(root, "gen-next").unwrap();
        let _ = write_desktop_quit_request(root).unwrap();
        assert_eq!(
            supervised_exit_after_child_gone(root).unwrap(),
            SupervisedRunExit::Cutover
        );
        assert!(read_cutover_request(root).unwrap().is_none());
    }

    #[test]
    fn child_exit_with_only_quit_hint_is_still_cutover() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let _ = write_desktop_quit_request(root).unwrap();
        assert_eq!(
            supervised_exit_after_child_gone(root).unwrap(),
            SupervisedRunExit::Cutover
        );
    }

    #[test]
    fn child_exit_without_signals_is_user_quit() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            supervised_exit_after_child_gone(dir.path()).unwrap(),
            SupervisedRunExit::UserQuit
        );
    }
}
