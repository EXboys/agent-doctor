//! Built-in `task` workspace (任务目录) for general scheduled and background tasks.

use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

use super::{init_workspace, load_workspaces, save_workspaces, WorkspacesDocument};

pub const TASK_WORKSPACE_NAME: &str = "task";

const TASK_DISMISSED_MARKER: &str = "task-workspace-dismissed";

pub fn task_workspace_project_path() -> PathBuf {
    crate::adapters::util::home_dir()
        .join(".agent-doctor")
        .join(TASK_WORKSPACE_NAME)
}

fn task_dismissed_marker_path() -> Result<PathBuf> {
    crate::adapters::util::config_dir()
        .map(|dir| dir.join("agent-doctor").join(TASK_DISMISSED_MARKER))
        .context("could not resolve config directory")
}

pub(crate) fn mark_task_workspace_dismissed() {
    if let Ok(path) = task_dismissed_marker_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, b"1\n");
    }
}

fn is_task_workspace_dismissed() -> bool {
    task_dismissed_marker_path()
        .map(|path| path.exists())
        .unwrap_or(false)
}

/// Ensure the built-in `task` workspace exists on disk without changing `active`.
/// Skips creation if the user explicitly removed `task`. Idempotent.
pub fn ensure_task_workspace() -> Result<WorkspacesDocument> {
    let doc = load_workspaces()?;
    if doc.workspaces.contains_key(TASK_WORKSPACE_NAME) || is_task_workspace_dismissed() {
        return Ok(doc);
    }

    let project_path = task_workspace_project_path();
    fs::create_dir_all(&project_path)
        .with_context(|| format!("create task workspace directory {}", project_path.display()))?;

    let report = init_workspace(
        Some(project_path),
        Some(TASK_WORKSPACE_NAME.to_string()),
        false,
    )?;

    // Leave `title` empty so the UI shows the localized label ("任务目录" / "Tasks")
    // while still letting the user rename it later.
    let mut updated = load_workspaces()?;
    if let Some(entry) = updated.workspaces.get_mut(&report.name) {
        entry.title.clear();
        save_workspaces(&updated)?;
    }
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::util::with_test_home;
    use crate::workspace::{remove_workspace, WorkspaceEntry, DEFAULT_WORKSPACE_NAME};
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    fn sample_entry(path: PathBuf) -> WorkspaceEntry {
        WorkspaceEntry {
            path: path.clone(),
            hermes_profile: "p".into(),
            codex_home: path.join("codex"),
            openclaw_agent_id: "p".into(),
            openclaw_workspace: path.join("openclaw"),
            title: String::new(),
        }
    }

    #[test]
    fn task_workspace_path_lives_under_home_not_documents() {
        let dir = tempdir().expect("tempdir");
        with_test_home(dir.path(), || {
            let path = task_workspace_project_path();
            assert_eq!(path, dir.path().join(".agent-doctor").join("task"));
        });
    }

    #[test]
    fn ensure_task_workspace_is_noop_when_present_or_dismissed() {
        let dir = tempdir().expect("tempdir");
        with_test_home(dir.path(), || {
            let mut workspaces = BTreeMap::new();
            workspaces.insert(
                DEFAULT_WORKSPACE_NAME.into(),
                sample_entry(dir.path().to_path_buf()),
            );
            workspaces.insert(
                TASK_WORKSPACE_NAME.into(),
                sample_entry(task_workspace_project_path()),
            );
            save_workspaces(&WorkspacesDocument {
                active: Some(DEFAULT_WORKSPACE_NAME.into()),
                workspaces,
            })
            .expect("seed workspaces");

            let doc = ensure_task_workspace().expect("already present");
            assert!(doc.workspaces.contains_key(TASK_WORKSPACE_NAME));

            remove_workspace(TASK_WORKSPACE_NAME, false).expect("remove task");
            assert!(
                is_task_workspace_dismissed(),
                "removing task records dismissal"
            );

            let after = ensure_task_workspace().expect("dismissed noop");
            assert!(!after.workspaces.contains_key(TASK_WORKSPACE_NAME));
            assert_eq!(after.active.as_deref(), Some(DEFAULT_WORKSPACE_NAME));
        });
    }
}
