mod backup_manifest;
mod deep_diagnose;
pub(crate) mod dispatch;
mod execute;
mod explain;
mod planner;
mod playbooks;
mod repair_loop;
mod restore;

pub use agent_doctor_kernel::browser_tools_gate;
pub use agent_doctor_kernel::official_agent;

pub use agent_doctor_core::mask::{
    load_masked_config_snippets, mask_config_file, mask_env_file_content, mask_secret_value,
    merge_env_with_vault, unmask_file_content, MaskedFileSnippet, SecretVault,
};
pub use browser_tools_gate::{browser_tools_allowed, HoldBrowserToolsOff};
pub use deep_diagnose::{
    deep_diagnose_llm_config, run_deep_diagnose_chat, run_deep_repair, DeepDiagnoseEvent,
    DeepDiagnoseOptions, DeepDiagnoseReport, DeepDiagnoseTurn, DeepRepairSummary,
    DEEP_DIAGNOSE_CANCELLED, DEEP_DIAGNOSE_NO_PROVIDER, DEEP_DIAGNOSE_UNSUPPORTED_PROTOCOL,
};
pub use execute::{execute_repair, RepairExecuteOptions, RepairExecuteReport};
pub use explain::explain_runtime;

use agent_doctor_core::repair_types::LlmConfig;
pub use agent_doctor_kernel::llm::{
    complete_plain_text, default_llm_config_for, official_llm_config, official_llm_config_for,
    OFFICIAL_GIFT_MODEL,
};
pub use agent_doctor_kernel::tools::{
    allowed_paths_for_official_agent, allowed_paths_for_runtime, bash_command_allowed,
    parse_tool_call, RepairToolCall, RepairToolExecutor, RepairToolKind, RepairToolResult,
    OFFICIAL_AGENT_RUNTIME_ID,
};
pub use planner::{
    build_masked_repair_context, AiRepairPlanner, DeterministicPlanner, PlannerOptions,
    PlannerResult, RepairPlanner,
};
pub use playbooks::{
    apply_claude_code_playbook, apply_claude_code_playbook_filtered, apply_codex_playbook,
    apply_codex_playbook_filtered, apply_cursor_playbook, apply_cursor_playbook_filtered,
    apply_deepseek_harness_playbook, apply_deepseek_harness_playbook_filtered,
    apply_hermes_playbook, apply_hermes_playbook_filtered, apply_openclaw_playbook,
    apply_openclaw_playbook_filtered, apply_qoder_playbook, apply_qoder_playbook_filtered,
    apply_workbuddy_playbook, apply_workbuddy_playbook_filtered, apply_zcode_playbook,
    apply_zcode_playbook_filtered, suggest_claude_code_repairs, suggest_codex_repairs,
    suggest_cursor_repairs, suggest_deepseek_harness_repairs, suggest_hermes_repairs,
    suggest_openclaw_repairs, suggest_qoder_repairs, suggest_workbuddy_repairs,
    suggest_zcode_repairs,
};
pub use repair_loop::{diff_probe_checks, execute_repair_loop};
pub use restore::{
    list_runtime_backup_ids, load_backup_snapshot, restore_backup_snapshot, restore_runtime_backup,
    RestoreReport,
};

// The redaction/diagnostic/action vocabulary moved to `agent_doctor_core::repair_types`
// so probe, install, workspace, and setup can share it without the repair
// execution loop. The re-export keeps every existing `crate::repair::*` path.
pub use agent_doctor_core::repair_types::{
    backups_root, build_repair_preview, build_repair_preview_from_bundle, AuditReport,
    BackupSnapshot, DiagnosticBundle, DiagnosticFact, ExplainCheck, ExplainInput,
    ExplainInstallFailure, ExplainReport, ExplainSuggestion, PlaybookApplyResult, RedactedFact,
    RedactionPolicy, Redactor, RepairAction, RepairActionKind, RepairPlan, RepairRisk,
    SensitivityLevel, SkippedRepairAction, SnapshotFile, SuggestedRepair,
};

/// Repair-domain write scope policy for chat sessions: allows writes inside
/// the active project workspace and directs out-of-scope runtime config edits
/// to the backed-up repair flow.
pub fn repair_chat_write_scope_policy() -> official_agent::WriteScopePolicy {
    official_agent::WriteScopePolicy::workspace_only().with_out_of_scope_messages(
        "这个文件不在当前项目文件夹里。runtime 配置只能在修复流程里修改（会先备份）：诊断页「让 Agent Doctor 修」，或命令行 agent-doctor repair <runtime> --apply。",
        "That file is outside the project folder. Runtime configs can only be changed in the repair flow (backed up first): the diagnose screen's \"Let Agent Doctor fix it\", or `agent-doctor repair <runtime> --apply`.",
    )
}

/// Repair-domain prompt addendum appended by the Agent Doctor chat host.
pub fn repair_chat_system_guidance(zh: bool) -> &'static str {
    if zh {
        "- runtime 的配置文件不要直接改：引导用户走修复流程（会先备份）。这个对话里只能改项目文件夹内的文件。"
    } else {
        "- Do not edit runtime config files directly: guide the person to the repair flow (which backs up first). In this chat you only edit files inside the project folder."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_scope_refuses_runtime_configs_but_allows_workspace() {
        let workspace = std::env::temp_dir().join("ad-official-agent-scope-test");
        std::fs::create_dir_all(&workspace).unwrap();
        let inside = workspace.join("notes.md");
        std::fs::write(&inside, "x").unwrap();
        let policy = repair_chat_write_scope_policy();
        assert!(official_agent::check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&inside.to_string_lossy()),
            Some(&workspace),
            &policy,
            true,
        )
        .is_ok());

        let outside = std::env::temp_dir().join("outside-scope.md");
        let error = official_agent::check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&outside.to_string_lossy()),
            Some(&workspace),
            &policy,
            true,
        )
        .unwrap_err();
        assert!(error.contains("修复流程") || error.contains("repair flow"));

        assert!(official_agent::check_write_scope(
            RepairToolKind::Bash,
            None,
            Some(&workspace),
            &policy,
            true,
        )
        .is_ok());
        assert!(official_agent::check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&inside.to_string_lossy()),
            None,
            &policy,
            true,
        )
        .is_err());
    }
}
