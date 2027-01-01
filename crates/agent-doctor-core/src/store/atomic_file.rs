//! Cross-process, cross-thread safe file updates.
//!
//! A read-modify-write on a shared config file (for example
//! `workspaces.yaml`, which the desktop windows, the CLI and MCP servers can
//! all touch) needs two guarantees:
//!
//! 1. **Exclusion over the whole read-modify-write.** An exclusive lock on a
//!    *sidecar* lock file (`<file>.lock`) is held from before the read until
//!    after the write. Locking the data file itself would not work: the atomic
//!    replace swaps in a new inode, so a waiter holding the old inode would no
//!    longer exclude anyone.
//! 2. **No torn reads.** New contents go to a temp file in the same directory,
//!    are flushed with `sync_all`, and then replace the target with one
//!    rename (`MoveFileExW` with replace on Windows). Readers therefore see
//!    either the old or the new file, never a half-written one.
//!
//! The lock is re-entrant for the same thread, so a locked update may call
//! another locked update on the same file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::ThreadId;

use anyhow::{Context, Result};

/// Sidecar lock file for `path` (`workspaces.yaml` -> `workspaces.yaml.lock`).
pub fn lock_path_for(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

/// Replace `path` with `bytes` atomically: temp file in the same directory,
/// `sync_all`, then rename over the target. Existing permissions are kept;
/// a new file is created as `0o644` on Unix.
pub fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;

    let mut tmp = tempfile::Builder::new()
        .prefix(".ad-atomic-")
        .tempfile_in(parent)
        .with_context(|| format!("failed to create a temp file next to {}", path.display()))?;
    apply_permissions(tmp.as_file(), path)?;
    tmp.write_all(bytes)
        .with_context(|| format!("failed to write {}", tmp.path().display()))?;
    tmp.as_file()
        .sync_all()
        .with_context(|| format!("failed to flush {}", tmp.path().display()))?;
    persist_with_retry(tmp, path)?;
    sync_dir(parent);
    Ok(())
}

fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn apply_permissions(file: &File, target: &Path) -> Result<()> {
    if let Ok(meta) = fs::metadata(target) {
        file.set_permissions(meta.permissions())
            .with_context(|| format!("failed to copy permissions of {}", target.display()))?;
        return Ok(());
    }
    // tempfile creates files owner-only (0600). Give a new shared config the
    // usual 0644 instead; the umask still applies on top of it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o644))
            .with_context(|| format!("failed to set permissions for {}", target.display()))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

fn persist_with_retry(tmp: tempfile::NamedTempFile, path: &Path) -> Result<()> {
    let mut tmp = tmp;
    let mut attempt = 0;
    loop {
        match tmp.persist(path) {
            Ok(_) => return Ok(()),
            Err(err) => {
                // On Windows a replace fails while another process has the
                // target open without FILE_SHARE_DELETE (or an indexer holds
                // it). Those windows are short, so retry briefly.
                attempt += 1;
                if attempt >= 20 || !is_transient_replace_error(&err.error) {
                    return Err(err.error)
                        .with_context(|| format!("failed to replace {}", path.display()));
                }
                tmp = err.file;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
    }
}

fn is_transient_replace_error(err: &std::io::Error) -> bool {
    cfg!(windows)
        && matches!(
            err.kind(),
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::AlreadyExists
        )
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    // Make the rename itself durable. Best effort: some filesystems refuse it.
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

// ---------------------------------------------------------------------------
// Locking
// ---------------------------------------------------------------------------

#[derive(Default)]
struct GateState {
    owner: Option<ThreadId>,
    depth: usize,
    file: Option<File>,
}

/// In-process re-entrant gate for one lock file. Threads of this process queue
/// here; the OS file lock then excludes other processes.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    freed: Condvar,
}

fn gates() -> &'static Mutex<HashMap<PathBuf, Arc<Gate>>> {
    static GATES: OnceLock<Mutex<HashMap<PathBuf, Arc<Gate>>>> = OnceLock::new();
    GATES.get_or_init(|| Mutex::new(HashMap::new()))
}

thread_local! {
    /// Gates this thread currently holds (for re-entrancy bookkeeping only).
    static HELD: RefCell<Vec<Arc<Gate>>> = const { RefCell::new(Vec::new()) };
}

/// Exclusive lock on a sidecar lock file. Released on drop.
pub struct FileLock {
    gate: Arc<Gate>,
}

impl FileLock {
    /// Block until this thread holds the exclusive lock for `path`'s sidecar.
    pub fn acquire(path: &Path) -> Result<Self> {
        let lock_path = lock_path_for(path);
        let key = absolute_key(&lock_path);
        let gate = {
            let mut map = gates().lock().unwrap_or_else(|p| p.into_inner());
            Arc::clone(map.entry(key).or_default())
        };

        let me = std::thread::current().id();
        let mut state = gate.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.owner == Some(me) {
            state.depth += 1;
        } else {
            while state.owner.is_some() {
                state = gate.freed.wait(state).unwrap_or_else(|p| p.into_inner());
            }
            let file = open_lock_file(&lock_path)?;
            lock_exclusive(&file)
                .with_context(|| format!("failed to lock {}", lock_path.display()))?;
            state.owner = Some(me);
            state.depth = 1;
            state.file = Some(file);
        }
        drop(state);
        HELD.with(|held| held.borrow_mut().push(Arc::clone(&gate)));
        Ok(Self { gate })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        HELD.with(|held| {
            held.borrow_mut().pop();
        });
        let mut state = self.gate.state.lock().unwrap_or_else(|p| p.into_inner());
        state.depth = state.depth.saturating_sub(1);
        if state.depth == 0 {
            if let Some(file) = state.file.take() {
                unlock(&file);
            }
            state.owner = None;
            self.gate.freed.notify_one();
        }
    }
}

fn absolute_key(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

fn open_lock_file(lock_path: &Path) -> Result<File> {
    if let Some(parent) = lock_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .with_context(|| format!("failed to open lock file {}", lock_path.display()))
}

/// What a locked update wants to do with the file.
pub enum Update<T> {
    /// Atomically replace the file with these bytes, then return the value.
    Write(Vec<u8>, T),
    /// Leave the file as it is and return the value.
    Keep(T),
}

/// Hold the exclusive sidecar lock for `path`, read the current contents
/// (`None` when the file does not exist), run `update`, and atomically
/// replace the file when it asks to. If `update` fails nothing is written.
pub fn locked_atomic_update<T>(
    path: &Path,
    update: impl FnOnce(Option<Vec<u8>>) -> Result<Update<T>>,
) -> Result<T> {
    let _lock = FileLock::acquire(path)?;
    let current = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err).with_context(|| format!("failed to read {}", path.display())),
    };
    match update(current)? {
        Update::Write(bytes, value) => {
            atomic_write_file(path, &bytes)?;
            Ok(value)
        }
        Update::Keep(value) => Ok(value),
    }
}

/// Blocking exclusive advisory lock (`flock(LOCK_EX)` on Unix,
/// `LockFileEx` on Windows). Released explicitly or when the handle closes.
#[cfg(unix)]
fn lock_exclusive(file: &File) -> std::io::Result<()> {
    use std::os::unix::io::AsRawFd;
    loop {
        // SAFETY: `file` owns a valid descriptor for the duration of the call.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

#[cfg(unix)]
fn unlock(file: &File) {
    use std::os::unix::io::AsRawFd;
    // SAFETY: as above.
    unsafe {
        libc::flock(file.as_raw_fd(), libc::LOCK_UN);
    }
}

#[cfg(windows)]
fn lock_exclusive(file: &File) -> std::io::Result<()> {
    windows_lock(
        file,
        windows::Win32::Storage::FileSystem::LOCKFILE_EXCLUSIVE_LOCK,
    )
}

#[cfg(all(windows, test))]
fn try_lock_exclusive(file: &File) -> std::io::Result<bool> {
    use windows::Win32::Storage::FileSystem::{LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY};
    match windows_lock(file, LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY) {
        Ok(()) => Ok(true),
        Err(err) if err.raw_os_error() == Some(33) => Ok(false), // ERROR_LOCK_VIOLATION
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
fn windows_lock(
    file: &File,
    flags: windows::Win32::Storage::FileSystem::LOCK_FILE_FLAGS,
) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::LockFileEx;
    use windows::Win32::System::IO::OVERLAPPED;
    let mut overlapped = OVERLAPPED::default();
    // SAFETY: the handle is valid while `file` lives; `overlapped` outlives the call.
    unsafe {
        LockFileEx(
            HANDLE(file.as_raw_handle()),
            flags,
            0,
            u32::MAX,
            u32::MAX,
            &mut overlapped,
        )
    }
    .map_err(|err| std::io::Error::from_raw_os_error(err.code().0 & 0xFFFF))
}

#[cfg(windows)]
fn unlock(file: &File) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::UnlockFileEx;
    use windows::Win32::System::IO::OVERLAPPED;
    let mut overlapped = OVERLAPPED::default();
    // SAFETY: as above.
    unsafe {
        let _ = UnlockFileEx(
            HANDLE(file.as_raw_handle()),
            0,
            u32::MAX,
            u32::MAX,
            &mut overlapped,
        );
    }
}

#[cfg(not(any(unix, windows)))]
fn lock_exclusive(_file: &File) -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn unlock(_file: &File) {}

#[cfg(all(unix, test))]
fn try_lock_exclusive(file: &File) -> std::io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `file` owns a valid descriptor for the duration of the call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let err = std::io::Error::last_os_error();
    if err.kind() == std::io::ErrorKind::WouldBlock {
        Ok(false)
    } else {
        Err(err)
    }
}

#[cfg(test)]
mod tests;
