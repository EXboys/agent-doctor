/** Board, list flow, filters, and the detail drawer. */

import { setAgentBrandIcon } from "../../agent-brand";
import type { ChatSession } from "../types";
import type { TeamupsSchedule } from "../../ipc";
import { getLocale, t } from "../../i18n";
import { isChatRunning } from "../live-runs";
import { setTaskFocus } from "../task-link";
import { isFinishedOnce, lastReplyAt, taskOutcome, taskState, type TaskState } from "../task-state";
import {
  collectWaitingSchedules,
} from "./flow";
import { getScheduleBinding } from "../proactive/schedule-bindings";
import { decideProposal } from "../proactive/decide";
import { describeDispatchDecision, taskKindLabel } from "../proactive/brain";
import { getSessionDispatch } from "../proactive/dispatch-ledger";
import {
  resolveProposalRisk,
} from "../proactive/plan";
import {
  listPendingPlans,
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
import { scheduleState, SCHEDULE_VIEW_KEY, type TaskListTab } from "./state";
import { buildBackupBlock } from "./backup-block";
import { makeAgentBadge, openForm } from "./form";
import { buildTaskRow, fullTaskTitle, makeTaskIconBtn } from "./task-row";
import { computerName, dailyPlanPromptText, formatDoneTime, freqSummary, isDailyPlanSchedule, isScheduleWaiting, runtimeDisplayLabel, scheduleTimeLabel, taskStateLabel } from "./format";
import { findScheduleSession, openScheduleSession, paintSchedules, removeSchedule, runNow, toggleSchedule } from "./manage";
import { dailyPlanWaitingChoice, planCardDeps, syncScenesSection } from "./proactive-ui";
import { syncPendingStageVisibility } from "../proactive/ui-plan-card";
import { formatDrawerReplyText, paintHistoryTimeline, setTimelineDrawerOpener, syncHistoryStageVisibility } from "./history-timeline";

export function applyTaskListTab(tab: TaskListTab): void {
  scheduleState.taskListTab = tab;
  document.querySelectorAll<HTMLButtonElement>("#chat-schedule-subtabs [data-task-tab]").forEach((btn) => {
    const on = btn.dataset.taskTab === tab;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  });
  pageEl()?.classList.toggle("is-single-task-tab", tab !== "all");
  syncTaskListTabVisibility();
}

export function syncTaskListTabVisibility(): void {
  const tab = scheduleState.taskListTab;
  const scheduledStage = document.querySelector<HTMLElement>("#chat-schedule-stage-scheduled");
  const runningStage = document.querySelector<HTMLElement>("#chat-schedule-stage-running");
  const runningList = document.querySelector<HTMLElement>("#chat-schedules-running-list");
  const runningEmpty = document.querySelector<HTMLElement>("#chat-schedules-running-empty");
  const doneStage = doneStageEl();
  const doneList = doneListEl();
  const doneEmpty = doneEmptyEl();

  const runningHasItems = Boolean(runningList && runningList.children.length > 0);
  const doneHasItems = Boolean(doneList && doneList.children.length > 0);

  if (scheduledStage) {
    // In "all", the "nothing scheduled" hint only helps when the whole list is empty.
    const listEmpty = !document.querySelector("#chat-schedules-list")?.children.length;
    const othersShown =
      runningHasItems ||
      doneHasItems ||
      Boolean(document.querySelector("#chat-proactive-plans")?.children.length) ||
      Boolean(document.querySelector("#chat-schedules-waiting")?.children.length);
    scheduledStage.hidden = !(tab === "scheduled" || (tab === "all" && !(listEmpty && othersShown)));
  }
  if (runningStage) {
    if (tab === "running") {
      runningStage.hidden = false;
      if (runningEmpty) runningEmpty.hidden = runningHasItems;
    } else if (tab === "all") {
      runningStage.hidden = !runningHasItems;
      if (runningEmpty) runningEmpty.hidden = true;
    } else {
      runningStage.hidden = true;
    }
  }
  if (doneStage) {
    if (tab === "done") {
      doneStage.hidden = false;
      if (doneEmpty) doneEmpty.hidden = doneHasItems;
    } else if (tab === "all") {
      doneStage.hidden = !doneHasItems;
      if (doneEmpty) doneEmpty.hidden = true;
    } else {
      doneStage.hidden = true;
    }
  }
  syncPendingStageVisibility(tab);
  syncHistoryStageVisibility(tab); if (tab === "history") paintHistoryTimeline();
}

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
    const viewLabel = toggle.querySelector<HTMLElement>("[data-view-label]");
    if (boardIcon) boardIcon.style.display = next === "board" ? "" : "none";
    if (listIcon) listIcon.style.display = next === "list" ? "" : "none";
    const zh = getLocale() !== "en";
    if (viewLabel) {
      viewLabel.textContent = next === "board" ? t("chat.scheduleViewBoard") : t("chat.scheduleViewList");
    }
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

export function runtimeOf(id: string | null | undefined, role?: string | null): { id: string; label: string } | null {
  if (!id) return null;
  const label = runtimeDisplayLabel(id);
  return { id, label: role ? `${role} · ${label}` : label };
}

export function isScheduleSelected(scheduleId: string): boolean {
  return (
    scheduleState.drawerSelection?.kind === "schedule" &&
    scheduleState.drawerSelection.scheduleId === scheduleId
  );
}

/** Feedback from "run now", shown on the row that was tapped. */
export function rowRunNote(scheduleId: string): { text: string; tone: "ok" | "warn" | "error" } | null {
  const note = scheduleState.drawerRunNote;
  return note?.scheduleId === scheduleId ? { text: note.text, tone: note.tone } : null;
}

/** One state per task, used by its row, its details and the chat list. */
export function scheduleTaskState(schedule: TeamupsSchedule): TaskState {
  const session = findScheduleSession(schedule);
  return (
    taskState({
      schedule,
      session,
      running: Boolean(session && isChatRunning(session.id)),
      waiting: Boolean(session && isScheduleWaiting(session.id)),
    }) ?? "scheduled"
  );
}

export function sessionTaskState(session: ChatSession): TaskState | null {
  return taskState({
    session,
    running: isChatRunning(session.id),
    waiting: isScheduleWaiting(session.id),
  });
}

/** A failure says so in words; every other state is clear from its icon. */
function failedNote(state: TaskState, label: string): { text: string; tone: "error" } | null {
  return state === "failed" ? { text: label, tone: "error" } : null;
}

function finishedScheduleRow(schedule: TeamupsSchedule, at: number): HTMLElement {
  const session = findScheduleSession(schedule);
  const binding = getScheduleBinding(schedule.id, schedule.chat);
  const state = scheduleTaskState(schedule);
  const label = taskStateLabel(state, schedule);
  let action: HTMLElement | null = null;
  if (state === "failed") {
    action = makeTaskIconBtn({
      kind: "retry",
      label: t("chat.taskRetry"),
      pinned: true,
      busy: scheduleState.dispatchingScheduleId === schedule.id,
      onClick: (btn) => void runNow(schedule, btn),
    });
  } else if (session) {
    action = makeTaskIconBtn({
      kind: "open",
      label: t("chat.schedulesDoneView"),
      onClick: () => openScheduleSession(session),
    });
  }
  return buildTaskRow({
    state,
    stateLabel: label,
    title: isDailyPlanSchedule(schedule)
      ? t("chat.proactivePlanEmptyTitle")
      : fullTaskTitle(schedule.title, schedule.prompt),
    note: rowRunNote(schedule.id) ?? failedNote(state, label),
    project: binding?.projectName || session?.workspaceName?.trim() || "",
    runtime: runtimeOf(binding?.runtime || session?.runtime),
    when: formatDoneTime(at),
    action,
    selected: isScheduleSelected(schedule.id),
    onSelect: () => selectScheduleCard(schedule.id),
  });
}

function finishedOneShotRow(session: ChatSession, at: number, fromVoice: boolean): HTMLElement {
  const state = sessionTaskState(session) ?? "done";
  const label = taskStateLabel(state);
  const project = session.workspaceName?.trim() || "";
  return buildTaskRow({
    state,
    stateLabel: label,
    title: session.title || t("chat.scheduleModeOnce"),
    note: failedNote(state, label),
    project: fromVoice ? [t("chat.autonomyVoiceBoardTag"), project].filter(Boolean).join(" · ") : project,
    runtime: runtimeOf(session.runtime, getSessionDispatch(session.id)?.roleLabel),
    when: formatDoneTime(at),
    action: makeTaskIconBtn({
      kind: "open",
      label: t("chat.schedulesDoneView"),
      pinned: state === "failed",
      onClick: () => openScheduleSession(session),
    }),
    selected:
      scheduleState.drawerSelection?.kind === "session" &&
      scheduleState.drawerSelection.sessionId === session.id,
    onSelect: () => selectSessionCard(session.id),
  });
}

export function paintFlowSections(): void {
  const pendingPlans = listPendingPlans();
  const waitingRuns = collectWaitingSchedules({
    schedules: scheduleState.schedulesCache,
    findSession: findScheduleSession,
    isWaiting: isScheduleWaiting,
    skipSchedule: (schedule) => isDailyPlanSchedule(schedule),
  });
  const waitingBox = waitingListEl();
  if (waitingBox) {
    waitingBox.replaceChildren();
    waitingBox.hidden = waitingRuns.length === 0;
    for (const item of waitingRuns) {
      const go = document.createElement("button");
      go.type = "button";
      go.className = "chat-schedules-primary";
      go.textContent = t("chat.schedulesWaitingAction");
      go.addEventListener("click", () => openScheduleSession(item.session));
      waitingBox.append(
        buildTaskRow({
          state: "waiting",
          stateLabel: t("chat.schedulesWaitingChoice"),
          title: fullTaskTitle(item.schedule.title, item.schedule.prompt),
          project: item.session.workspaceName?.trim() || "",
          runtime: runtimeOf(item.session.runtime),
          action: go,
          selected: isScheduleSelected(item.schedule.id),
          onSelect: () => selectScheduleCard(item.schedule.id),
        }),
      );
    }
  }

  const finished: { at: number; row: () => HTMLElement }[] = [];
  for (const schedule of scheduleState.schedulesCache) {
    const session = findScheduleSession(schedule);
    if (session && (isChatRunning(session.id) || isScheduleWaiting(session.id))) continue;
    if (!isFinishedOnce(schedule, session)) continue;
    const binding = getScheduleBinding(schedule.id, schedule.chat);
    if (
      !matchesActiveFilter(
        binding?.projectName || session?.workspaceName?.trim() || "",
        binding?.runtime || session?.runtime || "",
      )
    ) {
      continue;
    }
    const at = Math.max(lastReplyAt(session), schedule.last_run_at) || schedule.next_run_at;
    finished.push({ at, row: () => finishedScheduleRow(schedule, at) });
  }
  const voiceSessionIds = new Set((scheduleState.deps.liveTasks?.() ?? []).map((item) => item.sessionId));
  for (const session of oneShotTaskSessions()) {
    if (isChatRunning(session.id) || !taskOutcome(session)) continue;
    if (!matchesActiveFilter(session.workspaceName?.trim() || "", session.runtime || "")) continue;
    const at = Math.max(lastReplyAt(session), session.interrupted?.at ?? 0) || session.updatedAt;
    finished.push({ at, row: () => finishedOneShotRow(session, at, voiceSessionIds.has(session.id)) });
  }
  finished.sort((a, b) => b.at - a.at);
  const totalDone = finished.length;

  const doneStage = doneStageEl();
  const doneList = doneListEl();
  const doneCount = doneCountEl();
  const doneEmpty = doneEmptyEl();
  const tabDoneCount = document.querySelector<HTMLElement>("#chat-task-tab-count-done");
  if (tabDoneCount) { tabDoneCount.textContent = String(totalDone); tabDoneCount.hidden = totalDone === 0; }
  setTimelineDrawerOpener({ openSchedule: selectScheduleCard, openSession: selectSessionCard }); paintHistoryTimeline();
  if (doneStage && doneList) {
    doneList.replaceChildren();
    doneList.hidden = totalDone === 0;
    if (doneEmpty) doneEmpty.hidden = !(scheduleState.taskListTab === "done" && totalDone === 0);
    if (doneCount) {
      doneCount.textContent = String(totalDone);
      doneCount.hidden = totalDone === 0;
    }
    for (const item of finished) doneList.append(item.row());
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
  syncTaskListTabVisibility();
  paintScheduleDrawer();
  syncScenesSection();
}

export function syncProposalSelectionHighlight(): void {
  const selectedId =
    scheduleState.drawerSelection?.kind === "proposal" ? scheduleState.drawerSelection.proposal.proposalId : null;
  document.querySelectorAll<HTMLElement>(".chat-proposal-row").forEach((el) => {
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

  if (scheduleState.filterProject && !projects.has(scheduleState.filterProject)) scheduleState.filterProject = "";
  if (scheduleState.filterRuntime && !runtimes.has(scheduleState.filterRuntime)) scheduleState.filterRuntime = "";

  const showProjectFilter = projects.size > 1 || Boolean(scheduleState.filterProject);
  const showRuntimeFilter = runtimes.size > 1 || Boolean(scheduleState.filterRuntime);
  if (!showProjectFilter && !showRuntimeFilter) {
    scheduleState.openFilterMenu = null;
    host.hidden = true;
    host.replaceChildren();
    return;
  }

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

  if (showProjectFilter) {
    host.append(
      buildDropdown({
        kind: "project",
        activeValue: scheduleState.filterProject,
        triggerIcon: makeFolderIcon(),
        triggerLabel: scheduleState.filterProject || (zh ? "全部项目" : "All projects"),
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

  if (showRuntimeFilter) {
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
          ? runtimeDisplayLabel(scheduleState.filterRuntime)
          : zh
            ? "全部助手"
            : "All agents",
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
  keepFilterMenuInside(host);
}

/** The filters sit at the right edge, so an open menu slides left until it fits. */
function keepFilterMenuInside(host: HTMLElement): void {
  const menu = host.querySelector<HTMLElement>(".chat-schedule-filter-menu");
  const page = host.closest<HTMLElement>("#chat-schedule");
  if (!menu || !page) return;
  const gap = 12;
  const box = menu.getBoundingClientRect();
  const bounds = page.getBoundingClientRect();
  const over = box.right - (bounds.right - gap);
  if (over <= 0) return;
  menu.style.left = `${-Math.min(over, Math.max(0, box.left - bounds.left - gap))}px`;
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

function selectedTaskSessionId(): string | null {
  const picked = scheduleState.drawerSelection;
  if (picked?.kind === "session") return picked.sessionId;
  if (picked?.kind !== "schedule") return null;
  const schedule = scheduleState.schedulesCache.find((item) => item.id === picked.scheduleId);
  return (schedule && findScheduleSession(schedule)?.id) ?? null;
}

export function paintScheduleDrawer(): void {
  setTaskFocus(selectedTaskSessionId());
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
    const decide = (action: "do" | "skip") => {
      const cardDeps = planCardDeps();
      const done = decideProposal(plan, proposal, action, cardDeps);
      closeScheduleDrawer();
      cardDeps.refresh();
      void done.then(() => cardDeps.refresh());
    };
    startOneBtn.addEventListener("click", () => decide("do"));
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
    discardBtn.addEventListener("click", () => decide("skip"));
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
    const state = sessionTaskState(session);
    if (state) {
      statusChip.className = `chat-schedules-status is-${state}`;
      statusChip.textContent = taskStateLabel(state);
      chips.append(statusChip);
    }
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
        text.textContent = formatDrawerReplyText(reply.content, 600, zh);
        card.append(meta, text);
        body.append(card);
      }
    }

    const backup = buildBackupBlock(session.id, running, paintScheduleDrawer);
    if (backup) body.append(backup);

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
  const state = scheduleTaskState(schedule);
  const outcome = running ? null : taskOutcome(matchedSession, schedule);
  statusChip.className = `chat-schedules-status is-${state}`;
  statusChip.textContent = taskStateLabel(state, schedule);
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

  if (outcome === "failed" && schedule.last_status !== "missed") {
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
      .slice(-1)
      .reverse();
    if (replies.length > 0) {
      const actHead = document.createElement("h4");
      actHead.className = "chat-schedule-drawer-section";
      actHead.textContent = running
        ? t("chat.taskLiveProgress")
        : outcome
          ? `${t("chat.taskLastResult")} · ${taskStateLabel(outcome)}`
          : t("chat.taskLastResult");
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
        text.textContent = formatDrawerReplyText(reply.content, 420, zh);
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
