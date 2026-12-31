import { listPendingPlans } from "../chat/proactive/plan-store";
import { t } from "../i18n";
import { publishIslandSnapshot } from "../ipc";
import type { IslandProactivePlan } from "./track";

const TYPING_MS = 1200;

let republish: () => void = () => {};

/** Re-publish Ask window UI signals (active session / proactive plans). */
export function refreshIslandFeed(): void {
  republish();
}

function currentProactiveSignal(): { plan: IslandProactivePlan | null; title: string } {
  const pendingPlans = listPendingPlans();
  const topPlan = pendingPlans[0];
  const totalProposals = pendingPlans.reduce((sum, p) => sum + p.proposals.length, 0);
  if (!topPlan || totalProposals <= 0) {
    return { plan: null, title: "" };
  }
  return {
    title: t("island.proactivePill", { count: String(totalProposals) }),
    plan: {
      planId: topPlan.planId,
      date: topPlan.date,
      projectName: topPlan.projectName ?? undefined,
      proposals: topPlan.proposals.map((p) => ({
        proposalId: p.proposalId,
        title: p.title,
        reason: p.reason,
        category: p.category,
        expectedValue: p.expectedValue,
        permission: p.permission,
        riskLevel: p.riskLevel,
        riskNote: p.riskNote,
        hasDraft: Boolean(p.draftContent || p.draftSummary),
      })),
    },
  };
}

/** Publish Ask-window UI signals (typing, active session, proactive hints). Task truth lives in Rust TaskRunRegistry. */
export function startIslandPublisher(
  prompt: HTMLTextAreaElement,
  readActiveSessionId?: () => string,
): void {
  let typingUntil = 0;
  let publishTimer = 0;
  let typingTimer = 0;

  const publishNow = () => {
    const composing = Date.now() < typingUntil;
    const activeSessionId = readActiveSessionId?.().trim() || undefined;
    const proactive = currentProactiveSignal();
    void publishIslandSnapshot({
      composing,
      activeSessionId,
      proactivePlan: proactive.plan,
      proactiveTitle: proactive.title,
    }).catch(() => {});
    window.clearTimeout(typingTimer);
    if (composing) {
      typingTimer = window.setTimeout(publishNow, Math.max(0, typingUntil - Date.now()) + 30);
    }
  };

  const schedule = () => {
    window.clearTimeout(publishTimer);
    publishTimer = window.setTimeout(publishNow, 40);
  };
  republish = schedule;

  const markTyping = () => {
    typingUntil = Date.now() + TYPING_MS;
    schedule();
  };

  prompt.addEventListener("input", markTyping);
  prompt.addEventListener("keydown", markTyping);
  prompt.addEventListener("compositionstart", markTyping);
  schedule();
}
