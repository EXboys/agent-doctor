/**
 * Desktop confirmation card for pending DailyPlans.
 * Renders into `#chat-proactive-plans` on the schedule page
 * and calls back with approved TaskSpecs when the user confirms.
 */

import { getLocale, t } from "../../i18n";
import { commitRejectedProposals } from "./memory-store";
import { applyPlanDecision, approvedProposalsToTasks, resolveProposalRisk } from "./plan";
import { clearPendingPlan, listPendingPlans } from "./plan-store";
import type { DailyPlan, TaskProposal, TaskSpec } from "./types";

export type PlanCardDeps = {
  projectPathFor: (projectName: string | null) => string | null;
  onApproved: (tasks: TaskSpec[], plan: DailyPlan) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "muted" | "error") => void;
  planScheduled?: boolean;
  onCreatePlan?: () => void;
  onAskPlan?: () => void;
  onOpenRun?: () => void;
  asking?: boolean;
  askNote?: string;
  waitingChoice?: boolean;
  selectedProposalId?: string | null;
  onSelectProposal?: (proposal: TaskProposal, plan: DailyPlan) => void;
};

function splitDisplayText(title: string, reason: string): { title: string; detail: string } {
  const cleanTitle = title.trim();
  const cleanReason = reason.trim();
  if (cleanReason) return { title: cleanTitle, detail: cleanReason };
  const match = /^(.{2,26}?[？?]|.{2,24}?)(?:[：:]\s*|\s+)(.{8,})$/.exec(cleanTitle);
  if (match?.[1] && match[2]) {
    const head = match[1].replace(/[：:]$/, "").trim();
    const tail = match[2].trim();
    if (head && tail) return { title: head, detail: tail };
  }
  return { title: cleanTitle, detail: "" };
}

function shortDate(iso: string): string {
  const match = /^\d{4}-(\d{2})-(\d{2})$/.exec(iso.trim());
  if (!match) return iso;
  return `${Number(match[1])}/${Number(match[2])}`;
}

function renderOnePlan(plan: DailyPlan, deps: PlanCardDeps, repaint: () => void): HTMLElement {
  const card = document.createElement("section");
  card.className = "chat-proactive-plan-card";
  card.dataset.planId = plan.planId;

  const head = document.createElement("div");
  head.className = "chat-proactive-plan-head";
  const titleWrap = document.createElement("div");
  titleWrap.className = "chat-proactive-plan-title-wrap";
  const dot = document.createElement("span");
  dot.className = "chat-proactive-plan-dot";
  dot.setAttribute("aria-hidden", "true");
  const title = document.createElement("strong");
  title.className = "chat-proactive-plan-title";
  title.textContent = t("chat.proactivePlanHeading");
  const meta = document.createElement("span");
  meta.className = "chat-proactive-plan-meta";
  meta.textContent = [plan.projectName?.trim(), shortDate(plan.date)].filter(Boolean).join(" · ");
  titleWrap.append(dot, title);
  if (meta.textContent) titleWrap.append(meta);
  head.append(titleWrap);
  card.append(head);

  const list = document.createElement("div");
  list.className = "chat-proactive-plan-list";
  const checks = new Map<string, HTMLInputElement>();

  const startBtn = document.createElement("button");
  startBtn.type = "button";
  startBtn.className = "chat-schedules-primary";

  const syncStartBtn = () => {
    let selected = 0;
    for (const box of checks.values()) {
      if (box.checked) selected += 1;
    }
    startBtn.disabled = selected === 0;
    startBtn.textContent =
      selected > 0
        ? t("chat.proactivePlanStartCount", { count: String(selected) })
        : t("chat.proactivePlanStart");
  };

  for (const proposal of plan.proposals) {
    const row = document.createElement(deps.onSelectProposal ? "div" : "label");
    row.className = "chat-proactive-plan-item";
    row.dataset.proposalId = proposal.proposalId;
    if (deps.selectedProposalId === proposal.proposalId) {
      row.classList.add("is-selected");
    }
    if (deps.onSelectProposal) {
      row.addEventListener("click", (event) => {
        const target = event.target;
        if (target instanceof Element && target.closest("input")) return;
        deps.onSelectProposal?.(proposal, plan);
      });
    }

    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "chat-proactive-plan-check";
    box.checked = true;
    box.value = proposal.proposalId;
    box.addEventListener("change", syncStartBtn);
    checks.set(proposal.proposalId, box);

    const copy = document.createElement("div");
    copy.className = "chat-proactive-plan-copy";

    const { title: displayTitle, detail } = splitDisplayText(proposal.title, proposal.reason);

    const top = document.createElement("div");
    top.className = "chat-proactive-plan-item-top";
    const name = document.createElement("span");
    name.className = "chat-proactive-plan-item-title";
    name.textContent = displayTitle;
    const perm = document.createElement("span");
    perm.className = `chat-proactive-plan-perm is-${proposal.permission}`;
    perm.textContent =
      proposal.permission === "write_with_backup"
        ? t("chat.proactivePlanWriteBackup")
        : t("chat.proactivePlanReadonly");
    const zh = getLocale() !== "en";
    const risk = resolveProposalRisk(proposal, zh);
    const badges = document.createElement("span");
    badges.className = "chat-proactive-plan-badges";
    badges.append(perm);
    if (proposal.draftContent || proposal.draftSummary) {
      const draftPill = document.createElement("span");
      draftPill.className = "chat-proactive-plan-draft-badge";
      draftPill.textContent = zh ? "草稿已备好" : "Draft ready";
      badges.append(draftPill);
    }
    top.append(name, badges);
    copy.append(top);

    const reasonIsValue = Boolean(detail) && !proposal.expectedValue?.trim() && !proposal.draftSummary?.trim();
    const valueText =
      proposal.expectedValue?.trim() ||
      proposal.draftSummary?.trim() ||
      (reasonIsValue
        ? detail
        : zh
          ? "推进当前项目里还没收尾的事项"
          : "Closes an open loop in this project");
    const val = document.createElement("div");
    val.className = "chat-proactive-plan-value";
    const valTag = document.createElement("strong");
    valTag.textContent = zh ? "价值" : "Value";
    const valText = document.createElement("span");
    valText.textContent = valueText;
    val.append(valTag, valText);
    copy.append(val);

    const riskRow = document.createElement("div");
    riskRow.className = `chat-proactive-plan-risk-row is-${risk.level}`;
    const riskTag = document.createElement("strong");
    riskTag.textContent = zh ? "风险" : "Risk";
    const riskText = document.createElement("span");
    riskText.textContent = `${risk.label} · ${risk.note}`;
    riskRow.append(riskTag, riskText);
    copy.append(riskRow);

    if (detail && !reasonIsValue) {
      const reason = document.createElement("span");
      reason.className = "chat-proactive-plan-reason";
      reason.textContent = detail;
      copy.append(reason);
    }

    row.append(box, copy);
    list.append(row);
  }

  syncStartBtn();

  const foot = document.createElement("div");
  foot.className = "chat-proactive-plan-foot";

  const safety = document.createElement("span");
  safety.className = "chat-proactive-plan-safety";
  safety.textContent = t("chat.proactivePlanSafety");

  const actions = document.createElement("div");
  actions.className = "chat-proactive-plan-actions";

  const skipBtn = document.createElement("button");
  skipBtn.type = "button";
  skipBtn.className = "chat-schedules-cancel";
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
  foot.append(safety, actions);
  card.append(list, foot);
  return card;
}

function renderEmptyPlan(deps: PlanCardDeps): HTMLElement {
  const card = document.createElement("section");
  card.className = "chat-proactive-plan-card is-empty";

  const copy = document.createElement("div");
  copy.className = "chat-proactive-plan-empty-copy";
  const title = document.createElement("strong");
  title.className = "chat-proactive-plan-title";
  title.textContent = t("chat.proactivePlanEmptyTitle");
  const hint = document.createElement("p");
  hint.className = "chat-proactive-plan-hint";
  hint.textContent = deps.waitingChoice
    ? t("chat.proactivePlanAskWaitingChoice")
    : deps.asking
      ? t("chat.proactivePlanAsking")
      : deps.askNote ||
        (deps.planScheduled ? t("chat.proactivePlanEmptyReady") : t("chat.proactivePlanEmptyNeed"));
  copy.append(title, hint);

  const actions = document.createElement("div");
  actions.className = "chat-proactive-plan-actions";
  if (deps.planScheduled && deps.onCreatePlan && !deps.asking && !deps.waitingChoice) {
    const adjust = document.createElement("button");
    adjust.type = "button";
    adjust.className = "chat-schedules-cancel";
    adjust.textContent = t("chat.proactivePlanAdjust");
    adjust.addEventListener("click", () => deps.onCreatePlan?.());
    actions.append(adjust);
  }
  const start = document.createElement("button");
  start.type = "button";
  start.className = "chat-schedules-primary";
  start.disabled = Boolean(deps.asking);
  start.textContent = deps.waitingChoice
    ? t("chat.proactivePlanOpenChoice")
    : deps.asking
      ? t("chat.proactivePlanAskingAction")
      : t("chat.proactivePlanEmptyAction");
  start.addEventListener("click", () => {
    if (deps.waitingChoice) deps.onOpenRun?.();
    else deps.onAskPlan?.();
  });
  actions.append(start);
  card.append(copy, actions);
  return card;
}

/** Paint pending DailyPlans, or the empty 今日计划 block, on the schedule page. */
export function paintPendingPlans(deps: PlanCardDeps): void {
  const host = document.querySelector<HTMLElement>("#chat-proactive-plans");
  if (!host) return;
  const plans = listPendingPlans();
  host.replaceChildren();
  host.hidden = false;
  const repaint = () => paintPendingPlans(deps);
  if (plans.length === 0) {
    host.append(renderEmptyPlan(deps));
    return;
  }
  for (const plan of plans) {
    host.append(renderOnePlan(plan, deps, repaint));
  }
}
