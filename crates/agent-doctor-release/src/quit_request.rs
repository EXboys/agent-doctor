use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::paths::desktop_quit_request_path;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Write a quit request for a desktop that started before `issued_at` (now).
pub fn write_desktop_quit_request(root: &Path) -> io::Result<u64> {
    fs::create_dir_all(root)?;
    let issued_at = now_ms();
    fs::write(desktop_quit_request_path(root), format!("{issued_at}\n"))?;
    Ok(issued_at)
}

pub fn read_desktop_quit_request_ms(root: &Path) -> Option<u64> {
    let raw = fs::read_to_string(desktop_quit_request_path(root)).ok()?;
    let line = raw.lines().next()?.trim();
    line.parse().ok()
}

pub fn clear_desktop_quit_request(root: &Path) -> io::Result<()> {
    let path = desktop_quit_request_path(root);
    if path.is_file() {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Drop quit requests that no running desktop could still be acting on.
pub fn clear_stale_desktop_quit_request(root: &Path, desktop_started_ms: u64) -> io::Result<()> {
    let Some(issued) = read_desktop_quit_request_ms(root) else {
        return Ok(());
    };
    if issued <= desktop_started_ms.saturating_sub(500) {
        clear_desktop_quit_request(root)?;
    }
    Ok(())
}

pub fn should_desktop_honor_quit(root: &Path, desktop_started_ms: u64) -> bool {
    read_desktop_quit_request_ms(root)
        .is_some_and(|issued| issued > desktop_started_ms.saturating_sub(200))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_quit_is_cleared_for_new_desktop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let issued = write_desktop_quit_request(root).unwrap();
        let desktop_started = issued.saturating_add(1000);
        clear_stale_desktop_quit_request(root, desktop_started).unwrap();
        assert!(read_desktop_quit_request_ms(root).is_none());
    }

    #[test]
    fn fresh_quit_is_honored_after_desktop_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let desktop_started = now_ms();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let issued = write_desktop_quit_request(root).unwrap();
        assert!(issued > desktop_started);
        assert!(should_desktop_honor_quit(root, desktop_started));
    }

    #[test]
    fn orphan_quit_does_not_affect_later_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let _ = write_desktop_quit_request(root).unwrap();
        let later_start = now_ms().saturating_add(5000);
        clear_stale_desktop_quit_request(root, later_start).unwrap();
        assert!(!should_desktop_honor_quit(root, later_start));
    }
}
