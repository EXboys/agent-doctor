/** Load, list, and run the schedules stored for this computer. */

import { teamupsLoginFailure } from "../../friendly-error";
import type { ChatSession } from "../types";
import {
  openBrowserUrl,
  startTeamupsLogin,
  teamupsChannelClientId,
  teamupsChannelPref,
  teamupsChannelSetEnabled,
  teamupsClockOffsetMs,
  teamupsComputers,
  teamupsDeleteSchedule,
  teamupsRunSchedule,
  teamupsSchedules,
  teamupsUpdateSchedule,
  type TeamupsSchedule,
} from "../../ipc";
import { getLocale, t } from "../../i18n";
import {
  closeSchedulePage,
  isSchedulePageOpen,
} from "../overlay-pages";
import { isChatRunning } from "../live-runs";
import { announceTaskLink, scheduleChannelKey } from "../task-link";
import { isFinishedOnce } from "../task-state";
import {
  sortSchedulesForFlow,
} from "./flow";
import { getSessionDispatch } from "../proactive/dispatch-ledger";
import {
  deleteScheduleBinding,
  getScheduleBinding,
  saveScheduleBinding,
} from "../proactive/schedule-bindings";
import {
  guardEl,
  guardTextEl,
  guardActionEl,
  listEl,
  emptyEl,
  emptyTextEl,
  emptyNewEl,
  newEl,
  formEl,
  clientEl,
  refreshEl,
  countEl,
  runningStageEl,
  runningCountEl,
  runningListEl,
  runningEmptyEl,
} from "./dom";
import { scheduleState, SELF_PLACEHOLDER } from "./state";
import { isScheduleSelected, matchesActiveFilter, oneShotTaskSessions, paintFilterBar, paintFlowSections, paintScheduleDrawer, rowRunNote, runtimeOf, scheduleTaskState, sessionTaskState, selectScheduleCard, selectSessionCard } from "./board";
import { buildTaskRow, fullTaskTitle, makeTaskIconBtn } from "./task-row";
import { closeForm, paintClientSelect } from "./form";
import { formatRunningElapsed, freqSummary, friendlyScheduleError, isDailyPlanSchedule, isScheduleWaiting, runningStartMs, scheduleTimeShort, taskStateLabel } from "./format";
import { paint } from "./page";
import { paintPlans, syncScenesSection } from "./proactive-ui";

export function findScheduleSession(schedule: TeamupsSchedule): ChatSession | undefined {
  const key = scheduleChannelKey(schedule);
  return scheduleState.deps.sessions().find((session) => (session.channelKey?.trim() ?? "") === key);
}

export function openScheduleSession(session: ChatSession): void {
  closeSchedulePage();
  scheduleState.deps.switchSession(session.id);
}


export function effectiveSelectedClientId(): string {
  if (scheduleState.pickedClientId !== null) {
    return scheduleState.pickedClientId === SELF_PLACEHOLDER ? scheduleState.ownClientId : scheduleState.pickedClientId;
  }
  if (scheduleState.editingSchedule) return scheduleState.editingSchedule.client_id;
  return scheduleState.ownClientId;
}

export function needsLocalChannelWarning(): boolean {
  if (scheduleState.channelSignedIn !== true || scheduleState.channelEnabled) return false;
  const formOpen = Boolean(formEl() && !formEl()!.hidden);
  if (formOpen) {
    const selected = clientEl()?.value ?? effectiveSelectedClientId();
    if (
      !selected ||
      selected === SELF_PLACEHOLDER ||
      (scheduleState.ownClientId && selected === scheduleState.ownClientId)
    ) {
      return true;
    }
  }
  return scheduleState.schedulesCache.some(
    (item) => item.enabled && (!item.client_id || (scheduleState.ownClientId && item.client_id === scheduleState.ownClientId)),
  );
}

export function syncRefreshButton(): void {
  const btn = refreshEl();
  if (!btn) return;
  btn.disabled = scheduleState.schedulesLoading;
  btn.classList.toggle("is-loading", scheduleState.schedulesLoading);
}

export function paintGuard(): void {
  const box = guardEl();
  const text = guardTextEl();
  const action = guardActionEl();
  if (!box || !text || !action) return;

  if (scheduleState.channelSignedIn === false) {
    box.hidden = false;
    text.textContent = scheduleState.loginWaiting
      ? t("chat.schedulesGuardSigningIn")
      : t("chat.schedulesGuardSignIn");
    action.textContent = t("chat.schedulesGuardSignInAction");
    action.disabled = scheduleState.loginWaiting;
    action.dataset.mode = "signin";
    return;
  }

  if (needsLocalChannelWarning()) {
    box.hidden = false;
    text.textContent = t("chat.schedulesGuardChannelOff");
    action.textContent = t("chat.schedulesGuardChannelAction");
    action.disabled = false;
    action.dataset.mode = "channel";
    return;
  }

  box.hidden = true;
  delete action.dataset.mode;
}


export function syncRunningElapsedTimer(active: boolean): void {
  if (active && isSchedulePageOpen()) {
    if (scheduleState.runningElapsedTimer === null) {
      scheduleState.runningElapsedTimer = window.setInterval(() => {
        if (!isSchedulePageOpen()) {
          syncRunningElapsedTimer(false);
          return;
        }
        paintSchedules();
      }, 5000);
    }
  } else if (scheduleState.runningElapsedTimer !== null) {
    window.clearInterval(scheduleState.runningElapsedTimer);
    scheduleState.runningElapsedTimer = null;
  }
}

export function paintSchedules(): void {
  paintGuard();
  const list = listEl();
  const empty = emptyEl();
  const emptyText = emptyTextEl();
  const emptyCta = emptyNewEl();
  const createBtn = newEl();
  const form = formEl();
  const runningStage = runningStageEl();
  const runningList = runningListEl();
  const runningCount = runningCountEl();
  const runningEmpty = runningEmptyEl();
  if (!list || !empty) return;
  list.replaceChildren();
  runningList?.replaceChildren();

  if (scheduleState.channelSignedIn === false) {
    list.hidden = true;
    empty.hidden = true;
    if (createBtn) createBtn.hidden = true;
    if (form) form.hidden = true;
    const count = countEl();
    if (count) count.hidden = true;
    if (runningStage) runningStage.hidden = true;
    paintFlowSections();
    return;
  }

  const formOpen = Boolean(form && !form.hidden);
  paintFilterBar();

  const activeOneShots = oneShotTaskSessions().filter(
    (s) =>
      isChatRunning(s.id) &&
      matchesActiveFilter(s.workspaceName?.trim() || "", s.runtime || ""),
  );
  const filteredSchedules = scheduleState.schedulesCache.filter((s) => {
    const b = getScheduleBinding(s.id, s.chat);
    const m = findScheduleSession(s);
    return matchesActiveFilter(
      b?.projectName || m?.workspaceName?.trim() || "",
      b?.runtime || m?.runtime || "",
    );
  });

  const runningSchedules: TeamupsSchedule[] = [];
  const scheduledOnly: TeamupsSchedule[] = [];
  for (const s of filteredSchedules) {
    const matched = findScheduleSession(s);
    // Each task gets one row: the waiting group already holds the ones that need an answer.
    if (matched && isScheduleWaiting(matched.id) && !isDailyPlanSchedule(s)) continue;
    if (matched && isChatRunning(matched.id)) runningSchedules.push(s);
    else if (!isFinishedOnce(s, matched)) scheduledOnly.push(s);
  }

  const runningTotal = activeOneShots.length + runningSchedules.length;
  syncRunningElapsedTimer(runningTotal > 0);
  const tabRunCount = document.querySelector<HTMLElement>("#chat-task-tab-count-running");
  if (tabRunCount) {
    tabRunCount.textContent = String(runningTotal);
    tabRunCount.hidden = runningTotal === 0;
  }
  const boardEl = document.querySelector<HTMLElement>("#chat-schedule-board");
  boardEl?.classList.toggle("is-no-running", runningTotal === 0);
  if (runningStage && runningList) {
    runningStage.classList.toggle("has-running", runningTotal > 0);
    runningStage.hidden = runningTotal === 0;
    runningList.hidden = runningTotal === 0;
    if (runningEmpty) {
      runningEmpty.hidden = true;
    }
    if (runningCount) {
      runningCount.textContent = String(runningTotal);
      runningCount.hidden = runningTotal === 0;
    }
    for (const session of activeOneShots) {
      const state = sessionTaskState(session) ?? "running";
      runningList.append(
        buildTaskRow({
          state,
          stateLabel: taskStateLabel(state),
          title: session.title || t("chat.scheduleModeOnce"),
          project: session.workspaceName?.trim() || "",
          runtime: runtimeOf(session.runtime, getSessionDispatch(session.id)?.roleLabel),
          when: formatRunningElapsed(runningStartMs(session)),
          action: makeTaskIconBtn({
            kind: "open",
            label: t("chat.schedulesViewProgress"),
            pinned: true,
            onClick: () => openScheduleSession(session),
          }),
          selected:
            scheduleState.drawerSelection?.kind === "session" &&
            scheduleState.drawerSelection.sessionId === session.id,
          onSelect: () => selectSessionCard(session.id),
        }),
      );
    }
    for (const schedule of runningSchedules) {
      runningList.append(scheduleRow(schedule));
    }
  }

  const scheduledTotal = scheduledOnly.length;
  const count = countEl();
  if (count) {
    count.textContent = String(scheduledTotal);
    count.hidden = scheduledTotal === 0;
  }
  const tabSchedCount = document.querySelector<HTMLElement>("#chat-task-tab-count-scheduled");
  if (tabSchedCount) {
    tabSchedCount.textContent = String(scheduledTotal);
    tabSchedCount.hidden = scheduledTotal === 0;
  }

  if (scheduleState.schedulesLoading && !scheduleState.schedulesLoaded && runningTotal === 0) {
    list.hidden = true;
    empty.hidden = formOpen;
    if (emptyText) emptyText.textContent = t("chat.schedulesLoading");
    if (emptyCta) emptyCta.hidden = true;
    if (createBtn) createBtn.hidden = true;
    paintFlowSections();
    return;
  }

  const onTasksTab = scheduleState.assistantTab === "tasks";
  if (scheduledTotal === 0) {
    list.hidden = true;
    empty.hidden = formOpen;
    if (emptyText) emptyText.textContent = t("chat.schedulesEmpty");
    if (emptyCta) emptyCta.hidden = formOpen;
    if (createBtn) createBtn.hidden = !onTasksTab || runningTotal === 0 || formOpen;
    paintFlowSections();
    return;
  }

  empty.hidden = true;
  if (createBtn) createBtn.hidden = !onTasksTab || formOpen;
  list.hidden = false;
  const ordered = sortSchedulesForFlow(scheduledOnly, () => false);
  for (const schedule of ordered) list.append(scheduleRow(schedule));
  paintFlowSections();
  syncScenesSection();
}

export function scheduleRow(schedule: TeamupsSchedule): HTMLElement {
  const matched = findScheduleSession(schedule);
  const running = Boolean(matched && isChatRunning(matched.id));
  const missed = schedule.last_status === "missed";
  const state = scheduleTaskState(schedule);
  const failed = state === "failed";
  const binding = getScheduleBinding(schedule.id, schedule.chat);
  const stateLabel = taskStateLabel(state, schedule);
  const busy = scheduleState.dispatchingScheduleId === schedule.id;

  let action: HTMLElement;
  if (running && matched) {
    action = makeTaskIconBtn({
      kind: "open",
      label: t("chat.schedulesViewProgress"),
      pinned: true,
      onClick: () => openScheduleSession(matched),
    });
  } else if (!schedule.enabled) {
    action = makeTaskIconBtn({
      kind: "enable",
      label: t("chat.schedulesEnable"),
      pinned: true,
      onClick: (btn) => void toggleSchedule(schedule, btn),
    });
  } else {
    action = makeTaskIconBtn({
      kind: failed ? "retry" : "run",
      label: failed ? t("chat.taskRetry") : t("chat.schedulesRunNow"),
      pinned: failed,
      busy,
      onClick: (btn) => void runNow(schedule, btn),
    });
  }

  // The time on this row is the next run, so a past failure says "last time".
  const stateNote =
    state === "failed"
      ? { text: missed ? stateLabel : t("chat.taskLastFailed"), tone: "error" as const }
      : state === "paused"
        ? { text: stateLabel, tone: "muted" as const }
        : null;

  const row = buildTaskRow({
    state,
    stateLabel,
    title: isDailyPlanSchedule(schedule)
      ? t("chat.proactivePlanEmptyTitle")
      : fullTaskTitle(schedule.title, schedule.prompt),
    note: running ? null : (rowRunNote(schedule.id) ?? stateNote),
    project: binding?.projectName || matched?.workspaceName?.trim() || "",
    runtime: runtimeOf(binding?.runtime || matched?.runtime),
    when: running
      ? formatRunningElapsed(runningStartMs(matched, schedule.last_run_at))
      : schedule.enabled
        ? scheduleTimeShort(schedule) || freqSummary(schedule)
        : freqSummary(schedule),
    action,
    selected: isScheduleSelected(schedule.id),
    onSelect: () => selectScheduleCard(schedule.id),
  });
  if (scheduleState.editingSchedule?.id === schedule.id) row.classList.add("is-editing");
  return row;
}


export async function ensureOwnClientInfo(): Promise<string> {
  if (scheduleState.ownClientId && scheduleState.ownComputerName) return scheduleState.ownClientId;
  const pref = await teamupsChannelPref().catch(() => null);
  if (pref) {
    if (pref.client_id?.trim()) scheduleState.ownClientId = pref.client_id.trim();
    if (pref.computer_name?.trim()) scheduleState.ownComputerName = pref.computer_name.trim();
    scheduleState.channelSignedIn = pref.signed_in;
    scheduleState.channelEnabled = pref.enabled;
  }
  if (!scheduleState.ownClientId) {
    const id = (await teamupsChannelClientId().catch(() => "")).trim();
    if (id) scheduleState.ownClientId = id;
  }
  return scheduleState.ownClientId;
}

export async function loadSchedules(opts: { silent?: boolean } = {}): Promise<void> {
  if (scheduleState.schedulesLoading) return;
  scheduleState.schedulesLoading = true;
  syncRefreshButton();
  if (!opts.silent) paintSchedules();
  try {
    const pref = await teamupsChannelPref().catch(() => null);
    if (pref) {
      if (pref.client_id?.trim()) scheduleState.ownClientId = pref.client_id.trim();
      if (pref.computer_name?.trim()) scheduleState.ownComputerName = pref.computer_name.trim();
      scheduleState.channelSignedIn = pref.signed_in;
      scheduleState.channelEnabled = pref.enabled;
      if (pref.signed_in) scheduleState.loginWaiting = false;
    } else {
      await ensureOwnClientInfo();
    }
    if (scheduleState.channelSignedIn === false) {
      scheduleState.schedulesCache = [];
      scheduleState.computersCache = [];
      scheduleState.schedulesLoaded = false;
      return;
    }
    const [schedResult, compResult] = await Promise.allSettled([
      teamupsSchedules(),
      teamupsComputers(),
    ]);
    if (compResult.status === "fulfilled") {
      scheduleState.computersCache = compResult.value;
    }
    if (schedResult.status === "fulfilled") {
      scheduleState.schedulesCache = schedResult.value;
      for (const item of scheduleState.schedulesCache) {
        const cloudProject = (item.project_name || "").trim();
        const cloudRuntime = (item.runtime || "").trim();
        if (cloudProject || cloudRuntime) {
          saveScheduleBinding(
            item.id,
            { projectName: cloudProject, runtime: cloudRuntime },
            item.chat,
          );
        }
      }
      scheduleState.schedulesLoaded = true;
      const offset = await teamupsClockOffsetMs().catch(() => null);
      if (typeof offset === "number" && Number.isFinite(offset)) {
        scheduleState.serverClockOffsetMs = offset;
      }
    } else if (!opts.silent) {
      scheduleState.deps.setStatus(
        friendlyScheduleError(schedResult.reason, "chat.schedulesLoadFailed"),
        "warn",
      );
    }
  } catch (error) {
    if (!opts.silent) {
      scheduleState.deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
    }
  } finally {
    scheduleState.schedulesLoading = false;
    announceTaskLink();
    syncRefreshButton();
    paintClientSelect();
    paintSchedules();
    paintPlans();
    if (isSchedulePageOpen()) paint();
  }
}

export async function handleGuardAction(): Promise<void> {
  const mode = guardActionEl()?.dataset.mode;
  if (mode === "signin") {
    if (scheduleState.loginWaiting) return;
    scheduleState.loginWaiting = true;
    paintGuard();
    try {
      const started = await startTeamupsLogin();
      await openBrowserUrl(started.verification_url);
    } catch (error) {
      scheduleState.loginWaiting = false;
      paintGuard();
      scheduleState.deps.setStatus(teamupsLoginFailure(error), "warn");
    }
    return;
  }
  if (mode === "channel") {
    try {
      await teamupsChannelSetEnabled(true);
      scheduleState.channelEnabled = true;
      const settingsSwitch = document.querySelector<HTMLInputElement>(
        "#chat-settings-channel-switch",
      );
      if (settingsSwitch && !settingsSwitch.checked) {
        settingsSwitch.checked = true;
        settingsSwitch.dispatchEvent(new Event("change"));
      }
      paintGuard();
      scheduleState.deps.setStatus(t("chat.schedulesChannelTurnedOn"), "ok");
    } catch (error) {
      scheduleState.deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
    }
  }
}

export async function runNow(schedule: TeamupsSchedule, button: HTMLButtonElement): Promise<void> {
  const zh = getLocale() === "zh";
  if (scheduleState.dispatchingScheduleId === schedule.id) return;
  scheduleState.dispatchingScheduleId = schedule.id;
  button.disabled = true;
  scheduleState.drawerRunNote = {
    scheduleId: schedule.id,
    text: zh ? "正在向电脑派发这次执行…" : "Dispatching to your computer…",
    tone: "ok",
  };
  paintSchedules();

  const targetsThisPc = !schedule.client_id || schedule.client_id === scheduleState.ownClientId;
  const runLocally = async (): Promise<boolean> => {
    const matched = findScheduleSession(schedule);
    if (matched && scheduleState.deps.sendFollowUp) {
      const ok = await scheduleState.deps.sendFollowUp(matched.id, schedule.prompt);
      if (ok) return true;
    }
    if (scheduleState.deps.dispatchOneShotTask) {
      const binding = getScheduleBinding(schedule.id, schedule.chat);
      const sessionId = await scheduleState.deps.dispatchOneShotTask({
        prompt: schedule.prompt,
        projectName: binding?.projectName || schedule.project_name || "",
        runtime: binding?.runtime || schedule.runtime || "",
        channelKey: scheduleChannelKey(schedule),
        title: schedule.title,
      });
      if (sessionId) return true;
    }
    return false;
  };

  try {
    const outcome = await teamupsRunSchedule(schedule.id);
    if (!outcome.sent && targetsThisPc) {
      const localStarted = await runLocally();
      if (localStarted) {
        scheduleState.drawerRunNote = {
          scheduleId: schedule.id,
          text: zh ? "已在本机直接开始执行。" : "Started directly on this computer.",
          tone: "ok",
        };
        scheduleState.deps.setStatus(t("chat.schedulesRunSent"), "ok");
        paintSchedules();
        return;
      }
    }
    const msg = outcome.sent
      ? zh
        ? "已派发给电脑，正在启动执行…"
        : "Sent to your computer. Starting…"
      : zh
        ? "已加入队列，但电脑的远程通道当前未连接；连上后会自动开始。"
        : "Queued — this computer's remote link is offline right now; it will start once connected.";
    scheduleState.drawerRunNote = {
      scheduleId: schedule.id,
      text: msg,
      tone: outcome.sent ? "ok" : "warn",
    };
    scheduleState.deps.setStatus(
      outcome.sent
        ? t("chat.schedulesRunSent")
        : t("chat.schedulesRunQueued"),
      outcome.sent ? "ok" : "muted",
    );
    paintScheduleDrawer();
    void loadSchedules({ silent: true });
    if (outcome.sent) {
      for (const delay of [1200, 3500]) {
        window.setTimeout(() => {
          if (isSchedulePageOpen()) {
            void loadSchedules({ silent: true });
            paintSchedules();
          }
        }, delay);
      }
    }
  } catch (error) {
    if (targetsThisPc) {
      const localStarted = await runLocally().catch(() => false);
      if (localStarted) {
        scheduleState.drawerRunNote = {
          scheduleId: schedule.id,
          text: zh ? "已在本机直接开始执行。" : "Started directly on this computer.",
          tone: "ok",
        };
        scheduleState.deps.setStatus(t("chat.schedulesRunSent"), "ok");
        paintSchedules();
        return;
      }
    }
    const errText = friendlyScheduleError(error, "chat.schedulesLoadFailed");
    scheduleState.drawerRunNote = {
      scheduleId: schedule.id,
      text: errText,
      tone: "error",
    };
    scheduleState.deps.setStatus(errText, "error");
    paintScheduleDrawer();
  } finally {
    button.disabled = false;
    scheduleState.dispatchingScheduleId = null;
    paintSchedules();
    const note = scheduleState.drawerRunNote;
    window.setTimeout(() => {
      if (!note || scheduleState.drawerRunNote !== note) return;
      scheduleState.drawerRunNote = null;
      paintSchedules();
    }, 8000);
  }
}

export async function toggleSchedule(schedule: TeamupsSchedule, button: HTMLButtonElement): Promise<void> {
  button.disabled = true;
  try {
    const updated = await teamupsUpdateSchedule(schedule.id, {
      enabled: !schedule.enabled,
    });
    scheduleState.schedulesCache = scheduleState.schedulesCache.map((item) => (item.id === updated.id ? updated : item));
    paintSchedules();
  } catch (error) {
    scheduleState.deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
  } finally {
    button.disabled = false;
  }
}

export async function removeSchedule(schedule: TeamupsSchedule): Promise<void> {
  if (!window.confirm(t("chat.schedulesDeleteConfirm"))) return;
  try {
    await teamupsDeleteSchedule(schedule.id);
    deleteScheduleBinding(schedule.id, schedule.chat);
    scheduleState.schedulesCache = scheduleState.schedulesCache.filter((item) => item.id !== schedule.id);
    if (scheduleState.editingSchedule?.id === schedule.id) closeForm();
    paintSchedules();
    scheduleState.deps.setStatus(t("chat.schedulesDeleted"), "ok");
  } catch (error) {
    scheduleState.deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
  }
}
