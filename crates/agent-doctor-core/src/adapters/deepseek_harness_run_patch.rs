//! Per-run model isolation for DeepSeek Harness.
//!
//! dsh composes its config as bundle layers, the profile layer, the home layer
//! (`$DSH_HOME/cordis.patch.yml`), then every `--patch <path>` overlay, in that
//! order. A model pinned for one Agent Doctor turn therefore rides a private
//! temp overlay passed with `--patch`, and the shared home file is never
//! rewritten per turn: two concurrent sessions with different models, or a
//! user editing `dsh` config by hand, can no longer overwrite each other.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};

use super::deepseek_harness_patch::{clear_model_patch, model_patch_entries};

/// Folder under the OS temp dir that holds the per-run overlays.
const RUN_PATCH_DIR: &str = "agent-doctor-dsh-patches";
/// How long a deferred overlay stays on disk before a later sweep removes it.
const DEFERRED_PATCH_TTL: Duration = Duration::from_secs(10 * 60);
/// Crash leftovers (the app killed mid-turn) are removed once they are this old.
const ORPHAN_PATCH_TTL: Duration = Duration::from_secs(24 * 60 * 60);

static RUN_PATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Owns one per-run `--patch` overlay. Dropping it deletes the file, with a
/// short retry when Windows still holds the file open for the exiting child.
#[derive(Debug, Default)]
pub struct DeepSeekHarnessRunPatch {
    path: Option<PathBuf>,
}

impl DeepSeekHarnessRunPatch {
    /// The overlay to pass as `--patch <path>`, if this run pins a model.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Stop owning the file: it stays on disk until a later sweep. Used when
    /// the child was just spawned in the background and may not have read the
    /// overlay yet (a prewarmed standby process).
    pub fn defer_cleanup(mut self) {
        if let Some(path) = self.path.take() {
            deferred_patches()
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .push((Instant::now(), path));
        }
    }
}

impl Drop for DeepSeekHarnessRunPatch {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            remove_patch_file(&path);
        }
        sweep_deferred_patches();
    }
}

fn deferred_patches() -> &'static Mutex<Vec<(Instant, PathBuf)>> {
    static DEFERRED: OnceLock<Mutex<Vec<(Instant, PathBuf)>>> = OnceLock::new();
    DEFERRED.get_or_init(|| Mutex::new(Vec::new()))
}

fn sweep_deferred_patches() {
    let expired = {
        let mut held = deferred_patches()
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let (expired, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut *held)
            .into_iter()
            .partition(|(since, _)| since.elapsed() >= DEFERRED_PATCH_TTL);
        *held = keep;
        expired
    };
    for (_, path) in expired {
        remove_patch_file(&path);
    }
}

fn remove_patch_file(path: &Path) {
    for attempt in 0..3 {
        match fs::remove_file(path) {
            Ok(()) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) if attempt < 2 => std::thread::sleep(Duration::from_millis(20 * (attempt + 1))),
            Err(_) => return,
        }
    }
}

/// Hash one launch argument for warm-process matching. A per-run overlay path
/// is unique per spawn, so its *contents* are hashed instead of the path;
/// otherwise a parked dsh process would never match the next identical turn.
pub fn hash_deepseek_harness_launch_arg<H: std::hash::Hasher>(
    arg: &std::ffi::OsStr,
    state: &mut H,
) {
    use std::hash::Hash;
    let path = Path::new(arg);
    if path.parent() == Some(run_patch_dir().as_path()) {
        if let Ok(bytes) = fs::read(path) {
            bytes.hash(state);
            return;
        }
    }
    arg.hash(state);
}

pub(crate) fn run_patch_dir() -> PathBuf {
    std::env::temp_dir().join(RUN_PATCH_DIR)
}

/// Remove overlays left behind by a previous app process that died mid-turn.
fn sweep_orphan_patches(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age >= ORPHAN_PATCH_TTL);
        if old {
            remove_patch_file(&entry.path());
        }
    }
}

fn write_run_patch_in(dir: &Path, model: &str) -> Result<DeepSeekHarnessRunPatch> {
    fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    sweep_orphan_patches(dir);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = RUN_PATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("run-{}-{seq}-{nanos}.yml", std::process::id()));
    let rendered = serde_yaml::to_string(&serde_yaml::Value::Sequence(model_patch_entries(model)))
        .context("failed to serialize the DeepSeek Harness run patch")?;
    // Plain UTF-8 without BOM; `create_new` never truncates another run's file.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("failed to create {}", path.display()))?;
    std::io::Write::write_all(&mut file, rendered.as_bytes())
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(DeepSeekHarnessRunPatch { path: Some(path) })
}

/// Prepare one dsh launch: drop stale model pins that older Agent Doctor
/// versions wrote into the shared home patch (MCP inserts and user entries
/// stay), then, when this turn pins a compatible model, write a private
/// overlay for `--patch`. The home file is never given a per-turn model.
pub(crate) fn prepare_run_patch(
    home_patch: &Path,
    model: Option<&str>,
) -> Result<DeepSeekHarnessRunPatch> {
    prepare_run_patch_in(home_patch, model, &run_patch_dir())
}

fn prepare_run_patch_in(
    home_patch: &Path,
    model: Option<&str>,
    dir: &Path,
) -> Result<DeepSeekHarnessRunPatch> {
    let _ = clear_model_patch(home_patch);
    match model.map(str::trim).filter(|model| !model.is_empty()) {
        Some(model) => write_run_patch_in(dir, model),
        None => Ok(DeepSeekHarnessRunPatch::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::deepseek_harness_patch::{patched_model, read_patch_list};
    use super::*;
    use tempfile::TempDir;

    const HOME_WITH_STALE_PIN: &str = concat!(
        "- insert:\r\n",
        "  - id: mcp-browser\r\n",
        "    name: '@deepseek-ai/dsh-mcp-client'\r\n",
        "- id: agent-default-model\r\n",
        "  config:\r\n",
        "    provider: deepseek-official\r\n",
        "    model: hy4std\r\n",
        "- id: acp\r\n",
        "  config:\r\n",
        "    provider: deepseek-official\r\n",
        "    model: hy4std\r\n",
    );

    #[test]
    fn run_patch_pins_only_the_model_and_cleans_the_shared_home_patch() {
        let home = TempDir::new().unwrap();
        let runs = TempDir::new().unwrap();
        let home_patch = home.path().join("cordis.patch.yml");
        fs::write(&home_patch, HOME_WITH_STALE_PIN).unwrap();

        let guard =
            prepare_run_patch_in(&home_patch, Some("deepseek-v4-pro"), runs.path()).unwrap();
        let path = guard
            .path()
            .expect("explicit model gets an overlay")
            .to_path_buf();
        assert_eq!(
            patched_model(&path).unwrap().as_deref(),
            Some("deepseek-v4-pro")
        );
        assert_eq!(
            read_patch_list(&path).unwrap().len(),
            2,
            "only the two model entries"
        );
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "UTF-8 without BOM");

        assert_eq!(
            patched_model(&home_patch).unwrap(),
            None,
            "stale home pin removed"
        );
        let entries = read_patch_list(&home_patch).unwrap();
        assert_eq!(entries.len(), 1, "MCP insert survives");

        drop(guard);
        assert!(!path.exists(), "dropping the guard removes the overlay");
    }

    #[test]
    fn concurrent_runs_get_distinct_overlays_and_no_model_writes_none() {
        let home = TempDir::new().unwrap();
        let runs = TempDir::new().unwrap();
        let home_patch = home.path().join("cordis.patch.yml");

        let a = prepare_run_patch_in(&home_patch, Some("deepseek-flash"), runs.path()).unwrap();
        let b = prepare_run_patch_in(&home_patch, Some("deepseek-v4-pro"), runs.path()).unwrap();
        assert_ne!(a.path(), b.path());
        assert_eq!(
            patched_model(a.path().unwrap()).unwrap().as_deref(),
            Some("deepseek-flash")
        );
        assert_eq!(
            patched_model(b.path().unwrap()).unwrap().as_deref(),
            Some("deepseek-v4-pro")
        );
        assert!(!home_patch.exists(), "cleanup never creates the home patch");

        let none = prepare_run_patch_in(&home_patch, None, runs.path()).unwrap();
        assert!(none.path().is_none());
    }

    #[test]
    fn deferred_overlay_survives_until_swept() {
        let runs = TempDir::new().unwrap();
        let guard = write_run_patch_in(runs.path(), "deepseek-flash").unwrap();
        let path = guard.path().unwrap().to_path_buf();
        guard.defer_cleanup();
        assert!(path.exists());
        remove_patch_file(&path);
    }
}
