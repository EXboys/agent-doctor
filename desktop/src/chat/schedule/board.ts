/** Board, list flow, filters, and the detail drawer. */

import { setAgentBrandIcon } from "../../agent-brand";
import type { ChatSession } from "../types";
import { getLocale, t } from "../../i18n";
import { isChatRunning } from "../live-runs";
import {
  collectRecentDoneRuns,
  collectWaitingSchedules,
  summarizeSchedulePrompt,
} from "./flow";
import { getScheduleBinding } from "../proactive/schedule-bindings";
import { describeDispatchDecision, taskKindLabel } from "../proactive/brain";
import { getSessionDispatch } from "../proactive/dispatch-ledger";
import {
  applyPlanDecision,
  approvedProposalsToTasks,
  resolveProposalRisk,
} from "../proactive/plan";
import {
  clearPendingPlan,
  listPendingPlans,
  removeProposalFromPendingPlan,
  syncProposalDecisionToCloud,
} from "../proactive/plan-store";
import type { DailyPlan, TaskProposal } from "../proactive/types";
import {
  pageEl,
  waitingListEl,
  pendingColCountEl,
  doneStageEl,
  doneCountEl,
  doneListEl,
  doneEmptyEl,
  viewToggleEl,
  drawerEl,
  drawerBackdropEl,
  runtimeChipsEl,
} from "./dom";
import { scheduleState, SCHEDULE_VIEW_KEY } from "./state";
import { makeAgentBadge, openForm } from "./form";
import { computerName, dailyPlanPromptText, formatDoneTime, freqSummary, isDailyPlanSchedule, isScheduleWaiting, isSettledOnceSchedule, runtimeDisplayLabel, scheduleTimeLabel, statusLabel } from "./format";
import { findScheduleSession, openScheduleSession, paintSchedules, removeSchedule, runNow, toggleSchedule } from "./manage";
import { dailyPlanWaitingChoice, paintPlans, planCardDeps, syncScenesSection } from "./proactive-ui";

export function applyScheduleView(next: "board" | "list", persist = false): void {
  scheduleState.scheduleView = next;
  if (persist) {
    try {
      localStorage.setItem(SCHEDULE_VIEW_KEY, next);
    } catch {
      /* ignore */
    }
  }
  const page = pageEl();
  page?.classList.toggle("is-board-view", next === "board");
  page?.classList.toggle("is-list-view", next === "list");
  const toggle = viewToggleEl();
  if (toggle) {
    const boardIcon = toggle.querySelector<SVGElement>('[data-view-icon="board"]');
    const listIcon = toggle.querySelector<SVGElement>('[data-view-icon="list"]');
    if (boardIcon) boardIcon.style.display = next === "board" ? "" : "none";
    if (listIcon) listIcon.style.display = next === "list" ? "" : "none";
    const zh = getLocale() !== "en";
    const label =
      next === "board"
        ? zh
          ? "当前：看板视图（点击切换为列表）"
          : "Board view (click to switch to list)"
        : zh
          ? "当前：列表视图（点击切换为看板）"
          : "List view (click to switch to board)";
    toggle.title = label;
    toggle.setAttribute("aria-label", label);
  }
  paintFlowSections();
}

export function paintFlowSections(): void {
  const pendingPlans = listPendingPlans();
  const waitingRuns = collectWaitingSchedules({
    schedules: scheduleState.schedulesCache,
    findSession: findScheduleSession,
    isWaiting: isScheduleWaiting,
    skipSchedule: (schedule) => isDailyPlanSchedule(schedule),
  });
  const doneRuns = collectRecentDoneRuns({
    schedules: scheduleState.schedulesCache,
    findSession: findScheduleSession,
    isRunning: isChatRunning,
    isWaiting: isScheduleWaiting,
  });

  const waitingBox = waitingListEl();
  if (waitingBox) {
    waitingBox.replaceChildren();
    waitingBox.hidden = waitingRuns.length === 0;
    for (const item of waitingRuns) {
      const row = document.createElement("div");
      row.className = "chat-schedules-waiting-row";
      if (scheduleState.drawerSelection?.kind === "schedule" && scheduleState.drawerSelection.scheduleId === item.schedule.id) {
        row.classList.add("is-selected");
      }
      row.addEventListener("click", (event) => {
        if ((event.target as HTMLElement).closest("button")) return;
        selectScheduleCard(item.schedule.id);
      });
      const copy = document.createElement("div");
      copy.className = "chat-schedules-waiting-copy";
      const title = document.createElement("strong");
      title.textContent = item.schedule.title || item.schedule.prompt.slice(0, 32);
      const hint = document.createElement("span");
      hint.textContent = t("chat.schedulesWaitingChoice");
      copy.append(title, hint);
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "chat-schedules-primary";
      btn.textContent = t("chat.schedulesWaitingAction");
      btn.addEventListener("click", () => openScheduleSession(item.session));
      row.append(copy, btn);
      waitingBox.append(row);
    }
  }

  const filteredDoneRuns = doneRuns.filter((run) =>
    matchesActiveFilter(run.session.workspaceName?.trim() || "", run.session.runtime || ""),
  );
  const doneScheduleIds = new Set(doneRuns.map((run) => run.schedule.id));
  const settledOnceWithoutRun = scheduleState.schedulesCache.filter((s) => {
    if (!isSettledOnceSchedule(s) || doneScheduleIds.has(s.id)) return false;
    const b = getScheduleBinding(s.id, s.chat);
    const m = findScheduleSession(s);
    return matchesActiveFilter(
      b?.projectName || m?.workspaceName?.trim() || "",
      b?.runtime || m?.runtime || "",
    );
  });
  const doneOneShots = oneShotTaskSessions().filter(
    (s) =>
      !isChatRunning(s.id) &&
      s.messages.some((m) => m.role === "assistant" && m.content.trim().length > 0) &&
      matchesActiveFilter(s.workspaceName?.trim() || "", s.runtime || ""),
  );
  const totalDone = filteredDoneRuns.length + doneOneShots.length + settledOnceWithoutRun.length;

  const doneStage = doneStageEl();
  const doneList = doneListEl();
  const doneCount = doneCountEl();
  const doneEmpty = doneEmptyEl();
  if (doneStage && doneList) {
    doneList.replaceChildren();
    const showEmptyInBoard = scheduleState.scheduleView === "board" && totalDone === 0;
    doneStage.hidden = scheduleState.scheduleView === "list" && totalDone === 0;
    doneList.hidden = totalDone === 0;
    if (doneEmpty) doneEmpty.hidden = !showEmptyInBoard;
    if (doneCount) {
      doneCount.textContent = String(totalDone);
      doneCount.hidden = totalDone === 0;
    }
    for (const session of doneOneShots) {
      const row = document.createElement("div");
      row.className = "chat-schedules-done-row";
      if (scheduleState.drawerSelection?.kind === "session" && scheduleState.drawerSelection.sessionId === session.id) {
        row.classList.add("is-selected");
      }
      row.addEventListener("click", (event) => {
        if ((event.target as HTMLElement).closest("button")) return;
        selectSessionCard(session.id);
      });
      const copy = document.createElement("div");
      copy.className = "chat-schedules-done-copy";
      const metaTop = document.createElement("div");
      metaTop.className = "chat-schedules-card-meta-top";
      const voiceSessionIds = new Set(
        (scheduleState.deps.liveTasks?.() ?? []).map((item) => item.sessionId),
      );
      const tag = document.createElement("span");
      tag.className = "chat-schedules-card-tag";
      const baseTag = session.workspaceName?.trim() || t("chat.scheduleModeOnce");
      tag.textContent = voiceSessionIds.has(session.id)
        ? `${t("chat.autonomyVoiceBoardTag")} · ${baseTag}`
        : baseTag;
      const badge = document.createElement("span");
      badge.className = "chat-schedules-status is-done";
      badge.textContent = t("chat.schedulesDoneOk");
      metaTop.append(tag, badge);

      const top = document.createElement("div");
      top.className = "chat-schedules-topline";
      const titleBtn = document.createElement("button");
      titleBtn.type = "button";
      titleBtn.className = "chat-schedules-title-btn";
      titleBtn.textContent = session.title || t("chat.scheduleModeOnce");
      titleBtn.addEventListener("click", () => selectSessionCard(session.id));
      top.append(titleBtn);

      const lastReply = [...session.messages]
        .reverse()
        .find((m) => m.role === "assistant" && m.content.trim().length > 0);
      const summary = document.createElement("p");
      summary.className = "chat-schedules-done-summary";
      summary.textContent = (lastReply?.content || "").replace(/\s+/g, " ").trim().slice(0, 120);

      const cardFoot = document.createElement("div");
      cardFoot.className = "chat-schedules-card-foot";
      const owner = document.createElement("span");
      owner.className = "chat-schedules-card-owner";
      const dispatchRole = getSessionDispatch(session.id)?.roleLabel;
      if (session.runtime) {
        const rtLabel = runtimeDisplayLabel(session.runtime);
        owner.append(
          makeAgentBadge(session.runtime, dispatchRole ? `${dispatchRole} · ${rtLabel}` : rtLabel),
        );
      } else if (dispatchRole) {
        owner.textContent = dispatchRole;
      }
      const time = document.createElement("span");
      time.className = "chat-schedules-card-when";
      time.textContent = formatDoneTime(lastReply?.at ?? session.updatedAt);
      cardFoot.append(owner, time);

      copy.append(metaTop, top, summary, cardFoot);
      row.append(copy);
      doneList.append(row);
    }
    for (const run of filteredDoneRuns) {
      const row = document.createElement("div");
      row.className = "chat-schedules-done-row";
      if (scheduleState.drawerSelection?.kind === "schedule" && scheduleState.drawerSelection.scheduleId === run.schedule.id) {
        row.classList.add("is-selected");
      }
      row.addEventListener("click", (event) => {
        if ((event.target as HTMLElement).closest("button")) return;
        selectScheduleCard(run.schedule.id);
      });

      const copy = document.createElement("div");
      copy.className = "chat-schedules-done-copy";

      const metaTop = document.createElement("div");
      metaTop.className = "chat-schedules-card-meta-top";
      const tag = document.createElement("span");
      tag.className = "chat-schedules-card-tag";
      tag.textContent = run.session.workspaceName?.trim() || freqSummary(run.schedule);
      const badge = document.createElement("span");
      badge.className = `chat-schedules-status ${run.ok ? "is-done" : "is-failed"}`;
      badge.textContent = run.ok ? t("chat.schedulesDoneOk") : t("chat.schedulesDoneFailed");
      metaTop.append(tag, badge);

      const top = document.createElement("div");
      top.className = "chat-schedules-topline";
      const titleBtn = document.createElement("button");
      titleBtn.type = "button";
      titleBtn.className = "chat-schedules-title-btn";
      titleBtn.textContent = isDailyPlanSchedule(run.schedule)
        ? t("chat.proactivePlanEmptyTitle")
        : run.schedule.title || run.schedule.prompt.slice(0, 32);
      titleBtn.addEventListener("click", () => {
        if (scheduleState.scheduleView === "board") selectScheduleCard(run.schedule.id);
        else openScheduleSession(run.session);
      });
      top.append(titleBtn);

      const summary = document.createElement("p");
      summary.className = "chat-schedules-done-summary";
      summary.textContent = run.summary;

      const cardFoot = document.createElement("div");
      cardFoot.className = "chat-schedules-card-foot";
      const owner = document.createElement("span");
      owner.className = "chat-schedules-card-owner";
      const doneRuntimeId = run.session.runtime || "";
      if (doneRuntimeId) {
        owner.append(makeAgentBadge(doneRuntimeId, runtimeDisplayLabel(doneRuntimeId)));
      } else {
        owner.textContent = computerName(run.schedule.client_id, run.schedule.client_name);
      }
      const time = document.createElement("span");
      time.className = "chat-schedules-card-when";
      time.textContent = formatDoneTime(run.completedAt);
      cardFoot.append(owner, time);

      copy.append(metaTop, top, summary, cardFoot);

      const openBtn = document.createElement("button");
      openBtn.type = "button";
      openBtn.className = "chat-schedules-mini chat-schedules-done-open";
      openBtn.textContent = t("chat.schedulesDoneView");
      openBtn.addEventListener("click", () => openScheduleSession(run.session));

      row.append(copy, openBtn);
      doneList.append(row);
    }
    for (const schedule of settledOnceWithoutRun) {
      const row = document.createElement("div");
      row.className = "chat-schedules-done-row";
      if (scheduleState.drawerSelection?.kind === "schedule" && scheduleState.drawerSelection.scheduleId === schedule.id) {
        row.classList.add("is-selected");
      }
      row.addEventListener("click", (event) => {
        if ((event.target as HTMLElement).closest("button")) return;
        selectScheduleCard(schedule.id);
      });

      const binding = getScheduleBinding(schedule.id, schedule.chat);
      const matched = findScheduleSession(schedule);
      const workspaceTag = binding?.projectName || matched?.workspaceName?.trim() || "";
      const runtimeId = binding?.runtime || matched?.runtime || "";

      const copy = document.createElement("div");
      copy.className = "chat-schedules-done-copy";

      const metaTop = document.createElement("div");
      metaTop.className = "chat-schedules-card-meta-top";
      const tag = document.createElement("span");
      tag.className = "chat-schedules-card-tag";
      tag.textContent = workspaceTag || freqSummary(schedule);
      const badge = document.createElement("span");
      const ok = schedule.last_status === "done";
      badge.className = `chat-schedules-status ${ok ? "is-done" : "is-failed"}`;
      badge.textContent = statusLabel(schedule.last_status, schedule.enabled, schedule.freq);
      metaTop.append(tag, badge);

      const top = document.createElement("div");
      top.className = "chat-schedules-topline";
      const titleBtn = document.createElement("button");
      titleBtn.type = "button";
      titleBtn.className = "chat-schedules-title-btn";
      titleBtn.textContent = schedule.title || schedule.prompt.slice(0, 32);
      titleBtn.addEventListener("click", () => selectScheduleCard(schedule.id));
      top.append(titleBtn);

      const summary = document.createElement("p");
      summary.className = "chat-schedules-done-summary";
      summary.textContent = summarizeSchedulePrompt(
        isDailyPlanSchedule(schedule) ? dailyPlanPromptText(schedule.prompt) : schedule.prompt,
      );

      const cardFoot = document.createElement("div");
      cardFoot.className = "chat-schedules-card-foot";
      const owner = document.createElement("span");
      owner.className = "chat-schedules-card-owner";
      if (runtimeId) {
        owner.append(makeAgentBadge(runtimeId, runtimeDisplayLabel(runtimeId)));
      } else {
        owner.textContent = computerName(schedule.client_id, schedule.client_name);
      }
      const time = document.createElement("span");
      time.className = "chat-schedules-card-when";
      time.textContent = formatDoneTime(schedule.last_run_at || schedule.next_run_at);
      cardFoot.append(owner, time);

      copy.append(metaTop, top, summary, cardFoot);
      row.append(copy);
      doneList.append(row);
    }
  }

  const pendingItemCount =
    pendingPlans.reduce((sum, plan) => sum + plan.proposals.length, 0) +
    waitingRuns.length +
    (dailyPlanWaitingChoice() ? 1 : 0);
  const pendingColCount = pendingColCountEl();
  if (pendingColCount) {
    pendingColCount.textContent = String(pendingItemCount);
    pendingColCount.hidden = pendingItemCount === 0;
  }
  paintScheduleDrawer();
  syncScenesSection();
}

export function syncProposalSelectionHighlight(): void {
  const selectedId =
    scheduleState.drawerSelection?.kind === "proposal" ? scheduleState.drawerSelection.proposal.proposalId : null;
  document.querySelectorAll<HTMLElement>(".chat-proactive-plan-item").forEach((el) => {
    el.classList.toggle("is-selected", selectedId !== null && el.dataset.proposalId === selectedId);
  });
}

export function selectScheduleCard(scheduleId: string): void {
  scheduleState.drawerSelection =
    scheduleState.drawerSelection?.kind === "schedule" && scheduleState.drawerSelection.scheduleId === scheduleId
      ? null
      : { kind: "schedule", scheduleId };
  syncProposalSelectionHighlight();
  paintSchedules();
}

export function selectSessionCard(sessionId: string): void {
  scheduleState.drawerSelection =
    scheduleState.drawerSelection?.kind === "session" && scheduleState.drawerSelection.sessionId === sessionId
      ? null
      : { kind: "session", sessionId };
  syncProposalSelectionHighlight();
  paintSchedules();
}

export function selectProposalCard(proposal: TaskProposal, plan: DailyPlan): void {
  scheduleState.drawerSelection =
    scheduleState.drawerSelection?.kind === "proposal" &&
    scheduleState.drawerSelection.proposal.proposalId === proposal.proposalId
      ? null
      : { kind: "proposal", plan, proposal };
  syncProposalSelectionHighlight();
  paintSchedules();
}

export function closeScheduleDrawer(): void {
  if (scheduleState.drawerSelection === null) return;
  scheduleState.drawerSelection = null;
  scheduleState.drawerRunNote = null;
  syncProposalSelectionHighlight();
  paintSchedules();
}

export function oneShotTaskSessions(): ChatSession[] {
  const voiceIds = new Set((scheduleState.deps.liveTasks?.() ?? []).map((item) => item.sessionId));
  return scheduleState.deps
    .sessions()
    .filter(
      (s) =>
        (s.channelKey?.trim() ?? "").startsWith("phone:task-") || voiceIds.has(s.id),
    )
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

export function matchesActiveFilter(projectName: string, runtimeId: string): boolean {
  if (scheduleState.filterProject && projectName !== scheduleState.filterProject) return false;
  if (scheduleState.filterRuntime && runtimeId !== scheduleState.filterRuntime) return false;
  return true;
}



export function makeFolderIcon(): HTMLElement {
  const span = document.createElement("span");
  span.className = "chat-schedule-filter-icon";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML =
    '<svg width="13" height="13" viewBox="0 0 16 16" fill="none"><path d="M2 4.25A1.25 1.25 0 0 1 3.25 3h3.1c.36 0 .7.16.94.44l.9 1.06h4.56A1.25 1.25 0 0 1 14 5.75v6A1.25 1.25 0 0 1 12.75 13h-9.5A1.25 1.25 0 0 1 2 11.75v-7.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>';
  return span;
}

export function makeBotIcon(): HTMLElement {
  const span = document.createElement("span");
  span.className = "chat-schedule-filter-icon";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML =
    '<svg width="13" height="13" viewBox="0 0 16 16" fill="none"><rect x="2.5" y="4.5" width="11" height="8.5" rx="2.2" stroke="currentColor" stroke-width="1.25"/><path d="M8 2v2.5M5.75 8.5h.01M10.25 8.5h.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>';
  return span;
}

export function makeChevronIcon(): HTMLElement {
  const span = document.createElement("span");
  span.className = "chat-schedule-filter-chevron";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML =
    '<svg width="11" height="11" viewBox="0 0 12 12" fill="none"><path d="M2.5 4.5L6 8l3.5-3.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  return span;
}

export function paintFilterBar(): void {
  const host = document.querySelector<HTMLElement>("#chat-schedule-filters");
  if (!host) return;
  const projects = new Set<string>(Object.keys(scheduleState.deps.workspaceDoc()?.workspaces ?? {}));
  const runtimes = new Set<string>(scheduleState.installedAgentsCache.map((a) => a.id).filter(Boolean));
  for (const s of scheduleState.schedulesCache) {
    const b = getScheduleBinding(s.id, s.chat);
    const m = findScheduleSession(s);
    const p = b?.projectName || m?.workspaceName?.trim() || "";
    const r = b?.runtime || m?.runtime || "";
    if (p) projects.add(p);
    if (r) runtimes.add(r);
  }
  for (const s of oneShotTaskSessions()) {
    const p = s.workspaceName?.trim() || "";
    const r = s.runtime || "";
    if (p) projects.add(p);
    if (r) runtimes.add(r);
  }

  if (projects.size === 0 && runtimes.size === 0) {
    scheduleState.filterProject = "";
    scheduleState.filterRuntime = "";
    scheduleState.openFilterMenu = null;
    host.hidden = true;
    host.replaceChildren();
    return;
  }

  if (scheduleState.filterProject && !projects.has(scheduleState.filterProject)) scheduleState.filterProject = "";
  if (scheduleState.filterRuntime && !runtimes.has(scheduleState.filterRuntime)) scheduleState.filterRuntime = "";

  const zh = getLocale() !== "en";
  host.hidden = false;
  host.replaceChildren();

  const buildDropdown = (opts: {
    kind: "project" | "runtime";
    activeValue: string;
    triggerIcon: HTMLElement;
    triggerLabel: string;
    items: Array<{ value: string; label: string; runtimeId?: string }>;
    onPick: (value: string) => void;
  }) => {
    const wrap = document.createElement("div");
    wrap.className = "chat-schedule-filter-dropdown";
    const isOpen = scheduleState.openFilterMenu === opts.kind;

    const trigger = document.createElement("button");
    trigger.type = "button";
    trigger.className = "chat-schedule-filter-trigger";
    trigger.classList.toggle("is-active", Boolean(opts.activeValue));
    trigger.setAttribute("aria-expanded", isOpen ? "true" : "false");
    const labelSpan = document.createElement("span");
    labelSpan.textContent = opts.triggerLabel;
    trigger.append(opts.triggerIcon, labelSpan, makeChevronIcon());
    trigger.addEventListener("click", (event) => {
      event.stopPropagation();
      scheduleState.openFilterMenu = isOpen ? null : opts.kind;
      paintFilterBar();
    });
    wrap.append(trigger);

    if (isOpen) {
      const menu = document.createElement("div");
      menu.className = "chat-schedule-filter-menu";
      menu.setAttribute("role", "listbox");
      for (const item of opts.items) {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "chat-schedule-filter-option";
        const selected = item.value === opts.activeValue;
        btn.classList.toggle("is-selected", selected);
        const left = document.createElement("span");
        left.className = "chat-schedule-filter-option-left";
        if (item.runtimeId) {
          const ic = document.createElement("span");
          ic.className = "chat-schedules-agent-icon";
          setAgentBrandIcon(ic, item.runtimeId);
          left.append(ic);
        } else if (opts.kind === "project" && item.value) {
          left.append(makeFolderIcon());
        } else if (opts.kind === "runtime") {
          left.append(makeBotIcon());
        } else {
          left.append(makeFolderIcon());
        }
        const txt = document.createElement("span");
        txt.textContent = item.label;
        left.append(txt);
        btn.append(left);
        if (selected) {
          const check = document.createElement("span");
          check.className = "chat-schedule-filter-check";
          check.textContent = "✓";
          btn.append(check);
        }
        btn.addEventListener("click", (event) => {
          event.stopPropagation();
          scheduleState.openFilterMenu = null;
          opts.onPick(item.value);
        });
        menu.append(btn);
      }
      wrap.append(menu);
    }

    return wrap;
  };

  if (projects.size > 0) {
    host.append(
      buildDropdown({
        kind: "project",
        activeValue: scheduleState.filterProject,
        triggerIcon: makeFolderIcon(),
        triggerLabel: scheduleState.filterProject
          ? `${zh ? "项目：" : "Project: "}${scheduleState.filterProject}`
          : zh
            ? "项目：全部"
            : "Project: All",
        items: [
          { value: "", label: zh ? "全部项目" : "All projects" },
          ...[...projects].sort().map((p) => ({ value: p, label: p })),
        ],
        onPick: (val) => {
          scheduleState.filterProject = val;
          paintSchedules();
        },
      }),
    );
  }

  if (runtimes.size > 0) {
    let rtIcon: HTMLElement;
    if (scheduleState.filterRuntime) {
      rtIcon = document.createElement("span");
      rtIcon.className = "chat-schedules-agent-icon";
      setAgentBrandIcon(rtIcon, scheduleState.filterRuntime);
    } else {
      rtIcon = makeBotIcon();
    }
    host.append(
      buildDropdown({
        kind: "runtime",
        activeValue: scheduleState.filterRuntime,
        triggerIcon: rtIcon,
        triggerLabel: scheduleState.filterRuntime
          ? `${zh ? "助手：" : "Agent: "}${runtimeDisplayLabel(scheduleState.filterRuntime)}`
          : zh
            ? "助手：全部"
            : "Agent: All",
        items: [
          { value: "", label: zh ? "全部助手" : "All agents" },
          ...[...runtimes]
            .sort()
            .map((rt) => ({ value: rt, label: runtimeDisplayLabel(rt), runtimeId: rt })),
        ],
        onPick: (val) => {
          scheduleState.filterRuntime = val;
          paintSchedules();
        },
      }),
    );
  }

  if (scheduleState.filterProject || scheduleState.filterRuntime) {
    const clearBtn = document.createElement("button");
    clearBtn.type = "button";
    clearBtn.className = "chat-schedule-filter-clear";
    clearBtn.textContent = zh ? "清除筛选" : "Clear";
    clearBtn.addEventListener("click", () => {
      scheduleState.filterProject = "";
      scheduleState.filterRuntime = "";
      scheduleState.openFilterMenu = null;
      paintSchedules();
    });
    host.append(clearBtn);
  }
}

export function buildDrawerFollowUpBar(sessionId: string, running: boolean): HTMLElement {
  const form = document.createElement("form");
  form.className = "chat-schedule-drawer-followup";
  const input = document.createElement("input");
  input.type = "text";
  input.className = "chat-schedule-drawer-followup-input";
  input.placeholder = t("chat.scheduleDrawerFollowPlaceholder");
  input.disabled = running;
  const sendBtn = document.createElement("button");
  sendBtn.type = "submit";
  sendBtn.className = "chat-schedules-primary";
  sendBtn.textContent = t("chat.scheduleDrawerFollowSend");
  sendBtn.disabled = running;

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const text = input.value.trim();
    if (!text || running) return;
    input.disabled = true;
    sendBtn.disabled = true;
    void scheduleState.deps
      .sendFollowUp?.(sessionId, text)
      .then((ok) => {
        if (ok) {
          input.value = "";
          scheduleState.deps.setStatus(t("chat.scheduleDrawerFollowSent"), "ok");
          paintSchedules();
        } else {
          input.disabled = false;
          sendBtn.disabled = false;
        }
      })
      .catch(() => {
        input.disabled = false;
        sendBtn.disabled = false;
      });
  });

  form.append(input, sendBtn);
  return form;
}

export function paintScheduleDrawer(): void {
  const box = drawerEl();
  const backdrop = drawerBackdropEl();
  if (!box) return;
  if (scheduleState.drawerSelection === null) {
    box.hidden = true;
    if (backdrop) backdrop.hidden = true;
    box.replaceChildren();
    return;
  }

  const zh = getLocale() === "zh";

  if (scheduleState.drawerSelection.kind === "proposal") {
    const { plan, proposal } = scheduleState.drawerSelection;
    box.hidden = false;
    if (backdrop) backdrop.hidden = false;
    box.replaceChildren();

    const head = document.createElement("div");
    head.className = "chat-schedule-drawer-head";
    const crumb = document.createElement("span");
    crumb.className = "chat-schedule-drawer-crumb";
    crumb.textContent = [plan.projectName?.trim(), t("chat.proactivePlanHeading")]
      .filter(Boolean)
      .join(" › ");
    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "chat-schedule-drawer-close";
    closeBtn.setAttribute("aria-label", zh ? "关闭详情" : "Close details");
    closeBtn.textContent = "×";
    closeBtn.addEventListener("click", () => closeScheduleDrawer());
    head.append(crumb, closeBtn);

    const body = document.createElement("div");
    body.className = "chat-schedule-drawer-body";

    const heading = document.createElement("h3");
    heading.className = "chat-schedule-drawer-title";
    heading.textContent = (proposal.title || "").trim() || t("chat.proactivePlanHeading");

    const chips = document.createElement("div");
    chips.className = "chat-schedule-drawer-chips";
    const risk = resolveProposalRisk(proposal, zh);
    const riskChip = document.createElement("span");
    riskChip.className = `chat-proactive-plan-risk is-${risk.level}`;
    riskChip.textContent = risk.label;
    chips.append(riskChip);
    const permChip = document.createElement("span");
    permChip.className = `chat-proactive-plan-perm is-${proposal.permission}`;
    permChip.textContent =
      proposal.permission === "write_with_backup"
        ? t("chat.proactivePlanWriteBackup")
        : t("chat.proactivePlanReadonly");
    chips.append(permChip);
    const hasDraft = Boolean(proposal.draftContent || proposal.draftSummary);
    if (hasDraft) {
      const draftChip = document.createElement("span");
      draftChip.className = "chat-proactive-plan-draft-badge";
      draftChip.textContent = zh ? "草稿已备好" : "Draft ready";
      chips.append(draftChip);
    }
    if (proposal.draftCheck) {
      const checkChip = document.createElement("span");
      checkChip.className = "chat-schedule-drawer-chip";
      checkChip.textContent = proposal.draftCheck;
      chips.append(checkChip);
    }
    for (const label of [
      plan.date || "",
      plan.projectName?.trim() || "",
      plan.computerName || "",
    ].filter(Boolean)) {
      const chip = document.createElement("span");
      chip.className = "chat-schedule-drawer-chip";
      chip.textContent = label;
      chips.append(chip);
    }

    body.append(heading, chips);

    const assessBox = document.createElement("div");
    assessBox.className = `chat-schedule-drawer-assess is-${risk.level}`;
    const valueRow = document.createElement("div");
    valueRow.className = "chat-schedule-drawer-assess-row";
    const valueKey = document.createElement("strong");
    valueKey.textContent = zh ? "价值" : "Value";
    const valueVal = document.createElement("span");
    valueVal.textContent =
      proposal.expectedValue?.trim() ||
      proposal.draftSummary?.trim() ||
      proposal.reason?.trim() ||
      (zh ? "推进当前项目里还没收尾的事项" : "Closes an open loop in this project");
    valueRow.append(valueKey, valueVal);

    const riskRow = document.createElement("div");
    riskRow.className = `chat-schedule-drawer-assess-row is-risk is-${risk.level}`;
    const riskKey = document.createElement("strong");
    riskKey.textContent = zh ? "风险" : "Risk";
    const riskVal = document.createElement("span");
    riskVal.textContent = `${risk.label} · ${risk.note}`;
    riskRow.append(riskKey, riskVal);

    assessBox.append(valueRow, riskRow);
    body.append(assessBox);

    const reasonText = (proposal.reason || "").trim();
    if (reasonText) {
      const sec = document.createElement("h4");
      sec.className = "chat-schedule-drawer-section";
      sec.textContent = zh ? "建议说明" : "Why this matters";
      const p = document.createElement("p");
      p.className = "chat-schedule-drawer-prompt";
      p.textContent = reasonText;
      body.append(sec, p);
    }

    if (hasDraft) {
      const draftHead = document.createElement("h4");
      draftHead.className = "chat-schedule-drawer-section";
      draftHead.textContent = zh ? "已准备好的草稿（未改动原文件）" : "Ready draft (workspace untouched)";
      const draftBox = document.createElement("div");
      draftBox.className = "chat-schedule-drawer-draft";
      if (proposal.draftSummary) {
        const sum = document.createElement("p");
        sum.className = "chat-schedule-drawer-draft-summary";
        sum.textContent = proposal.draftSummary;
        draftBox.append(sum);
      }
      if (proposal.draftContent) {
        const pre = document.createElement("pre");
        pre.className = "chat-schedule-drawer-draft-body";
        pre.textContent = proposal.draftContent;
        draftBox.append(pre);
      }
      body.append(draftHead, draftBox);
    }

    const taskPrompt = (proposal.toTask?.prompt || "").trim();
    if (taskPrompt && taskPrompt !== reasonText && taskPrompt !== (proposal.title || "").trim()) {
      const sec = document.createElement("h4");
      sec.className = "chat-schedule-drawer-section";
      sec.textContent = zh ? "将要执行的内容" : "Planned prompt";
      const p = document.createElement("p");
      p.className = "chat-schedule-drawer-prompt";
      p.textContent = taskPrompt;
      body.append(sec, p);
    }

    const foot = document.createElement("div");
    foot.className = "chat-schedule-drawer-foot";
    const startOneBtn = document.createElement("button");
    startOneBtn.type = "button";
    startOneBtn.className = "chat-schedules-primary";
    startOneBtn.textContent = hasDraft
      ? zh
        ? "一键采纳"
        : "Adopt draft"
      : zh
        ? "开始做这一项"
        : "Run this item";
    startOneBtn.addEventListener("click", () => {
      const now = new Date();
      const applied = applyPlanDecision(plan, {
        planId: plan.planId,
        approvedIds: [proposal.proposalId],
        rejectedIds: [],
        decidedVia: "desktop",
        decidedAtMs: now.getTime(),
      });
      const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
      const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
      const tasks = approvedProposalsToTasks(applied.plan, tz, hhmm).map((task) =>
        proposal.draftContent
          ? {
              ...task,
              prompt: `请直接按我确认采纳的以下草稿落地执行，不需要重新调研；完成后用一句话说明结果：\n\n${proposal.draftContent}`,
            }
          : task,
      );
      if (plan.proposals.length <= 1) clearPendingPlan("", plan.planId);
      else removeProposalFromPendingPlan(plan.planId, proposal.proposalId);
      syncProposalDecisionToCloud(plan.planId, proposal.proposalId, "dispatched");
      closeScheduleDrawer();
      planCardDeps().onApproved(tasks, applied.plan);
    });
    if (proposal.draftContent) {
      const copyBtn = document.createElement("button");
      copyBtn.type = "button";
      copyBtn.className = "chat-schedules-mini";
      copyBtn.textContent = zh ? "复制草稿" : "Copy draft";
      copyBtn.addEventListener("click", () => {
        void navigator.clipboard
          ?.writeText(proposal.draftContent || "")
          .then(() => scheduleState.deps.setStatus(zh ? "草稿已复制到剪贴板。" : "Draft copied.", "ok"))
          .catch(() => {});
      });
      foot.append(startOneBtn, copyBtn);
    } else {
      foot.append(startOneBtn);
    }
    const discardBtn = document.createElement("button");
    discardBtn.type = "button";
    discardBtn.className = "chat-schedules-mini";
    discardBtn.textContent = hasDraft ? (zh ? "丢弃" : "Discard") : zh ? "这次不做" : "Skip";
    discardBtn.addEventListener("click", () => {
      removeProposalFromPendingPlan(plan.planId, proposal.proposalId);
      syncProposalDecisionToCloud(plan.planId, proposal.proposalId, "reject");
      closeScheduleDrawer();
      paintPlans();
      paintSchedules();
      scheduleState.deps.setStatus(zh ? "已跳过这条建议。" : "Skipped this proposal.", "muted");
    });
    foot.append(discardBtn);

    box.append(head, body, foot);
    return;
  }

  if (scheduleState.drawerSelection.kind === "session") {
    const targetSessionId = scheduleState.drawerSelection.sessionId;
    const session = scheduleState.deps.sessions().find((item) => item.id === targetSessionId);
    if (!session) {
      scheduleState.drawerSelection = null;
      box.hidden = true;
      if (backdrop) backdrop.hidden = true;
      box.replaceChildren();
      return;
    }
    const running = isChatRunning(session.id);
    const workspaceTag = session.workspaceName?.trim() || "";
    const runtimeId = session.runtime || "";
    const runtimeTag = runtimeId ? runtimeDisplayLabel(runtimeId) : "";
    const titleText = session.title || t("chat.scheduleModeOnce");

    box.hidden = false;
    if (backdrop) backdrop.hidden = false;
    box.replaceChildren();

    const head = document.createElement("div");
    head.className = "chat-schedule-drawer-head";
    const crumb = document.createElement("span");
    crumb.className = "chat-schedule-drawer-crumb";
    crumb.textContent = workspaceTag ? `${workspaceTag} › ${titleText}` : titleText;
    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "chat-schedule-drawer-close";
    closeBtn.setAttribute("aria-label", zh ? "关闭详情" : "Close details");
    closeBtn.textContent = "×";
    closeBtn.addEventListener("click", () => closeScheduleDrawer());
    head.append(crumb, closeBtn);

    const body = document.createElement("div");
    body.className = "chat-schedule-drawer-body";
    const heading = document.createElement("h3");
    heading.className = "chat-schedule-drawer-title";
    heading.textContent = titleText;

    const chips = document.createElement("div");
    chips.className = "chat-schedule-drawer-chips";
    const statusChip = document.createElement("span");
    statusChip.className = running
      ? "chat-schedules-status is-running"
      : "chat-schedules-status is-done";
    statusChip.textContent = running ? t("chat.schedulesRunningNow") : t("chat.schedulesDoneOk");
    chips.append(statusChip);
    if (runtimeId) {
      const rtChip = document.createElement("span");
      rtChip.className = "chat-schedule-drawer-chip";
      rtChip.append(makeAgentBadge(runtimeId, runtimeTag));
      chips.append(rtChip);
    }
    if (workspaceTag) {
      const wsChip = document.createElement("span");
      wsChip.className = "chat-schedule-drawer-chip";
      wsChip.textContent = workspaceTag;
      chips.append(wsChip);
    }
    body.append(heading, chips);

    const dispatchRec = getSessionDispatch(session.id);
    if (dispatchRec) {
      const dispatchBox = document.createElement("div");
      dispatchBox.className = `chat-schedule-drawer-dispatch${dispatchRec.fellBack ? " is-fallback" : ""}`;

      const dispatchHead = document.createElement("div");
      dispatchHead.className = "chat-schedule-drawer-dispatch-head";
      const dispatchTitle = document.createElement("span");
      dispatchTitle.className = "chat-schedule-drawer-dispatch-title";
      dispatchTitle.textContent = t("chat.scheduleDrawerDispatchTitle");
      dispatchHead.append(dispatchTitle);

      if (dispatchRec.roleLabel) {
        const roleTag = document.createElement("span");
        roleTag.className = "chat-schedule-drawer-dispatch-pill";
        roleTag.textContent = dispatchRec.roleLabel;
        dispatchHead.append(roleTag);
      }

      const kindTag = document.createElement("span");
      kindTag.className = "chat-schedule-drawer-dispatch-pill";
      kindTag.textContent = taskKindLabel(dispatchRec.taskKind, zh);
      dispatchHead.append(kindTag);

      if (dispatchRec.fellBack) {
        const fbTag = document.createElement("span");
        fbTag.className = "chat-schedule-drawer-dispatch-pill is-fallback";
        fbTag.textContent = t("chat.scheduleDrawerDispatchFallback");
        dispatchHead.append(fbTag);
      }

      const dispatchDesc = document.createElement("p");
      dispatchDesc.className = "chat-schedule-drawer-dispatch-desc";
      dispatchDesc.textContent = describeDispatchDecision(
        {
          runtime: dispatchRec.runtime,
          model: null,
          slotId: dispatchRec.slotId ?? null,
          fellBack: dispatchRec.fellBack,
          reason: dispatchRec.reason,
        },
        runtimeDisplayLabel(dispatchRec.runtime),
        zh,
      );

      dispatchBox.append(dispatchHead, dispatchDesc);
      body.append(dispatchBox);
    }

    const firstUser = session.messages.find((m) => m.role === "user" && m.content.trim());
    if (firstUser) {
      const promptBlock = document.createElement("p");
      promptBlock.className = "chat-schedule-drawer-prompt";
      promptBlock.textContent = firstUser.content.trim();
      body.append(promptBlock);
    }

    const replies = session.messages
      .filter((m) => m.role === "assistant" && m.content.trim().length > 0)
      .slice(-2)
      .reverse();
    if (replies.length > 0) {
      const actHead = document.createElement("h4");
      actHead.className = "chat-schedule-drawer-section";
      actHead.textContent = running
        ? zh
          ? "实时进展"
          : "Live progress"
        : zh
          ? "执行结果"
          : "Result";
      body.append(actHead);
      for (const reply of replies) {
        const card = document.createElement("div");
        card.className = "chat-schedule-drawer-activity";
        const meta = document.createElement("div");
        meta.className = "chat-schedule-drawer-activity-meta";
        const who = document.createElement("strong");
        who.textContent = runtimeTag || "Agent";
        const at = document.createElement("span");
        at.textContent = formatDoneTime(reply.at);
        meta.append(who, at);
        const text = document.createElement("p");
        text.className = "chat-schedule-drawer-activity-text";
        text.textContent = reply.content.trim().slice(0, 600);
        card.append(meta, text);
        body.append(card);
      }
    }

    const foot = document.createElement("div");
    foot.className = "chat-schedule-drawer-foot";
    const openChatBtn = document.createElement("button");
    openChatBtn.type = "button";
    openChatBtn.className = "chat-schedules-primary";
    openChatBtn.textContent = zh ? "打开完整对话" : "Open full chat";
    openChatBtn.addEventListener("click", () => openScheduleSession(session));
    foot.append(openChatBtn);

    box.append(head, body, buildDrawerFollowUpBar(session.id, running), foot);
    return;
  }

  const targetId = scheduleState.drawerSelection.kind === "schedule" ? scheduleState.drawerSelection.scheduleId : null;
  const schedule = scheduleState.schedulesCache.find((item) => item.id === targetId);
  if (!schedule) {
    scheduleState.drawerSelection = null;
    box.hidden = true;
    if (backdrop) backdrop.hidden = true;
    box.replaceChildren();
    return;
  }

  const matchedSession = findScheduleSession(schedule);
  const running = Boolean(matchedSession && isChatRunning(matchedSession.id));
  const titleText = isDailyPlanSchedule(schedule)
    ? t("chat.proactivePlanEmptyTitle")
    : schedule.title || schedule.prompt.slice(0, 40);
  const binding = getScheduleBinding(schedule.id, schedule.chat);
  const workspaceTag = binding?.projectName || matchedSession?.workspaceName?.trim() || "";
  const effectiveRuntime = binding?.runtime || matchedSession?.runtime || "";
  const runtimeTag = effectiveRuntime ? runtimeDisplayLabel(effectiveRuntime) : "";

  box.hidden = false;
  if (backdrop) backdrop.hidden = false;
  box.replaceChildren();

  const head = document.createElement("div");
  head.className = "chat-schedule-drawer-head";
  const crumb = document.createElement("span");
  crumb.className = "chat-schedule-drawer-crumb";
  crumb.textContent = workspaceTag ? `${workspaceTag} › ${titleText}` : titleText;
  const closeBtn = document.createElement("button");
  closeBtn.type = "button";
  closeBtn.className = "chat-schedule-drawer-close";
  closeBtn.setAttribute("aria-label", zh ? "关闭详情" : "Close details");
  closeBtn.textContent = "×";
  closeBtn.addEventListener("click", () => closeScheduleDrawer());
  head.append(crumb, closeBtn);

  const body = document.createElement("div");
  body.className = "chat-schedule-drawer-body";

  const heading = document.createElement("h3");
  heading.className = "chat-schedule-drawer-title";
  heading.textContent = titleText;

  const chips = document.createElement("div");
  chips.className = "chat-schedule-drawer-chips";
  const statusChip = document.createElement("span");
  statusChip.className = running
    ? "chat-schedules-status is-running"
    : `chat-schedules-status is-${schedule.last_status || "quiet"}`;
  statusChip.textContent = running
    ? t("chat.schedulesRunningNow")
    : statusLabel(schedule.last_status, schedule.enabled, schedule.freq);
  chips.append(statusChip);

  for (const label of [
    freqSummary(schedule),
    scheduleTimeLabel(schedule),
    computerName(schedule.client_id, schedule.client_name),
  ].filter(Boolean)) {
    const chip = document.createElement("span");
    chip.className = "chat-schedule-drawer-chip";
    chip.textContent = label;
    chips.append(chip);
  }
  if (effectiveRuntime) {
    const rtChip = document.createElement("span");
    rtChip.className = "chat-schedule-drawer-chip";
    rtChip.append(makeAgentBadge(effectiveRuntime, runtimeTag));
    chips.append(rtChip);
  }

  body.append(heading, chips);

  if (running && scheduleState.drawerRunNote?.scheduleId === schedule.id) {
    scheduleState.drawerRunNote = null;
  }
  const activeRunNote = scheduleState.drawerRunNote?.scheduleId === schedule.id ? scheduleState.drawerRunNote : null;

  if (schedule.last_status === "failed" && !running) {
    const failBox = document.createElement("div");
    failBox.className = "chat-schedule-drawer-failed";
    const failMsg = document.createElement("p");
    failMsg.textContent = t("chat.scheduleDrawerFailedHint");
    const failActions = document.createElement("div");
    failActions.className = "chat-schedule-drawer-failed-actions";
    const retryBtn = document.createElement("button");
    retryBtn.type = "button";
    retryBtn.className = "chat-schedules-primary";
    retryBtn.textContent = t("chat.scheduleDrawerRetryNow");
    retryBtn.addEventListener("click", () => void runNow(schedule, retryBtn));
    const switchBtn = document.createElement("button");
    switchBtn.type = "button";
    switchBtn.className = "chat-schedules-mini";
    switchBtn.textContent = t("chat.scheduleDrawerSwitchRetry");
    switchBtn.addEventListener("click", () => {
      closeScheduleDrawer();
      openForm(schedule);
      runtimeChipsEl()?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    });
    failActions.append(retryBtn, switchBtn);
    failBox.append(failMsg, failActions);
    if (activeRunNote) {
      const noteEl = document.createElement("p");
      noteEl.className = `chat-schedule-drawer-run-note is-${activeRunNote.tone}`;
      noteEl.textContent = activeRunNote.text;
      failBox.append(noteEl);
    }
    body.append(failBox);
  } else if (activeRunNote) {
    const noteEl = document.createElement("p");
    noteEl.className = `chat-schedule-drawer-run-note is-${activeRunNote.tone}`;
    noteEl.textContent = activeRunNote.text;
    body.append(noteEl);
  }

  const promptBlock = document.createElement("p");
  promptBlock.className = "chat-schedule-drawer-prompt";
  promptBlock.textContent = isDailyPlanSchedule(schedule)
    ? dailyPlanPromptText(schedule.prompt)
    : schedule.prompt;

  body.append(promptBlock);

  if (matchedSession) {
    const replies = matchedSession.messages
      .filter((m) => m.role === "assistant" && m.content.trim().length > 0)
      .slice(-2)
      .reverse();
    if (replies.length > 0) {
      const actHead = document.createElement("h4");
      actHead.className = "chat-schedule-drawer-section";
      actHead.textContent = zh ? "最近执行记录" : "Activity";
      body.append(actHead);

      for (const reply of replies) {
        const card = document.createElement("div");
        card.className = "chat-schedule-drawer-activity";
        const meta = document.createElement("div");
        meta.className = "chat-schedule-drawer-activity-meta";
        const who = document.createElement("strong");
        who.textContent = runtimeTag || "Agent";
        const at = document.createElement("span");
        at.textContent = formatDoneTime(reply.at);
        meta.append(who, at);
        const text = document.createElement("p");
        text.className = "chat-schedule-drawer-activity-text";
        text.textContent = reply.content.trim().slice(0, 420);
        card.append(meta, text);
        body.append(card);
      }
    }
  }

  const foot = document.createElement("div");
  foot.className = "chat-schedule-drawer-foot";
  if (matchedSession) {
    const openChatBtn = document.createElement("button");
    openChatBtn.type = "button";
    openChatBtn.className = "chat-schedules-primary";
    openChatBtn.textContent = zh ? "打开完整对话" : "Open full chat";
    openChatBtn.addEventListener("click", () => openScheduleSession(matchedSession));
    foot.append(openChatBtn);
  }
  const runBtn = document.createElement("button");
  runBtn.type = "button";
  runBtn.className = "chat-schedules-mini";
  runBtn.textContent = t("chat.schedulesRunNow");
  runBtn.addEventListener("click", () => void runNow(schedule, runBtn));
  const editBtn = document.createElement("button");
  editBtn.type = "button";
  editBtn.className = "chat-schedules-mini";
  editBtn.textContent = t("chat.schedulesEdit");
  editBtn.addEventListener("click", () => {
    closeScheduleDrawer();
    openForm(schedule);
  });
  const toggleBtn = document.createElement("button");
  toggleBtn.type = "button";
  toggleBtn.className = "chat-schedules-mini";
  toggleBtn.textContent = schedule.enabled ? t("chat.schedulesDisable") : t("chat.schedulesEnable");
  toggleBtn.addEventListener("click", () => void toggleSchedule(schedule, toggleBtn));
  const delBtn = document.createElement("button");
  delBtn.type = "button";
  delBtn.className = "chat-schedules-mini is-danger";
  delBtn.textContent = t("chat.schedulesDelete");
  delBtn.addEventListener("click", () => {
    closeScheduleDrawer();
    void removeSchedule(schedule);
  });
  foot.append(runBtn, editBtn, toggleBtn, delBtn);

  if (matchedSession && scheduleState.deps.sendFollowUp) {
    box.append(head, body, buildDrawerFollowUpBar(matchedSession.id, running), foot);
  } else {
    box.append(head, body, foot);
  }
}
