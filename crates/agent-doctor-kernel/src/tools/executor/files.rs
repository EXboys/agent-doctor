use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::tools::diff::unified_diff;
use crate::tools::discover::{grep_allowed_files, list_allowed_directory};
use crate::tools::patch::patch_structured_file;
use crate::tools::policy::path_is_allowed;
use agent_doctor_core::mask::{is_env_file, mask_config_file, unmask_file_content, SecretVault};
use agent_doctor_core::repair_types::{RepairToolKind, RepairToolResult};

use super::{failed, ok, RepairToolExecutor};

impl RepairToolExecutor {
    pub(super) fn read_file(&mut self, path: Option<&str>) -> Result<RepairToolResult> {
        let path = match self.resolve_path(path, RepairToolKind::Read) {
            Ok(path) => path,
            Err(result) => return Ok(result),
        };

        if !path.exists() {
            return Ok(ok(
                RepairToolKind::Read,
                false,
                None,
                format!("(file not found: {})", path.display()),
            ));
        }

        let raw = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let mut snippet_vault = SecretVault::default();
        let masked = mask_config_file(&path, &raw, &mut snippet_vault);
        self.vault.absorb(snippet_vault);

        Ok(ok(
            RepairToolKind::Read,
            false,
            None,
            format_numbered_lines(&masked),
        ))
    }

    pub(super) fn list_dir(&mut self, path: Option<&str>) -> Result<RepairToolResult> {
        if let Some(path) = path {
            let path = PathBuf::from(path);
            if !path_is_allowed(&path, &self.allowed_paths) {
                return Ok(failed(
                    RepairToolKind::ListDir,
                    false,
                    format!("path not allowed: {}", path.display()),
                ));
            }
        }

        match list_allowed_directory(path.map(Path::new), &self.allowed_paths) {
            Ok(output) => Ok(ok(RepairToolKind::ListDir, false, None, output)),
            Err(error) => Ok(failed(RepairToolKind::ListDir, false, error.to_string())),
        }
    }

    pub(super) fn grep_files(
        &mut self,
        path: Option<&str>,
        pattern: Option<&str>,
    ) -> Result<RepairToolResult> {
        let Some(pattern) = pattern else {
            return Ok(failed(
                RepairToolKind::GrepFiles,
                false,
                "grep_files requires pattern".to_string(),
            ));
        };

        let path_buf = path.map(PathBuf::from);
        if let Some(ref path) = path_buf {
            if !path_is_allowed(path, &self.allowed_paths) {
                return Ok(failed(
                    RepairToolKind::GrepFiles,
                    false,
                    format!("path not allowed: {}", path.display()),
                ));
            }
        }

        match grep_allowed_files(
            pattern,
            path_buf.as_deref(),
            &self.allowed_paths,
            &mut self.vault,
        ) {
            Ok(output) => Ok(ok(RepairToolKind::GrepFiles, false, None, output)),
            Err(error) => Ok(failed(RepairToolKind::GrepFiles, false, error.to_string())),
        }
    }

    pub(super) fn write_file(
        &mut self,
        path: Option<&str>,
        content: Option<&str>,
    ) -> Result<RepairToolResult> {
        let path = match self.resolve_path(path, RepairToolKind::WriteFile) {
            Ok(path) => path,
            Err(result) => return Ok(result),
        };
        let Some(content) = content else {
            return Ok(failed(
                RepairToolKind::WriteFile,
                false,
                "write_file requires content".to_string(),
            ));
        };

        let original = self.read_original(&path);
        let unmasked = unmask_file_content(&path, original.as_deref(), content, &self.vault);

        if !self.apply_writes {
            let before = original.unwrap_or_default();
            let diff = unified_diff(&path.display().to_string(), &before, &unmasked);
            return Ok(ok(
                RepairToolKind::WriteFile,
                false,
                Some(mask_diff(&diff, &path, &mut self.vault)),
                format!("preview: would write {} byte(s)", unmasked.len()),
            ));
        }

        self.write_text(&path, &unmasked)?;
        Ok(ok(
            RepairToolKind::WriteFile,
            true,
            None,
            format!("wrote {} byte(s) to {}", unmasked.len(), path.display()),
        ))
    }

    pub(super) fn search_replace(
        &mut self,
        path: Option<&str>,
        old_string: Option<&str>,
        new_string: Option<&str>,
    ) -> Result<RepairToolResult> {
        let path = match self.resolve_path(path, RepairToolKind::SearchReplace) {
            Ok(path) => path,
            Err(result) => return Ok(result),
        };
        let Some(old_string) = old_string else {
            return Ok(failed(
                RepairToolKind::SearchReplace,
                false,
                "search_replace requires old_string".to_string(),
            ));
        };
        let new_string = new_string.unwrap_or("");

        if !path.exists() {
            return Ok(failed(
                RepairToolKind::SearchReplace,
                false,
                format!("file not found: {}", path.display()),
            ));
        }

        let original = self
            .read_original(&path)
            .context("search_replace requires readable file")?;
        let old_unmasked = self.vault.restore_tokens_in_text(old_string);
        let new_unmasked = self.vault.restore_tokens_in_text(new_string);

        let matches = count_occurrences(&original, &old_unmasked);
        if matches == 0 {
            return Ok(failed(
                RepairToolKind::SearchReplace,
                false,
                "old_string not found — copy exact text from read_file (without line numbers)"
                    .to_string(),
            ));
        }
        if matches > 1 {
            return Ok(failed(
                RepairToolKind::SearchReplace,
                false,
                format!("old_string matched {matches} times — include more surrounding context"),
            ));
        }

        let updated = original.replacen(&old_unmasked, &new_unmasked, 1);

        if !self.apply_writes {
            let diff = unified_diff(&path.display().to_string(), &original, &updated);
            return Ok(ok(
                RepairToolKind::SearchReplace,
                false,
                Some(mask_diff(&diff, &path, &mut self.vault)),
                "preview: search_replace ready".to_string(),
            ));
        }

        self.write_text(&path, &updated)?;
        Ok(ok(
            RepairToolKind::SearchReplace,
            true,
            None,
            format!("replaced 1 occurrence in {}", path.display()),
        ))
    }

    pub(super) fn patch_config(
        &mut self,
        path: Option<&str>,
        key_path: Option<&str>,
        value: Option<&str>,
    ) -> Result<RepairToolResult> {
        let path = match self.resolve_path(path, RepairToolKind::PatchConfig) {
            Ok(path) => path,
            Err(result) => return Ok(result),
        };
        let Some(key_path) = key_path else {
            return Ok(failed(
                RepairToolKind::PatchConfig,
                false,
                "patch_config requires key_path".to_string(),
            ));
        };
        let Some(value) = value else {
            return Ok(failed(
                RepairToolKind::PatchConfig,
                false,
                "patch_config requires value".to_string(),
            ));
        };

        if !path.exists() {
            return Ok(failed(
                RepairToolKind::PatchConfig,
                false,
                format!("file not found: {}", path.display()),
            ));
        }

        let original = self
            .read_original(&path)
            .context("patch_config requires readable file")?;
        let unmasked_value = self.vault.restore_tokens_in_text(value);
        let updated = patch_structured_file(&path, key_path, &unmasked_value)?;

        if !self.apply_writes {
            let diff = unified_diff(&path.display().to_string(), &original, &updated);
            return Ok(ok(
                RepairToolKind::PatchConfig,
                false,
                Some(mask_diff(&diff, &path, &mut self.vault)),
                format!("preview: would set {key_path}"),
            ));
        }

        self.write_text(&path, &updated)?;
        Ok(ok(
            RepairToolKind::PatchConfig,
            true,
            None,
            format!("patched {key_path} in {}", path.display()),
        ))
    }

    fn resolve_path(
        &self,
        path: Option<&str>,
        kind: RepairToolKind,
    ) -> std::result::Result<PathBuf, RepairToolResult> {
        let Some(path) = path else {
            return Err(failed(kind, false, "path is required".to_string()));
        };
        let path = PathBuf::from(path);
        if !path_is_allowed(&path, &self.allowed_paths) {
            return Err(failed(
                kind,
                false,
                format!("path not allowed: {}", path.display()),
            ));
        }
        Ok(path)
    }

    fn read_original(&self, path: &Path) -> Option<String> {
        if path.exists() {
            fs::read_to_string(path).ok()
        } else {
            None
        }
    }

    fn write_text(&mut self, path: &Path, content: &str) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        // The allowed-path check ran on un-normalized text (the file may not
        // have existed yet). Now that parents exist, re-check the resolved
        // path so symlinked parents cannot carry the write outside the roots.
        let resolved = path.canonicalize().or_else(|_| {
            path.parent()
                .and_then(|parent| parent.canonicalize().ok())
                .map(|parent| parent.join(path.file_name().unwrap_or_default()))
                .ok_or_else(|| anyhow::anyhow!("failed to resolve {}", path.display()))
        })?;
        if !path_is_allowed(&resolved, &self.allowed_paths) {
            anyhow::bail!("{} resolves outside allowed paths", path.display());
        }
        fs::write(path, content).with_context(|| format!("failed to write {}", path.display()))?;

        if is_env_file(path) {
            let mut refresh_vault = SecretVault::default();
            let _ = mask_config_file(path, content, &mut refresh_vault);
            self.vault.absorb(refresh_vault);
        }
        Ok(())
    }
}

fn format_numbered_lines(masked: &str) -> String {
    masked
        .lines()
        .enumerate()
        .map(|(index, line)| format!("{:>6}|{line}", index + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    haystack.match_indices(needle).count()
}

fn mask_diff(diff: &str, path: &Path, vault: &mut SecretVault) -> String {
    if diff.is_empty() {
        return diff.to_string();
    }
    mask_config_file(path, diff, vault)
}
