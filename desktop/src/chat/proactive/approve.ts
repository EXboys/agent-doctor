/**
 * Shared confirmation split: knowledge/memory drafts save now; project and
 * skill items still need an agent turn.
 */

import { applyDirectKnowledgeDraft, isDirectDraftProposal } from "./memory-store";
import { approvedProposalsToTasks } from "./plan";
import type { DailyPlan, TaskProposal, TaskSpec } from "./types";

export function splitApprovedProposals(plan: DailyPlan): {
  direct: TaskProposal[];
  agent: TaskProposal[];
} {
  const approved = new Set(plan.approvedIds);
  const direct: TaskProposal[] = [];
  const agent: TaskProposal[] = [];
  for (const proposal of plan.proposals) {
    if (!approved.has(proposal.proposalId)) continue;
    if (isDirectDraftProposal(proposal)) direct.push(proposal);
    else agent.push(proposal);
  }
  return { direct, agent };
}

export async function saveApprovedDirectDrafts(opts: {
  projectPath: string | null;
  plan: DailyPlan;
  now?: Date;
}): Promise<number> {
  const { direct } = splitApprovedProposals(opts.plan);
  if (direct.length === 0) return 0;
  const results = await Promise.all(
    direct.map((proposal) =>
      applyDirectKnowledgeDraft({
        projectPath: opts.projectPath,
        proposal,
        now: opts.now,
      }).catch(() => ({ saved: false, path: "" })),
    ),
  );
  return results.filter((item) => item.saved).length;
}

export function agentTasksAfterDirectSave(
  plan: DailyPlan,
  tz: string,
  hhmm: string,
): TaskSpec[] {
  const { agent } = splitApprovedProposals(plan);
  if (agent.length === 0) return [];
  const agentIds = new Set(agent.map((item) => `${plan.planId}:${item.proposalId}`));
  return approvedProposalsToTasks(plan, tz, hhmm).filter((task) => agentIds.has(task.id));
}

export function approvalAckText(opts: {
  savedCount: number;
  agentTasks: readonly TaskSpec[];
}): string {
  const { savedCount, agentTasks } = opts;
  if (savedCount === 0 && agentTasks.length === 0) {
    return "好的，今天这几条先不做，后续也不会重复打扰。";
  }
  if (savedCount > 0 && agentTasks.length === 0) {
    return `好的，已把确认的 ${savedCount} 项存进知识库。`;
  }
  if (savedCount > 0) {
    return `已存入知识库 ${savedCount} 项，开始做其余 ${agentTasks.length} 项：${agentTasks.map((item) => `「${item.title}」`).join("、")}。`;
  }
  return `收到，开始执行你确认的 ${agentTasks.length} 项：${agentTasks.map((item) => `「${item.title}」`).join("、")}。`;
}
