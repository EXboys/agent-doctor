use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use super::paths::frontend_releases_dir;
use super::state::FrontendCurrentState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontendPruneReport {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
}

pub fn prune_frontend_generations(
    home: &Path,
    state: &FrontendCurrentState,
    retain_extra: usize,
) -> io::Result<FrontendPruneReport> {
    let releases = frontend_releases_dir(home);
    if !releases.is_dir() {
        return Ok(FrontendPruneReport {
            removed: vec![],
            kept: vec![],
        });
    }

    let mut protect = HashSet::new();
    for id in [state.active.as_deref(), state.lkg.as_deref()]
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
    Ok(FrontendPruneReport { removed, kept })
}

fn gens_sorted_newest(releases: &Path) -> io::Result<Vec<(String, std::time::SystemTime)>> {
    let mut gens: Vec<(String, std::time::SystemTime)> = Vec::new();
    for ent in fs::read_dir(releases)? {
        let ent = ent?;
        if !ent.file_type()?.is_dir() {
            continue;
        }
        let name = ent.file_name().to_string_lossy().into_owned();
        let modified = ent.metadata()?.modified().unwrap_or(std::time::UNIX_EPOCH);
        gens.push((name, modified));
    }
    gens.sort_by_key(|b| std::cmp::Reverse(b.1));
    Ok(gens)
}
