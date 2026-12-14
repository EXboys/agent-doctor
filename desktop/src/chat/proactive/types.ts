/**
 * Unified v1 contracts for the six-layer proactive assistant pipeline:
 *   0. Plan & Approval -> 1. Trigger -> 2. Gate -> 3. Runner -> 4. Memory -> 5. Delivery
 *
 * Pure types only (no DOM or IPC imports) so every layer stays decoupled and testable.
 */

export type TaskMode = "digest" | "watch" | "plan";

export type TaskPermission = "readonly" | "write_with_backup";

export type GateKind = "none" | "workspace_mtime" | "git_diff";

export type ScheduleFreq = "daily" | "weekly" | "once";

export type TaskSchedule = {
  kind: "recurring" | "once";
  freq: ScheduleFreq;
  hhmm: string;
  weekdays: string;
  tz: string;
};

export type TaskTarget = {
  /** Bound computer id; empty string follows account default computer. */
  clientId: string;
  /** Bound project/workspace name, or null for global scope. */
  projectName: string | null;
  /** Bound runtime id, or null to follow current default (built-in doctor if none). */
  runtime: string | null;
};

export type TaskGate = {
  kind: GateKind;
  /** Optional relative path or extra gate parameters. */
  path?: string;
};

export type TaskNotify = {
  enabled: boolean;
  channel: "feishu" | "none";
  respectQuietHours: boolean;
};

export type TaskSpec = {
  id: string;
  title: string;
  mode: TaskMode;
  prompt: string;
  schedule: TaskSchedule;
  target: TaskTarget;
  gate: TaskGate;
  /** Locked at save time; never inherits interactive chat autoApprove. */
  permission: TaskPermission;
  notify: TaskNotify;
  /** Set when this one-shot task was promoted from an approved DailyPlan. */
  sourcePlanId?: string;
};

export type ProposalRiskLevel = "low" | "medium" | "high";

export type ProposalCategory = "project" | "knowledge" | "memory" | "skill";

export type TaskProposal = {
  proposalId: string;
  title: string;
  reason: string;
  permission: TaskPermission;
  toTask: Omit<TaskSpec, "id" | "schedule">;
  /** Action dimension: project work vs knowledge wiki / personal memory / reusable skill. */
  category?: ProposalCategory;
  /** Optional relative wiki path (e.g. "notes/release-plan.md" or "preferences.md") for direct save. */
  targetPath?: string;
  /** Plain-language expected value / benefit if the user approves this action. */
  expectedValue?: string;
  /** Risk tier for fast human judgment (low / medium / high). */
  riskLevel?: ProposalRiskLevel;
  /** Plain-language risk & reversibility note (e.g. "不改原文件" / "修改前自动备份，可还原"). */
  riskNote?: string;
  /** One-line summary of a ready-to-adopt draft prepared during the proactive scan. */
  draftSummary?: string;
  /** Full draft content (report / patch / checklist / rewrite) ready for one-click adoption. */
  draftContent?: string;
  /** Short verification note (e.g. "已核对最近改动"). */
  draftCheck?: string;
};

export type DailyPlanStatus = "pending" | "decided" | "expired";

export type DailyPlan = {
  planId: string;
  /** YYYY-MM-DD in the user's local timezone. */
  date: string;
  clientId: string;
  computerName: string;
  projectName: string | null;
  status: DailyPlanStatus;
  createdAtMs: number;
  expiresAtMs: number;
  proposals: TaskProposal[];
  approvedIds: string[];
  rejectedIds: string[];
};

export type PlanDecision = {
  planId: string;
  approvedIds: string[];
  rejectedIds: string[];
  decidedVia: "desktop" | "feishu_card" | "feishu_text";
  decidedAtMs: number;
};

export type ChangeSignal =
  | { changed: false; fingerprint: string; reason: string }
  | { changed: true; fingerprint: string; deltaSummary: string };

export type RunStatus = "alert" | "digest" | "plan_ready" | "no_change" | "failed";

export type RunErrorKind = "offline" | "auth" | "rate_limit" | "runtime";

export type MemoryFact = {
  scope: "global" | "project";
  topic: string;
  text: string;
};

export type RunOutcome = {
  taskId: string;
  jobId: string;
  status: RunStatus;
  /** One-line summary delivered to the phone. */
  headline: string;
  /** Full markdown kept in the desktop chat transcript. */
  detailMarkdown: string;
  plan?: DailyPlan;
  backupId?: string;
  memoryFact?: MemoryFact;
  errorKind?: RunErrorKind;
};

export type QuietHoursPref = {
  enabled: boolean;
  /** HH:MM in 24-hour format, e.g. "22:00". */
  startHhmm: string;
  /** HH:MM in 24-hour format, e.g. "08:00". */
  endHhmm: string;
};

export type DeliveryDecision =
  | { action: "send_text"; text: string; channelKey: string }
  | { action: "send_plan_card"; plan: DailyPlan; fallbackText: string; channelKey: string }
  | { action: "queue_quiet"; headline: string; deliverAtMs: number; channelKey: string }
  | { action: "suppress"; reason: "no_change" | "notify_off" | "duplicate" | "empty" };

export type ProactiveLogEntry = {
  date: string;
  time: string;
  kind: "sent" | "approved" | "rejected" | "fact";
  taskTitle: string;
  summary: string;
};
