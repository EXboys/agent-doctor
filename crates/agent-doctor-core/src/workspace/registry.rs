//! `workspaces.yaml` reads and locked read-modify-write updates.
//!
//! Every write goes through [`crate::store::atomic_file`], so concurrent
//! writers (desktop windows, the CLI, MCP) serialize on
//! `workspaces.yaml.lock` and never lose each other's changes, and readers
//! never observe a half-written file.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::{workspaces_path, WorkspacesDocument};
use crate::store::atomic_file::{atomic_write_file, locked_atomic_update, FileLock, Update};

pub fn load_workspaces() -> Result<WorkspacesDocument> {
    let path = workspaces_path()?;
    if !path.exists() {
        return Ok(WorkspacesDocument::default());
    }
    let raw = std::fs::read_to_string(&path)?;
    parse_document(&raw, &path)
}

fn parse_document(raw: &str, path: &Path) -> Result<WorkspacesDocument> {
    serde_yaml::from_str(raw).with_context(|| format!("failed to parse {}", path.display()))
}

/// Overwrite `workspaces.yaml` atomically under the sidecar lock.
///
/// Prefer [`update_workspaces`] when the new contents depend on the current
/// ones: a plain save still replaces whatever another writer stored before.
pub fn save_workspaces(doc: &WorkspacesDocument) -> Result<PathBuf> {
    let path = workspaces_path()?;
    let raw = serde_yaml::to_string(doc)?;
    let _lock = FileLock::acquire(&path)?;
    atomic_write_file(&path, raw.as_bytes())?;
    Ok(path)
}

/// Read `workspaces.yaml`, let `change` modify it, and write it back, all
/// while holding the exclusive sidecar lock. Returns `change`'s value.
///
/// If `change` fails, or returns `Ok((false, _))` (nothing changed), the
/// file is left untouched.
pub fn update_workspaces<T>(
    change: impl FnOnce(&mut WorkspacesDocument) -> Result<(bool, T)>,
) -> Result<T> {
    let path = workspaces_path()?;
    locked_atomic_update(&path, |current| {
        let mut doc = match current {
            Some(bytes) => {
                let raw = String::from_utf8(bytes)
                    .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
                parse_document(&raw, &path)?
            }
            None => WorkspacesDocument::default(),
        };
        let (dirty, value) = change(&mut doc)?;
        if !dirty {
            return Ok(Update::Keep(value));
        }
        let raw = serde_yaml::to_string(&doc)?;
        Ok(Update::Write(raw.into_bytes(), value))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::util::with_test_home;
    use crate::workspace::{remove_workspace, set_workspace_title, WorkspaceEntry};
    use std::collections::BTreeMap;

    fn entry(path: &str) -> WorkspaceEntry {
        WorkspaceEntry {
            path: PathBuf::from(path),
            hermes_profile: "default".into(),
            codex_home: PathBuf::from(path).join("codex"),
            openclaw_agent_id: "main".into(),
            openclaw_workspace: PathBuf::from(path).join("oc"),
            title: String::new(),
        }
    }

    /// Concurrent read-modify-writes on one registry file lose nothing.
    ///
    /// Uses an explicit temp path: `with_test_home` is thread-local, so worker
    /// threads calling `workspaces_path()` would resolve the real config dir.
    #[test]
    fn concurrent_read_modify_write_loses_no_updates() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("workspaces.yaml");
        let threads = 8;
        let per_thread = 15;
        std::thread::scope(|scope| {
            for t in 0..threads {
                let path = path.clone();
                scope.spawn(move || {
                    for i in 0..per_thread {
                        let name = format!("t{t}-{i}");
                        locked_atomic_update(&path, |current| {
                            let mut doc: WorkspacesDocument = match current {
                                Some(bytes) => serde_yaml::from_slice(&bytes).unwrap(),
                                None => WorkspacesDocument::default(),
                            };
                            doc.workspaces
                                .insert(name.clone(), entry(&format!("/p/{name}")));
                            Ok(Update::Write(
                                serde_yaml::to_string(&doc).unwrap().into_bytes(),
                                (),
                            ))
                        })
                        .unwrap();
                        // Readers running alongside writers must always parse.
                        if let Ok(raw) = std::fs::read_to_string(&path) {
                            serde_yaml::from_str::<WorkspacesDocument>(&raw).unwrap();
                        }
                    }
                });
            }
        });
        let raw = std::fs::read_to_string(&path).unwrap();
        let doc: WorkspacesDocument = serde_yaml::from_str(&raw).unwrap();
        assert_eq!(doc.workspaces.len(), threads * per_thread);
        let leftovers: Vec<_> = std::fs::read_dir(temp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".ad-atomic-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
    }

    #[test]
    fn workspace_mutations_keep_each_others_changes() {
        let temp = tempfile::tempdir().unwrap();
        with_test_home(temp.path(), || {
            let alpha = temp.path().join("alpha").to_string_lossy().into_owned();
            let beta = temp.path().join("beta").to_string_lossy().into_owned();
            let mut workspaces = BTreeMap::new();
            workspaces.insert("alpha".to_string(), entry(&alpha));
            workspaces.insert("beta".to_string(), entry(&beta));
            save_workspaces(&WorkspacesDocument {
                active: Some("alpha".into()),
                workspaces,
            })
            .unwrap();

            set_workspace_title("alpha", "Alpha").unwrap();
            // Same locked read-modify-write shape as `use_workspace`, without
            // its runtime binding side effects.
            update_workspaces(|doc| {
                doc.active = Some("beta".into());
                Ok((true, ()))
            })
            .unwrap();
            remove_workspace("alpha", false).unwrap();
            let doc = load_workspaces().unwrap();
            assert!(!doc.workspaces.contains_key("alpha"));
            assert!(doc.workspaces.contains_key("beta"));
            assert_eq!(doc.active.as_deref(), Some("beta"));
        });
    }

    #[test]
    fn failed_update_leaves_file_untouched() {
        let temp = tempfile::tempdir().unwrap();
        with_test_home(temp.path(), || {
            let mut workspaces = BTreeMap::new();
            workspaces.insert("alpha".to_string(), entry("/p/alpha"));
            save_workspaces(&WorkspacesDocument {
                active: Some("alpha".into()),
                workspaces,
            })
            .unwrap();
            let before = std::fs::read(workspaces_path().unwrap()).unwrap();
            let err = set_workspace_title("missing", "x").unwrap_err();
            assert!(err.to_string().contains("not found"));
            let after = std::fs::read(workspaces_path().unwrap()).unwrap();
            assert_eq!(before, after);
        });
    }

    #[test]
    fn nested_locked_updates_do_not_deadlock() {
        let temp = tempfile::tempdir().unwrap();
        with_test_home(temp.path(), || {
            update_workspaces(|doc| {
                doc.workspaces.insert("outer".into(), entry("/p/outer"));
                // Same thread re-enters the lock through a plain save.
                let mut inner = doc.clone();
                inner.active = Some("outer".into());
                save_workspaces(&inner)?;
                Ok((true, ()))
            })
            .unwrap();
            let doc = load_workspaces().unwrap();
            assert!(doc.workspaces.contains_key("outer"));
        });
    }
}
