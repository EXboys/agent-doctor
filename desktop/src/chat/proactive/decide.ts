/** Say yes or no to one suggestion. The row and the details use the same path. */

import { t } from "../../i18n";
import { NoBackupError } from "../task-backup";
import { commitApprovedProposals, commitRejectedProposals } from "./memory-store";
import { applyPlanDecision, approvedProposalsToTasks } from "./plan";
import {
  clearPendingPlan,
  listPendingPlans,
  removeProposalFromPendingPlan,
  syncProposalDecisionToCloud,
} from "./plan-store";
import type { DailyPlan, TaskProposal, TaskSpec } from "./types";

export type DecideDeps = {
  projectPathFor: (projectName: string | null) => string | null;
  /** Resolves false when the work could not start or be saved. */
  onApproved: (tasks: TaskSpec[], plan: DailyPlan) => Promise<boolean>;
};

const starting = new Set<string>();
const failed = new Map<string, string>();

const keyOf = (plan: DailyPlan, proposal: TaskProposal): string => `${plan.planId}:${proposal.proposalId}`;

export function proposalPhase(plan: DailyPlan, proposal: TaskProposal): "idle" | "starting" | "failed" {
  const key = keyOf(plan, proposal);
  return starting.has(key) ? "starting" : failed.has(key) ? "failed" : "idle";
}

export function proposalProblem(plan: DailyPlan, proposal: TaskProposal): string {
  return failed.get(keyOf(plan, proposal)) ?? "";
}

// Each write reads the whole log first, so quick taps must take turns.
let logQueue: Promise<unknown> = Promise.resolve();
function queueLog(write: () => Promise<unknown>): void {
  logQueue = logQueue.then(write).catch(() => {});
}

function dropFromPending(plan: DailyPlan, proposal: TaskProposal): void {
  removeProposalFromPendingPlan(plan.planId, proposal.proposalId);
  if (!listPendingPlans().some((item) => item.planId === plan.planId)) clearPendingPlan("", plan.planId);
}

export function tasksForApproval(plan: DailyPlan, now: Date): TaskSpec[] {
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
  const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
  const drafts = new Map(plan.proposals.map((item) => [`${plan.planId}:${item.proposalId}`, item.draftContent]));
  return approvedProposalsToTasks(plan, tz, hhmm).map((task) => {
    const draft = drafts.get(task.id);
    return draft
      ? {
          ...task,
          prompt: `请直接按我确认采纳的以下草稿落地执行，不需要重新调研；完成后用一句话说明结果：\n\n${draft}`,
        }
      : task;
  });
}

/** The suggestion stays in the list until its work has really started. */
export async function decideProposal(
  plan: DailyPlan,
  proposal: TaskProposal,
  action: "do" | "skip",
  deps: DecideDeps,
): Promise<boolean> {
  const key = keyOf(plan, proposal);
  if (starting.has(key)) return true;
  failed.delete(key);
  const now = new Date();
  const picked = [proposal.proposalId];
  // Only this suggestion goes in: a decision marks everything else in the plan as declined.
  const { plan: decided, accepted } = applyPlanDecision(
    { ...plan, proposals: [proposal] },
    {
      planId: plan.planId,
      approvedIds: action === "do" ? picked : [],
      rejectedIds: action === "skip" ? picked : [],
      decidedVia: "desktop",
      decidedAtMs: now.getTime(),
    },
  );
  if (!accepted) return false;
  const projectPath = deps.projectPathFor(plan.projectName);

  if (action === "skip") {
    dropFromPending(plan, proposal);
    syncProposalDecisionToCloud(plan.planId, proposal.proposalId, "reject");
    queueLog(() => commitRejectedProposals({ projectPath, plan: decided, now }));
    return true;
  }

  starting.add(key);
  let problem = t("chat.proposalStartFailed");
  const ok = await deps.onApproved(tasksForApproval(decided, now), decided).catch((error) => {
    if (error instanceof NoBackupError) problem = error.message;
    return false;
  });
  starting.delete(key);
  if (!ok) {
    failed.set(key, problem);
    return false;
  }
  dropFromPending(plan, proposal);
  syncProposalDecisionToCloud(plan.planId, proposal.proposalId, "dispatched");
  queueLog(() => commitApprovedProposals({ projectPath, plan: decided, now }));
  return true;
}
