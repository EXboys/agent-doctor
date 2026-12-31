import type { BrowserMcpDiagnoseWireReport, DoctorReport, InstallRuntimeResponse, LiveProbeReport, McpConfigureReport, McpInventoryReport, McpModuleStatus, ModeSwitchReport, RepairPreviewResponse, RestoreSummary, RuntimeVersionStatus, SkillMountReport, SkillsInventoryReport, SyncReport } from "../types";
import { invoke } from "@tauri-apps/api/core";
import { readBrowserToolsEnabled } from "../chat/hands-pref";

export type ApplyReport = {
  runtime_id: string;
  config_path: string;
  backup_path: string | null;
  restart_hint: string;
};

export type BrowserMcpWireReport = {
  results: Array<{
    runtime: string;
    ok: boolean;
    config_path: string | null;
    message: string;
  }>;
};

export type DeepDiagnoseReport = {
  answer: string;
  model: string;
  tool_calls: number;
  open_issues: number;
};

export type DeepRepairSummary = {
  runtime_id: string;
  backup_id: string;
  issue_score_before: number;
  issue_score_after: number;
  executed: string[];
  skipped: { id: string; reason: string }[];
  fixed: RepairCheckChange[];
  new_issues: RepairCheckChange[];
  rolled_back_issues: RepairCheckChange[];
};

export type RepairCheckChange = {
  id: string;
  title: string;
  status: string;
  message: string;
};

export function runSync(): Promise<SyncReport> {
  return invoke("run_sync_command");
}

export function listSkillsInventory(args: {
  remoteStats?: boolean | null;
}): Promise<SkillsInventoryReport> {
  return invoke("list_skills_inventory_command", args);
}

export function skillMountRuntimeIds(): Promise<string[]> {
  return invoke("skill_mount_runtime_ids_command");
}

export function skillRemove(args: {
  scope: "global" | "project" | "agent";
  projectName?: string | null;
  runtime?: string | null;
  skillId: string;
}): Promise<void> {
  return invoke("skill_remove_command", args);
}

export function readSkillDoc(installedPath: string): Promise<string> {
  return invoke("read_skill_doc_command", { installedPath });
}

export type ProjectSubagent = {
  id: string;
  name: string;
  responsibility: string;
};

export function listProjectSubagents(args: { projectName: string }): Promise<ProjectSubagent[]> {
  return invoke("list_project_subagents_command", args);
}

export function saveProjectSubagent(args: {
  projectName: string;
  id?: string | null;
  name: string;
  responsibility: string;
}): Promise<{ subagent: ProjectSubagent; notes: string[] }> {
  return invoke("save_project_subagent_command", args);
}

export function deleteProjectSubagent(args: { projectName: string; id: string }): Promise<void> {
  return invoke("delete_project_subagent_command", args);
}

export function skillInstall(args: {
  scope: "global" | "project" | "agent";
  projectName?: string | null;
  runtime?: string | null;
  paths: string[];
}): Promise<{ installed: string[]; replaced: string[]; skipped: number }> {
  return invoke("skill_install_command", args);
}

export function listMcpInventory(): Promise<McpInventoryReport> {
  return invoke("list_mcp_inventory_command");
}

export function mcpStatus(args: {
  port?: number | null;
  probeChrome?: boolean | null;
  discoverChrome?: boolean | null;
}): Promise<McpModuleStatus> {
  return invoke("mcp_status_command", args);
}

export function mcpConfigure(args: {
  runtime: string;
  port?: number | null;
  headless?: boolean | null;
  userDataDir?: string | null;
  profileDirectory?: string | null;
}): Promise<McpConfigureReport> {
  return invoke("mcp_configure_command", args);
}

export function mcpDiagnoseWire(args: {
  port?: number | null;
  headless?: boolean | null;
  userDataDir?: string | null;
  profileDirectory?: string | null;
}): Promise<BrowserMcpDiagnoseWireReport> {
  return invoke("mcp_diagnose_wire_command", args);
}

export function mountSyncedSkills(args: {
  skillIds?: string[] | null;
  runtimes?: string[] | null;
}): Promise<SkillMountReport> {
  return invoke("mount_synced_skills_command", args);
}

export function unmountSyncedSkills(args: {
  skillIds?: string[] | null;
  runtimes?: string[] | null;
}): Promise<SkillMountReport> {
  return invoke("unmount_synced_skills_command", args);
}

export function wireBrowserMcp(): Promise<BrowserMcpWireReport> {
  return invoke("wire_browser_mcp_command");
}

export function wireComputerMcp(): Promise<BrowserMcpWireReport> {
  return invoke("wire_computer_mcp_command");
}

export function rewireCurrentMode(args: {
  withBrowserMcp?: boolean | null;
}): Promise<ModeSwitchReport> {
  return invoke("rewire_current_mode_command", args);
}

export function runDoctor(): Promise<DoctorReport> {
  return invoke("run_doctor_command");
}

export function cachedDoctorReport(): Promise<DoctorReport | null> {
  return invoke("cached_doctor_report_command");
}

export function checkRuntimeVersions(args: {
  installed: Array<{ runtimeId: string; version: string | null }>;
}): Promise<RuntimeVersionStatus[]> {
  return invoke("check_runtime_versions_command", args);
}

export function runRepairPreview(args: { runtime: string }): Promise<RepairPreviewResponse> {
  return invoke("run_repair_preview_command", args);
}

export function runRepairExecute(args: { runtime: string }): Promise<RepairPreviewResponse> {
  return invoke("run_repair_execute_command", {
    ...args,
    allowBrowserTools: readBrowserToolsEnabled(),
  });
}

export function deepDiagnoseChat(args: {
  runtime: string;
  question: string;
  history?: unknown;
  locale?: string | null;
}): Promise<DeepDiagnoseReport> {
  return invoke("deep_diagnose_chat_command", args);
}

export function cancelDeepDiagnose(): Promise<boolean> {
  return invoke("cancel_deep_diagnose_command");
}

export function deepRepair(args: { runtime: string }): Promise<DeepRepairSummary> {
  return invoke("deep_repair_command", args);
}

export function runBrowserSmoke(): Promise<{ ok: boolean; detail: string }> {
  return invoke("run_browser_smoke_command");
}

/** One minimal real call against the runtime's gateway — runtime evidence. */
export function probeRuntimeLive(args: { runtime: string }): Promise<LiveProbeReport> {
  return invoke("probe_runtime_live_command", args);
}

export type CurrentServiceProbeReport = {
  status: "pass" | "fail" | "not_configured" | string;
  ok: boolean;
  detail: string;
};

/** Real call against the current service, separate from one assistant. */
export function probeCurrentService(): Promise<CurrentServiceProbeReport> {
  return invoke("probe_current_service_command");
}

export function runRepairRollback(args: {
  runtime: string;
  backup?: string | null;
}): Promise<RestoreSummary> {
  return invoke("run_repair_rollback_command", args);
}

export function installRuntime(args: {
  runtime: string;
  force?: boolean | null;
  update?: boolean | null;
}): Promise<InstallRuntimeResponse> {
  return invoke("install_runtime_command", args);
}

export function uninstallRuntime(args: { runtime: string }): Promise<void> {
  return invoke("uninstall_runtime_command", args);
}

export function fetchRuntimeCatalog(): Promise<
  Array<{
    id: string;
    label: string;
    ask: boolean;
    opens_app: boolean;
    browser_mcp: boolean;
    skill_mount: boolean;
  }>
> {
  return invoke("runtime_catalog_command");
}

export function submitInstallInput(line: string): Promise<void> {
  return invoke("submit_install_input_command", { line });
}
