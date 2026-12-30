use std::path::{Path, PathBuf};

use agent_doctor_core::repair_types::RepairToolKind;

use crate::tools::path_is_allowed;

const DEFAULT_OUT_OF_SCOPE_ZH: &str = "这个文件不在当前允许写入的目录范围内，本次执行拒绝修改。";
const DEFAULT_OUT_OF_SCOPE_EN: &str =
    "That file is outside the allowed write directories for this turn.";

/// Policy governing which file paths a write tool may modify during a turn,
/// plus optional caller-supplied refusal messages returned to the model when
/// a write targets a path outside those roots.
#[derive(Debug, Clone, Default)]
pub struct WriteScopePolicy {
    /// Explicit directories where file writes are permitted. When empty,
    /// falls back to the turn's `workspace` (if provided).
    pub allowed_write_roots: Vec<PathBuf>,
    /// Optional caller-specific refusal message (Simplified Chinese).
    pub out_of_scope_message_zh: Option<String>,
    /// Optional caller-specific refusal message (English).
    pub out_of_scope_message_en: Option<String>,
}

impl WriteScopePolicy {
    /// Default policy: allow file writes inside the turn's `workspace` only.
    pub fn workspace_only() -> Self {
        Self::default()
    }

    /// Allow file writes only inside the given explicit root directories.
    pub fn with_roots(allowed_write_roots: Vec<PathBuf>) -> Self {
        Self {
            allowed_write_roots,
            ..Self::default()
        }
    }

    /// Attach caller-specific refusal messages for out-of-scope writes.
    pub fn with_out_of_scope_messages(
        mut self,
        zh: impl Into<String>,
        en: impl Into<String>,
    ) -> Self {
        self.out_of_scope_message_zh = Some(zh.into());
        self.out_of_scope_message_en = Some(en.into());
        self
    }

    fn effective_roots(&self, workspace: Option<&Path>) -> Vec<PathBuf> {
        if !self.allowed_write_roots.is_empty() {
            return self.allowed_write_roots.clone();
        }
        workspace
            .map(|root| vec![root.to_path_buf()])
            .unwrap_or_default()
    }

    fn refusal_message(&self, zh: bool) -> String {
        if zh {
            self.out_of_scope_message_zh
                .clone()
                .unwrap_or_else(|| DEFAULT_OUT_OF_SCOPE_ZH.to_string())
        } else {
            self.out_of_scope_message_en
                .clone()
                .unwrap_or_else(|| DEFAULT_OUT_OF_SCOPE_EN.to_string())
        }
    }
}

/// Validate whether a write tool call targets an allowed write root under
/// `policy`. Bash calls are governed by the command allowlist instead.
pub fn check_write_scope(
    kind: RepairToolKind,
    path: Option<&str>,
    workspace: Option<&Path>,
    policy: &WriteScopePolicy,
    zh: bool,
) -> std::result::Result<(), String> {
    if kind == RepairToolKind::Bash {
        return Ok(());
    }
    let Some(path) = path else {
        return Ok(()); // executor reports the missing path itself
    };
    let roots = policy.effective_roots(workspace);
    if !roots.is_empty() && path_is_allowed(Path::new(path), &roots) {
        return Ok(());
    }
    Err(policy.refusal_message(zh))
}

pub(super) fn permission_detail(
    kind: RepairToolKind,
    path: Option<&str>,
    command: Option<&str>,
) -> String {
    match kind {
        RepairToolKind::Bash => command.unwrap_or_default().to_string(),
        RepairToolKind::PatchConfig => path.unwrap_or_default().to_string(),
        _ => path.unwrap_or_default().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_workspace_policy_allows_inside_and_refuses_outside() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("notes.md");
        std::fs::write(&inside, "x").unwrap();
        let policy = WriteScopePolicy::workspace_only();

        assert!(check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&inside.to_string_lossy()),
            Some(dir.path()),
            &policy,
            true,
        )
        .is_ok());

        let outside = std::env::temp_dir().join("ad-kernel-outside-scope.md");
        let err_zh = check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&outside.to_string_lossy()),
            Some(dir.path()),
            &policy,
            true,
        )
        .unwrap_err();
        assert!(err_zh.contains("允许写入"));
        assert!(!err_zh.contains("修复流程"));

        let err_en = check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&outside.to_string_lossy()),
            Some(dir.path()),
            &policy,
            false,
        )
        .unwrap_err();
        assert!(err_en.contains("allowed write directories"));
        assert!(!err_en.contains("repair flow"));

        assert!(
            check_write_scope(RepairToolKind::Bash, None, Some(dir.path()), &policy, true).is_ok()
        );
        assert!(check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&inside.to_string_lossy()),
            None,
            &policy,
            true,
        )
        .is_err());
    }

    #[test]
    fn custom_roots_and_messages_override_defaults() {
        let allowed = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let target = allowed.path().join("ok.txt");
        std::fs::write(&target, "ok").unwrap();

        let policy = WriteScopePolicy::with_roots(vec![allowed.path().to_path_buf()])
            .with_out_of_scope_messages("自定义中文拒绝", "custom en refusal");

        assert!(check_write_scope(
            RepairToolKind::WriteFile,
            Some(&target.to_string_lossy()),
            Some(workspace.path()),
            &policy,
            true,
        )
        .is_ok());

        let denied = workspace.path().join("nope.txt");
        std::fs::write(&denied, "no").unwrap();
        assert_eq!(
            check_write_scope(
                RepairToolKind::WriteFile,
                Some(&denied.to_string_lossy()),
                Some(workspace.path()),
                &policy,
                true,
            )
            .unwrap_err(),
            "自定义中文拒绝"
        );
        assert_eq!(
            check_write_scope(
                RepairToolKind::WriteFile,
                Some(&denied.to_string_lossy()),
                Some(workspace.path()),
                &policy,
                false,
            )
            .unwrap_err(),
            "custom en refusal"
        );
    }
}
