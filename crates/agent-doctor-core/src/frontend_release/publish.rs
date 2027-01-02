use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::bundle::{validate_frontend_bundle, BundleValidation};
use super::paths::{frontend_generation_dir, frontend_releases_dir};
use super::prune::{prune_frontend_generations, FrontendPruneReport};
use super::state::{
    read_frontend_current, write_frontend_current_atomic, FrontendCurrentState,
    DEFAULT_FRONTEND_RETAIN_EXTRA,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontendPublishResult {
    pub generation_id: String,
    pub generation_dir: PathBuf,
    pub validation: BundleValidation,
    pub pruned: FrontendPruneReport,
}

pub fn new_generation_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("gen-{secs}-{}", std::process::id())
}

/// Copy `source_dist` into a new immutable generation and atomically activate it.
pub fn publish_frontend_dist(home: &Path, source_dist: &Path) -> io::Result<FrontendPublishResult> {
    let validation = validate_frontend_bundle(source_dist);
    if !validation.ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            validation.errors.join("; "),
        ));
    }
    let gen_id = new_generation_id();
    let gen_dir = frontend_generation_dir(home, &gen_id);
    fs::create_dir_all(frontend_releases_dir(home))?;
    fs::create_dir_all(&gen_dir)?;
    copy_dir_all(source_dist, &gen_dir)?;

    let stamp = FrontendGenerationMeta {
        id: gen_id.clone(),
        built_at: secs_now(),
    };
    let meta_path = gen_dir.join("frontend-generation.json");
    let meta_json = serde_json::to_string_pretty(&stamp)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(meta_path, meta_json)?;

    let mut state = read_frontend_current(home)?;
    if state.lkg.is_none() {
        state.lkg = Some(gen_id.clone());
    }
    state.active = Some(gen_id.clone());
    write_frontend_current_atomic(home, &state)?;

    let pruned = prune_frontend_generations(home, &state, DEFAULT_FRONTEND_RETAIN_EXTRA)?;

    Ok(FrontendPublishResult {
        generation_id: gen_id,
        generation_dir: gen_dir,
        validation,
        pruned,
    })
}

/// Point `active` at `lkg` when the staged UI is broken.
pub fn rollback_frontend_to_lkg(home: &Path) -> io::Result<FrontendCurrentState> {
    let mut state = read_frontend_current(home)?;
    let Some(lkg) = state.lkg.clone() else {
        state.active = None;
        write_frontend_current_atomic(home, &state)?;
        return Ok(state);
    };
    let dir = frontend_generation_dir(home, &lkg);
    if !validate_frontend_bundle(&dir).ok {
        state.active = None;
        write_frontend_current_atomic(home, &state)?;
        return Ok(state);
    }
    state.active = Some(lkg);
    write_frontend_current_atomic(home, &state)?;
    Ok(state)
}

/// Escape hatch: use the Rust-embedded `frontendDist` only.
pub fn clear_staged_frontend(home: &Path) -> io::Result<FrontendCurrentState> {
    let mut state = read_frontend_current(home)?;
    state.active = None;
    write_frontend_current_atomic(home, &state)?;
    Ok(state)
}

#[derive(serde::Serialize)]
struct FrontendGenerationMeta {
    id: String,
    built_at: u64,
}

fn secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn copy_dir_all(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for ent in fs::read_dir(from)? {
        let ent = ent?;
        let ty = ent.file_type()?;
        let dest = to.join(ent.file_name());
        if ty.is_dir() {
            copy_dir_all(&ent.path(), &dest)?;
        } else if ty.is_file() {
            fs::copy(ent.path(), dest)?;
        }
    }
    Ok(())
}
