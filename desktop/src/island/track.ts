import type { PlanStep } from "../plan";

export type IslandPendingKind = "choice" | "line" | "secret" | "options";

export type IslandPending = {
  kind: IslandPendingKind;
  requestId: string;
  sessionId: string;
  title: string;
  detail: string;
  inputJson?: string;
  /** What the assistant wants to run, e.g. Edit or Bash. */
  tool?: string;
};

/** How the last turn ended. Empty while a turn is still going. */
export type IslandOutcome = "" | "ok" | "failed" | "stopped";

/** What the short top bar should emphasize. */
export type IslandTone = "" | "working" | "waiting" | "done" | "failed" | "stopped";

export type IslandProactiveProposal = {
  proposalId: string;
  title: string;
  reason: string;
  category?: string;
  expectedValue?: string;
  permission: "readonly" | "write_with_backup" | string;
  riskLevel?: string;
  riskNote?: string;
  hasDraft?: boolean;
};

export type IslandProactivePlan = {
  planId: string;
  date: string;
  projectName?: string;
  proposals: IslandProactiveProposal[];
};

/** One conversation row projected by backend TaskRunRegistry. */
export type IslandRow = {
  id: string;
  agent: string;
  badge: string;
  runtime: string;
  project?: string;
  preview: string;
  sent: string;
  spoken: string;
  at: number;
  current: boolean;
  needsYou: boolean;
  working: boolean;
  plan?: PlanStep[];
  turns?: { role: "user" | "assistant"; content: string }[];
  interrupted?: boolean;
  outcome?: IslandOutcome;
};

/** Pure UI signal published by the Ask window; task state lives in TaskRunRegistry. */
export type IslandSnapshot = {
  composing: boolean;
  activeSessionId?: string;
  proactivePlan?: IslandProactivePlan | null;
  proactiveTitle?: string;
  hideWhenIdle?: boolean;
};

export type IslandView = {
  shown: boolean;
  expanded: boolean;
  title: string;
  detail: string;
  rows?: IslandRow[];
  proactivePlan?: IslandProactivePlan | null;
  attention: boolean;
  pending: IslandPending | null;
  tone?: IslandTone | string;
  computerHud?: boolean;
};

export function islandOutcome(status: "succeeded" | "failed" | "cancelled" | "timed_out"): IslandOutcome {
  if (status === "succeeded") return "ok";
  if (status === "cancelled") return "stopped";
  return "failed";
}
