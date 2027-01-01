export interface RuntimeDoctorResult {
  id: string;
  display_name: string;
  installed: boolean;
  incomplete_install?: boolean;
  version: string | null;
  binary_path: string | null;
  config_paths: string[];
  profile: {
    gateway_url: string | null;
    key_source: string | null;
  };
}

export type VersionCompareStatus = "up_to_date" | "update_available" | "below_minimum" | "unknown";

export interface LiveProbeReport {
  runtime_id: string;
  ok: boolean;
  outcome:
    | "model_ok"
    | "auth_failed"
    | "not_found"
    | "unreachable"
    | "no_gateway"
    | "no_key"
    | "error";
  detail: string;
  resolved_url?: string;
}

export interface RuntimeVersionStatus {
  runtime_id: string;
  installed: string | null;
  latest: string | null;
  recommended: string | null;
  minimum: string | null;
  status: VersionCompareStatus;
}

export interface DoctorReport {
  profile_env_path: string | null;
  profile_env_exists: boolean;
  active_preset: string | null;
  runtimes: RuntimeDoctorResult[];
}

export interface HermesSettings {
  provider: string;
  model: string;
  base_url: string;
  api_key_env: string | null;
  api_key_configured: boolean;
  api_key_hint: string | null;
}

export interface ProfileEntry {
  hermes?: Pick<HermesSettings, "provider" | "model" | "base_url">;
  models?: Array<Pick<HermesSettings, "provider" | "model" | "base_url">>;
}

export interface ProfilesDocument { active: string | null; profiles: Record<string, ProfileEntry>; }

export interface WorkspaceEntry {
  path: string;
  hermes_profile: string;
  codex_home: string;
  openclaw_agent_id: string;
  openclaw_workspace: string;
  /** Name shown in the chat project list. Empty keeps the folder name. */
  title?: string;
}

export interface WorkspacesDocument {
  active: string | null;
  workspaces: Record<string, WorkspaceEntry>;
}

export interface UseProfileReport {
  profile: string;
  applied: Array<{
    runtime_id: string;
    config_path: string;
    backup_path: string | null;
    restart_hint: string;
  }>;
  skipped: string[];
}

export interface RepairPreviewResponse {
  runtime_id: string;
  display_name: string;
  summary: {
    pass: number;
    warn: number;
    fail: number;
    not_applicable: number;
    not_checked: number;
  };
  checks: Array<{
    id?: string;
    title: string;
    status: "pass" | "warn" | "fail" | "n/a" | "not checked";
    /** Evidence class: a static gap is `unverified`, never a fault. */
    category?: "fault" | "unverified" | "hardening" | "healthy";
    message: string;
    details: string[];
  }>;
  /** Where the agent's API key actually lives, when the probe could tell. */
  credential_source?: string;
  plan_summary: string;
  suggested_repairs: Array<{
    id: string;
    title: string;
    description: string;
    auto_fixable: boolean;
  }>;
  can_apply_repair: boolean;
  backup_ids: string[];
  last_execute: {
    backup_id: string;
    backup_root: string;
    executed: string[];
    skipped: Array<{ id: string; reason: string }>;
    verification_summary: string;
    rollback_hint: string;
    guide_path: string | null;
    browser_smoke?: { ok: boolean; detail: string } | null;
  } | null;
}

export type RestoreSummary = {
  backup_id: string;
  backup_root: string;
  restored_files: string[];
  notices?: string[];
};

export type InstallRuntimeResponse = {
  runtime_id: string;
  install_needed: boolean;
  install_succeeded: boolean;
  install_attempts: number;
  install_log_path: string | null;
  manual_fallback: string[];
  skipped: Array<{ id: string; reason: string }>;
  after_installed: boolean;
};

export type InstallProgressEvent = {
  runtime_id: string;
  phase: string;
  message: string;
  percent: number;
  input_kind?: string;
};

export interface SandboxConfig {
  enabled: boolean;
  claude_account: string | null;
  codex_account: string | null;
  /** Why the sandbox cannot run yet; null means ready. */
  blocker: string | null;
}

export interface SubscriptionPoolRow {
  name: string;
  remaining: number;
  expires_at: string;
  disabled: boolean;
  holder: string;
  cap: number | null;
  proxy: string;
  runtime: string;
  quota_known: boolean;
}

export type { OpenSessionReport } from "./open-session-report";

export interface SyncReport {
  installed: number;
  skipped: number;
  failed: number;
  base_url?: string;
  bundle_id?: string;
  outcomes?: Array<{ skill_id: string; version: string; outcome: string; detail?: string | null }>;
}

export interface TeamupsCatalogItem {
  id: string;
  kind: string;
  name: string;
  description: string;
  free: boolean;
  price_label: string | null;
  owned: boolean;
  installed: boolean;
  skill_count: number | null;
  pack_slug: string | null;
  purchase_url: string | null;
  version: string | null;
  /** "resource" = free storefront skill from the /resources page. */
  origin?: string | null;
  /** Storefront category label from the /resources page. */
  category_label?: string | null;
  /** Absolute zip URL — resource installs download it directly. */
  download_url?: string | null;
  sha256?: string | null;
  downloads?: number | null;
  author?: string | null;
}

export interface TeamupsMallCatalog {
  base_url: string;
  has_license: boolean;
  items: TeamupsCatalogItem[];
}

export interface TeamupsAccountStatus {
  base_url: string;
  signed_in: boolean;
  account_id?: string | null;
  name?: string | null;
  pack_count: number;
  packs: string[];
  official?: {
    active: boolean;
    via: "trial" | "member" | "none";
    trial_calls_left: number;
    member_until: string | null;
    token_cap: number;
    tokens_used: number;
    tokens_remaining: number;
    tokens_saved?: number;
    tokens_before?: number;
    period: string | null;
  } | null;
  agent?: {
    enabled: boolean;
    calls_left: number;
    monthly_calls: number;
    reset_date: string | null;
  } | null;
  live?: {
    enabled: boolean;
    granted: boolean;
    path?: string | null;
    monthly_seconds: number;
    seconds_left: number;
    reset_date: string | null;
  } | null;
}

export interface TeamupsLoginStart {
  device_code: string;
  user_code: string;
  verification_url: string;
  interval_sec: number;
  expires_in_sec: number;
}

export interface TeamupsLoginPoll {
  status: "pending" | "approved" | "expired" | "denied";
  packs: string[];
}

export type ClusterBackendKind = "exo" | "ollama" | "llama_cpp";
export type ClusterHostSupport = "supported" | "mac_os_too_old" | "consume_only";
export type ClusterDaemonOwner = "not_running" | "managed_by_us" | "external_process";

export interface ClusterNodeSummary {
  node_id: string;
  label: string;
  total_memory_bytes: number;
  available_memory_bytes: number;
}

export interface ClusterModelTier {
  id: "fast" | "balanced" | "large" | string;
  model_id: string;
  min_usable_bytes: number;
  fits_cluster: boolean;
  recommended: boolean;
  size_bytes?: number;
  on_disk?: boolean;
}

export interface ClusterResolvedNamespace {
  namespace: string;
  source: "custom_code" | "account" | "generated_code";
  pairing_code?: string | null;
}

export interface ClusterStatus {
  backend: ClusterBackendKind;
  exo_compatible: boolean;
  offered_backends: ClusterBackendKind[];
  host_support: ClusterHostSupport;
  runtime_installed: boolean;
  daemon_owner: ClusterDaemonOwner;
  reachable: boolean;
  dashboard_url?: string | null;
  namespace: ClusterResolvedNamespace;
  nodes: ClusterNodeSummary[];
  usable_memory_bytes: number;
  active_models: string[];
  incompatible_peer_count: number;
  tiers: ClusterModelTier[];
  selected_model: string;
  provider_active: boolean;
  peer_hosts: string;
  remote_origin?: string | null;
  model_source?: "modelscope" | "huggingface" | string;
  /** Weights already on disk, whether or not a model is running. */
  installed_models?: string[];
}

export interface LanClusterCandidate {
  backend: ClusterBackendKind;
  origin: string;
  host: string;
  node_count: number;
  device_labels: string[];
  usable_memory_bytes: number;
  active_models: string[];
}

export interface ClusterInstallProgress {
  downloaded_bytes: number;
  total_bytes?: number | null;
  stage: "downloading" | "extracting" | string;
}

export interface SkillAgentUsage {
  runtime: string;
  scope: string;
  path: string;
  mounted: boolean;
}

export interface SkillSource {
  kind: "global" | "project" | "agent" | string;
  project?: string | null;
  path: string;
}

export interface SkillInventoryItem {
  skill_id: string;
  name: string;
  version: string;
  description: string | null;
  installed_path: string;
  agents: SkillAgentUsage[];
  sources?: SkillSource[];
  override_project?: string | null;
  call_count: number | null;
  success_count: number | null;
  success_rate: number | null;
  first_success_rate: number | null;
  download_count: number | null;
  metrics_source: string;
  needs_video?: boolean;
}

export interface VideoKeyChoice {
  provider_id: string;
  name: string;
  vendor: string;
  api_key_hint: string;
  selected: boolean;
}

export interface VideoConfigDocument {
  choices: VideoKeyChoice[];
  vendor: string | null;
  selected_provider_id: string | null;
  model: string;
  verified: boolean;
  status: string;
}

export interface SkillsInventoryReport {
  skills_dir: string;
  lock_path: string;
  bundle_id: string | null;
  skills: SkillInventoryItem[];
  available_mount_runtimes?: string[];
  remote_stats_ok: boolean;
  remote_stats_error: string | null;
}

export interface SkillMountReport {
  mounted: number;
  unmounted: number;
  skipped: number;
  failed: number;
}

export interface McpInventoryItem {
  name: string;
  scope: string;
  config_path: string;
  command: string | null;
  args: string[];
  healthy: boolean;
  issue: string | null;
  is_browser: boolean;
  runtime_hint: string;
}

export interface McpInventoryReport {
  workspace_name: string | null;
  workspace_path: string | null;
  servers: McpInventoryItem[];
  total: number;
  healthy: number;
  issues: number;
  browser_configured: boolean;
}

export interface BrowserMcpStatus {
  chrome_found: boolean;
  binary: string | null;
  version: string | null;
  user_data_dir: string | null;
  profile_directory: string;
  system_user_data_dir: string;
  isolated_user_data_dir: string;
  cdp_connected: boolean;
  ws_endpoint: string | null;
  port: number;
}

export interface BrowserMcpTargetStatus {
  runtime_id: string;
  display_name: string;
  installed: boolean;
  configured: boolean;
}

export interface BrowserMcpDiagnoseIssue {
  code: string;
  message: string;
}

export interface BrowserMcpTargetAction {
  runtime_id: string;
  display_name: string;
  installed: boolean;
  configured_before: boolean;
  action: string;
  ok: boolean;
  config_path: string | null;
  message: string;
}

export interface BrowserMcpDiagnoseWireReport {
  chrome_ok: boolean;
  cli_ok: boolean;
  issues: BrowserMcpDiagnoseIssue[];
  targets: BrowserMcpTargetAction[];
  wrote: number;
  failed: number;
  skipped: number;
}

export interface McpModuleStatus {
  browser: BrowserMcpStatus;
  inventory: McpInventoryReport;
  configured_runtimes: string[];
  targets: BrowserMcpTargetStatus[];
  binary: string;
  config_snippet: unknown;
  browser_deferred?: boolean;
}

export interface McpConfigureReport {
  runtime: string;
  port: number;
  config_path: string;
  binary: string;
}

export type ResourceFilter = "all" | "skill" | "mcp" | "issue";
export type ResourceRow = {
  kind: "skill" | "mcp";
  name: string;
  sub: string;
  meta: string;
  tone: "ok" | "warn" | "bad" | "muted";
  issue: boolean;
  skillId?: string;
  needsMount?: boolean;
  action?: "open-browser";
};

export interface PersonalProviderStatus {
  configured: boolean;
  gateway_url: string | null;
  model: string | null;
  api_key_hint: string | null;
  profile_env_path: string | null;
  active_id: string | null;
  active_name: string | null;
  protocol: string | null;
}

export interface PersonalProviderListItem {
  id: string;
  name: string;
  url: string;
  model: string;
  protocol: string;
  api_key_hint: string;
  active: boolean;
}

export interface PersonalProvidersDocument {
  active_id: string | null;
  providers: PersonalProviderListItem[];
  store_path: string;
}

export interface PersonalProviderVerifyReport {
  ok: boolean;
  status_code: number | null;
  checked_url: string | null;
  message: string;
  models_sample: string[];
  /** GLM key matched the other product line (pay-as-you-go or coding plan). */
  resolved_url?: string | null;
}

export interface TokenUsage {
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
}

/** Turns added up per local day (days since 1970-01-01), tool, service and model. */
export interface UsageDayRow extends TokenUsage {
  day: number;
  runtime: string;
  /** Empty for team mode and turns stored before ids were kept. */
  provider_id: string;
  provider: string;
  model: string;
  turns: number;
}

export interface NativeAccountRow {
  runtime_id: string;
  using_subscription: boolean;
  logged_in: boolean;
  desktop_logged_in?: boolean;
  desktop_needs_sync?: boolean;
  reachable: boolean;
  visible: boolean;
  provider_name: string;
  /** Models this signed-in account listed. Empty until that list arrives. */
  models: string[];
  /** Menu text for `models`, same order. Empty entry keeps the id. */
  model_labels?: string[];
  /** `auto`, `cursor`, or `other`, same order as `models`. Empty keeps one list. */
  model_sections?: string[];
  /** Cursor Models bar on the plan page, 0–100. */
  quota_cursor_percent?: number;
  /** Other Models bar on the plan page, 0–100. */
  quota_other_percent?: number;
  /** Short ChatGPT window length, in hours. */
  quota_hours?: number;
  /** Used percent of that short window, 0–100. */
  quota_hours_percent?: number;
  /** Used percent of the weekly window, 0–100. */
  quota_week_percent?: number;
  /** Credits still left on a Qoder or WorkBuddy account. */
  quota_credits_left?: number;
}

export interface NativeAccountStatus {
  rows: NativeAccountRow[];
}

export interface NativeAccountSwitch {
  runtime_id: string;
  using_subscription: boolean;
  outcome: string;
  provider_name: string;
  /** What the login tool printed when it stopped without signing in. */
  detail?: string;
}

export interface PersonalProviderSetupReport {
  profile_env_path: string;
  gateway_url: string;
  model: string;
  provider_id: string | null;
  provider_name: string | null;
  runtimes: Array<{ runtime_id: string; applied: boolean }>;
  verify: PersonalProviderVerifyReport | null;
}

export type ProviderProtocol = "openai" | "anthropic";
export type ActiveMode = "personal" | "team" | "unset";

export type ModeStatus = {
  mode: ActiveMode | string;
  /** Build edition: personal | team (locked package, not a runtime switch). */
  edition?: string;
  personal_ready: boolean;
  team_ready: boolean;
  active_label: string | null;
  active_gateway_url: string | null;
  active_key_hint: string | null;
  personal_active_id: string | null;
  personal_active_name: string | null;
  team_base_url: string | null;
};

export type ModeSwitchReport = {
  mode: string;
  active_label: string | null;
  active_gateway_url: string | null;
  message: string;
  model?: string | null;
  source_id?: string | null;
  probe_ok?: boolean | null;
  probe_detail?: string | null;
  warnings?: string[];
  runtimes: Array<{
    runtime_id: string;
    applied: boolean;
    effector?: string | null;
    effector_ok?: boolean | null;
    probe_ok?: boolean | null;
  }>;
  browser_mcp?: {
    results: Array<{
      runtime: string;
      ok: boolean;
      config_path?: string | null;
      message: string;
    }>;
  } | null;
};

export type MainTabId = "diagnose" | "resources" | "provider" | "workspace";
export type ProviderTabId = "personal";

export type RepairStatusFilter = "all" | RepairPreviewResponse["checks"][number]["status"];

export type WindowSizeReport = { width: number; height: number };

export type RelatedTag = { kind: "skill" | "mcp"; name: string; broken: boolean };

export interface WorkspaceCheck {
  id: string;
  title: string;
  status: "pass" | "warn" | "fail";
  detail: string;
}

export interface WorkspaceDoctorReport {
  active: string | null;
  checks: WorkspaceCheck[];
}

export interface WorkspaceFixReport {
  active: string | null;
  actions: Array<{
    id: string;
    title: string;
    applied: boolean;
    detail: string;
  }>;
}

export interface RemoteHostsDocument {
  hosts: Record<
    string,
    {
      ssh_config_host: string;
      hostname?: string | null;
      user?: string | null;
      port?: number | null;
      identity_file?: string | null;
      projects: Record<string, { path: string; runtimes: string[] }>;
    }
  >;
}

export interface RemoteHostRow {
  host_id: string;
  target: string;
  managed: boolean;
  project_count: number;
  display_name?: string;
  linked_client?: boolean;
}

export interface LinkHello {
  computer_name: string;
  version: string;
  daemon_port: number;
}

export interface LinkHostStatus {
  hostId: string;
  displayName: string;
  target: string;
  linkedClient: boolean;
  connected: boolean;
  computerName: string;
  message: string;
}

export interface LinkConnectReport {
  hostId: string;
  ok: boolean;
  connected: boolean;
  computerName: string;
  message: string;
  kind: string;
}

export interface LinkWorkspaceRow {
  name: string;
  path: string;
  title?: string;
  active: boolean;
}

export interface LinkDirEntry {
  name: string;
  relative_path: string;
  is_dir: boolean;
}

export interface LinkDoctorSummary {
  pass: number;
  warn: number;
  fail: number;
  message: string;
}

export interface LinkFixSummary {
  applied: number;
  message: string;
}

export type RemoteHostProbeStatus = "unknown" | "probing" | "ok" | "fail";

export interface RemoteHostProbeReport {
  host_id: string;
  target: string;
  ok: boolean;
  message: string;
}

export interface RemoteProjectRow {
  host_id: string;
  project_id: string;
  path: string;
  runtimes: string[];
  ssh_config_host: string;
  managed?: boolean;
}

export interface RemoteProbeCheck {
  id: string;
  title: string;
  status: "pass" | "warn" | "fail" | "not_applicable" | "not_checked";
  severity: string;
  message: string;
  details: string[];
}

export interface RemoteDoctorReport {
  host_id: string;
  ssh_config_host: string;
  project_id: string;
  project_path: string;
  remote_home: string | null;
  connectivity_ok: boolean;
  checks: RemoteProbeCheck[];
  runtimes: Array<{
    runtime_id: string;
    display_name: string;
    binary_name: string;
    checks: RemoteProbeCheck[];
  }>;
  report_path: string | null;
}

export type TaskRunKind = "chat" | "knowledge";

export type TaskSource = "chat" | "voice" | "phone" | "schedule" | "island" | "unknown";

export type TaskStatus =
  | "running"
  | "waiting_approval"
  | "succeeded"
  | "failed"
  | "cancelled"
  | "timed_out"
  | "interrupted";

export interface TaskArtifact {
  path: string;
  additions: number;
  deletions: number;
}

export interface TaskPendingApproval {
  session_id: string;
  request_id: string;
  tool_name: string;
  detail: string;
  input_json: string;
  input_mode: string;
  suggestions_json?: string | null;
}

export interface TaskPlanStep {
  text: string;
  state: "pending" | "doing" | "done";
}

export interface TaskToolStep {
  id: string;
  kind?: string;
  name?: string;
  status: string;
  title?: string;
  path?: string;
  command?: string;
  query?: string;
  line_start?: number | null;
  line_end?: number | null;
  additions?: number;
  deletions?: number;
  added_lines?: string[];
  deleted_lines?: string[];
  output?: string;
  exit_code?: number | null;
}

export type TaskRunUsage = {
  input_tokens: number; output_tokens: number; cache_read_tokens: number; cache_write_tokens?: number;
  context_used?: number | null; context_limit?: number | null;
};

export interface TaskRun {
  id: string;
  backend_session_id: string | null;
  owner: string;
  kind: TaskRunKind;
  runtime: string;
  cwd: string;
  workspace_name: string | null;
  source: TaskSource;
  status: TaskStatus;
  phase: string;
  detail: string;
  plan: TaskPlanStep[];
  steps: TaskToolStep[];
  artifacts: TaskArtifact[];
  pending: TaskPendingApproval[];
  summary: string;
  prompt_preview?: string | null;
  usage?: TaskRunUsage | null;
  working_memory?: Record<string, unknown> | null; turn_id?: string | null;
  started_at_ms: number;
  updated_at_ms: number;
  finished_at_ms: number | null;
}
export interface TaskRunSnapshot {
  version: number; runs: TaskRun[];
  events?: import("./task-runs-client").TaskEvent[];
}
