use std::path::PathBuf;

use crate::adapters::util::home_join;
use crate::custom_commands::default_custom_commands_dir;
use crate::ui_custom::default_ui_custom_dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum L1AssetKind {
    UiManifest,
    UserCss,
    CustomCommand,
    Skill,
}

#[derive(Debug, Clone)]
pub struct L1WatchRoot {
    pub kind: L1AssetKind,
    pub path: PathBuf,
    /// When true, watch recursively (skills tree).
    pub recursive: bool,
}

/// Directories the desktop should watch for L1 hot reload.
pub fn l1_watch_roots() -> Vec<L1WatchRoot> {
    let custom = default_ui_custom_dir();
    let home_skills = home_join(".agent-doctor/skills");
    vec![
        L1WatchRoot {
            kind: L1AssetKind::UiManifest,
            path: custom.clone(),
            recursive: false,
        },
        L1WatchRoot {
            kind: L1AssetKind::UserCss,
            path: custom,
            recursive: false,
        },
        L1WatchRoot {
            kind: L1AssetKind::CustomCommand,
            path: default_custom_commands_dir(),
            recursive: false,
        },
        L1WatchRoot {
            kind: L1AssetKind::Skill,
            path: home_skills,
            recursive: true,
        },
    ]
}
