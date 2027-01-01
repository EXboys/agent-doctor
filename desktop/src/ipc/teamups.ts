import type { SyncReport, TeamupsAccountStatus, TeamupsLoginPoll, TeamupsLoginStart, TeamupsMallCatalog } from "../types";
import { invoke } from "@tauri-apps/api/core";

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
    usage?: { used: number; limit: number | null };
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
  project?: string; // Registered project this chat belongs to (a projects[].name).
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
