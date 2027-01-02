//! L1 assets: prompts/custom UI files that reload without recompiling Rust.

mod paths;
mod validate;

pub use paths::{l1_watch_roots, L1AssetKind, L1WatchRoot};
pub use validate::{
    classify_l1_path, validate_commands_file, validate_l1_path, validate_manifest_file,
    validate_skill_md, validate_user_css_file, L1ValidateOutcome, L1ValidationError,
};

#[cfg(test)]
mod tests;
