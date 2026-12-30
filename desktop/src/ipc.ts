//! Desktop command contract. This is the only module that names a Tauri command.
//!
//! Argument fields use the camelCase Tauri sends. Result fields stay in the
//! serde shape declared in `types.ts`. `desktop/src-tauri` checks this list
//! against `generate_handler!`.

import { invoke } from "@tauri-apps/api/core";
import { readBrowserToolsEnabled, readComputerUseEnabled } from "./chat/hands-pref";
import type { PromptSessionReport } from "./chat/types";
import type {
  TranscriptImportCandidate,
  TranscriptImportPayload,
} from "./chat/types";
import type {
  BrowserMcpDiagnoseWireReport,
  DoctorReport,
  HermesSettings,
  InstallRuntimeResponse,
  McpConfigureReport,
  McpInventoryReport,
  McpModuleStatus,
  ModeStatus,
  ModeSwitchReport,
  OpenSessionReport,
  PersonalProviderSetupReport,
  PersonalProviderStatus,
  PersonalProviderVerifyReport,
  NativeAccountStatus,
  NativeAccountSwitch,
  UsageDayRow,
  PersonalProvidersDocument,
  VideoConfigDocument,
  ProfilesDocument,
  RemoteDoctorReport,
  RemoteHostProbeReport,
  RemoteHostRow,
  RemoteHostsDocument,
  RemoteProjectRow,
  RepairPreviewResponse,
  RestoreSummary,
  LiveProbeReport,
  RuntimeVersionStatus,
  SandboxConfig,
  SubscriptionPoolRow,
  SkillMountReport,
  SkillsInventoryReport,
  SyncReport,
  TeamupsAccountStatus,
  TeamupsLoginPoll,
  TeamupsLoginStart,
  TeamupsMallCatalog,
  UseProfileReport,
  WindowSizeReport,
  WorkspaceDoctorReport,
  WorkspaceFixReport,
  WorkspacesDocument,
} from "./types";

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

export type SpeechCapability = {
  available: boolean;
  backend: string;
  reason?: string | null;
};

export type SpeechResult = {
  text: string;
  confidence: number;
  isFinal: boolean;
};

export type ImageTextReport = {
  readings: { name: string; text: string; ok: boolean }[];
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

export type WorkspaceStatusReport = {
  active: string | null;
  cwd: string;
  matched_workspace: string | null;
  runtimes: Array<{
    runtime_id: string;
    isolation_tier: string;
    expected: string;
    actual: string;
    aligned: boolean;
    hint: string;
  }>;
};

export type StartPromptSessionArgs = {
  runtime: string;
  prompt: string;
  cwd?: string | null;
  workspaceName?: string | null;
  timeoutSec?: number | null;
  dangerouslySkipPermissions?: boolean | null;
  fullAuto?: boolean | null;
  resumeThreadId?: string | null;
  selectedMcps?: string[] | null;
  imagePaths?: string[] | null;
  /** Chat session id, so several chats can run at the same time. */
  clientRunId?: string | null;
  /** Saved provider for this chat. Empty keeps the checked default. */
  providerId?: string | null;
  /** Model for this chat. Empty keeps that provider's saved model. */
  model?: string | null;
  /** Settings switch for opening web pages. Omitted uses the saved switch. */
  browserToolsEnabled?: boolean | null;
  /** Settings switch for controlling this computer. Omitted uses the saved switch. */
  computerUseEnabled?: boolean | null;
  /**
   * Recent questions and answers. Codex uses this only when the saved thread
   * cannot be resumed and the new turn has not started.
   */
  resumeFallback?: string | null;
  /** Voice-led fast turn: prefer low thinking / low reasoning effort. */
  fastTurn?: boolean | null;
};

export function runSync(): Promise<SyncReport> {
  return invoke("run_sync_command");
}

export function listSubscriptionPool(): Promise<SubscriptionPoolRow[]> {
  return invoke("list_subscription_pool_command");
}

export function setSubscriptionDisabled(name: string, disabled: boolean): Promise<SubscriptionPoolRow> {
  return invoke("set_subscription_disabled_command", { name, disabled });
}

export function reclaimSubscription(name: string): Promise<SubscriptionPoolRow> {
  return invoke("reclaim_subscription_command", { name });
}

export function setSubscriptionCap(name: string, cap: number | null): Promise<SubscriptionPoolRow> {
  return invoke("set_subscription_cap_command", { name, cap });
}

export function setSubscriptionProxy(name: string, proxy: string | null): Promise<SubscriptionPoolRow> {
  return invoke("set_subscription_proxy_command", { name, proxy });
}

export function startSubscriptionLogin(runtime: string, name: string): Promise<SubscriptionPoolRow> {
  return invoke("start_subscription_login_command", { runtime, name });
}

export function sandboxConfig(): Promise<SandboxConfig> {
  return invoke("sandbox_config_command");
}

export function setSandboxEnabled(on: boolean): Promise<SandboxConfig> {
  return invoke("set_sandbox_enabled_command", { on });
}

export function setSandboxAccount(name: string): Promise<SandboxConfig> {
  return invoke("set_sandbox_account_command", { name });
}

export function saveGeminiKey(args: {
  name: string;
  mode: "api" | "cloud";
  apiKey: string;
  project: string;
  location: string;
}): Promise<SubscriptionPoolRow> {
  return invoke("save_gemini_key_command", args);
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

export function listTeamupsMallCatalog(): Promise<TeamupsMallCatalog> {
  return invoke("list_teamups_mall_catalog_command");
}

export function startTeamupsLogin(): Promise<TeamupsLoginStart> {
  return invoke("start_teamups_login_command");
}

export function pollTeamupsLogin(args: { deviceCode: string }): Promise<TeamupsLoginPoll> {
  return invoke("poll_teamups_login_command", args);
}

export function teamupsAccountStatus(): Promise<TeamupsAccountStatus> {
  return invoke("teamups_account_status_command");
}

export function teamupsChannelConnected(): Promise<boolean> {
  return invoke("teamups_channel_connected_command");
}

export function teamupsChannelPref(): Promise<{
  enabled: boolean;
  signed_in: boolean;
  client_id: string;
  computer_name?: string;
  transcript_enabled?: boolean;
  node_enabled?: boolean;
  node_relax?: boolean;
}> {
  return invoke("teamups_channel_pref_command");
}

export function teamupsChannelSetNodeEnabled(enabled: boolean): Promise<void> {
  return invoke("teamups_channel_set_node_enabled_command", { enabled });
}

export function teamupsChannelSetNodeRelax(enabled: boolean): Promise<void> {
  return invoke("teamups_channel_set_node_relax_command", { enabled });
}

/** 会话内容上传开关。关掉时电脑会顺带请求清空这个账号的 desk: 云端副本
 *  （线不在线都成立：离线时攒着，下次连接补发）。 */
export function teamupsChannelSetTranscriptEnabled(enabled: boolean): Promise<void> {
  return invoke("teamups_channel_set_transcript_enabled_command", { enabled });
}

/** 增量上传一条本地会话的行。线没连上时抛错，调用方留着下次再发。 */
export function teamupsChannelTranscript(
  chat: string,
  title: string,
  updatedAt: number,
  rows: unknown[],
): Promise<void> {
  return invoke("teamups_channel_transcript_command", { chat, title, updatedAt, rows });
}

/// 站点上那批排期：手机和本机管的是同一份数据。
export type TeamupsSchedule = {
  id: string;
  chat: string;
  title: string;
  prompt: string;
  freq: string;
  hhmm: string;
  weekdays: string;
  tz: string;
  client_id: string;
  client_name: string;
  project_name?: string;
  runtime?: string;
  mode?: string;
  next_run_at: number;
  enabled: boolean;
  last_status: string;
  last_run_at: number;
};

export type TeamupsComputer = {
  id: string;
  name: string;
  os: string;
  default: boolean;
  node?: boolean;
};

export type TeamupsScheduleInput = {
  prompt: string;
  freq: string;
  hhmm: string;
  weekdays: string;
  tz: string;
  client_id: string;
  client_name?: string;
  project_name?: string;
  runtime?: string;
  mode?: string;
};

export function teamupsSchedules(): Promise<TeamupsSchedule[]> {
  return invoke("teamups_schedules_command");
}

export function teamupsClockOffsetMs(): Promise<number | null> {
  return invoke("teamups_clock_offset_ms_command");
}

export function teamupsCreateSchedule(input: TeamupsScheduleInput): Promise<TeamupsSchedule> {
  return invoke("teamups_create_schedule_command", { input });
}

export function teamupsUpdateSchedule(
  id: string,
  patch: Record<string, unknown>,
): Promise<TeamupsSchedule> {
  return invoke("teamups_update_schedule_command", { id, patch });
}

export function teamupsToggleSchedule(id: string, enabled: boolean): Promise<TeamupsSchedule> {
  return invoke("teamups_toggle_schedule_command", { id, enabled });
}

export function teamupsDeleteSchedule(id: string): Promise<boolean> {
  return invoke("teamups_delete_schedule_command", { id });
}

export function teamupsRunSchedule(id: string): Promise<{ sent: boolean; job_id: string }> {
  return invoke("teamups_run_schedule_command", { id });
}

export type TeamupsProactiveProposal = {
  proposalId: string;
  title: string;
  reason: string;
  permission: string;
  prompt: string;
  expectedValue?: string;
  riskLevel?: "low" | "medium" | "high";
  riskNote?: string;
  draftSummary?: string;
  draftContent?: string;
  draftCheck?: string;
  category?: "project" | "knowledge" | "memory" | "skill";
  targetPath?: string;
  status: "pending" | "approved" | "rejected" | "dispatched";
  decidedAt?: number;
};

export type TeamupsProactivePlan = {
  id: string;
  chat: string;
  date: string;
  projectName: string;
  runtime: string;
  clientId: string;
  clientName: string;
  proposals: TeamupsProactiveProposal[];
  createdAt?: number;
  updatedAt?: number;
};

export function teamupsProactivePlans(): Promise<TeamupsProactivePlan[]> {
  return invoke("teamups_proactive_plans_command");
}

export function teamupsUpsertProactivePlan(
  plan: TeamupsProactivePlan,
): Promise<TeamupsProactivePlan> {
  return invoke("teamups_upsert_proactive_plan_command", { plan });
}

export function teamupsDecideProactivePlan(
  planId: string,
  proposalId: string,
  action: "approve" | "reject" | "dispatched",
): Promise<TeamupsProactivePlan> {
  return invoke("teamups_decide_proactive_plan_command", { planId, proposalId, action });
}

export type ProactiveGateSignal = {
  changed: boolean;
  fingerprint: string;
  reason: string;
  deltaSummary: string;
};

export function proactiveGateCheck(args: {
  taskId: string;
  kind: "none" | "workspace_mtime" | "git_diff";
  workspacePath?: string | null;
}): Promise<ProactiveGateSignal> {
  return invoke("proactive_gate_check_command", {
    taskId: args.taskId,
    kind: args.kind,
    workspacePath: args.workspacePath ?? null,
  });
}

export type DispatchTaskKind = "general" | "coding" | "research" | "computer" | "ops";
export type DispatchPermission = "readonly" | "confirm_write" | "write_with_backup";

export interface SpecialistSlot {
  id: string;
  label: string;
  kinds: DispatchTaskKind[];
  runtime: string;
  model?: string | null;
  fallbackRuntime?: string | null;
  enabled: boolean;
}

export interface BrainConfig {
  brainRuntime: string;
  brainModel?: string | null;
  defaultWorkerRuntime?: string | null;
  specialists: SpecialistSlot[];
  rememberOutcomes: boolean;
}

export interface DispatchRequest {
  taskId: string;
  title: string;
  kind: DispatchTaskKind;
  prompt: string;
  projectPath?: string | null;
  workspaceName?: string | null;
  preferredRuntime?: string | null;
  permission: DispatchPermission;
  contextNotes: string[];
  browserToolsEnabled: boolean;
  computerUseEnabled: boolean;
}

export interface DispatchDecision {
  runtime: string;
  model?: string | null;
  slotId?: string | null;
  fellBack: boolean;
  reason: string;
}

export interface DispatchOutcome {
  taskId: string;
  title: string;
  decision: DispatchDecision;
  succeeded: boolean;
  summary: string;
  error?: string | null;
  memoryEntryWritten: boolean;
}

export interface DispatchLedgerEntry {
  sessionId: string;
  taskKind: DispatchTaskKind;
  runtime: string;
  slotId?: string | null;
  roleLabel?: string | null;
  reason: string;
  fellBack: boolean;
  decidedAtMs: number;
}

export interface ScheduleBindingRecord {
  projectName: string;
  runtime: string;
}

export interface ProactiveLocalState {
  dispatchLedger: DispatchLedgerEntry[];
  scheduleBindings: Record<string, ScheduleBindingRecord>;
}

export function proactiveBrainConfigGet(): Promise<BrainConfig> {
  return invoke("proactive_brain_config_get_command");
}

export function proactiveBrainConfigSave(config: BrainConfig): Promise<BrainConfig> {
  return invoke("proactive_brain_config_save_command", { config });
}

export function proactiveDispatchPreview(request: DispatchRequest): Promise<DispatchDecision> {
  return invoke("proactive_dispatch_preview_command", { request });
}

export function proactiveDispatchRun(request: DispatchRequest): Promise<DispatchOutcome> {
  return invoke("proactive_dispatch_run_command", { request });
}

export function proactiveLocalStateGet(): Promise<ProactiveLocalState> {
  return invoke("proactive_local_state_get_command");
}

export function proactiveDispatchLedgerSave(
  entries: DispatchLedgerEntry[],
): Promise<DispatchLedgerEntry[]> {
  return invoke("proactive_dispatch_ledger_save_command", { entries });
}

export function proactiveScheduleBindingsSave(
  bindings: Record<string, ScheduleBindingRecord>,
): Promise<Record<string, ScheduleBindingRecord>> {
  return invoke("proactive_schedule_bindings_save_command", { bindings });
}

export function teamupsComputers(): Promise<TeamupsComputer[]> {
  return invoke("teamups_computers_command");
}

export interface PoolDispatchResult {
  jobId: string;
  computerId?: string | null;
}

export function teamupsDispatchPool(
  text: string,
  clientRunId: string,
  computerId?: string,
  fallbackText?: string,
): Promise<PoolDispatchResult> {
  return invoke("teamups_dispatch_pool_command", {
    clientRunId,
    text,
    computerId: computerId?.trim() || null,
    fallbackText: fallbackText?.trim() || null,
  });
}

export function teamupsChannelClientId(): Promise<string> {
  return invoke("teamups_channel_client_id_command");
}

export function polishSchedulePrompt(args: {
  prompt: string;
  runtime?: string | null;
  providerId?: string | null;
  model?: string | null;
  locale?: string | null;
}): Promise<string> {
  return invoke("polish_schedule_prompt_command", {
    prompt: args.prompt,
    runtime: args.runtime ?? null,
    providerId: args.providerId ?? null,
    model: args.model ?? null,
    locale: args.locale ?? null,
  });
}

export function teamupsChannelSetEnabled(enabled: boolean): Promise<void> {
  return invoke("teamups_channel_set_enabled_command", { enabled });
}

export type ChannelReplyImage = {
  name: string;
  mime: string;
  data: string;
};

export function teamupsChannelImage(
  path: string,
  cwd?: string | null,
): Promise<ChannelReplyImage> {
  return invoke("teamups_channel_image_command", {
    path,
    cwd: cwd?.trim() || null,
  });
}

export function teamupsChannelReply(
  id: string,
  text: string,
  ok: boolean,
  done = true,
  trace?: {
    delta?: boolean;
    text?: string;
    thinking: string;
    tools: { name: string; status: string; detail: string; output: string }[];
    files?: {
      path: string;
      name: string;
      kind: "change" | "output";
      additions: number;
      deletions: number;
      addedLines: string[];
      deletedLines: string[];
    }[];
    steps?: {
      kind: string;
      text?: string;
      id?: string;
      name?: string;
      status?: string;
      detail?: string;
      output?: string;
    }[];
    /** 会话上下文占用（估算），手机端用来画用量条。随终稿 trace 走。 */
    usage?: { used: number; limit: number };
  },
  chat = "",
  images?: ChannelReplyImage[],
): Promise<void> {
  const payload =
    trace &&
    (trace.delta ||
      trace.thinking ||
      trace.text ||
      trace.tools.length > 0 ||
      (trace.files?.length ?? 0) > 0 ||
      (trace.steps?.length ?? 0) > 0 ||
      trace.usage)
      ? trace
      : undefined;
  return invoke("teamups_channel_reply_command", {
    id,
    text,
    ok,
    done,
    trace: payload,
    chat: chat.trim(),
    images: images?.length ? images : undefined,
  });
}

export type PhoneChatState = "running" | "waiting" | "done" | "failed";

export type PhoneChatSnapshot = {
  chat: string;
  title: string;
  state: PhoneChatState;
  updatedAt: number;
  folder?: string;
};

/** Tell the phone how each of its chats is doing, and which projects it can use. */
export function teamupsChannelChats(
  chats: PhoneChatSnapshot[],
  projects: { name: string; label: string }[] = [],
): Promise<void> {
  return invoke("teamups_channel_chats_command", { chats: { chats, projects } });
}

/**
 * What this computer can run, for the phone's agent / model picker. Sent when
 * the site asks (on connect and whenever the phone opens the sheet).
 */
export function teamupsChannelInventory(args: {
  agents: Array<{ id: string; name: string }>;
  models: Array<{
    id: string;
    agent: string;
    label: string;
    provider: string;
    providerName?: string;
    builtin?: boolean;
    account?: boolean;
  }>;
  current: { agent: string; model: string; provider: string };
}): Promise<void> {
  return invoke("teamups_channel_inventory_command", args);
}

/**
 * Per-conversation archive cursors (phone conversation id -> merged
 * `updatedAt`). The next hello carries them, so the site replays only the
 * conversations that moved; an empty map asks for everything it kept.
 */
export function teamupsChannelSince(since: Record<string, number>): Promise<void> {
  return invoke("teamups_channel_since_command", { since });
}

/** One step of a Feishu message, written to this computer's channel log. */
export function teamupsChannelNote(id: string, step: string): void {
  void invoke("teamups_channel_note_command", { id, step }).catch(() => {});
}

export type TeamupsChannelQuestion = {
  question: string;
  options: { label: string; description?: string }[];
  multiSelect: boolean;
};

export function teamupsChannelAsk(
  id: string,
  requestId: string,
  text: string,
  wait = true,
  questions?: TeamupsChannelQuestion[],
  chat = "",
): Promise<void> {
  return invoke("teamups_channel_ask_command", {
    id,
    requestId,
    text,
    wait,
    questions,
    chat: chat.trim(),
  });
}

export function signOutTeamups(): Promise<TeamupsAccountStatus> {
  return invoke("sign_out_teamups_command");
}

export function installTeamupsMallItem(args: {
  kind: string;
  id: string;
  packSlug?: string | null;
}): Promise<SyncReport> {
  return invoke("install_teamups_mall_item_command", args);
}

export function installTeamupsResource(args: { id: string }): Promise<SyncReport> {
  return invoke("install_teamups_resource_command", args);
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

export function getPersonalProviderStatus(): Promise<PersonalProviderStatus> {
  return invoke("get_personal_provider_status_command");
}

export function listPersonalProviders(): Promise<PersonalProvidersDocument> {
  return invoke("list_personal_providers_command");
}

export function getVideoConfig(): Promise<VideoConfigDocument> {
  return invoke("get_video_config_command");
}

export function selectVideoProvider(providerId: string): Promise<VideoConfigDocument> {
  return invoke("select_video_provider_command", { providerId });
}

export function setVideoModel(model: string): Promise<VideoConfigDocument> {
  return invoke("set_video_model_command", { model });
}

export function verifyVideoKey(): Promise<VideoConfigDocument> {
  return invoke("verify_video_key_command");
}

export function nativeAccountStatus(probe: boolean): Promise<NativeAccountStatus> {
  return invoke("native_account_status_command", { probe });
}

export function refreshSubscriptionModels(runtimeId: string): Promise<string[]> {
  return invoke("refresh_subscription_models_command", { runtimeId });
}

export function useNativeSubscription(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("use_native_subscription_command", { runtimeId });
}

export function resignNativeSubscription(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("resign_native_subscription_command", { runtimeId });
}

export function signOutNativeSubscription(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("sign_out_native_subscription_command", { runtimeId });
}

export function useCurrentService(runtimeId: string): Promise<NativeAccountSwitch> {
  return invoke("use_current_service_command", { runtimeId });
}

export function upsertPersonalProvider(args: {
  id: string | null;
  name: string;
  url: string;
  key: string;
  model: string;
  protocol: string;
  activate: boolean;
}): Promise<PersonalProvidersDocument> {
  return invoke("upsert_personal_provider_command", { args });
}

export function deletePersonalProvider(args: { id: string }): Promise<PersonalProvidersDocument> {
  return invoke("delete_personal_provider_command", args);
}

export function activatePersonalProvider(args: { id: string }): Promise<PersonalProviderSetupReport> {
  return invoke("activate_personal_provider_command", args);
}

export function verifyPersonalProvider(args: {
  url: string;
  key: string;
  protocol: string;
}): Promise<PersonalProviderVerifyReport> {
  return invoke("verify_personal_provider_command", args);
}

export function tokenUsageByDay(args: {
  sinceTs: number;
  tzOffsetSec: number;
}): Promise<UsageDayRow[]> {
  return invoke("token_usage_by_day_command", args);
}

export function applyPersonalProvider(args: {
  url: string;
  key: string;
  model: string;
  protocol: string;
}): Promise<PersonalProviderSetupReport> {
  return invoke("apply_personal_provider_command", args);
}

export function getModeStatus(): Promise<ModeStatus> {
  return invoke("get_mode_status_command");
}

export function getProductEdition(): Promise<string> {
  return invoke("get_product_edition_command");
}

export function switchToPersonalMode(args: {
  providerId?: string | null;
  withBrowserMcp?: boolean | null;
}): Promise<ModeSwitchReport> {
  return invoke("switch_to_personal_mode_command", args);
}

export function switchToTeamMode(args: {
  withBrowserMcp?: boolean | null;
}): Promise<ModeSwitchReport> {
  return invoke("switch_to_team_mode_command", args);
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

export function listInstalledAskAgents(): Promise<Array<{ id: string; label: string }>> {
  return invoke("list_installed_ask_agents_command");
}

export function listTranscripts(
  source: string,
): Promise<Array<TranscriptImportCandidate>> {
  return invoke("list_import_sessions_command", { source });
}

export function importTranscript(
  source: string,
  path: string,
): Promise<TranscriptImportPayload> {
  return invoke("import_session_command", { source, path });
}

export function runDoctor(): Promise<DoctorReport> {
  return invoke("run_doctor_command");
}

export function checkRuntimeVersions(args: {
  installed: Array<{ runtimeId: string; version: string | null }>;
}): Promise<RuntimeVersionStatus[]> {
  return invoke("check_runtime_versions_command", args);
}

export function listProfiles(): Promise<ProfilesDocument> {
  return invoke("list_profiles_command");
}

export function listWorkspaces(): Promise<WorkspacesDocument> {
  return invoke("list_workspaces_command");
}

export function getAppLocale(): Promise<string | null> {
  return invoke("get_app_locale_command");
}

export function setAppLocale(locale: string): Promise<void> {
  return invoke("set_app_locale_command", { locale });
}

export type AgentMemorySnippet = {
  label: string;
  body: string;
};

export type AgentMemoryReport = {
  runtime: string;
  snippets: AgentMemorySnippet[];
  emptyHint?: string | null;
};

export function listAgentMemory(args: {
  runtime: string;
  workspaceName?: string | null;
}): Promise<AgentMemoryReport> {
  return invoke("list_agent_memory_command", args);
}

export type WorkspaceDirEntry = {
  name: string;
  relativePath: string;
  isDir: boolean;
};

export type WorkspaceFilePayload = {
  relativePath: string;
  name: string;
  content: string;
  language: string;
  editable: boolean;
  isImage: boolean;
  absolutePath: string;
  sheets: WorkspaceSheet[] | null;
  sizeBytes: number;
};

export type WorkspaceSheet = {
  name: string;
  rows: string[][];
  truncated: boolean;
};

export function listWorkspaceDir(args: {
  root: string;
  relative?: string | null;
}): Promise<WorkspaceDirEntry[]> {
  return invoke("list_workspace_dir_command", args);
}

export function readWorkspaceFile(args: {
  root: string;
  relative: string;
}): Promise<WorkspaceFilePayload> {
  return invoke("read_workspace_file_command", args);
}

/** `external` means `relativePath` is an absolute path outside the project. */
export type WorkspaceMatch = { relativePath: string; isDir: boolean; external: boolean };

export function findWorkspacePath(args: {
  root: string;
  query: string;
}): Promise<WorkspaceMatch | null> {
  return invoke("find_workspace_path_command", args);
}

export function writeWorkspaceFile(args: {
  root: string;
  relative: string;
  content: string;
}): Promise<void> {
  return invoke("write_workspace_file_command", args);
}

export type KnowledgePage = {
  path: string;
  title: string;
  modifiedMs: number;
  category?: string | null;
};

export type KnowledgeImport = {
  root: string;
  sources: string[];
  files: number;
  skipped: number;
  unreadable: number;
};

export type KnowledgeContext = {
  wiki: string;
  index: string;
  full?: string | null;
  /** Uploaded files that are not wiki pages yet. */
  rawDir?: string | null;
};

/** `projectPath` null means the global knowledge base in the home folder. */
export function knowledgePages(args: {
  projectPath: string | null;
}): Promise<{ root: string; pages: KnowledgePage[] }> {
  return invoke("knowledge_pages_command", args);
}

export function knowledgeSaveOrder(args: {
  projectPath: string | null;
  category: string;
  pagePaths: string[];
  movedPath?: string | null;
}): Promise<void> {
  return invoke("knowledge_save_order_command", args);
}

export function knowledgeReadPage(args: { projectPath: string | null; path: string }): Promise<string> {
  return invoke("knowledge_read_page_command", args);
}

export function knowledgeReadRules(args: { projectPath: string | null }): Promise<string> {
  return invoke("knowledge_read_rules_command", args);
}

export function knowledgePrepare(args: { projectPath: string | null }): Promise<string> {
  return invoke("knowledge_prepare_command", args);
}

export function knowledgeImport(args: { projectPath: string | null; paths: string[] }): Promise<KnowledgeImport> {
  return invoke("knowledge_import_command", args);
}

export function knowledgeAddSource(args: {
  projectPath: string | null;
  name: string;
  content: string;
}): Promise<KnowledgeImport> {
  return invoke("knowledge_add_source_command", args);
}

export function knowledgeSavePage(args: {
  projectPath: string | null;
  path: string;
  content: string;
}): Promise<void> {
  return invoke("knowledge_save_page_command", args);
}

export function knowledgeDeletePage(args: { projectPath: string | null; path: string }): Promise<void> {
  return invoke("knowledge_delete_page_command", args);
}

export function knowledgeClear(args: { projectPath: string | null }): Promise<void> {
  return invoke("knowledge_clear_command", args);
}

export function knowledgeContext(args: { projectPath: string | null }): Promise<KnowledgeContext | null> {
  return invoke("knowledge_context_command", args);
}

export type KnowledgeSyncReport = {
  state: "synced" | "off" | "signed_out" | "too_big" | "held" | "failed" | "idle" | string;
  syncedAtMs: number | null;
  detail: string;
};

/** Upload and download one knowledge folder for the signed-in account. */
export function knowledgeSync(args: { projectPath: string | null }): Promise<KnowledgeSyncReport> {
  return invoke("knowledge_sync_command", args);
}

export function initWorkspace(args: {
  path: string;
  name?: string | null;
  gitRoot: boolean;
  /** When true (default), switch global default project after register — main window flow. */
  activate?: boolean | null;
}): Promise<{ name: string; skipped_links?: string[] }> {
  return invoke("init_workspace_command", args);
}

export function useWorkspace(args: { name: string }): Promise<void> {
  return invoke("use_workspace_command", args);
}

/** Take a project off the list. The folder on disk stays. */
export function setWorkspaceTitle(args: { name: string; title: string }): Promise<WorkspacesDocument> {
  return invoke("set_workspace_title_command", args);
}

export function removeWorkspace(args: { name: string }): Promise<void> {
  return invoke("remove_workspace_command", args);
}

export function workspaceStatus(): Promise<WorkspaceStatusReport> {
  return invoke("workspace_status_command");
}

export function workspaceDoctor(): Promise<WorkspaceDoctorReport> {
  return invoke("workspace_doctor_command");
}

export function workspaceFix(args: { migrateClaudeMcp: boolean }): Promise<WorkspaceFixReport> {
  return invoke("workspace_fix_command", args);
}

export function listRemoteHosts(): Promise<RemoteHostsDocument> {
  return invoke("list_remote_hosts_command");
}

export function listRemoteHostRows(): Promise<RemoteHostRow[]> {
  return invoke("list_remote_host_rows_command");
}

export function listRemoteProjects(): Promise<RemoteProjectRow[]> {
  return invoke("list_remote_projects_command");
}

export function bootstrapRemoteHost(args: {
  id: string;
  hostname: string;
  user: string;
  port: number;
  password: string;
}): Promise<RemoteHostsDocument> {
  return invoke("bootstrap_remote_host_command", args);
}

export function addRemoteHost(args: {
  id: string;
  sshConfigHost: string;
}): Promise<RemoteHostsDocument> {
  return invoke("add_remote_host_command", args);
}

export function addRemoteProject(args: {
  host: string;
  name: string;
  path: string;
  runtimes: string[];
}): Promise<void> {
  return invoke("add_remote_project_command", args);
}

export function removeRemoteHost(args: { id: string }): Promise<void> {
  return invoke("remove_remote_host_command", args);
}

export function removeRemoteProject(args: { host: string; name: string }): Promise<void> {
  return invoke("remove_remote_project_command", args);
}

export function probeRemoteHost(args: { id: string }): Promise<RemoteHostProbeReport> {
  return invoke("probe_remote_host_command", args);
}

export function runRemoteDoctor(args: {
  target: string;
  runtime?: string | null;
}): Promise<RemoteDoctorReport> {
  return invoke("run_remote_doctor_command", args);
}

export function nearbySharing(): Promise<boolean> {
  return invoke("nearby_sharing_command");
}

export function setNearbySharing(args: { enabled: boolean }): Promise<void> {
  return invoke("set_nearby_sharing_command", args);
}

export function thisComputerName(): Promise<string> {
  return invoke("this_computer_name_command");
}

export function listNearbyComputers(): Promise<
  Array<{ id: string; name: string; addr: string; port: number; account?: string }>
> {
  return invoke("list_nearby_computers_command");
}

export function pendingNearbyAsks(): Promise<Array<{ id: string; name: string }>> {
  return invoke("pending_nearby_asks_command");
}

export function answerNearbyAsk(args: { id: string; allow: boolean }): Promise<void> {
  return invoke("answer_nearby_ask_command", args);
}

export function useNearbyComputer(args: {
  id: string;
}): Promise<import("./types").LinkConnectReport> {
  return invoke("use_nearby_computer_command", args);
}

export type AccountComputerRow = {
  id: string;
  name: string;
  connected: boolean;
};

export type AccountLinkStatus = {
  signedIn: boolean;
  sharing: boolean;
  publicIp: string;
  keysReady: boolean;
  computers: AccountComputerRow[];
};

export function setWanShare(args: { enabled: boolean }): Promise<void> {
  return invoke("set_wan_share_command", args);
}

export function accountLinkStatus(): Promise<AccountLinkStatus> {
  return invoke("account_link_status_command");
}

export function connectAccountComputer(args: {
  id: string;
}): Promise<import("./types").LinkConnectReport> {
  return invoke("connect_account_computer_command", args);
}

export function connectLinkedHost(args: { id: string }): Promise<import("./types").LinkConnectReport> {
  return invoke("connect_linked_host_command", args);
}

export function disconnectLinkedHost(args: { id: string }): Promise<void> {
  return invoke("disconnect_linked_host_command", args);
}

export function listLinkedHostStatus(): Promise<import("./types").LinkHostStatus[]> {
  return invoke("list_linked_host_status_command");
}

export function linkedPing(args: {
  hostId: string;
}): Promise<import("./types").LinkHello> {
  return invoke("linked_ping_command", args);
}

export function linkedListWorkspaces(args: {
  hostId: string;
}): Promise<import("./types").LinkWorkspaceRow[]> {
  return invoke("linked_list_workspaces_command", args);
}

export function linkedInitWorkspace(args: {
  hostId: string;
  path: string;
  name?: string | null;
}): Promise<{ name: string; path: string }> {
  return invoke("linked_init_workspace_command", args);
}

export function linkedListDir(args: {
  hostId: string;
  path: string;
}): Promise<import("./types").LinkDirEntry[]> {
  return invoke("linked_list_dir_command", args);
}

export function linkedListProjectDir(args: {
  hostId: string;
  root: string;
  relative?: string | null;
}): Promise<import("./types").LinkDirEntry[]> {
  return invoke("linked_list_project_dir_command", args);
}

export function linkedReadFile(args: {
  hostId: string;
  root: string;
  relative: string;
}): Promise<{
  relative_path: string;
  name: string;
  content: string;
  language: string;
  editable: boolean;
  is_image: boolean;
  absolute_path: string;
  size_bytes: number;
}> {
  return invoke("linked_read_file_command", args);
}

export function linkedWriteFile(args: {
  hostId: string;
  root: string;
  relative: string;
  content: string;
}): Promise<void> {
  return invoke("linked_write_file_command", args);
}

export function linkedAgentPlaces(): Promise<Record<string, string>> {
  return invoke("linked_agent_places_command");
}

export function setLinkedAgentPlace(args: {
  workspaceKey: string;
  place: "local" | "remote";
}): Promise<string> {
  return invoke("set_linked_agent_place_command", args);
}

export function linkedWorkspaceDoctor(args: {
  hostId: string;
}): Promise<import("./types").LinkDoctorSummary> {
  return invoke("linked_workspace_doctor_command", args);
}

export function linkedWorkspaceFix(args: {
  hostId: string;
  migrateClaudeMcp: boolean;
}): Promise<import("./types").LinkFixSummary> {
  return invoke("linked_workspace_fix_command", {
    hostId: args.hostId,
    migrateClaudeMcp: args.migrateClaudeMcp,
  });
}

export function useProfile(args: { name: string }): Promise<UseProfileReport> {
  return invoke("use_profile_command", args);
}

export function getHermesModel(): Promise<HermesSettings> {
  return invoke("get_hermes_model_command");
}

export function setHermesModel(args: {
  provider: string;
  model: string;
  baseUrl: string;
  apiKey?: string | null;
}): Promise<ApplyReport> {
  return invoke("set_hermes_model_command", args);
}

export function applyProfileModel(args: {
  profile: string;
  provider: string;
  model: string;
  baseUrl: string;
}): Promise<ApplyReport> {
  return invoke("apply_profile_model_command", args);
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

export type ComputerUseAccess = {
  platform: "macos" | "windows" | "linux" | string;
  trusted: boolean;
  /** `accessibility`, `screen`, or `none`. */
  step: string;
  settings_url: string | null;
};

/** Grants still required to operate this computer. Windows has no extra switch. */
export function computerUseAccess(): Promise<ComputerUseAccess> {
  return invoke("computer_use_access_command");
}

/** macOS shows its own allow dialog and opens Accessibility. */
export function computerUsePrompt(): Promise<boolean> {
  return invoke("computer_use_prompt_command");
}

export type ComputerMode = "drive" | "background" | "guide" | "dry-run";

export type ComputerPrivacy = {
  use_default_excludes: boolean;
  exclude_apps: string[];
  strict_single_app: boolean;
};

export type ComputerCompanion = {
  enabled: boolean;
  mouse_takeover: boolean;
};

export type AppNotesConfig = {
  enabled: boolean;
  apps: Record<string, string[]>;
};

export type ReadinessProblem = {
  id: string;
  label: string;
  summary: string;
  settings_url: string | null;
  requires_restart: boolean;
};

export type ComputerReadiness = {
  platform: string;
  checked_at_ms: number;
  mode: ComputerMode;
  accessibility: boolean;
  screen_recording: boolean;
  input_monitoring: boolean;
  ready: boolean;
  problems: ReadinessProblem[];
};

export function computerGetMode(): Promise<ComputerMode> {
  return invoke("computer_get_mode");
}

export type SetComputerModeResult = {
  mode: ComputerMode;
  effective_mode: ComputerMode;
  env_override: boolean;
};

export function computerSetMode(mode: ComputerMode): Promise<SetComputerModeResult> {
  return invoke("computer_set_mode", { mode });
}

export function computerGetCompanion(): Promise<ComputerCompanion> {
  return invoke("computer_get_companion");
}

export function computerSetCompanion(
  companion: ComputerCompanion,
): Promise<{ companion: ComputerCompanion }> {
  return invoke("computer_set_companion", { companion });
}

export type ComputerPhase =
  | "idle"
  | "thinking"
  | "looking"
  | "working"
  | "paused"
  | "done"
  | "error";

export type ComputerStep = {
  id: number;
  tool: string;
  label: string;
  status: "doing" | "done" | "error";
  phase: ComputerPhase;
  atMs: number;
};

export type ComputerLiveState = {
  armed: boolean;
  mode: ComputerMode;
  phase: ComputerPhase;
  reason: "esc" | "takeover" | null;
  startedAtMs: number | null;
  steps: ComputerStep[];
  companionEnabled?: boolean;
  mouseTakeover?: boolean;
};

export function computerLiveState(): Promise<ComputerLiveState> {
  return invoke("computer_live_state");
}

export function computerStopRuns(): Promise<number> {
  return invoke("computer_stop_runs");
}

export type VoicePttPhase = "idle" | "listening" | "sent" | "stopped" | "cancelled" | "error";

export type VoicePttState = {
  phase: VoicePttPhase;
  text: string;
  error: string;
};

export function voicePttToggle(): Promise<void> {
  return invoke("voice_ptt_toggle");
}

export function voicePttCancel(): Promise<void> {
  return invoke("voice_ptt_cancel");
}

export function voicePttSetRoute(route: "local" | "cloud"): Promise<void> {
  return invoke("voice_ptt_set_route", { route });
}

export function voicePttState(): Promise<VoicePttState> {
  return invoke("voice_ptt_state");
}

export type LiveRegion = "domestic" | "overseas";

export type LivePhase =
  | "off"
  | "connecting"
  | "reconnecting"
  | "listening"
  | "speaking"
  | "working"
  | "interrupted"
  | "error";

export type LivePrefs = {
  enabled: boolean;
  region: LiveRegion;
  aecEnabled: boolean;
  idleTimeoutSecs: number;
};

export type LiveSnapshot = {
  active: boolean;
  phase: LivePhase;
  region: LiveRegion;
  adapter: string;
  aecActive: boolean;
  muted: boolean;
  micRms: number;
  elapsedSecs: number;
  /** Connected time the vendor charges for. */
  billedSecs: number;
  /** Nobody spoke, so the call hung up by itself. */
  endedIdle: boolean;
  bargeCount: number;
  userTranscript: string;
  assistantTranscript: string;
  error: string;
  /** The job handed over by voice. It goes on while the talk does. */
  task: { state: LiveTaskState; text: string };
};

export type LiveTaskState = "idle" | "running" | "needs_you" | "done" | "failed";

export function liveTaskReply(id: string, output: Record<string, unknown>, isError: boolean): Promise<boolean> {
  return invoke("live_task_reply", { id, output, isError });
}

export function liveTaskReport(state: LiveTaskState, text: string, speech: string): Promise<void> {
  return invoke("live_task_report", { state, text, speech });
}

export type LiveKeyStatus = {
  doubao: boolean;
  qwen: boolean;
  gemini: boolean;
  openai: boolean;
};

export function liveDuplexKeyStatus(): Promise<LiveKeyStatus> {
  return invoke("live_duplex_key_status");
}

export function liveDuplexSaveKey(
  vendor: "doubao" | "qwen" | "gemini" | "openai",
  apiKey: string,
): Promise<LiveKeyStatus> {
  return invoke("live_duplex_save_key", { vendor, apiKey });
}

export function liveDuplexGetPrefs(): Promise<LivePrefs> {
  return invoke("live_duplex_get_prefs");
}

export function liveDuplexSetPrefs(prefs: LivePrefs): Promise<LivePrefs> {
  return invoke("live_duplex_set_prefs", { prefs });
}

export function liveDuplexState(): Promise<LiveSnapshot> {
  return invoke("live_duplex_state");
}

export function liveDuplexStart(region?: LiveRegion, directToAgent = false): Promise<LiveSnapshot> {
  return invoke("live_duplex_start", { region: region ?? null, directToAgent });
}

export function liveDuplexStop(): Promise<LiveSnapshot> {
  return invoke("live_duplex_stop");
}

export function liveDuplexSetMuted(muted: boolean): Promise<LiveSnapshot> {
  return invoke("live_duplex_set_muted", { muted });
}

export function liveDuplexTestAec(): Promise<LiveSnapshot> {
  return invoke("live_duplex_test_aec");
}

export function computerGetPrivacy(): Promise<ComputerPrivacy> {
  return invoke("computer_get_privacy");
}

export function computerSetPrivacy(privacy: ComputerPrivacy): Promise<{ privacy: ComputerPrivacy }> {
  return invoke("computer_set_privacy", { privacy });
}

export function computerGetReadiness(): Promise<ComputerReadiness> {
  return invoke("computer_get_readiness");
}

export function computerGetAppNotes(): Promise<AppNotesConfig> {
  return invoke("computer_get_app_notes");
}

export function computerAddAppNote(app: string, note: string): Promise<AppNotesConfig> {
  return invoke("computer_add_app_note", { app, note });
}

export function computerRemoveAppNote(app: string, index: number): Promise<AppNotesConfig> {
  return invoke("computer_remove_app_note", { app, index });
}

export function computerClearAppHints(): Promise<void> {
  return invoke("computer_clear_app_hints");
}

export type ComputerSkillDraftItem = {
  app: string;
  slug: string;
  preview: string;
};

export function computerListSkillDrafts(): Promise<ComputerSkillDraftItem[]> {
  return invoke("computer_list_skill_drafts");
}

export function computerSaveSkillDraft(app: string): Promise<string> {
  return invoke("computer_save_skill_draft", { app });
}

export type SavedComputerSkillItem = {
  slug: string;
  title: string;
  preview: string;
  steps: string[];
  shortcuts: string[];
  surfaces: string[];
  params: string[];
  content: string;
};

export function computerListSavedSkills(): Promise<SavedComputerSkillItem[]> {
  return invoke("computer_list_saved_skills");
}

export function computerDeleteSavedSkill(slug: string): Promise<void> {
  return invoke("computer_delete_saved_skill", { slug });
}

export type WhisperLocalConfig = {
  enabled: boolean;
  base_url: string;
  language?: string | null;
};

export function computerGetWhisperLocal(): Promise<WhisperLocalConfig> {
  return invoke("computer_get_whisper_local");
}

export function computerSetWhisperLocal(
  config: WhisperLocalConfig,
): Promise<{ whisper_local: WhisperLocalConfig }> {
  return invoke("computer_set_whisper_local", { config });
}

export function computerProbeWhisperLocal(): Promise<string> {
  return invoke("computer_probe_whisper_local");
}

export type ComputerClockRecord = {
  ts_ms: number;
  source: string;
  tool: string;
  mode: string;
  ok: boolean;
  observe_ms?: number | null;
  transport_ms?: number | null;
  infer_ms?: number | null;
  dispatch_ms?: number | null;
  app_ms?: number | null;
  feedback_ms?: number | null;
  total_ms: number;
};

export function computerRecentClocks(limit?: number): Promise<ComputerClockRecord[]> {
  return invoke("computer_recent_clocks", { limit });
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

export function openPath(args: { path: string }): Promise<void> {
  return invoke("open_path_command", args);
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

export function savePastedImage(bytes: number[], mime: string): Promise<string> {
  return invoke("save_pasted_image_command", { bytes, mime });
}

export function savePastedText(text: string): Promise<string> {
  return invoke("save_pasted_text_command", { text });
}

export function readPastedText(path: string): Promise<string> {
  return invoke("read_pasted_text_command", { path });
}

export function clipboardFilePaths(): Promise<string[]> {
  return invoke("clipboard_file_paths_command");
}

export function existingLocalPaths(paths: string[]): Promise<string[]> {
  return invoke("existing_local_paths_command", { paths });
}

export function resolveChatImage(args: { project: string; path: string }): Promise<string | null> {
  return invoke("resolve_chat_image_command", args);
}

export function revealChatFile(args: { path: string }): Promise<void> {
  return invoke("reveal_chat_file_command", args);
}

export function openChatFile(args: { path: string }): Promise<void> {
  return invoke("open_chat_file_command", args);
}

export function copyChatFile(args: { path: string }): Promise<void> {
  return invoke("copy_chat_file_command", args);
}

export function notifyChatDone(args: { title: string; body: string }): Promise<void> {
  return invoke("notify_chat_done_command", args);
}

export function quitPromptPending(): Promise<boolean> {
  return invoke("quit_prompt_pending_command");
}

export function dismissQuitPrompt(): Promise<void> {
  return invoke("dismiss_quit_prompt_command");
}

export function confirmAppQuit(): Promise<void> {
  return invoke("confirm_app_quit_command");
}

export function openSession(args: {
  runtime: string;
  cwd?: string | null;
  prompt?: string | null;
  terminal?: boolean | null;
  /** Open the official desktop window (Qoder / WorkBuddy / ZCode). */
  app?: boolean | null;
}): Promise<OpenSessionReport> {
  return invoke("open_session_command", args);
}

/** TEMP: webview debug trace for the doctor fold investigation. */
export function adDebug(line: string): Promise<void> {
  void invoke("ad_debug_write_command", { line }).catch(() => {});
  return Promise.resolve();
}

/** TEMP: dump the live transcript DOM for offline replay of the fold layout. */
export async function adDebugDump(logHtml: string): Promise<void> {
  await invoke("ad_debug_dump_command", { logHtml }).catch(() => {});
}

export function openAskWindow(args: { runtime?: string | null }): Promise<void> {
  return invoke("open_ask_window_command", args);
}

export function closeAskWindow(args: { destroy?: boolean | null }): Promise<void> {
  return invoke("close_ask_window_command", args);
}

export function openResourcesWindow(args: { section?: string | null }): Promise<void> {
  return invoke("open_resources_window_command", args);
}

export function closeResourcesWindow(args: { destroy?: boolean | null }): Promise<void> {
  return invoke("close_resources_window_command", args);
}

export function hideMainWindow(): Promise<void> {
  return invoke("hide_main_window_command");
}

export function companionWindowsState(): Promise<{ main: boolean; resources: boolean }> {
  return invoke("companion_windows_state_command");
}

export function openDiagnoseWindow(args: { runtime?: string | null }): Promise<void> {
  return invoke("open_diagnose_window_command", args);
}

/** Open the local exo compute board in an in-app window (downloads / devices). */
export function openClusterBoardWindow(args: { url: string }): Promise<void> {
  return invoke("open_cluster_board_window_command", args);
}

export function openLlamaBoardWindow(): Promise<void> {
  return invoke("open_llama_board_window_command");
}

export function closeDiagnoseWindow(args: { destroy?: boolean | null }): Promise<void> {
  return invoke("close_diagnose_window_command", args);
}

export function focusMainTab(args: { tab?: string | null }): Promise<void> {
  return invoke("focus_main_tab_command", args);
}

export function resizeMainWindow(args: {
  width?: number | null;
  height?: number | null;
}): Promise<WindowSizeReport> {
  return invoke("resize_main_window_command", args);
}

/** Open this chat's assistant before the first sentence. Sending attaches to it. */
export function prewarmPromptSession(args: StartPromptSessionArgs): Promise<void> {
  return invoke("prewarm_prompt_session_command", {
    ...args,
    browserToolsEnabled: args.browserToolsEnabled ?? readBrowserToolsEnabled(),
    computerUseEnabled: args.computerUseEnabled ?? readComputerUseEnabled(),
  });
}

export function startPromptSession(args: StartPromptSessionArgs): Promise<PromptSessionReport> {
  return invoke("start_prompt_session_command", {
    ...args,
    browserToolsEnabled: args.browserToolsEnabled ?? readBrowserToolsEnabled(),
    computerUseEnabled: args.computerUseEnabled ?? readComputerUseEnabled(),
  });
}

export type LivePromptRun = {
  client_run_id: string;
  session_id: string | null;
};

/** Runs this window started that are still going (they outlive a page reload). */
export function listPromptRuns(): Promise<LivePromptRun[]> {
  return invoke("list_prompt_runs_command");
}

/** Show again the questions a reloaded page never saw. */
export function replayPromptAsks(clientRunId: string): Promise<number> {
  return invoke("replay_prompt_asks_command", { clientRunId });
}

export type PromptSessionFinished = {
  client_run_id: string;
  status: PromptSessionReport["status"];
  runtime_thread_id: string | null;
};

export function cancelPromptSession(clientRunId?: string | null): Promise<boolean> {
  return invoke("cancel_prompt_session_command", { clientRunId: clientRunId ?? null });
}

/** Hand more words to a running turn without stopping it. `false`: this turn cannot take them. */
export function steerPromptSession(clientRunId: string, text: string): Promise<boolean> {
  return invoke("steer_prompt_session_command", { clientRunId, text });
}

export function resolvePermissionSession(args: {
  sessionId: string;
  requestId: string;
  allow: boolean;
  text?: string | null;
  updatedPermissionsJson?: string | null;
}): Promise<boolean> {
  return invoke("resolve_permission_session_command", args);
}

/** The user asked to send the local prompt-session log for diagnosis. */
export function reportPromptLog(): Promise<void> {
  return invoke("report_prompt_log_command");
}

/** A rating click or a feedback-form submit; anonymous, click = consent. */
export function reportFeedback(args: {
  reason: string;
  note?: string;
  runtime?: string;
  turnStatus?: string;
}): Promise<void> {
  return invoke("report_feedback_command", {
    reason: args.reason,
    note: args.note ?? null,
    runtime: args.runtime ?? null,
    turnStatus: args.turnStatus ?? null,
  });
}

export function submitInstallInput(line: string): Promise<void> {
  return invoke("submit_install_input_command", { line });
}

export function speechCapability(): Promise<SpeechCapability> {
  return invoke("speech_capability_command");
}

export function voiceCloudReady(): Promise<boolean> {
  return invoke("voice_cloud_ready_command");
}

export function speechDictate(args: {
  language?: string | null;
  route?: "local" | "cloud" | null;
}): Promise<SpeechResult> {
  return invoke("speech_dictate_command", args);
}

export function speechCancelDictation(): Promise<void> {
  return invoke("speech_cancel_dictation_command");
}

export function voiceListenStart(args: {
  language?: string | null;
  route?: "local" | "cloud" | null;
}): Promise<void> {
  return invoke("voice_listen_start_command", args);
}

export function voiceListenStop(): Promise<void> {
  return invoke("voice_listen_stop_command");
}

export function voiceSpeak(args: {
  text: string;
  language?: string | null;
  route?: "local" | "cloud" | null;
}): Promise<void> {
  return invoke("voice_speak_command", args);
}

export function voiceSpeakStop(): Promise<void> {
  return invoke("voice_speak_stop_command");
}

export function voiceHostedReduce<S, E>(args: {
  state: S;
  input: unknown;
}): Promise<{ state: S; effects: E[] }> {
  return invoke("voice_hosted_reduce_command", args);
}

export function voiceTurnEnd(args: {
  text: string;
}): Promise<{ thinking: boolean; holdMs: number; textToSend: string }> {
  return invoke("voice_turn_end_command", args);
}

export function readImageTexts(args: { paths: string[] }): Promise<ImageTextReport> {
  return invoke("read_image_texts_command", args);
}

export function startRegionCapture(): Promise<void> {
  return invoke("start_region_capture_command");
}

export function completeRegionCapture(args: {
  x: number;
  y: number;
  width: number;
  height: number;
}): Promise<void> {
  return invoke("complete_region_capture_command", args);
}

export function cancelRegionCapture(): Promise<void> {
  return invoke("cancel_region_capture_command");
}

export function takePendingScreenshot(): Promise<string | null> {
  return invoke("take_pending_screenshot_command");
}

export function pinPicker(): Promise<void> {
  return invoke("pin_picker_command");
}

export type AskImageSupport = {
  runtime: string;
  sees_images: boolean;
  model: string | null;
  formats: string[];
};

export function askImageSupport(args: {
  runtime: string;
  providerId?: string | null;
  model?: string | null;
  workspaceName?: string | null;
}): Promise<AskImageSupport> {
  return invoke("ask_image_support_command", args);
}

export function publishIslandSnapshot(snapshot: import("./island/track").IslandSnapshot): Promise<void> {
  return invoke("publish_island_snapshot_command", { snapshot });
}

export function islandSetHover(hovering: boolean, sticky = false): Promise<void> {
  return invoke("island_set_hover_command", { hovering, sticky });
}

export function islandRestore(): Promise<void> {
  return invoke("island_restore_command");
}

export function islandPlaceChip(
  label: string,
  x: number,
  y: number,
  commit: boolean,
): Promise<void> {
  return invoke("island_place_chip_command", { label, x, y, commit });
}

export function islandPin(): Promise<void> {
  return invoke("island_pin_command");
}

export function islandOpenSession(sessionId: string): Promise<void> {
  return invoke("island_open_session_command", { sessionId });
}

export function islandSendText(
  sessionId: string,
  text: string,
  paths?: string[],
): Promise<void> {
  return invoke("island_send_text_command", {
    sessionId,
    text,
    ...(paths && paths.length > 0 ? { paths } : {}),
  });
}

export function islandClearShot(): Promise<void> {
  return invoke("island_clear_shot_command");
}

export function currentIslandShot(): Promise<string[]> {
  return invoke("current_island_shot_command");
}

export function islandShotPreview(path?: string): Promise<string> {
  return invoke("island_shot_preview_command", path ? { path } : {});
}

export function islandForgetShot(path: string): Promise<void> {
  return invoke("island_forget_shot_command", { path });
}

export function islandSetReading(reading: boolean): Promise<void> {
  return invoke("island_set_reading_command", { reading });
}

export function islandSetContentHeight(height: number): Promise<void> {
  return invoke("island_set_content_height_command", { height });
}

export function islandHideWhenIdle(): Promise<boolean> {
  return invoke("island_hide_when_idle_command");
}

export function islandEnabled(): Promise<boolean> {
  return invoke("island_enabled_command");
}

export function islandSetEnabled(enabled: boolean): Promise<void> {
  return invoke("island_set_enabled_command", { enabled });
}

export function islandSetHideWhenIdle(hide: boolean): Promise<void> {
  return invoke("island_set_hide_when_idle_command", { hide });
}

/** Saved chat projection. `null` until the first successful save on this computer. */
export function loadChatStore(): Promise<string | null> {
  return invoke("load_chat_store_command");
}

/** Session titles and times. Bodies stay on disk until one chat is opened. */
export function listChatStore(): Promise<string | null> {
  return invoke("list_chat_store_command");
}

export function loadChatSession(id: string): Promise<string | null> {
  return invoke("load_chat_session_command", { id });
}

export function searchChatStore(query: string): Promise<string> {
  return invoke("search_chat_store_command", { query });
}

export function saveChatStore(store: string): Promise<void> {
  return invoke("save_chat_store_command", { store });
}

export function islandClaimKeyboard(): Promise<void> {
  return invoke("island_claim_keyboard_command");
}

export function currentIslandView(): Promise<import("./island/track").IslandView> {
  return invoke("current_island_view_command");
}

/**
 * Open an `http(s)` page in the user's everyday browser session (bypassing
 * Agent Doctor's isolated `chrome-cdp` instance when running on macOS).
 */
export async function openBrowserUrl(url: string): Promise<void> {
  try {
    await invoke("open_browser_url_command", { url });
  } catch {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  }
}

export function getClusterStatus(): Promise<import("./types").ClusterStatus> {
  return invoke("get_cluster_status_command");
}

export function startLocalCluster(): Promise<import("./types").ClusterStatus> {
  return invoke("start_local_cluster_command");
}

export function cancelClusterInstall(): Promise<void> {
  return invoke("cancel_cluster_install_command");
}

export function stopCluster(): Promise<import("./types").ClusterStatus> {
  return invoke("stop_cluster_command");
}

export function activateClusterModel(modelId: string): Promise<import("./types").ClusterStatus> {
  return invoke("activate_cluster_model_command", { modelId });
}

export function scanLanClusters(): Promise<import("./types").LanClusterCandidate[]> {
  return invoke("scan_lan_clusters_command");
}

export function scanLlamaPeers(): Promise<string[]> {
  return invoke("scan_llama_peers_command");
}

export function connectRemoteCluster(
  hostOrUrl: string,
  modelId?: string | null,
): Promise<import("./types").ClusterStatus> {
  return invoke("connect_remote_cluster_command", {
    hostOrUrl,
    modelId: modelId ?? null,
  });
}

export function healLocalCluster(): Promise<import("./types").ClusterStatus> {
  return invoke("heal_local_cluster_command");
}

export function setClusterPairingCode(
  code?: string | null,
): Promise<import("./types").ClusterStatus> {
  return invoke("set_cluster_pairing_code_command", { code: code ?? null });
}

export function setClusterBackend(
  backend: import("./types").ClusterBackendKind,
): Promise<import("./types").ClusterStatus> {
  return invoke("set_cluster_backend_command", { backend });
}

export function setLlamaPeerHosts(peers: string): Promise<import("./types").ClusterStatus> {
  return invoke("set_llama_peer_hosts_command", { peers });
}

export function setClusterModelSource(
  source: "modelscope" | "huggingface",
): Promise<import("./types").ClusterStatus> {
  return invoke("set_cluster_model_source_command", { source });
}

export interface UiThemePalette {
  bg?: string | null;
  panel?: string | null;
  side_bg?: string | null;
  composer_bg?: string | null;
  text?: string | null;
  muted?: string | null;
  accent?: string | null;
  user_bubble?: string | null;
}

export interface UiAppearanceTokens {
  light: UiThemePalette;
  dark: UiThemePalette;
  radius_px?: number | null;
  font_scale?: number | null;
}

export interface UiLayoutPrefs {
  side_width_px?: number | null;
  content_width_px?: number | null;
  density?: "compact" | "comfortable" | "spacious" | null;
}

export interface UiSettingsNavEntry {
  visible: boolean;
  order: number;
}

export interface UiSettingsItemEntry {
  visible: boolean;
  order: number;
}

export interface UiSettingsShell {
  nav: Record<string, UiSettingsNavEntry>;
  items: Record<string, UiSettingsItemEntry>;
}

export interface UiCustomization {
  schema_version: number;
  base_app_version: string;
  appearance: UiAppearanceTokens;
  layout: UiLayoutPrefs;
  settings: UiSettingsShell;
  copy_zh: Record<string, string>;
  copy_en: Record<string, string>;
}

export interface UiCustomIntent {
  timestamp_ms: number;
  app_version: string;
  user_prompt: string;
  summary: string;
  changed_fields: string[];
}

export interface UiFieldConflict {
  field: string;
  base_value: string;
  user_value: string;
  incoming_value: string;
}

export interface PendingUiUpdate {
  from_version: string;
  to_version: string;
  baseline: UiCustomization;
  user: UiCustomization;
  incoming: UiCustomization;
  auto_merged: UiCustomization;
  conflicts: UiFieldConflict[];
  agent_draft?: UiCustomization | null;
  agent_summary?: string | null;
}

export interface UiCustomState {
  active: UiCustomization;
  has_customization: boolean;
  intents: UiCustomIntent[];
  undo_count: number;
  pending_update?: PendingUiUpdate | null;
  recovery_notice?: string | null;
}

export interface AgentCustomizeResult {
  state: UiCustomState;
  summary: string;
}

export function uiCustomLoad(official: UiCustomization): Promise<UiCustomState> {
  return invoke("ui_custom_load_command", { official });
}

export function uiCustomSave(
  official: UiCustomization,
  next: UiCustomization,
  userPrompt?: string | null,
  summary?: string | null,
): Promise<UiCustomState> {
  return invoke("ui_custom_save_command", {
    official,
    next,
    userPrompt: userPrompt ?? null,
    summary: summary ?? null,
  });
}

export function uiCustomApplyPrompt(
  official: UiCustomization,
  current: UiCustomization,
  prompt: string,
  locale?: string | null,
): Promise<AgentCustomizeResult> {
  return invoke("ui_custom_apply_prompt_command", {
    official,
    current,
    prompt,
    locale: locale ?? null,
  });
}

export function uiCustomAgentMerge(locale?: string | null): Promise<PendingUiUpdate> {
  return invoke("ui_custom_agent_merge_command", { locale: locale ?? null });
}

export function uiCustomResolveUpdate(
  choice: "keep_user" | "use_incoming" | "apply_draft",
): Promise<UiCustomState> {
  return invoke("ui_custom_resolve_update_command", { choice });
}

export function uiCustomUndo(official: UiCustomization): Promise<UiCustomState> {
  return invoke("ui_custom_undo_command", { official });
}

export function uiCustomReset(official: UiCustomization): Promise<UiCustomState> {
  return invoke("ui_custom_reset_command", { official });
}
