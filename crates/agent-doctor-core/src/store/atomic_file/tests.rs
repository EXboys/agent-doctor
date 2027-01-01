use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn atomic_write_replaces_contents_and_leaves_no_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg.yaml");
    atomic_write_file(&path, b"a: 1\n").unwrap();
    atomic_write_file(&path, b"a: 2\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "a: 2\n");
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["cfg.yaml".to_string()]);
}

#[test]
fn failed_update_does_not_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg.yaml");
    atomic_write_file(&path, b"before").unwrap();
    let err = locked_atomic_update::<()>(&path, |_| anyhow::bail!("nope")).unwrap_err();
    assert!(err.to_string().contains("nope"));
    assert_eq!(std::fs::read(&path).unwrap(), b"before");
}

#[test]
fn concurrent_threads_lose_no_updates_and_readers_never_see_torn_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("counter.txt");
    atomic_write_file(&path, b"0").unwrap();
    let torn = AtomicUsize::new(0);
    let threads = 6;
    let per_thread = 40;
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let path = path.clone();
            scope.spawn(move || {
                for _ in 0..per_thread {
                    locked_atomic_update(&path, |current| {
                        let n: u64 = String::from_utf8(current.unwrap_or_default())
                            .unwrap()
                            .trim()
                            .parse()
                            .unwrap();
                        Ok(Update::Write((n + 1).to_string().into_bytes(), ()))
                    })
                    .unwrap();
                }
            });
        }
        let path_r = path.clone();
        let torn = &torn;
        scope.spawn(move || {
            for _ in 0..400 {
                if let Ok(raw) = std::fs::read_to_string(&path_r) {
                    if raw.trim().parse::<u64>().is_err() {
                        torn.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        });
    });
    let n: u64 = std::fs::read_to_string(&path)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(n, (threads * per_thread) as u64);
    assert_eq!(torn.load(Ordering::SeqCst), 0);
}

#[test]
fn lock_is_reentrant_on_the_same_thread() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg.yaml");
    let outer = FileLock::acquire(&path).unwrap();
    let inner = FileLock::acquire(&path).unwrap();
    drop(inner);
    drop(outer);
    // Lock is free again for a fresh acquisition.
    let again = FileLock::acquire(&path).unwrap();
    drop(again);
}

/// Child half of \`lock_excludes_other_processes\`: runs only when re-executed.
#[test]
fn lock_child_process_probe() {
    let Ok(path) = std::env::var("AD_ATOMIC_LOCK_PROBE") else {
        return;
    };
    let lock_path = lock_path_for(Path::new(&path));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    match try_lock_exclusive(&file) {
        Ok(false) => std::process::exit(3),
        Ok(true) => std::process::exit(0),
        Err(err) => panic!("unexpected lock error: {err:?}"),
    }
}

#[test]
fn lock_excludes_other_processes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg.yaml");
    let held = FileLock::acquire(&path).unwrap();
    let exe = std::env::current_exe().unwrap();
    let status = std::process::Command::new(exe) // raw-spawn-ok: re-exec the test binary to probe the lock from another process
        .args([
            "--exact",
            "store::atomic_file::tests::lock_child_process_probe",
        ])
        .env("AD_ATOMIC_LOCK_PROBE", &path)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(
        status.code(),
        Some(3),
        "another process acquired a held lock"
    );
    drop(held);
    let status = std::process::Command::new(std::env::current_exe().unwrap()) // raw-spawn-ok: re-exec the test binary
        .args([
            "--exact",
            "store::atomic_file::tests::lock_child_process_probe",
        ])
        .env("AD_ATOMIC_LOCK_PROBE", &path)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(0), "lock stayed held after release");
}
