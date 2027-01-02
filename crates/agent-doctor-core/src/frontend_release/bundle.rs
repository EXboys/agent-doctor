use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// HTML entry points the desktop webviews expect (see `desktop/vite.config.ts`).
pub const REQUIRED_HTML_PAGES: &[&str] = &[
    "index.html",
    "chat.html",
    "resources.html",
    "diagnose.html",
    "llama-board.html",
    "island.html",
    "dock.html",
    "screenshot.html",
    "toolbox-overlay.html",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleValidation {
    pub ok: bool,
    pub errors: Vec<String>,
}

impl BundleValidation {
    fn fail(errors: Vec<String>) -> Self {
        Self { ok: false, errors }
    }
}

/// Ensure `dist` looks like a Vite production build we can serve via the asset protocol.
pub fn validate_frontend_bundle(dist: &Path) -> BundleValidation {
    let mut errors = Vec::new();
    if !dist.is_dir() {
        return BundleValidation::fail(vec![format!("not a directory: {}", dist.display())]);
    }
    for page in REQUIRED_HTML_PAGES {
        let path = dist.join(page);
        if !path.is_file() {
            errors.push(format!("missing {page}"));
            continue;
        }
        if let Err(err) = sanity_check_html(&path) {
            errors.push(format!("{page}: {err}"));
        }
    }
    if !dist.join("assets").is_dir() {
        errors.push("missing assets/ directory".into());
    }
    BundleValidation {
        ok: errors.is_empty(),
        errors,
    }
}

fn sanity_check_html(path: &Path) -> io::Result<()> {
    let bytes = fs::read(path)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "html file too large",
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "html is not valid UTF-8"))?;
    if !text.contains("<html") && !text.contains("<!DOCTYPE") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "does not look like HTML",
        ));
    }
    Ok(())
}

/// Resolve the active bundle directory when state and disk agree.
pub fn resolve_active_bundle(home: &Path, active_id: &str) -> Option<PathBuf> {
    let dir = super::paths::frontend_generation_dir(home, active_id);
    let report = validate_frontend_bundle(&dir);
    if report.ok {
        Some(dir)
    } else {
        None
    }
}

/// Active L2 bundle when `frontend-current.json` and on-disk files validate.
pub fn effective_staged_frontend_dir(home: &Path) -> Option<PathBuf> {
    let state = super::state::read_frontend_current(home).ok()?;
    let active = state.active?;
    resolve_active_bundle(home, &active)
}
