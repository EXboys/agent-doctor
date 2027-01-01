/**
 * "Waiting for you" rows on the schedule page: one line per suggestion that
 * needs a yes or no. Details, value and drafts live in the side panel.
 */

import { getLocale, t } from "../../i18n";
import { svg, TASK_STATE_ICONS } from "../task-icons";
import { decideProposal, proposalPhase, proposalProblem, type DecideDeps } from "./decide";
import { resolveProposalCategory, resolveProposalRisk } from "./plan";
import { listPendingPlans } from "./plan-store";
import type { DailyPlan, ProposalCategory, TaskProposal } from "./types";

export type PlanCardDeps = DecideDeps & {
  /** Redraw the page after a decision. */
  refresh: () => void;
  onOpenRun?: () => void;
  waitingChoice?: boolean;
  selectedProposalId?: string | null;
  onSelectProposal: (proposal: TaskProposal, plan: DailyPlan) => void;
};

const CATEGORY_ICONS: Record<ProposalCategory, string> = {
  project: svg(
    '<path d="M2 4.25c0-.7.55-1.25 1.25-1.25h3l1.5 1.75h5c.7 0 1.25.55 1.25 1.25v5.75c0 .7-.55 1.25-1.25 1.25h-9.5C2.55 13 2 12.45 2 11.75v-7.5Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>',
  ),
  knowledge: svg(
    '<path d="M8 4.25C6.7 3.2 4.9 2.9 2.25 3v9.25c2.65-.1 4.45.2 5.75 1.25 1.3-1.05 3.1-1.35 5.75-1.25V3C11.1 2.9 9.3 3.2 8 4.25Zm0 0v9.25" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>',
  ),
  memory: svg(
    '<path d="M4 2.5h8v11L8 10.75 4 13.5v-11Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>',
  ),
  skill: svg(
    '<path d="M8 1.75 9.65 6.35 14.25 8 9.65 9.65 8 14.25 6.35 9.65 1.75 8 6.35 6.35 8 1.75Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>',
  ),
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

function pendingRow(opts: {
  icon: string;
  iconLabel: string;
  iconClass: string;
  title: string;
  note?: { text: string; tone: "muted" | "warn" | "error" } | null;
  project?: string;
  actions: HTMLElement[];
  onSelect: () => void;
}): HTMLElement {
  const row = document.createElement("div");
  row.className = "chat-task-row chat-proposal-row";
  row.dataset.pendingItem = "1";
  row.addEventListener("click", (event) => {
    if ((event.target as HTMLElement).closest("button")) return;
    opts.onSelect();
  });

  const icon = document.createElement("span");
  icon.className = `chat-task-row-icon ${opts.iconClass}`;
  icon.setAttribute("role", "img");
  icon.setAttribute("aria-label", opts.iconLabel);
  icon.title = opts.iconLabel;
  icon.innerHTML = opts.icon;

  const main = document.createElement("div");
  main.className = "chat-task-row-main";
  const title = document.createElement("button");
  title.type = "button";
  title.className = "chat-schedules-title-btn";
  title.textContent = opts.title;
  title.title = opts.title;
  title.addEventListener("click", opts.onSelect);
  main.append(title);
  if (opts.note) {
    const note = document.createElement("span");
    note.className = `chat-task-row-note is-${opts.note.tone}`;
    note.textContent = opts.note.text;
    main.append(note);
  }

  const side = document.createElement("div");
  side.className = "chat-task-row-side";
  if (opts.project) {
    const project = document.createElement("span");
    project.className = "chat-task-row-project";
    project.textContent = opts.project;
    project.title = opts.project;
    side.append(project);
  }

  const action = document.createElement("span");
  action.className = "chat-task-row-action";
  action.append(...opts.actions);
  row.append(icon, main, side, action);
  return row;
}

function lineBtn(label: string, onClick: () => void): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "chat-line-btn is-primary";
  btn.textContent = label;
  btn.addEventListener("click", onClick);
  return btn;
}

function proposalRow(plan: DailyPlan, proposal: TaskProposal, deps: PlanCardDeps): HTMLElement {
  const zh = getLocale() !== "en";
  const { title } = splitDisplayText(proposal.title, proposal.reason);
  const category = resolveProposalCategory(proposal, zh);
  const phase = proposalPhase(plan, proposal);
  const select = () => deps.onSelectProposal(proposal, plan);

  const decide = (action: "do" | "skip") => {
    const done = decideProposal(plan, proposal, action, deps);
    deps.refresh();
    void done.then(() => deps.refresh());
  };

  const go = lineBtn(phase === "starting" ? t("chat.proposalStarting") : t("chat.proposalDo"), () => {
    // Something hard to undo gets read first; the panel has its own start button.
    if (resolveProposalRisk(proposal, zh).level === "high") select();
    else decide("do");
  });
  go.disabled = phase === "starting";
  go.setAttribute("aria-label", t("chat.proposalDoNamed", { title }));

  const skip = document.createElement("button");
  skip.type = "button";
  skip.className = "chat-task-icon-btn is-pinned";
  skip.disabled = phase === "starting";
  skip.title = t("chat.proposalSkip");
  skip.setAttribute("aria-label", t("chat.proposalSkipNamed", { title }));
  skip.innerHTML =
    '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>';
  skip.addEventListener("click", () => decide("skip"));

  const row = pendingRow({
    icon: CATEGORY_ICONS[category.category],
    iconLabel: category.label,
    iconClass: "is-proposal",
    title,
    note:
      phase === "failed"
        ? { text: proposalProblem(plan, proposal), tone: "error" }
        : proposal.permission === "write_with_backup"
          ? { text: t("chat.proposalEditsFiles"), tone: "warn" }
          : null,
    project: plan.projectName?.trim() || "",
    actions: [go, skip],
    onSelect: select,
  });
  row.dataset.proposalId = proposal.proposalId;
  row.classList.toggle("is-selected", deps.selectedProposalId === proposal.proposalId);
  return row;
}

function waitingChoiceRow(deps: PlanCardDeps): HTMLElement {
  const open = () => deps.onOpenRun?.();
  return pendingRow({
    icon: TASK_STATE_ICONS.waiting,
    iconLabel: t("chat.sessionAwaitingConfirm"),
    iconClass: "is-waiting",
    title: t("chat.proactivePlanEmptyTitle"),
    actions: [lineBtn(t("chat.proactivePlanOpenChoice"), open)],
    onSelect: open,
  });
}

function activeTaskTabFromDom(): "all" | "pending" | "running" | "scheduled" | "done" | "history" {
  const raw = document.querySelector<HTMLElement>("#chat-schedule-subtabs [data-task-tab].is-on")?.dataset.taskTab;
  if (raw === "pending" || raw === "running" || raw === "scheduled" || raw === "done" || raw === "history") return raw;
  return "all";
}

export function syncPendingStageVisibility(
  taskTab: "all" | "pending" | "running" | "scheduled" | "done" | "history" = activeTaskTabFromDom(),
): void {
  const stage = document.querySelector<HTMLElement>("#chat-schedule-stage-pending");
  const head = document.querySelector<HTMLElement>("#chat-schedule-pending-head");
  const plansHost = document.querySelector<HTMLElement>("#chat-proactive-plans");
  const waitingBox = document.querySelector<HTMLElement>("#chat-schedules-waiting");
  const pendingEmpty = document.querySelector<HTMLElement>("#chat-schedules-pending-empty");
  const countEl = document.querySelector<HTMLElement>("#chat-schedules-pending-col-count");
  const tabCountEl = document.querySelector<HTMLElement>("#chat-task-tab-count-pending");
  if (!stage || !plansHost) return;

  const pendingRows = plansHost.querySelectorAll('[data-pending-item="1"]').length;
  const waitingRows = waitingBox && !waitingBox.hidden ? waitingBox.children.length : 0;
  const pendingCount = pendingRows + waitingRows;

  const allowInTab = taskTab === "all" || taskTab === "pending";
  stage.hidden = !allowInTab || (taskTab === "all" && pendingCount === 0);
  plansHost.hidden = plansHost.children.length === 0;
  if (pendingEmpty) {
    pendingEmpty.hidden = !(taskTab === "pending" && pendingCount === 0);
  }
  if (head) {
    head.hidden = taskTab === "pending" || pendingCount === 0;
  }
  if (countEl) {
    countEl.textContent = String(pendingCount);
    countEl.hidden = pendingCount === 0;
  }
  if (tabCountEl) {
    tabCountEl.textContent = String(pendingCount);
    tabCountEl.hidden = pendingCount === 0;
  }
}

/** Paint what needs a decision. Learned habits live on the roles page. */
export function paintPendingPlans(deps: PlanCardDeps): void {
  const host = document.querySelector<HTMLElement>("#chat-proactive-plans");
  if (!host) return;
  const rows = listPendingPlans().flatMap((plan) =>
    plan.proposals.map((proposal) => proposalRow(plan, proposal, deps)),
  );
  if (rows.length === 0 && deps.waitingChoice) rows.push(waitingChoiceRow(deps));
  host.replaceChildren(...rows);
  syncPendingStageVisibility();
}
