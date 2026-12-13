/**
 * Layer 0 (Plan & Approval): DailyPlan state machine, lenient model output
 * parser, and Feishu text-reply decision parser ("1", "1 2", "全做", "不用").
 */

import type {
  DailyPlan,
  PlanDecision,
  TaskPermission,
  TaskProposal,
  TaskSpec,
} from "./types";

const MAX_PROPOSALS = 3;

export function endOfLocalDayMs(now: Date): number {
  const end = new Date(now.getTime());
  end.setHours(23, 59, 59, 999);
  return end.getTime();
}

export function localDateString(now: Date): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function createDailyPlan(opts: {
  planId: string;
  clientId: string;
  computerName: string;
  projectName: string | null;
  proposals: TaskProposal[];
  now: Date;
  expiresAtMs?: number;
}): DailyPlan {
  return {
    planId: opts.planId,
    date: localDateString(opts.now),
    clientId: opts.clientId,
    computerName: opts.computerName,
    projectName: opts.projectName,
    status: "pending",
    createdAtMs: opts.now.getTime(),
    expiresAtMs: opts.expiresAtMs ?? endOfLocalDayMs(opts.now),
    proposals: opts.proposals.slice(0, MAX_PROPOSALS),
    approvedIds: [],
    rejectedIds: [],
  };
}

/** Expire a pending plan once `nowMs >= expiresAtMs`. Never auto-approves. */
export function expirePlanIfNeeded(plan: DailyPlan, nowMs: number): DailyPlan {
  if (plan.status !== "pending") return plan;
  if (nowMs < plan.expiresAtMs) return plan;
  return {
    ...plan,
    status: "expired",
  };
}

/** Apply a user decision to a pending plan. Non-pending plans are unchanged. */
export function applyPlanDecision(
  plan: DailyPlan,
  decision: PlanDecision,
): { plan: DailyPlan; accepted: boolean } {
  const checked = expirePlanIfNeeded(plan, decision.decidedAtMs);
  if (checked.status !== "pending" || checked.planId !== decision.planId) {
    return { plan: checked, accepted: false };
  }
  const validIds = new Set(checked.proposals.map((p) => p.proposalId));
  const approvedSet = new Set(decision.approvedIds.filter((id) => validIds.has(id)));
  const rejectedSet = new Set(
    decision.rejectedIds.filter((id) => validIds.has(id) && !approvedSet.has(id)),
  );
  // Anything not approved is treated as skipped/rejected for this day.
  for (const id of validIds) {
    if (!approvedSet.has(id)) rejectedSet.add(id);
  }
  return {
    accepted: true,
    plan: {
      ...checked,
      status: "decided",
      approvedIds: Array.from(approvedSet),
      rejectedIds: Array.from(rejectedSet),
    },
  };
}

/** Convert approved proposals from a decided plan into one-shot TaskSpecs. */
export function approvedProposalsToTasks(
  plan: DailyPlan,
  tz: string,
  nowHhmm: string,
): TaskSpec[] {
  if (plan.status !== "decided" || plan.approvedIds.length === 0) return [];
  const approved = new Set(plan.approvedIds);
  const out: TaskSpec[] = [];
  for (const proposal of plan.proposals) {
    if (!approved.has(proposal.proposalId)) continue;
    out.push({
      ...proposal.toTask,
      id: `${plan.planId}:${proposal.proposalId}`,
      title: proposal.title,
      permission: proposal.permission,
      sourcePlanId: plan.planId,
      schedule: {
        kind: "once",
        freq: "once",
        hhmm: nowHhmm,
        weekdays: "",
        tz,
      },
    });
  }
  return out;
}

function normalizePermission(raw: unknown): TaskPermission {
  return raw === "write_with_backup" ? "write_with_backup" : "readonly";
}

function extractJsonBlock(raw: string): string | null {
  const fenced = /```(?:json)?\s*([\s\S]*?)```/i.exec(raw);
  if (fenced && fenced[1]) return fenced[1].trim();
  const start = raw.indexOf("{");
  const end = raw.lastIndexOf("}");
  if (start >= 0 && end > start) return raw.slice(start, end + 1);
  const arrStart = raw.indexOf("[");
  const arrEnd = raw.lastIndexOf("]");
  if (arrStart >= 0 && arrEnd > arrStart) return raw.slice(arrStart, arrEnd + 1);
  return null;
}

/**
 * Leniently parse a model reply into a DailyPlan.
 * Returns null when the reply cannot be parsed into valid proposals so the
 * caller can gracefully fall back to a plain digest message.
 */
export function parseDailyPlanReply(opts: {
  rawReply: string;
  planId: string;
  clientId: string;
  computerName: string;
  projectName: string | null;
  runtime: string | null;
  now: Date;
}): DailyPlan | null {
  const jsonText = extractJsonBlock(opts.rawReply);
  if (!jsonText) return null;

  let parsed: unknown;
  try {
    parsed = JSON.parse(jsonText);
  } catch {
    return null;
  }

  const list = Array.isArray(parsed)
    ? parsed
    : parsed && typeof parsed === "object" && Array.isArray((parsed as { proposals?: unknown }).proposals)
      ? (parsed as { proposals: unknown[] }).proposals
      : null;
  if (!list || list.length === 0) return null;

  const proposals: TaskProposal[] = [];
  for (let i = 0; i < list.length && proposals.length < MAX_PROPOSALS; i += 1) {
    const item = list[i];
    if (!item || typeof item !== "object") continue;
    const row = item as Record<string, unknown>;
    const title = typeof row.title === "string" ? row.title.trim() : "";
    const prompt = typeof row.prompt === "string" ? row.prompt.trim() : title;
    if (!title || !prompt) continue;
    const reason = typeof row.reason === "string" ? row.reason.trim() : "";
    const permission = normalizePermission(row.permission);
    proposals.push({
      proposalId: `p${proposals.length + 1}`,
      title,
      reason,
      permission,
      toTask: {
        title,
        mode: "digest",
        prompt,
        target: {
          clientId: opts.clientId,
          projectName: opts.projectName,
          runtime: opts.runtime,
        },
        gate: { kind: "none" },
        permission,
        notify: {
          enabled: true,
          channel: "feishu",
          respectQuietHours: false,
        },
      },
    });
  }

  if (proposals.length === 0) return null;
  return createDailyPlan({
    planId: opts.planId,
    clientId: opts.clientId,
    computerName: opts.computerName,
    projectName: opts.projectName,
    proposals,
    now: opts.now,
  });
}

const REJECT_ALL_RE = /^(不用|不用了|跳过|今天不做|都不做|取消|算了|0|none|skip|no)$/i;
const APPROVE_ALL_RE = /^(全做|都做|全部|全部执行|好的|好|行|ok|all|yes)$/i;

/**
 * Parse a short Feishu text reply against a pending DailyPlan.
 * Returns null if the message looks like normal chat instead of a plan decision.
 */
export function parseFeishuPlanReply(
  text: string,
  plan: DailyPlan,
  nowMs: number,
): PlanDecision | null {
  const checked = expirePlanIfNeeded(plan, nowMs);
  if (checked.status !== "pending" || checked.proposals.length === 0) return null;

  const cleaned = text
    .trim()
    .replace(/^[做执行选开始确认]+[：:\s]*/u, "")
    .replace(/[。！!.,，、]+$/u, "")
    .trim();
  if (!cleaned) return null;

  const allIds = checked.proposals.map((p) => p.proposalId);

  if (REJECT_ALL_RE.test(cleaned)) {
    return {
      planId: checked.planId,
      approvedIds: [],
      rejectedIds: allIds,
      decidedVia: "feishu_text",
      decidedAtMs: nowMs,
    };
  }

  if (APPROVE_ALL_RE.test(cleaned)) {
    return {
      planId: checked.planId,
      approvedIds: allIds,
      rejectedIds: [],
      decidedVia: "feishu_text",
      decidedAtMs: nowMs,
    };
  }

  // Match explicit item numbers like "1", "1 2", "1,3", "1和2", "1、2、3".
  const stripped = cleaned.replace(/[和与及,，、\s]+/gu, " ").trim();
  if (!/^\d+( \d+)*$/.test(stripped)) return null;

  const indices = stripped.split(" ").map((n) => Number(n));
  const approvedIds: string[] = [];
  const seen = new Set<string>();
  for (const idx of indices) {
    if (idx < 1 || idx > checked.proposals.length) return null;
    const id = checked.proposals[idx - 1]!.proposalId;
    if (!seen.has(id)) {
      seen.add(id);
      approvedIds.push(id);
    }
  }
  if (approvedIds.length === 0) return null;

  return {
    planId: checked.planId,
    approvedIds,
    rejectedIds: allIds.filter((id) => !seen.has(id)),
    decidedVia: "feishu_text",
    decidedAtMs: nowMs,
  };
}
