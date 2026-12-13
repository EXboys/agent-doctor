/**
 * Desktop confirmation card for pending DailyPlans.
 * Decoupled from schedule-page.ts: renders into `#chat-proactive-plans` and
 * calls back with approved TaskSpecs when the user clicks "Run selected".
 */

import { t } from "../../i18n";
import { commitRejectedProposals } from "./memory-store";
import { applyPlanDecision, approvedProposalsToTasks } from "./plan";
import { clearPendingPlan, listPendingPlans } from "./plan-store";
import type { DailyPlan, TaskSpec } from "./types";

export type PlanCardDeps = {
  projectPathFor: (projectName: string | null) => string | null;
  onApproved: (tasks: TaskSpec[], plan: DailyPlan) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "muted" | "error") => void;
};

const hostEl = () => document.querySelector<HTMLElement>("#chat-proactive-plans");

function renderOnePlan(plan: DailyPlan, deps: PlanCardDeps, repaint: () => void): HTMLElement {
  const card = document.createElement("section");
  card.className = "chat-proactive-plan-card";
  card.dataset.planId = plan.planId;

  const head = document.createElement("div");
  head.className = "chat-proactive-plan-head";
  const title = document.createElement("strong");
  title.className = "chat-proactive-plan-title";
  const scope = plan.projectName ? ` · ${plan.projectName}` : "";
  title.textContent = `${t("chat.proactivePlanTitle", { date: plan.date })}${scope}`;
  const hint = document.createElement("p");
  hint.className = "chat-proactive-plan-hint";
  hint.textContent = t("chat.proactivePlanHint");
  head.append(title, hint);

  const list = document.createElement("div");
  list.className = "chat-proactive-plan-list";
  const checks = new Map<string, HTMLInputElement>();

  for (const proposal of plan.proposals) {
    const row = document.createElement("label");
    row.className = "chat-proactive-plan-item";

    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = true;
    box.value = proposal.proposalId;
    checks.set(proposal.proposalId, box);

    const copy = document.createElement("div");
    copy.className = "chat-proactive-plan-copy";

    const top = document.createElement("div");
    top.className = "chat-proactive-plan-item-top";
    const name = document.createElement("span");
    name.className = "chat-proactive-plan-item-title";
    name.textContent = proposal.title;
    const perm = document.createElement("span");
    perm.className = `chat-proactive-plan-perm is-${proposal.permission}`;
    perm.textContent =
      proposal.permission === "write_with_backup"
        ? t("chat.proactivePlanWriteBackup")
        : t("chat.proactivePlanReadonly");
    top.append(name, perm);
    copy.append(top);

    if (proposal.reason.trim()) {
      const reason = document.createElement("span");
      reason.className = "chat-proactive-plan-reason";
      reason.textContent = proposal.reason.trim();
      copy.append(reason);
    }

    row.append(box, copy);
    list.append(row);
  }

  const actions = document.createElement("div");
  actions.className = "chat-proactive-plan-actions";

  const skipBtn = document.createElement("button");
  skipBtn.type = "button";
  skipBtn.className = "chat-schedules-toolbtn";
  skipBtn.textContent = t("chat.proactivePlanSkip");
  skipBtn.addEventListener("click", () => {
    const now = new Date();
    const applied = applyPlanDecision(plan, {
      planId: plan.planId,
      approvedIds: [],
      rejectedIds: plan.proposals.map((p) => p.proposalId),
      decidedVia: "desktop",
      decidedAtMs: now.getTime(),
    });
    clearPendingPlan("", plan.planId);
    if (applied.accepted) {
      void commitRejectedProposals({
        projectPath: deps.projectPathFor(plan.projectName),
        plan: applied.plan,
        now,
      }).catch(() => {});
    }
    deps.setStatus(t("chat.proactivePlanSkipped"), "muted");
    repaint();
  });

  const startBtn = document.createElement("button");
  startBtn.type = "button";
  startBtn.className = "chat-schedules-primary";
  startBtn.textContent = t("chat.proactivePlanStart");
  startBtn.addEventListener("click", () => {
    const approvedIds: string[] = [];
    const rejectedIds: string[] = [];
    for (const [id, box] of checks) {
      if (box.checked) approvedIds.push(id);
      else rejectedIds.push(id);
    }
    if (approvedIds.length === 0) {
      deps.setStatus(t("chat.proactivePlanNeedOne"), "warn");
      return;
    }
    const now = new Date();
    const applied = applyPlanDecision(plan, {
      planId: plan.planId,
      approvedIds,
      rejectedIds,
      decidedVia: "desktop",
      decidedAtMs: now.getTime(),
    });
    clearPendingPlan("", plan.planId);
    if (!applied.accepted) {
      repaint();
      return;
    }
    if (applied.plan.rejectedIds.length > 0) {
      void commitRejectedProposals({
        projectPath: deps.projectPathFor(plan.projectName),
        plan: applied.plan,
        now,
      }).catch(() => {});
    }
    const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
    const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
    const tasks = approvedProposalsToTasks(applied.plan, tz, hhmm);
    deps.onApproved(tasks, applied.plan);
    deps.setStatus(t("chat.proactivePlanStarted", { count: String(tasks.length) }), "ok");
    repaint();
  });

  actions.append(skipBtn, startBtn);
  card.append(head, list, actions);
  return card;
}

/** Paint all currently pending DailyPlans into `#chat-proactive-plans`. */
export function paintPendingPlans(deps: PlanCardDeps): void {
  const host = hostEl();
  if (!host) return;
  const plans = listPendingPlans();
  host.replaceChildren();
  if (plans.length === 0) {
    host.hidden = true;
    return;
  }
  host.hidden = false;
  const repaint = () => paintPendingPlans(deps);
  for (const plan of plans) {
    host.append(renderOnePlan(plan, deps, repaint));
  }
}
