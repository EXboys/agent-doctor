/**
 * Layer 0 (Plan & Approval): DailyPlan state machine, lenient model output
 * parser, and Feishu text-reply decision parser ("1", "1 2", "全做", "不用").
 */

import type {
  DailyPlan,
  PlanDecision,
  ProposalCategory,
  ProposalRiskLevel,
  TaskPermission,
  TaskProposal,
  TaskSpec,
} from "./types";

const MAX_PROPOSALS = 3;
const MAX_TITLE_CHARS = 48;
const CATEGORY_TAG =
  /^(?:\[(?:项目|知识库|知识|记忆|技能|Project|Knowledge|Memory|Skill)\]|【(?:项目|知识库|知识|记忆|技能)】)\s*/i;
const CATEGORY_ONLY =
  /^(?:\[)?(?:项目|知识库|知识|记忆|技能|Project|Knowledge|Memory|Skill)(?:\])?$/i;

/** Drop the category mark the numbered list puts in front of a title. */
export function plainProposalTitle(raw: string): string {
  return raw
    .trim()
    .replace(/[（(]只看[，,]\s*不改文件[）)]/g, "")
    .replace(/[（(]改文件前会先备份[）)]/g, "")
    .replace(/[（(]会改文件，先备份[）)]/g, "")
    .replace(CATEGORY_TAG, "")
    .trim();
}

function isCategoryOnlyTitle(title: string): boolean {
  return CATEGORY_ONLY.test(title.trim());
}

/**
 * A suggestion is worth interrupting the user only when the title is a
 * decision they can judge at a glance. Compiler logs, commit hashes, lint
 * nits, and routine "go check X" chores stay out.
 */
export function proposalWorthShowing(proposal: {
  title: string;
  reason?: string;
  expectedValue?: string;
  prompt?: string;
}): boolean {
  const title = plainProposalTitle(proposal.title);
  if (!title || isCategoryOnlyTitle(title)) return false;
  if (title.length < 4 || title.length > MAX_TITLE_CHARS) return false;
  const blob = `${title} ${proposal.reason ?? ""} ${proposal.expectedValue ?? ""} ${proposal.prompt ?? ""}`;
  if (looksLikeDevNoise(blob)) return false;
  if (looksLikeLowValueChore(title, proposal.reason ?? "", proposal.expectedValue ?? "")) {
    return false;
  }
  return true;
}

export function keepValuableProposals(plan: DailyPlan): DailyPlan | null {
  const proposals: TaskProposal[] = [];
  let rewritten = false;
  for (const item of plan.proposals) {
    const title = plainProposalTitle(item.title);
    const next =
      title === item.title
        ? item
        : { ...item, title, toTask: { ...item.toTask, title } };
    if (next !== item) rewritten = true;
    if (
      !proposalWorthShowing({
        title: next.title,
        reason: next.reason,
        expectedValue: next.expectedValue,
        prompt: next.toTask.prompt,
      })
    ) {
      rewritten = true;
      continue;
    }
    proposals.push(next);
  }
  if (proposals.length === 0) return null;
  if (!rewritten && proposals.length === plan.proposals.length) return plan;
  return { ...plan, proposals };
}

function looksLikeDevNoise(text: string): boolean {
  return (
    /\bTS\d{4}\b/i.test(text) ||
    /\btsc\b/i.test(text) ||
    /\beslint\b/i.test(text) ||
    /\bclippy\b/i.test(text) ||
    /\bnpx\b/i.test(text) ||
    /\bcargo\s+(?:build|test|check)\b/i.test(text) ||
    /[A-Za-z0-9_./-]+\.(?:ts|tsx|js|jsx|rs|py|go):\d+/.test(text) ||
    /\b[\w-]+\.(?:ts|tsx|jsx|rs)\b/i.test(text) ||
    /\b(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}\b/i.test(text) ||
    /未使用/.test(text) ||
    /\bunused\b/i.test(text)
  );
}

function looksLikeLowValueChore(title: string, reason: string, expectedValue: string): boolean {
  const text = `${title} ${reason} ${expectedValue}`;
  if (/代码风格|格式化|重构建议|可以考虑|顺便看/.test(text)) return true;
  if (/\blint\b/i.test(text) && !/失败|连不上|还没|卡住/.test(text)) return true;
  if (/本周还未查|例行检查|巡检一下|例行巡检/.test(text)) return true;
  if (/^(检查|看看|巡检)/.test(title) && !/失败|连不上|还没|卡住|过期|没收尾|告警还在|坏了/.test(text)) {
    return true;
  }
  if (/^(Check|Review|Inspect)\b/i.test(title) && !/fail|broken|missing|blocked|still/i.test(text)) {
    return true;
  }
  return false;
}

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

function normalizeRiskLevel(raw: unknown): ProposalRiskLevel | undefined {
  if (raw === "low" || raw === "medium" || raw === "high") return raw;
  return undefined;
}

export function normalizeProposalCategory(raw: unknown): ProposalCategory | undefined {
  if (typeof raw !== "string") return undefined;
  const key = raw.trim().toLowerCase();
  if (key === "project" || key === "task" || key === "code") return "project";
  if (key === "knowledge" || key === "wiki" || key === "doc" || key === "note") return "knowledge";
  if (key === "memory" || key === "preference" || key === "habit") return "memory";
  if (key === "skill" || key === "skills" || key === "workflow") return "skill";
  return undefined;
}

/** Keep wiki target paths strictly relative and inside the wiki folder. */
export function sanitizeWikiTargetPath(raw: unknown): string | undefined {
  if (typeof raw !== "string") return undefined;
  const trimmed = raw.trim().replace(/\\/g, "/");
  if (!trimmed || trimmed.startsWith("/") || /^[a-zA-Z]:/.test(trimmed)) {
    return undefined;
  }
  const parts = trimmed.split("/").filter(Boolean);
  if (parts.length === 0 || parts.some((seg) => seg === "." || seg === "..")) {
    return undefined;
  }
  const cleaned = parts.join("/");
  return cleaned.endsWith(".md") ? cleaned : `${cleaned}.md`;
}

/** Plain-language badge label for a proposal category. */
export function resolveProposalCategory(
  proposal: Pick<TaskProposal, "category">,
  zh = true,
): { category: ProposalCategory; label: string } {
  const category: ProposalCategory = proposal.category ?? "project";
  const label =
    category === "knowledge"
      ? zh
        ? "知识库"
        : "Knowledge"
      : category === "memory"
        ? zh
          ? "记忆"
          : "Memory"
        : category === "skill"
          ? zh
            ? "技能"
            : "Skill"
          : zh
            ? "项目"
            : "Project";
  return { category, label };
}

/** Always returns a clear risk tier + plain-language reversibility note for UI display. */
export function resolveProposalRisk(
  proposal: Pick<TaskProposal, "permission" | "riskLevel" | "riskNote" | "draftContent">,
  zh = true,
): { level: ProposalRiskLevel; label: string; note: string } {
  const level: ProposalRiskLevel =
    proposal.riskLevel ?? (proposal.permission === "write_with_backup" ? "medium" : "low");
  const label =
    level === "high"
      ? zh
        ? "高风险"
        : "High risk"
      : level === "medium"
        ? zh
          ? "中风险"
          : "Medium risk"
        : zh
          ? "低风险"
          : "Low risk";
  const note =
    proposal.riskNote?.trim() ||
    (level === "high"
      ? zh
        ? "涉及不可逆或对外操作，建议仔细核对后再确认。"
        : "Involves external or hard-to-reverse actions. Review carefully first."
      : level === "medium"
        ? zh
          ? "会修改项目文件，执行前会自动备份，14 天内可以还原。"
          : "Will edit project files. A copy is made first, so you can undo it for 14 days."
        : proposal.draftContent
          ? zh
            ? "草稿阶段不改动原文件，采纳前随时可以丢弃。"
            : "Workspace files stay untouched until you adopt this draft."
          : zh
            ? "只读分析与整理，不会修改你的项目文件。"
            : "Read-only analysis. Does not modify your project files.");
  return { level, label, note };
}

function proposalFromParts(
  opts: {
    clientId: string;
    projectName: string | null;
    runtime: string | null;
  },
  index: number,
  title: string,
  reason: string,
  prompt: string,
  permission: TaskPermission,
  extra?: {
    category?: ProposalCategory;
    targetPath?: string;
    expectedValue?: string;
    riskLevel?: ProposalRiskLevel;
    riskNote?: string;
    summary?: string;
    content?: string;
    check?: string;
  },
): TaskProposal {
  const category = extra?.category;
  const targetPath = extra?.targetPath?.trim() || undefined;
  const expectedValue = extra?.expectedValue?.trim() || undefined;
  const riskLevel = extra?.riskLevel;
  const riskNote = extra?.riskNote?.trim() || undefined;
  const draftSummary = extra?.summary?.trim() || undefined;
  const draftContent = extra?.content?.trim() || undefined;
  const draftCheck = extra?.check?.trim() || undefined;
  return {
    proposalId: `p${index}`,
    title,
    reason,
    permission,
    ...(category ? { category } : {}),
    ...(targetPath ? { targetPath } : {}),
    ...(expectedValue ? { expectedValue } : {}),
    ...(riskLevel ? { riskLevel } : {}),
    ...(riskNote ? { riskNote } : {}),
    ...(draftSummary ? { draftSummary } : {}),
    ...(draftContent ? { draftContent } : {}),
    ...(draftCheck ? { draftCheck } : {}),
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
  };
}

function proposalsFromJson(opts: {
  rawReply: string;
  clientId: string;
  projectName: string | null;
  runtime: string | null;
}): TaskProposal[] | null {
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
    const title = plainProposalTitle(typeof row.title === "string" ? row.title : "");
    const prompt = typeof row.prompt === "string" ? row.prompt.trim() : title;
    if (!title || !prompt) continue;
    const reason = typeof row.reason === "string" ? row.reason.trim() : "";
    const expectedValuePreview =
      typeof row.expectedValue === "string"
        ? row.expectedValue.trim()
        : typeof row.value === "string"
          ? row.value.trim()
          : "";
    if (!proposalWorthShowing({ title, reason, expectedValue: expectedValuePreview, prompt })) continue;
    const category = normalizeProposalCategory(row.category ?? row.kind ?? row.type);
    const targetPath = sanitizeWikiTargetPath(row.targetPath ?? row.wikiPath);
    const expectedValue = expectedValuePreview;
    const riskLevel = normalizeRiskLevel(row.riskLevel ?? row.risk);
    const riskNote = typeof row.riskNote === "string" ? row.riskNote.trim() : "";
    const draftSummary = typeof row.draftSummary === "string" ? row.draftSummary.trim() : "";
    const draftContent = typeof row.draftContent === "string" ? row.draftContent.trim() : "";
    const draftCheck = typeof row.draftCheck === "string" ? row.draftCheck.trim() : "";
    proposals.push(
      proposalFromParts(
        opts,
        proposals.length + 1,
        title,
        reason,
        prompt,
        normalizePermission(row.permission),
        category || targetPath || expectedValue || riskLevel || riskNote || draftSummary || draftContent || draftCheck
          ? {
              category,
              targetPath,
              expectedValue,
              riskLevel,
              riskNote,
              summary: draftSummary,
              content: draftContent,
              check: draftCheck,
            }
          : undefined,
      ),
    );
  }
  return proposals.length > 0 ? proposals : null;
}

function splitHeadingLine(raw: string): { title: string; detail: string } {
  const clean = plainProposalTitle(raw.replace(/\*\*/g, "").trim());
  const match = /^(.{2,26}?[？?]|.{2,24}?)(?:[：:]\s*|\s+)(.{8,})$/.exec(clean);
  if (match?.[1] && match[2]) {
    const title = match[1].replace(/[：:]$/, "").trim();
    const detail = match[2].trim();
    if (title && detail) return { title, detail };
  }
  return { title: clean, detail: "" };
}

/** When the model writes a numbered report instead of JSON, still offer those items for confirmation. */
function proposalsFromHeadings(opts: {
  rawReply: string;
  clientId: string;
  projectName: string | null;
  runtime: string | null;
}): TaskProposal[] | null {
  const lines = opts.rawReply.split(/\r?\n/);
  const heading = /^(?:#{1,3}\s*)?(?:[①②③]|[1-3][\.、)]|（[1-3]）)\s*(.+?)\s*$/;
  const found: Array<{ title: string; reason: string }> = [];
  let current: { title: string; inlineDetail: string; body: string[] } | null = null;
  const flush = () => {
    if (!current) return;
    const bodyLine =
      current.body
        .map((line) => line.replace(/^[-*]\s+/, "").replace(/\*\*/g, "").trim())
        .find((line) => line && !line.startsWith("|") && !line.startsWith("```")) ?? "";
    const reason = current.inlineDetail || bodyLine;
    const clippedReason = reason.slice(0, 140);
    const prompt = clippedReason ? `请处理：${current.title}。${clippedReason}` : `请处理：${current.title}`;
    if (proposalWorthShowing({ title: current.title, reason: clippedReason, prompt })) {
      found.push({ title: current.title, reason: clippedReason });
    }
    current = null;
  };
  for (const line of lines) {
    const match = heading.exec(line.trim());
    if (match?.[1]) {
      flush();
      if (found.length >= MAX_PROPOSALS) break;
      const parts = splitHeadingLine(match[1]);
      current = { title: parts.title, inlineDetail: parts.detail, body: [] };
      continue;
    }
    if (current) current.body.push(line);
  }
  flush();
  if (found.length === 0) return null;
  return found.slice(0, MAX_PROPOSALS).map((item, index) =>
    proposalFromParts(
      opts,
      index + 1,
      item.title,
      item.reason,
      item.reason ? `请处理：${item.title}。${item.reason}` : `请处理：${item.title}`,
      "readonly",
    ),
  );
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
 * Returns null when the reply cannot be parsed into proposals worth showing,
 * so the caller can stay quiet instead of interrupting the user.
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
  const proposals = (proposalsFromJson(opts) ?? proposalsFromHeadings(opts))?.filter((item) =>
    proposalWorthShowing({
      title: item.title,
      reason: item.reason,
      expectedValue: item.expectedValue,
      prompt: item.toTask.prompt,
    }),
  );
  if (!proposals || proposals.length === 0) return null;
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
