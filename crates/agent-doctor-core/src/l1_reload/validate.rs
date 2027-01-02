use std::fs;
use std::path::{Path, PathBuf};

use crate::custom_commands::{is_safe_command_id, parse_custom_command, MAX_COMMAND_FILE_BYTES};
use crate::ui_custom::{self, UiCustomization};

use super::paths::L1AssetKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct L1ValidationError {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum L1ValidateOutcome {
    /// File is valid; consumers may reload this asset kind.
    Ok { kind: L1AssetKind, path: PathBuf },
    /// Malformed input — keep the last good UI/runtime state.
    Failed(L1ValidationError),
    /// Path is outside L1 hot-reload scope.
    Ignored,
}

pub fn classify_l1_path(path: &Path) -> Option<L1AssetKind> {
    let file_name = path.file_name()?.to_str()?;
    if file_name == "manifest.json" {
        return path
            .parent()
            .is_some_and(|p| p.ends_with("custom"))
            .then_some(L1AssetKind::UiManifest);
    }
    if file_name == "user.css" {
        return path
            .parent()
            .is_some_and(|p| p.ends_with("custom"))
            .then_some(L1AssetKind::UserCss);
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
    {
        if path.parent().is_some_and(|p| p.ends_with("commands")) {
            return Some(L1AssetKind::CustomCommand);
        }
        if file_name.eq_ignore_ascii_case("SKILL.md") {
            return Some(L1AssetKind::Skill);
        }
    }
    None
}

pub fn validate_manifest_file(path: &Path) -> Result<UiCustomization, L1ValidationError> {
    let raw = fs::read_to_string(path).map_err(|e| err(path, e.to_string()))?;
    serde_json::from_str::<UiCustomization>(&raw)
        .map(|c| ui_custom::sanitize_customization(&c))
        .map_err(|e| err(path, format!("manifest JSON invalid: {e}")))
}

pub fn validate_user_css_file(path: &Path) -> Result<String, L1ValidationError> {
    const MAX_USER_CSS_BYTES: usize = 128 * 1024;
    let meta = fs::metadata(path).map_err(|e| err(path, e.to_string()))?;
    if !meta.is_file() {
        return Err(err(path, "user.css is not a file".into()));
    }
    if meta.len() as usize > MAX_USER_CSS_BYTES {
        return Err(err(
            path,
            format!("user.css exceeds {MAX_USER_CSS_BYTES} bytes"),
        ));
    }
    let bytes = fs::read(path).map_err(|e| err(path, e.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|_| err(path, "user.css is not UTF-8".into()))?;
    Ok(text.replace('\0', ""))
}

pub fn validate_commands_file(path: &Path, id_from_stem: &str) -> Result<(), L1ValidationError> {
    if !is_safe_command_id(id_from_stem) {
        return Err(err(path, format!("unsafe command id {id_from_stem:?}")));
    }
    let meta = fs::metadata(path).map_err(|e| err(path, e.to_string()))?;
    if meta.len() > MAX_COMMAND_FILE_BYTES {
        return Err(err(
            path,
            format!("command file exceeds {MAX_COMMAND_FILE_BYTES} bytes"),
        ));
    }
    let bytes = fs::read(path).map_err(|e| err(path, e.to_string()))?;
    let text =
        String::from_utf8(bytes).map_err(|_| err(path, "command file is not UTF-8".into()))?;
    let _ = parse_custom_command(id_from_stem, &text);
    Ok(())
}

pub fn validate_skill_md(path: &Path) -> Result<(), L1ValidationError> {
    const MAX_SKILL_BYTES: u64 = 256 * 1024;
    let meta = fs::metadata(path).map_err(|e| err(path, e.to_string()))?;
    if meta.len() > MAX_SKILL_BYTES {
        return Err(err(path, "SKILL.md too large".into()));
    }
    let bytes = fs::read(path).map_err(|e| err(path, e.to_string()))?;
    String::from_utf8(bytes).map_err(|_| err(path, "SKILL.md is not UTF-8".into()))?;
    Ok(())
}

pub fn validate_l1_path(path: &Path) -> L1ValidateOutcome {
    let Some(kind) = classify_l1_path(path) else {
        return L1ValidateOutcome::Ignored;
    };
    let result = match kind {
        L1AssetKind::UiManifest => validate_manifest_file(path).map(|_| ()),
        L1AssetKind::UserCss => validate_user_css_file(path).map(|_| ()),
        L1AssetKind::CustomCommand => {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            validate_commands_file(path, stem)
        }
        L1AssetKind::Skill => validate_skill_md(path),
    };
    match result {
        Ok(()) => L1ValidateOutcome::Ok {
            kind,
            path: path.to_path_buf(),
        },
        Err(e) => L1ValidateOutcome::Failed(e),
    }
}

fn err(path: &Path, message: String) -> L1ValidationError {
    L1ValidationError {
        path: path.to_path_buf(),
        message,
    }
}
