//! Shared domain core for Agent Doctor: runtime discovery, doctor checks,
//! workspace isolation, provider/secret storage, computer-use preferences &
//! timing ledger, and edition gates.
//!
//! Concrete repair playbooks live in `agent-doctor-repair`, Ask sessions in
//! `agent-doctor-prompt`, and OS input/capture in `agent-doctor-computer`.

pub mod adapter;
pub mod adapters;
/// Loopback HTTP/1.1 proxy that prunes older `screen_snapshot` images for
/// external Anthropic-protocol runtimes (e.g. Claude Code).
pub mod anthropic_screen_proxy;
pub mod browser_wire;
/// One manual diagnosis report: the user clicked "上报日志" on a failed
/// confirmation card, sending the local prompt-session log to the server.
pub mod client_log;
/// Six-clock latency ledger for computer-use actions (timings only, no text/images).
pub mod computer_clock;
/// Shared computer-use mode (`drive` / `background` / `guide` / `dry-run`),
/// privacy exclusions, whisper-local config, and per-app notes.
pub mod computer_prefs;
/// Shared fine-grained safety gate for computer-use actions (built-in Ask + MCP).
pub mod computer_safety;
/// Shared JSON config-syntax suggestions and fixes used by every runtime playbook.
pub mod config_syntax;
pub mod custom_commands;
pub mod dock_preflight;
pub mod doctor;
pub mod edition;
pub mod exec;
pub mod frontend_release;
pub mod install;
/// Anonymous install ping (count machines without an account).
pub mod install_ping;
pub mod knowledge_sync;
pub mod l1_reload;
pub mod lifecycle;
/// Secret vault and masking helpers for presenting config to the LLM.
pub mod mask;
pub mod presets;
pub mod proactive;
pub mod probe;
pub mod profile;
/// Proxy variables every agent CLI child gets; applied in `exec::command_for_path`.
pub use agent_doctor_proxy as proxy;
pub mod remote;
/// Redaction, diagnostic, and typed-action types shared by probe, install,
/// workspace, setup, and the repair crate.
pub mod repair_types;
pub mod runtime;
/// Shrink a picture before it goes into a model request (chat or screen shot).
pub mod send_image;
/// Overlay env computation for spawning agent CLIs. Lives below
/// `agent-doctor-prompt` because setup/merge and session_launch need it too.
pub mod session_env;
mod session_env_deepseek;
pub mod session_launch;
pub mod setup;
pub mod skills;
pub mod store;
pub mod subagents;
pub mod subscription;
/// Copy a project before a task edits it, and put it back on request.
pub mod task_backup;
/// Character-boundary helpers for text that gets cut by byte count.
pub mod text;
pub mod ui_custom;
pub mod usage;
pub mod version_check;
pub mod workspace;

/// Named pipe the desktop app serves. The computer tool connects here on Windows.
pub const COMPUTER_HAND_PIPE: &str = r"\\.\pipe\agent-doctor-computer";

/// MCP config Claude reads only when this app launches it.
///
/// It stays out of the project `.mcp.json`, so Claude the person opens in that
/// folder does not see a computer tool that only works while this app is open.
pub fn claude_computer_mcp_config_path() -> Option<std::path::PathBuf> {
    adapters::util::config_dir().map(|dir| {
        dir.join("agent-doctor")
            .join("ask")
            .join("claude-computer-mcp.json")
    })
}

/// Remove a `computer` server from a project `.mcp.json`. Other servers stay.
/// A file that does not parse is left untouched.
pub fn forget_project_computer_mcp(project_dir: &std::path::Path) -> bool {
    let path = project_dir.join(".mcp.json");
    let Ok(content) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(&content) else {
        return false;
    };
    let Some(servers) = doc.get_mut("mcpServers").and_then(|v| v.as_object_mut()) else {
        return false;
    };
    if servers.remove("computer").is_none() {
        return false;
    }
    let Ok(updated) = serde_json::to_string_pretty(&doc) else {
        return false;
    };
    std::fs::write(&path, format!("{updated}\n")).is_ok()
}

/// Probing a broken program (a placeholder `.exe` left by a failed download)
/// makes Windows pop a "16-bit application" dialog over the app. Children
/// inherit this mode, so the start of a failed spawn becomes an error code.
pub fn quiet_system_error_dialogs() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX,
        };
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
}

pub use adapter::{
    AdapterDiscovery, ApplyReport, RuntimeAdapter, RuntimeModelPreset, RuntimeModelState,
    RuntimeProfile,
};
pub use adapters::{
    refresh_managed_runtime_path, CodexAdapter, DeepSeekHarnessAdapter, HermesAdapter,
    HermesSettings, OpenClawAdapter, DEEPSEEK_API_KEY_ENV, DEEPSEEK_BASE_URL_ENV,
    DEEPSEEK_HARNESS_CLI, DEEPSEEK_HARNESS_NPM_PACKAGE, DEEPSEEK_HARNESS_RUNTIME_ID,
    DEEPSEEK_HARNESS_VERSION,
};
pub use browser_wire::{
    install_browser_mcp_wire_backend, BrowserMcpWireBackend, BrowserMcpWireReport,
    BrowserMcpWireResult, WireBrowserMcpOptions, BROWSER_MCP_WIRE_RUNTIMES,
    DEFAULT_BROWSER_MCP_PORT,
};
pub use doctor::{run_doctor, DoctorReport, RuntimeDoctorResult};
pub use edition::{ensure_edition_allows_mode, product_edition, ProductEdition};
pub use exec::{ExecBackend, ExecOutput, LocalBackend};
pub use install::{
    build_explain_input, execute_install, execute_install_with_progress, needs_binary_install,
    InstallOptions, InstallProgressEvent, InstallReport,
};
pub use knowledge_sync::{sync_knowledge, KnowledgeSyncReport};
pub use lifecycle::{
    deepseek_harness_install_shell_command, deepseek_harness_shell_command,
    deepseek_harness_update_shell_command, hermes_shell_command, openclaw_shell_command,
    run_deepseek_harness_lifecycle, run_hermes_lifecycle, run_openclaw_lifecycle,
    run_shell_command_streaming, submit_install_line, uninstall_runtime, waiting_input_kind,
    DeepSeekHarnessLifecycleAction, HermesLifecycleAction, OpenClawLifecycleAction,
};
pub use presets::{
    apply_profile_model, default_local_hermes_preset, default_work_models, effective_models,
    init_example_profiles, load_profiles, merge_builtin_profiles, profiles_path, set_runtime_model,
    show_config, use_profile, HermesProfilePreset, ProfileEntry, ProfilesDocument,
    UseProfileReport,
};
pub use probe::{
    probe_all_runtimes, probe_current_service, probe_runtime, probe_runtime_live,
    CurrentServiceProbeReport, LiveProbeOutcome, ProbeCategory, ProbeCheck, ProbeSeverity,
    ProbeStatus, RuntimeLiveProbeReport, RuntimeProbeReport,
};
pub use profile::{
    agent_profile_path, company_baseline_path, read_agent_profile, read_company_baseline,
    read_company_profile, AgentProfile, CompanyProfile, ProviderKind,
};
pub use remote::{
    account_host_id, account_identity_file, account_ssh_public_key, account_ssh_user, add_host,
    add_project, bootstrap_and_add_host, choose_account_route, connect_nearby, decide_ask,
    is_link_daemon_running, is_public_ipv4, is_ssh_ed25519_pub, is_ssh_user, list_hosts,
    list_nearby, list_projects, load_remote_hosts, mark_host_linked, nearby_sharing,
    open_link_tunnel, open_nearby_client, pending_asks, probe_local_daemon, probe_remote_host,
    public_ssh_entry, publish_managed_logins, register_link_method, remote_hosts_path,
    remote_key_path_for, remote_keys_dir, remote_root_dir, remove_host, remove_project,
    run_remote_doctor, run_remote_doctor_with_backend, save_remote_hosts, saved_account_client_id,
    set_nearby_sharing, set_wan_share, spawn_lan_link, spawn_link_daemon,
    sync_account_authorized_keys, this_computer_name, upsert_managed_host, wan_share_enabled,
    write_remote_doctor_report, AccountRoute, BootstrapHostOptions, LinkClient, LinkConnectFailure,
    LinkDaemonGuard, LinkDirEntry, LinkDoctorSummary, LinkExecBackend, LinkExecResult,
    LinkFilePayload, LinkFixSummary, LinkHello, LinkImageBlob, LinkInitResult, LinkMethodHandler,
    LinkMethodOutcome, LinkPush, LinkResponse, LinkRpcContext, LinkSocket, LinkTunnel,
    LinkWorkspaceRow, NearbyAsk, NearbyComputer, NearbyEndpoint, RemoteDoctorOptions,
    RemoteDoctorReport, RemoteHostEntry, RemoteHostProbeReport, RemoteHostsDocument,
    RemoteProjectEntry, RemoteRuntimeDoctorResult, SshBackend, SshTarget, LINK_DAEMON_PORT,
};
pub use send_image::{
    align_screen_shot_for_send, click_scale_for_send, encode_image, encode_screen_image,
    is_sendable_image, load_for_send, sniff_media_type, write_shrunk, EncodedImage,
    MAX_IMAGE_BYTES, SENDABLE_IMAGE_EXTS,
};
pub use skills::{
    list_skills_inventory, list_skills_inventory_with_options, mount_synced_skills,
    skill_mount_runtime_ids, unmount_synced_skills, SkillAgentUsage, SkillInventoryItem,
    SkillMountOptions, SkillMountReport, SkillSyncOutcome, SkillsInventoryOptions,
    SkillsInventoryReport, SyncReport,
};
pub use subscription::{
    forget_reported_subscription, list_subscription_pool, load_reported_subscriptions,
    reclaim_subscription, remember_reported_subscription, run_enabled_sandbox, sandbox_config,
    sandbox_enabled, sandbox_launch, save_gemini_key, set_sandbox_account, set_sandbox_enabled,
    set_subscription_cap, set_subscription_disabled, set_subscription_proxy,
    start_subscription_login, ReportedSubscription, SandboxConfig, SandboxReport,
    SubscriptionPoolRow,
};
// Repair vocabulary that lives in core; the playbooks and execution loop
// moved to `agent-doctor-repair` (see its facade for those symbols).
pub use install::{register_install_repair_followups, InstallRepairFollowups};
pub use mask::{
    load_masked_config_snippets, mask_config_file, mask_env_file_content, mask_secret_value,
    merge_env_with_vault, unmask_file_content, MaskedFileSnippet, SecretVault,
};
pub use proactive::{check_and_record_gate, evaluate_gate, ChangeSignal, GateKind};
pub use repair_types::{
    backups_root, build_repair_preview, build_repair_preview_from_bundle, fallback_explain,
    probe_health_summary, probe_issue_score, AuditReport, BackupSnapshot, CheckChange, CheckDiff,
    DiagnosticBundle, DiagnosticFact, ExplainCheck, ExplainInput, ExplainInstallFailure,
    ExplainReport, ExplainSuggestion, LlmConfig, MaskedRepairContext, PlaybookApplyResult,
    RedactedFact, RedactionPolicy, Redactor, RepairAction, RepairActionKind, RepairLoopOptions,
    RepairLoopReport, RepairLoopRound, RepairPlan, RepairRisk, RepairToolKind, RepairToolResult,
    SensitivityLevel, SkippedRepairAction, SnapshotFile, SuggestedRepair,
};
pub use runtime::{
    adapter_by_id, all_adapters, all_runtime_ids, apply_runtime_playbook,
    apply_runtime_playbook_filtered, descriptor_by_id, installed_agents_with_binary,
    normalize_runtime, run_runtime_lifecycle, runtime_catalog, runtime_supports_lifecycle,
    runtime_supports_playbook, suggest_runtime_repairs, InstalledAgent, RuntimeCatalogEntry,
    RuntimeDescriptor, RuntimeLifecycleAction, RuntimeProbeSpec,
};
pub use runtime::{register_runtime_playbooks, RuntimePlaybooks};
pub use session_launch::{
    claude_cli_deep_link, open_interactive_session, open_runtime_desktop_app, open_url,
    resolve_session_cwd, runtime_desktop_app_path, OpenSessionMethod, OpenSessionOptions,
    OpenSessionReport,
};
pub use setup::{
    activate_personal_provider, anthropic_gateway_url_from_evotown_base, apply_codex_slot,
    apply_hermes_slot, apply_mode_switch, apply_openclaw_slot, clear_codex_placeholder_auth,
    delete_personal_provider, effector_label, evotown_agent_env_path, evotown_base_from_gateway,
    execute_personal_provider_setup, execute_setup, gateway_url_from_evotown_base,
    get_video_config, invalidate_video_verification, is_native_provider_id, is_native_subscription,
    is_runtime_logged_in, list_personal_providers, load_mode_status, load_personal_provider_status,
    native_account_status, native_provider_id, normalize_personal_gateway_url, normalize_protocol,
    parse_native_provider_id, probe_endpoint_bundle, project_bundle, refresh_account_models,
    resign_native_subscription, resolve_zcode_account_launch, resolve_zcode_account_selection,
    runtime_has_usable_subscription, runtime_strategies, select_video_provider, set_video_model,
    sign_out_native_subscription, skill_markdown_needs_video, strategy_for,
    switch_to_personal_mode, switch_to_team_mode, turn_uses_native_account,
    upsert_personal_provider, use_current_service, use_native_subscription,
    verify_personal_provider, verify_personal_provider_with_protocol, verify_video_key,
    write_evotown_agent_env, BundleProbeReport, EffectorKind, EndpointBundle, ModeStatus,
    ModeSwitchReport, ModeSwitchTarget, NativeAccountRow, NativeAccountStatus, NativeAccountSwitch,
    PersonalProviderListItem, PersonalProviderOptions, PersonalProviderSetupReport,
    PersonalProviderStatus, PersonalProviderVerifyReport, PersonalProvidersDocument,
    RuntimeSetupResult, RuntimeStrategy, SetupOptions, SetupReport, UpsertPersonalProviderOptions,
    VideoConfigDocument, VideoKeyChoice, WriteSemantics, CODEX_PERSONAL_SLOT, CODEX_TEAM_SLOT,
    COMPANY_DEFAULT_MODEL, HERMES_PERSONAL_SLOT, HERMES_TEAM_SLOT, MODE_PERSONAL, MODE_TEAM,
    MODE_UNSET, NATIVE_PROVIDER_PREFIX, OPENCLAW_PERSONAL_SLOT, OPENCLAW_PROVIDER_ID,
    OPENCLAW_TEAM_SLOT, PROTOCOL_ANTHROPIC, PROTOCOL_OPENAI,
};
pub use skills::{
    clean_reply_images, execute_skills_sync, fetch_free_resources, install_free_resource,
    install_local_skills, install_teamups_mall_item, list_teamups_mall_catalog,
    load_local_skills_layout, parse_channel_auto_allow, parse_channel_choices, parse_channel_stop,
    parse_teamups_channel_job, parse_teamups_channel_sync, poll_teamups_login, read_reply_image,
    read_reply_image_in, remove_local_skill, resolve_skills_source, save_skills_source_override,
    set_teamups_channel_enabled, set_teamups_channel_node_enabled,
    set_teamups_channel_node_relax_enabled, set_teamups_channel_since,
    set_teamups_transcript_clear_pending, set_teamups_transcript_sync_enabled, sign_out_teamups,
    skill_roots, start_teamups_login, teamups_account_status, teamups_channel_auth,
    teamups_channel_client_id, teamups_channel_computer_name, teamups_channel_enabled,
    teamups_channel_heard, teamups_channel_hello, teamups_channel_node_enabled,
    teamups_channel_node_relax_enabled, teamups_channel_presence, teamups_channel_reply,
    teamups_channel_signed_in, teamups_channel_since, teamups_channel_transcript_clear_frame,
    teamups_channel_transcript_frame, teamups_channel_ws_url, teamups_computers,
    teamups_create_schedule, teamups_decide_proactive_plan, teamups_delete_schedule,
    teamups_pool_channel_auth, teamups_proactive_plans, teamups_run_schedule, teamups_schedules,
    teamups_server_clock_offset_ms, teamups_transcript_clear_pending,
    teamups_transcript_sync_enabled, teamups_update_schedule, teamups_upsert_proactive_plan,
    teamups_voice_ticket, LocalSkillsLayout, ResolvedSkillsSource, SkillInstallError,
    SkillInstallReport, SkillsSyncOptions, TeamupsAccountStatus, TeamupsCatalogItem,
    TeamupsChannelFile, TeamupsChannelJob, TeamupsClient, TeamupsComputer, TeamupsIatUrl,
    TeamupsLiveStatus, TeamupsLoginPoll, TeamupsLoginPollStatus, TeamupsLoginStart,
    TeamupsMallCatalog, TeamupsOfficialStatus, TeamupsPackManifest, TeamupsProactivePlan,
    TeamupsProactiveProposal, TeamupsRunOutcome, TeamupsSchedule, TeamupsScheduleInput,
    TeamupsSkillEntry, TeamupsVoiceTicket,
};
pub use store::{
    default_skills_cache_dir, default_teamups_base_url, open_settings_store, settings_db_path,
    PersonalProviderRecord, ProactiveGateState, SettingsStore, SkillsSourceKind,
    SkillsSourceSettings, TeamSettings,
};
pub use subagents::{
    delete_project_subagent, list_project_subagents, save_project_subagent, SubagentError,
    SubagentRecord, SubagentSaveReport,
};
pub use version_check::{
    check_runtime_versions, check_runtime_versions_cached, RuntimeVersionStatus,
    VersionCompareStatus,
};
pub use workspace::{
    active_env_path, bash_hook_file_path, browser_configured_runtimes,
    browser_mcp_wire_options_for_active_workspace, diagnose_and_wire_browser_mcp,
    ensure_default_workspace, ensure_stable_agent_doctor_cli, enter_workspace, fish_hook_file_path,
    hook_file_path, init_workspace, install_bash_hook, install_fish_hook, install_powershell_hook,
    install_zsh_hook, installed_browser_mcp_runtime_ids, invalidate_mcp_inventory_cache,
    list_browser_mcp_targets, list_mcp_inventory, list_mcp_inventory_with_doc,
    list_runtime_agent_memory, load_workspaces, match_workspace_for_path,
    migrate_claude_global_mcp_to_project, powershell_hook_file_path, remove_workspace,
    render_direnv_envrc, render_shell_env, render_shell_env_for_name, resolve_agent_doctor_binary,
    save_workspaces, set_workspace_title, use_workspace, use_workspace_with_options,
    wire_browser_mcp_installed, workspace_capability_matrix, workspace_doctor, workspace_fix,
    workspace_hook_status, workspace_show, workspace_status, workspaces_path, write_direnv_envrc,
    AgentMemoryReport, AgentMemorySnippet, BrowserMcpDiagnoseIssue, BrowserMcpDiagnoseWireReport,
    BrowserMcpTargetAction, BrowserMcpTargetStatus, CapabilityCell, CapabilityMatrix,
    ClaudeMcpMigrationReport, EnterWorkspaceReport, GatewayRestartReport, InitWorkspaceReport,
    McpInventoryItem, McpInventoryReport, ShellHookStatus, UseWorkspaceOptions, UseWorkspaceReport,
    WorkspaceCheck, WorkspaceCheckStatus, WorkspaceDoctorReport, WorkspaceEntry,
    WorkspaceFixAction, WorkspaceFixOptions, WorkspaceFixReport, WorkspaceShowReport,
    WorkspaceSnapshotStatus, WorkspaceStatusReport, WorkspacesDocument,
};

pub use workspace::agent_memory::sync::{
    apply_agent_memory_sync, compare_agent_memory, preview_agent_memory_sync,
    AgentMemoryCompareReport, AgentMemorySyncPreview, AgentMemorySyncRequest,
    AgentMemorySyncResult, MemoryCompareEntry, MemoryCompareSummary, MemoryDiffLine,
    MemoryEntryStatus, MemoryOccurrence, MemoryRuntimeTarget, MemorySyncAppliedTarget,
    MemorySyncItem, MemorySyncTargetAction, MemorySyncTargetPreview,
};
