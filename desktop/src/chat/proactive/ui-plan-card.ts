/**
 * Desktop confirmation card for pending DailyPlans.
 * Renders into `#chat-proactive-plans` on the schedule page
 * and calls back with approved TaskSpecs when the user confirms.
 */

import { getLocale, t } from "../../i18n";
import {
  computerDeleteSavedSkill,
  computerListSavedSkills,
  computerListSkillDrafts,
  computerSaveSkillDraft,
  type ComputerSkillDraftItem,
  type SavedComputerSkillItem,
} from "../../ipc";
import { commitApprovedProposals, commitRejectedProposals } from "./memory-store";
import {
  applyPlanDecision,
  approvedProposalsToTasks,
  resolveProposalCategory,
  resolveProposalRisk,
} from "./plan";
import { clearPendingPlan, listPendingPlans, syncProposalDecisionToCloud } from "./plan-store";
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
  const cleanTitle = title
    .trim()
    .replace(/[（(]只看[，,]\s*不改文件[）)]/g, "")
    .replace(/[（(]改文件前会先备份[）)]/g, "")
    .trim();
  const cleanReason = reason.trim();
  if (cleanReason) return { title: cleanTitle || title.trim(), detail: cleanReason };
  const match = /^(.{2,26}?[？?]|.{2,24}?)(?:[：:]\s*|\s+)(.{8,})$/.exec(cleanTitle);
  if (match?.[1] && match[2]) {
    const head = match[1].replace(/[：:]$/, "").trim();
    const tail = match[2].trim();
    if (head && tail) return { title: head, detail: tail };
  }
  return { title: cleanTitle || title.trim(), detail: "" };
}

function compactLine(text: string, max = 28): string {
  const first = text.replace(/\s+/g, " ").split(/[。！？\n]/)[0]?.trim() || text.trim();
  return first.length > max ? `${first.slice(0, max)}…` : first;
}

function compactRiskLine(
  proposal: TaskProposal,
  risk: { level: string; label: string },
  zh: boolean,
): string {
  const shortLevel = zh ? risk.label.replace("风险", "") : risk.label.replace(" risk", "");
  const note = proposal.riskNote?.trim();
  if (note) return `${shortLevel} · ${compactLine(note, 16)}`;
  if (risk.level === "high") return zh ? "高 · 先核对再确认" : "High · review first";
  if (proposal.permission === "write_with_backup" || risk.level === "medium") {
    return zh ? "中 · 改前会备份" : "Medium · backup first";
  }
  if (proposal.draftContent) return zh ? "低 · 草稿，不改原文件" : "Low · draft only";
  return zh ? "低 · 不改文件" : "Low · no file edits";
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

    const { title: displayTitle } = splitDisplayText(proposal.title, proposal.reason);

    const top = document.createElement("div");
    top.className = "chat-proactive-plan-item-top";
    const nameWrap = document.createElement("div");
    nameWrap.className = "chat-proactive-plan-item-name";
    const name = document.createElement("span");
    name.className = "chat-proactive-plan-item-title";
    name.textContent = displayTitle;
    const zh = getLocale() !== "en";
    const cat = resolveProposalCategory(proposal, zh);
    const risk = resolveProposalRisk(proposal, zh);
    const catPill = document.createElement("span");
    catPill.className = `chat-proactive-plan-cat-badge is-${cat.category}`;
    catPill.textContent = cat.label;
    nameWrap.append(catPill, name);
    if (proposal.draftContent || proposal.draftSummary) {
      const draftPill = document.createElement("span");
      draftPill.className = "chat-proactive-plan-draft-badge";
      draftPill.textContent = zh ? "草稿" : "Draft";
      nameWrap.append(draftPill);
    }
    top.append(nameWrap);
    if (deps.onSelectProposal) {
      const more = document.createElement("span");
      more.className = "chat-proactive-plan-more";
      more.textContent = zh ? "看说明" : "Details";
      top.append(more);
    }
    copy.append(top);

    const valueText = compactLine(
      proposal.expectedValue?.trim() ||
        proposal.draftSummary?.trim() ||
        (zh ? `做完能把「${displayTitle}」收尾` : `Closes "${displayTitle}"`),
    );
    const assess = document.createElement("div");
    assess.className = "chat-proactive-plan-assess";
    const val = document.createElement("div");
    val.className = "chat-proactive-plan-value";
    const valTag = document.createElement("strong");
    valTag.textContent = zh ? "价值" : "Value";
    const valText = document.createElement("span");
    valText.textContent = valueText;
    val.append(valTag, valText);
    const riskRow = document.createElement("div");
    riskRow.className = `chat-proactive-plan-risk-row is-${risk.level}`;
    const riskTag = document.createElement("strong");
    riskTag.textContent = zh ? "风险" : "Risk";
    const riskText = document.createElement("span");
    riskText.textContent = compactRiskLine(proposal, risk, zh);
    riskRow.append(riskTag, riskText);
    assess.append(val, riskRow);
    copy.append(assess);

    row.append(box, copy);
    list.append(row);
  }

  syncStartBtn();

  const foot = document.createElement("div");
  foot.className = "chat-proactive-plan-foot";

  const safety = document.createElement("span");
  safety.className = "chat-proactive-plan-safety";
  safety.textContent =
    getLocale() === "en" ? "Nothing runs until you confirm." : "不点确认不会自己执行";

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
      for (const id of applied.plan.rejectedIds) {
        syncProposalDecisionToCloud(plan.planId, id, "reject");
      }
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
    if (applied.plan.approvedIds.length > 0) {
      void commitApprovedProposals({
        projectPath: deps.projectPathFor(plan.projectName),
        plan: applied.plan,
        now,
      }).catch(() => {});
    }
    if (applied.plan.rejectedIds.length > 0) {
      void commitRejectedProposals({
        projectPath: deps.projectPathFor(plan.projectName),
        plan: applied.plan,
        now,
      }).catch(() => {});
    }
    for (const id of applied.plan.approvedIds) {
      syncProposalDecisionToCloud(plan.planId, id, "dispatched");
    }
    for (const id of applied.plan.rejectedIds) {
      syncProposalDecisionToCloud(plan.planId, id, "reject");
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

const SKILL_DRAFT_SEEN_KEY = "agent-doctor.proactive.skill-drafts-seen.v1";

function skillDraftKey(item: ComputerSkillDraftItem): string {
  return `${item.slug}::${item.preview}`;
}

function readSeenSkillDrafts(): Set<string> {
  try {
    const raw = localStorage.getItem(SKILL_DRAFT_SEEN_KEY);
    if (!raw) return new Set();
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed)
      ? new Set(parsed.filter((x): x is string => typeof x === "string"))
      : new Set();
  } catch {
    return new Set();
  }
}

function markSeenSkillDraft(key: string): void {
  try {
    const seen = readSeenSkillDrafts();
    seen.add(key);
    localStorage.setItem(SKILL_DRAFT_SEEN_KEY, JSON.stringify([...seen].slice(-60)));
  } catch {
    // ignore storage errors
  }
}

function renderSkillEvolutionCard(
  item: ComputerSkillDraftItem,
  deps: PlanCardDeps,
  onDone: () => void,
): HTMLElement {
  const card = document.createElement("article");
  card.className = "chat-proactive-plan-card";
  card.dataset.skillEvolutionSlug = item.slug;

  const head = document.createElement("div");
  head.className = "chat-proactive-plan-head";
  const titleWrap = document.createElement("div");
  titleWrap.className = "chat-proactive-plan-title-wrap";
  const title = document.createElement("strong");
  title.className = "chat-proactive-plan-title";
  title.textContent = t("chat.proactiveSkillTitle", { app: item.app });
  const badge = document.createElement("span");
  badge.className = "chat-proactive-plan-badge";
  badge.textContent = t("chat.proactiveSkillBadge");
  titleWrap.append(title, badge);
  head.append(titleWrap);

  const body = document.createElement("p");
  body.className = "chat-proactive-plan-summary";
  body.textContent = t("chat.proactiveSkillBody", { steps: item.preview });

  const foot = document.createElement("div");
  foot.className = "chat-proactive-plan-foot";
  const safety = document.createElement("span");
  safety.className = "chat-proactive-plan-safety";
  safety.textContent = t("chat.proactiveSkillSafety");

  const actions = document.createElement("div");
  actions.className = "chat-proactive-plan-actions";
  const skipBtn = document.createElement("button");
  skipBtn.type = "button";
  skipBtn.className = "chat-schedules-ghost";
  skipBtn.textContent = t("chat.proactiveSkillSkip");
  skipBtn.addEventListener("click", () => {
    markSeenSkillDraft(skillDraftKey(item));
    card.remove();
    onDone();
  });

  const saveBtn = document.createElement("button");
  saveBtn.type = "button";
  saveBtn.className = "chat-schedules-primary";
  saveBtn.textContent = t("chat.proactiveSkillSave");
  saveBtn.addEventListener("click", () => {
    saveBtn.disabled = true;
    void computerSaveSkillDraft(item.app)
      .then(() => {
        markSeenSkillDraft(skillDraftKey(item));
        deps.setStatus(t("chat.computerHintsSavedSkill", { app: item.app }), "ok");
        card.remove();
        onDone();
      })
      .catch(() => {
        saveBtn.disabled = false;
        deps.setStatus(t("chat.computerHintsSaveSkillFailed"), "error");
      });
  });

  actions.append(skipBtn, saveBtn);
  foot.append(safety, actions);
  card.append(head, body, foot);
  return card;
}

function renderSavedSkillsBlock(
  items: SavedComputerSkillItem[],
  deps: PlanCardDeps,
  repaint: () => void,
): HTMLElement {
  const box = document.createElement("details");
  box.className = "chat-proactive-plan-card chat-learned-skills";
  box.dataset.learnedSkills = "1";
  box.open = items.length <= 3;

  const summary = document.createElement("summary");
  summary.className = "chat-proactive-plan-head chat-learned-skills-head";

  const titleWrap = document.createElement("div");
  titleWrap.className = "chat-proactive-plan-title-wrap";
  const chevron = document.createElement("span");
  chevron.className = "chat-learned-skills-chevron";
  chevron.setAttribute("aria-hidden", "true");
  chevron.textContent = "▸";
  const title = document.createElement("strong");
  title.className = "chat-proactive-plan-title";
  title.textContent = t("chat.proactiveLearnedTitle", { count: String(items.length) });
  const badge = document.createElement("span");
  badge.className = "chat-proactive-plan-badge";
  badge.textContent = t("resources.skillLearnedBadge");
  titleWrap.append(chevron, title, badge);

  const hint = document.createElement("span");
  hint.className = "chat-proactive-plan-meta";
  hint.textContent = t("chat.proactiveLearnedHint");

  summary.append(titleWrap, hint);
  box.append(summary);

  const list = document.createElement("div");
  list.className = "chat-proactive-plan-list";
  for (const item of items) {
    const row = document.createElement("div");
    row.className = "chat-learned-skill-row";

    const top = document.createElement("div");
    top.className = "chat-learned-skill-top";

    const copy = document.createElement("button");
    copy.type = "button";
    copy.className = "chat-learned-skill-copy";
    const nameEl = document.createElement("span");
    nameEl.className = "chat-learned-skill-name";
    nameEl.textContent = item.title;
    copy.append(nameEl);
    if (item.preview) {
      const subEl = document.createElement("span");
      subEl.className = "chat-learned-skill-sub";
      subEl.textContent = compactLine(item.preview, 72);
      copy.append(subEl);
    }

    const actions = document.createElement("div");
    actions.className = "chat-learned-skill-actions";

    const viewBtn = document.createElement("button");
    viewBtn.type = "button";
    viewBtn.className = "chat-learned-skill-btn";
    viewBtn.textContent = t("chat.proactiveLearnedView");

    const detail = document.createElement("div");
    detail.className = "chat-learned-skill-detail";
    detail.hidden = true;

    if (item.surfaces && item.surfaces.length) {
      const surfaceLabels: Record<string, string> = {
        file: "文件",
        shell: "命令",
        browser: "网页",
        computer: "电脑",
      };
      const chips = document.createElement("div");
      chips.className = "chat-learned-skill-surfaces";
      for (const s of item.surfaces) {
        const chip = document.createElement("span");
        chip.className = "chat-learned-skill-surface-chip";
        chip.textContent = surfaceLabels[s] ?? s;
        chips.append(chip);
      }
      detail.append(chips);
    }

    const paramInputs = new Map<string, HTMLInputElement>();
    if (item.params && item.params.length) {
      const paramWrap = document.createElement("div");
      paramWrap.className = "chat-learned-skill-params";
      for (const paramName of item.params) {
        const label = document.createElement("label");
        label.className = "chat-learned-skill-param-field";
        const span = document.createElement("span");
        span.textContent = paramName;
        const input = document.createElement("input");
        input.type = "text";
        input.placeholder = `可选：填入「${paramName}」`;
        paramInputs.set(paramName, input);
        label.append(span, input);
        paramWrap.append(label);
      }
      detail.append(paramWrap);
    }

    const intro = document.createElement("p");
    intro.className = "chat-learned-skill-detail-intro";
    intro.textContent = item.steps.length
      ? t("chat.proactiveLearnedStepsIntro")
      : t("chat.proactiveLearnedEmptySteps");
    detail.append(intro);

    if (item.steps.length) {
      const ol = document.createElement("ol");
      ol.className = "chat-learned-skill-steps";
      for (const step of item.steps) {
        const li = document.createElement("li");
        li.textContent = step;
        ol.append(li);
      }
      detail.append(ol);
    }

    if (item.shortcuts.length) {
      const scWrap = document.createElement("div");
      scWrap.className = "chat-learned-skill-shortcuts";
      const scLabel = document.createElement("span");
      scLabel.className = "chat-learned-skill-shortcuts-label";
      scLabel.textContent = t("chat.proactiveLearnedShortcuts");
      scWrap.append(scLabel);
      for (const sc of item.shortcuts) {
        const kbd = document.createElement("kbd");
        kbd.textContent = sc;
        scWrap.append(kbd);
      }
      detail.append(scWrap);
    }

    const toggleDetail = () => {
      detail.hidden = !detail.hidden;
      viewBtn.textContent = detail.hidden
        ? t("chat.proactiveLearnedView")
        : t("chat.proactiveLearnedHide");
      row.classList.toggle("is-expanded", !detail.hidden);
    };
    copy.addEventListener("click", toggleDetail);
    viewBtn.addEventListener("click", toggleDetail);

    const tryBtn = document.createElement("button");
    tryBtn.type = "button";
    tryBtn.className = "chat-learned-skill-btn is-primary";
    tryBtn.textContent = t("chat.proactiveLearnedTry");
    tryBtn.addEventListener("click", () => {
      const now = Date.now();
      const d = new Date(now);
      const hhmm = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
      const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
      const planId = `learned-plan-${now}`;
      const filledParams: string[] = [];
      for (const [key, input] of paramInputs.entries()) {
        const val = input.value.trim();
        if (val) filledParams.push(`${key}=${val}`);
      }
      const paramSuffix = filledParams.length
        ? ` 本次参数：${filledParams.join("，")}。`
        : "";
      const spec: TaskSpec = {
        id: `learned-skill-${item.slug}-${now}`,
        title: item.title,
        mode: "plan",
        prompt: `按工作区里已保存的技能「${item.slug}」（${item.title}）执行这套常用操作。${paramSuffix}遇到高风险步骤先征得我同意。`,
        schedule: {
          kind: "once",
          freq: "once",
          hhmm,
          weekdays: "",
          tz,
        },
        target: {
          clientId: "",
          projectName: null,
          runtime: null,
        },
        gate: { kind: "none" },
        permission: "write_with_backup",
        notify: { enabled: false, channel: "none", respectQuietHours: false },
        sourcePlanId: planId,
      };
      const syntheticPlan: DailyPlan = {
        planId,
        date: d.toISOString().slice(0, 10),
        clientId: "",
        computerName: "",
        projectName: null,
        status: "decided",
        createdAtMs: now,
        expiresAtMs: now + 3600_000,
        proposals: [],
        approvedIds: [],
        rejectedIds: [],
      };
      deps.onApproved([spec], syntheticPlan);
    });

    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "chat-learned-skill-btn is-danger";
    delBtn.textContent = t("chat.proactiveLearnedDelete");
    delBtn.addEventListener("click", () => {
      delBtn.disabled = true;
      void computerDeleteSavedSkill(item.slug)
        .then(() => {
          deps.setStatus(t("chat.proactiveLearnedDeleted", { title: item.title }), "muted");
          repaint();
        })
        .catch(() => {
          delBtn.disabled = false;
          deps.setStatus(t("chat.proactiveLearnedDeleteFailed"), "error");
        });
    });

    actions.append(viewBtn, tryBtn, delBtn);
    top.append(copy, actions);
    row.append(top, detail);
    list.append(row);
  }
  box.append(list);
  return box;
}

let skillDraftPaintSeq = 0;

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
  } else {
    for (const plan of plans) {
      host.append(renderOnePlan(plan, deps, repaint));
    }
  }

  // Self-evolution nudge & learned Skills echo: surface newly learned desktop
  // workflows at the top and keep saved Skills visible below with 1-click try/delete.
  const mySeq = ++skillDraftPaintSeq;
  void Promise.all([
    computerListSkillDrafts().catch(() => [] as ComputerSkillDraftItem[]),
    computerListSavedSkills().catch(() => [] as SavedComputerSkillItem[]),
  ]).then(([drafts, saved]) => {
    if (mySeq !== skillDraftPaintSeq || !host.isConnected) return;
    const savedSlugs = new Set(saved.map((item) => item.slug));
    const seen = readSeenSkillDrafts();
    const fresh = drafts.filter(
      (item) => !savedSlugs.has(item.slug) && !seen.has(skillDraftKey(item)),
    );
    for (const item of fresh) {
      host.prepend(renderSkillEvolutionCard(item, deps, repaint));
    }
    if (saved.length > 0) {
      host.append(renderSavedSkillsBlock(saved, deps, repaint));
    }
  });
}
