//! Versioned frontend `dist` bundles under `~/.agent-doctor` (L2).
//!
//! Immutable generations live in `frontend-releases/<gen-id>/`. The pointer file
//! `frontend-current.json` tracks `active` and `lkg` for rollback.

mod bundle;
mod paths;
mod prune;
mod publish;
mod state;

pub use bundle::{
    effective_staged_frontend_dir, resolve_active_bundle, validate_frontend_bundle,
    BundleValidation, REQUIRED_HTML_PAGES,
};
pub use paths::{
    default_agent_doctor_home, effective_agent_doctor_home, frontend_current_path,
    frontend_generation_dir, frontend_releases_dir,
};
pub use prune::{prune_frontend_generations, FrontendPruneReport};
pub use publish::{
    clear_staged_frontend, publish_frontend_dist, rollback_frontend_to_lkg, FrontendPublishResult,
};
pub use state::{
    read_frontend_current, write_frontend_current_atomic, FrontendCurrentState,
    DEFAULT_FRONTEND_RETAIN_EXTRA,
};

#[cfg(test)]
mod tests;
