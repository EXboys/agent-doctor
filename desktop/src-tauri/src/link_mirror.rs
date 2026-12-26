//! Keep a local working copy of a linked project so this computer's agent
//! can open and edit the same files the user sees.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use agent_doctor_core::LinkClient;

use crate::link_session::LinkSessionState;

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    "__pycache__",
    ".venv",
    "venv",
    ".turbo",
    "coverage",
];

#[derive(Clone)]
struct ActiveMirror {
    host_id: String,
    remote_root: String,
    local_root: PathBuf,
}

static ACTIVE: Mutex<Option<HashMap<String, ActiveMirror>>> = Mutex::new(None);

fn with_active<R>(f: impl FnOnce(&mut HashMap<String, ActiveMirror>) -> R) -> R {
    let mut guard = ACTIVE.lock().unwrap_or_else(|err| err.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    f(map)
}

fn mirror_key(host_id: &str, project: &str) -> String {
    format!("{host_id}::{project}")
}

pub fn skip_dir_name(name: &str) -> bool {
    SKIP_DIRS.iter().any(|skip| name.eq_ignore_ascii_case(skip))
}

pub fn local_mirror_dir(host_id: &str, project_name: &str) -> PathBuf {
    let safe = |raw: &str| -> String {
        let s: String = raw
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if s.is_empty() {
            "default".into()
        } else {
            s
        }
    };
    let dir = dirs::home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".agent-doctor")
        .join("remote-vps")
        .join(safe(host_id))
        .join(safe(project_name));
    let _ = fs::create_dir_all(&dir);
    dir
}

fn walk_remote(
    client: &mut LinkClient,
    remote_root: &str,
    relative: &str,
    files: &mut Vec<String>,
) -> Result<(), String> {
    let entries = client
        .list_project_dir(remote_root, relative)
        .map_err(|err| format!("{err:#}"))?;
    for entry in entries {
        if entry.is_dir {
            if skip_dir_name(&entry.name) {
                continue;
            }
            walk_remote(client, remote_root, &entry.relative_path, files)?;
        } else {
            files.push(entry.relative_path);
        }
    }
    Ok(())
}

fn walk_local(root: &Path, relative: &str, files: &mut Vec<String>) {
    let dir = if relative.is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let Ok(read) = fs::read_dir(&dir) else {
        return;
    };
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        let path = item.path();
        let child = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        if path.is_dir() {
            if skip_dir_name(&name) {
                continue;
            }
            walk_local(root, &child, files);
        } else if path.is_file() {
            files.push(child);
        }
    }
}

fn write_local(local_root: &Path, relative: &str, content: &str) -> Result<(), String> {
    let path = local_root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(path, content).map_err(|err| err.to_string())
}

fn fill_local_from_remote(
    sessions: &LinkSessionState,
    host_id: &str,
    remote_root: &str,
    local_root: &Path,
) -> Result<(), String> {
    sessions.with_client(host_id, |client| {
        let mut files = Vec::new();
        walk_remote(client, remote_root, "", &mut files).map_err(|err| anyhow::anyhow!(err))?;
        for relative in files {
            let payload = match client.read_file(remote_root, &relative) {
                Ok(payload) => payload,
                Err(_) => continue,
            };
            if !payload.editable || payload.is_image {
                continue;
            }
            write_local(local_root, &relative, &payload.content)
                .map_err(|err| anyhow::anyhow!(err))?;
        }
        Ok(())
    })
}

pub fn pull_mirror(
    sessions: &LinkSessionState,
    host_id: &str,
    remote_root: &str,
    local_root: &Path,
) -> Result<(), String> {
    let _ = fs::remove_dir_all(local_root);
    fs::create_dir_all(local_root).map_err(|err| err.to_string())?;
    fill_local_from_remote(sessions, host_id, remote_root, local_root)
}

pub fn push_mirror(
    sessions: &LinkSessionState,
    host_id: &str,
    remote_root: &str,
    local_root: &Path,
) -> Result<(), String> {
    sessions.with_client(host_id, |client| {
        let mut local_files = Vec::new();
        walk_local(local_root, "", &mut local_files);
        let mut local_set = HashSet::new();
        for relative in &local_files {
            local_set.insert(relative.clone());
            let path = local_root.join(relative);
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            if bytes.contains(&0) {
                continue;
            }
            let content = String::from_utf8_lossy(&bytes);
            let remote = client.read_file(remote_root, relative).ok();
            if remote.as_ref().is_some_and(|file| file.content == content) {
                continue;
            }
            client
                .write_file(remote_root, relative, &content)
                .map_err(|err| anyhow::anyhow!("{err:#}"))?;
        }

        let mut remote_files = Vec::new();
        walk_remote(client, remote_root, "", &mut remote_files)
            .map_err(|err| anyhow::anyhow!(err))?;
        for relative in remote_files {
            if local_set.contains(&relative) {
                continue;
            }
            let payload = match client.read_file(remote_root, &relative) {
                Ok(payload) => payload,
                Err(_) => continue,
            };
            if !payload.editable || payload.is_image {
                continue;
            }
            let _ = client.delete_file(remote_root, &relative);
        }
        Ok(())
    })
}

pub fn remember_mirror(host_id: &str, project: &str, remote_root: &str, local_root: PathBuf) {
    with_active(|map| {
        map.insert(
            mirror_key(host_id, project),
            ActiveMirror {
                host_id: host_id.to_string(),
                remote_root: remote_root.to_string(),
                local_root,
            },
        );
    });
}

pub fn forget_mirror(host_id: &str, project: &str) {
    with_active(|map| {
        map.remove(&mirror_key(host_id, project));
    });
}

fn mirrors_for_host(host_id: &str) -> Vec<ActiveMirror> {
    with_active(|map| {
        map.values()
            .filter(|item| item.host_id == host_id)
            .cloned()
            .collect()
    })
}

pub fn sync_before_remote_exec(sessions: &LinkSessionState, host_id: &str) {
    for mirror in mirrors_for_host(host_id) {
        let _ = push_mirror(
            sessions,
            &mirror.host_id,
            &mirror.remote_root,
            &mirror.local_root,
        );
    }
}

pub fn sync_after_remote_exec(sessions: &LinkSessionState, host_id: &str) {
    for mirror in mirrors_for_host(host_id) {
        let _ = fill_local_from_remote(
            sessions,
            &mirror.host_id,
            &mirror.remote_root,
            &mirror.local_root,
        );
    }
}

pub fn watch_mirror(
    sessions: LinkSessionState,
    host_id: String,
    remote_root: String,
    local_root: PathBuf,
    stop: Arc<std::sync::atomic::AtomicBool>,
) {
    thread::Builder::new()
        .name("ad-link-mirror".into())
        .spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(700));
                if stop.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                let _ = push_mirror(&sessions, &host_id, &remote_root, &local_root);
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_dir_name_hides_build_and_git_folders() {
        assert!(skip_dir_name("node_modules"));
        assert!(skip_dir_name(".git"));
        assert!(!skip_dir_name("src"));
    }
}
