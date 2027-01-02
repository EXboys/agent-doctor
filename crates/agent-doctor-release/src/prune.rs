use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use crate::state::CurrentState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneReport {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
}

/// Keep `active`, `lkg`, `pending`, and the newest `retain_extra` other generations.
pub fn prune_generations(
    root: &Path,
    state: &CurrentState,
    retain_extra: usize,
) -> io::Result<PruneReport> {
    let releases = root.join("releases");
    if !releases.is_dir() {
        return Ok(PruneReport {
            removed: vec![],
            kept: vec![],
        });
    }

    let mut protect = HashSet::new();
    for id in [
        state.active.as_deref(),
        state.lkg.as_deref(),
        state.pending.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        protect.insert(id.to_string());
    }

    let sorted = gens_sorted_newest(&releases)?;
    let mut keep = protect.clone();
    let mut extras = 0usize;
    for (id, _) in &sorted {
        if protect.contains(id) {
            continue;
        }
        if extras < retain_extra {
            keep.insert(id.clone());
            extras += 1;
        }
    }

    let mut removed = Vec::new();
    let mut kept = Vec::new();
    for ent in fs::read_dir(&releases)? {
        let ent = ent?;
        if !ent.file_type()?.is_dir() {
            continue;
        }
        let id = ent.file_name().to_string_lossy().into_owned();
        if keep.contains(&id) {
            kept.push(id);
            continue;
        }
        fs::remove_dir_all(ent.path())?;
        removed.push(id);
    }
    kept.sort();
    removed.sort();
    Ok(PruneReport { removed, kept })
}

fn gens_sorted_newest(releases: &Path) -> io::Result<Vec<(String, std::time::SystemTime)>> {
    let mut gens: Vec<(String, std::time::SystemTime)> = Vec::new();
    for ent in fs::read_dir(releases)? {
        let ent = ent?;
        if !ent.file_type()?.is_dir() {
            continue;
        }
        let name = ent.file_name().to_string_lossy().into_owned();
        let mtime = ent
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        gens.push((name, mtime));
    }
    gens.sort_by_key(|a| std::cmp::Reverse(a.1));
    Ok(gens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CurrentState;

    fn touch_gen(root: &Path, id: &str) {
        let p = root.join("releases").join(id);
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("marker"), id).unwrap();
    }

    #[test]
    fn prune_keeps_lkg_and_recent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for id in ["g1", "g2", "g3", "g4", "g5"] {
            touch_gen(root, id);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let state = CurrentState {
            active: Some("g5".into()),
            lkg: Some("g2".into()),
            pending: None,
            last_failure: None,
        };
        let report = prune_generations(root, &state, 2).unwrap();
        assert!(report.kept.contains(&"g2".to_string()));
        assert!(report.kept.contains(&"g5".to_string()));
        assert!(!report.removed.contains(&"g2".to_string()));
        assert!(!report.removed.contains(&"g5".to_string()));
    }

    #[test]
    fn default_retain_extra_constant() {
        assert_eq!(crate::DEFAULT_RETAIN_EXTRA, 3);
    }
}
