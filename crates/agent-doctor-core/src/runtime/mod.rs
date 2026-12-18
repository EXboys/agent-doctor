mod bash_allowlist;
mod registry;

pub use bash_allowlist::{
    bash_command_allowed_for_official_agent, bash_command_allowed_for_runtime,
    runtime_allowed_bash_commands,
};

pub(crate) use registry::{
    bind_workspace_runtimes, find_workspace_repair, open_session,
    skill_mount_runtime_ids as descriptor_skill_mount_runtime_ids, ConfigFormat,
    WorkspaceBindInput,
};

pub use registry::{register_runtime_playbooks, RuntimePlaybooks};

pub fn normalize_runtime(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "claude" | "claude_code" | "claude-code" | "claudecode" => "claude-code".into(),
        "codex" | "openai-codex" => "codex".into(),
        "openclaw" | "claw" => "openclaw".into(),
        "hermes" => "hermes".into(),
        "deepseek-harness" | "deepseek_harness" | "deepseek" | "dsh" => "deepseek-harness".into(),
        "cursor" | "cursor-cli" | "cursor-agent" => "cursor".into(),
        "qoder" => "qoder".into(),
        "workbuddy" | "codebuddy" => "workbuddy".into(),
        "zcode" | "z-code" => "zcode".into(),
        "pi" | "pi-coding-agent" | "pi_coding_agent" => "pi".into(),
        "agy" | "antigravity" | "antigravity-cli" => "antigravity".into(),
        other => other.to_string(),
    }
}

pub use registry::{
    adapter_by_id, all_adapters, all_runtime_ids, apply_runtime_playbook,
    apply_runtime_playbook_filtered, descriptor_by_id, installed_agents_with_binary,
    run_runtime_lifecycle, runtime_catalog, runtime_supports_lifecycle, runtime_supports_playbook,
    suggest_runtime_repairs, InstalledAgent, RuntimeCatalogEntry, RuntimeDescriptor,
    RuntimeLifecycleAction, RuntimeProbeSpec,
};
