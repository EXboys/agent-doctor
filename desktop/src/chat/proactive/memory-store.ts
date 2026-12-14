/**
 * Layer 4 (Memory, IPC adapter): persists proactive outcomes and rejected plan
 * proposals into the existing local knowledge wiki (`wiki/proactive-log.md`)
 * and triggers account sync.
 */

import { knowledgeReadPage, knowledgeSavePage } from "../../ipc";
import { syncKnowledgeFolder } from "../knowledge-sync";
import {
  appendProactiveLog,
  buildDirectDraftMarkdown,
  PROACTIVE_LOG_PATH,
} from "./memory";
import { localDateString, sanitizeWikiTargetPath } from "./plan";
import type { DailyPlan, ProactiveLogEntry, RunOutcome, TaskProposal, TaskSpec } from "./types";

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function localTimeString(now: Date): string {
  return `${pad2(now.getHours())}:${pad2(now.getMinutes())}`;
}

export async function readProactiveLog(projectPath: string | null): Promise<string> {
  try {
    return await knowledgeReadPage({ projectPath, path: PROACTIVE_LOG_PATH });
  } catch {
    return "";
  }
}

export async function commitProactiveOutcome(opts: {
  projectPath: string | null;
  spec: TaskSpec;
  outcome: RunOutcome;
  now?: Date;
}): Promise<boolean> {
  const { projectPath, spec, outcome } = opts;
  if (outcome.status === "no_change" || outcome.status === "failed") return false;
  const summary = outcome.memoryFact?.text.trim() || outcome.headline.trim();
  if (!summary) return false;

  const now = opts.now ?? new Date();
  const entry: ProactiveLogEntry = {
    date: localDateString(now),
    time: localTimeString(now),
    kind: outcome.memoryFact ? "fact" : "sent",
    taskTitle: spec.title || "定时任务",
    summary,
  };

  const existing = await readProactiveLog(projectPath);
  const next = appendProactiveLog(existing, [entry]);
  await knowledgeSavePage({
    projectPath,
    path: PROACTIVE_LOG_PATH,
    content: next,
  });
  syncKnowledgeFolder(projectPath);
  return true;
}

export async function commitRejectedProposals(opts: {
  projectPath: string | null;
  plan: DailyPlan;
  now?: Date;
}): Promise<boolean> {
  const { projectPath, plan } = opts;
  if (plan.status !== "decided" || plan.rejectedIds.length === 0) return false;
  const rejectedSet = new Set(plan.rejectedIds);
  const now = opts.now ?? new Date();
  const entries: ProactiveLogEntry[] = plan.proposals
    .filter((p) => rejectedSet.has(p.proposalId))
    .map((p) => ({
      date: localDateString(now),
      time: localTimeString(now),
      kind: "rejected",
      taskTitle: "今日建议",
      summary: p.title,
    }));
  if (entries.length === 0) return false;

  const existing = await readProactiveLog(projectPath);
  const next = appendProactiveLog(existing, entries);
  await knowledgeSavePage({
    projectPath,
    path: PROACTIVE_LOG_PATH,
    content: next,
  });
  syncKnowledgeFolder(projectPath);
  return true;
}

export async function commitApprovedProposals(opts: {
  projectPath: string | null;
  plan: DailyPlan;
  now?: Date;
}): Promise<boolean> {
  const { projectPath, plan } = opts;
  if (plan.status !== "decided" || plan.approvedIds.length === 0) return false;
  const approvedSet = new Set(plan.approvedIds);
  const now = opts.now ?? new Date();
  const entries: ProactiveLogEntry[] = plan.proposals
    .filter((p) => approvedSet.has(p.proposalId))
    .map((p) => ({
      date: localDateString(now),
      time: localTimeString(now),
      kind: "approved",
      taskTitle: "今日建议",
      summary: p.title,
    }));
  if (entries.length === 0) return false;

  const existing = await readProactiveLog(projectPath);
  const next = appendProactiveLog(existing, entries);
  await knowledgeSavePage({
    projectPath,
    path: PROACTIVE_LOG_PATH,
    content: next,
  });
  syncKnowledgeFolder(projectPath);
  return true;
}

function slugForKnowledgeTitle(title: string): string {
  const ascii = title
    .toLowerCase()
    .replace(/[^a-z0-9\u4e00-\u9fff]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32);
  return ascii || "note";
}

export function isDirectDraftProposal(
  proposal: Pick<TaskProposal, "category" | "draftContent">,
): boolean {
  return (
    (proposal.category === "knowledge" || proposal.category === "memory") &&
    Boolean(proposal.draftContent?.trim())
  );
}

/**
 * Directly save a low-risk `knowledge` or `memory` draft into the local wiki
 * without invoking an extra LLM round-trip.
 */
export async function applyDirectKnowledgeDraft(opts: {
  projectPath: string | null;
  proposal: TaskProposal;
  now?: Date;
}): Promise<{ saved: boolean; path: string }> {
  const { projectPath, proposal } = opts;
  if (!isDirectDraftProposal(proposal)) return { saved: false, path: "" };
  const category = proposal.category as "knowledge" | "memory";
  const now = opts.now ?? new Date();
  const date = localDateString(now);
  const path =
    sanitizeWikiTargetPath(proposal.targetPath) ??
    (category === "memory"
      ? "preferences.md"
      : `notes/${date}-${slugForKnowledgeTitle(proposal.title)}.md`);

  const existing = await knowledgeReadPage({ projectPath, path }).catch(() => "");
  const next = buildDirectDraftMarkdown({
    existingMarkdown: existing,
    category,
    title: proposal.title,
    draftContent: proposal.draftContent!,
    date,
  });
  await knowledgeSavePage({
    projectPath,
    path,
    content: next,
  });
  syncKnowledgeFolder(projectPath);
  return { saved: true, path };
}
