use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Context, Result};

use crate::exec::{run_probe_cached, VERSION_PROBE_TIMEOUT};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Copy an executable into `dest` via a sibling temp file and rename.
///
/// Overwriting a signed Mach-O binary in place (`fs::copy` directly to `dest`)
/// mutates the existing inode. On Apple Silicon macOS, any running child still
/// holding that vnode — or a cached kernel code-signature blob — makes later
/// launches die with `SIGKILL (Code Signature Invalid)`. Renaming a temp file
/// always installs a fresh inode.
pub(crate) fn atomic_copy_executable(source: &Path, dest: &Path) -> Result<()> {
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }

    let name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("agent-doctor");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.tmp.{}.{seq}", std::process::id()));

    let copy_result = (|| -> Result<()> {
        fs::copy(source, &tmp).with_context(|| {
            format!(
                "copy {} → {} (staging for {})",
                source.display(),
                tmp.display(),
                dest.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;
        }
        replace_file(&tmp, dest)?;
        Ok(())
    })();

    if copy_result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    copy_result
}

#[cfg(unix)]
fn replace_file(tmp: &Path, dest: &Path) -> Result<()> {
    fs::rename(tmp, dest).with_context(|| format!("rename {} → {}", tmp.display(), dest.display()))
}

#[cfg(windows)]
fn replace_file(tmp: &Path, dest: &Path) -> Result<()> {
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(tmp, dest).with_context(|| format!("rename {} → {}", tmp.display(), dest.display()))
}

/// Cached `--version` launch check for an Agent Doctor CLI binary.
///
/// Healthy binaries are probed once per `(path, mtime, size)` and served from
/// `run_probe_cached` afterwards. Failed launches are never cached.
pub(crate) fn is_runnable_agent_doctor_cli(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(output) = run_probe_cached(path, &["--version"], VERSION_PROBE_TIMEOUT) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .to_ascii_lowercase();
    text.contains("agent-doctor")
}

/// Ensure `dest` holds a runnable managed copy of `resolved`.
///
/// - When `should_refresh` is false and `dest` starts cleanly, `dest` is kept.
/// - When `dest` is missing, stale, or fails `--version`, `resolved` is
///   installed atomically into a fresh inode and probed again.
/// - If the managed copy still cannot start, retries once after unlinking
///   `dest`, then falls back to `resolved` only if `resolved` itself starts.
pub(crate) fn sync_managed_cli(
    resolved: &Path,
    dest: &Path,
    should_refresh: bool,
) -> Result<PathBuf> {
    let dest_healthy = dest.is_file() && is_runnable_agent_doctor_cli(dest);
    if !should_refresh && dest_healthy {
        return Ok(dest.to_path_buf());
    }

    atomic_copy_executable(resolved, dest).with_context(|| {
        format!(
            "copy {} → {} for stable MCP command",
            resolved.display(),
            dest.display()
        )
    })?;
    if is_runnable_agent_doctor_cli(dest) {
        return Ok(dest.to_path_buf());
    }

    // One self-heal pass: unlink any poisoned target entry and write again.
    let _ = fs::remove_file(dest);
    atomic_copy_executable(resolved, dest).with_context(|| {
        format!(
            "re-copy {} → {} after failed launch check",
            resolved.display(),
            dest.display()
        )
    })?;
    if is_runnable_agent_doctor_cli(dest) {
        return Ok(dest.to_path_buf());
    }

    if is_runnable_agent_doctor_cli(resolved) {
        return Ok(resolved.to_path_buf());
    }
    bail!(
        "Agent Doctor CLI at {} could not start (`--version` failed)",
        dest.display()
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use tempfile::tempdir;

    fn write_script(path: &Path, body: &str) {
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn atomic_copy_installs_a_new_inode() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src-cli");
        let dest = dir.path().join("bin").join("agent-doctor");
        write_script(&src, "#!/bin/sh\necho 'agent-doctor 0.1.99'\n");
        atomic_copy_executable(&src, &dest).unwrap();
        let first_ino = fs::metadata(&dest).unwrap().ino();

        write_script(&src, "#!/bin/sh\necho 'agent-doctor 0.1.100'\n");
        atomic_copy_executable(&src, &dest).unwrap();
        let second_ino = fs::metadata(&dest).unwrap().ino();

        assert_ne!(
            first_ino, second_ino,
            "replacing a binary must swap to a fresh inode instead of overwriting in place"
        );
    }

    #[test]
    fn sync_self_heals_an_unrunnable_dest_even_without_refresh_flag() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("good-cli");
        let dest = dir.path().join("bin").join("agent-doctor");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();

        write_script(&src, "#!/bin/sh\necho 'agent-doctor 0.1.103'\n");
        write_script(&dest, "#!/bin/sh\nexit 137\n");
        let broken_ino = fs::metadata(&dest).unwrap().ino();

        let chosen = sync_managed_cli(&src, &dest, false).unwrap();
        assert_eq!(chosen, dest);
        assert_ne!(fs::metadata(&dest).unwrap().ino(), broken_ino);
        assert!(is_runnable_agent_doctor_cli(&dest));
    }

    #[test]
    fn sync_keeps_healthy_dest_untouched_when_no_refresh_is_needed() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src-cli");
        let dest = dir.path().join("bin").join("agent-doctor");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();

        write_script(&src, "#!/bin/sh\necho 'agent-doctor 0.1.103'\n");
        write_script(&dest, "#!/bin/sh\necho 'agent-doctor 0.1.103'\n");
        let original_ino = fs::metadata(&dest).unwrap().ino();

        let chosen = sync_managed_cli(&src, &dest, false).unwrap();
        assert_eq!(chosen, dest);
        assert_eq!(fs::metadata(&dest).unwrap().ino(), original_ino);
    }

    #[test]
    fn sync_fails_when_neither_dest_nor_source_can_start() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("broken-src");
        let dest = dir.path().join("bin").join("agent-doctor");
        write_script(&src, "#!/bin/sh\nexit 137\n");

        let err = sync_managed_cli(&src, &dest, true).unwrap_err();
        assert!(err.to_string().contains("could not start"));
    }
}
