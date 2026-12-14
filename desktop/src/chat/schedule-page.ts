import { listen } from "@tauri-apps/api/event";
import { setAgentBrandIcon } from "../agent-brand";
import type { WorkspaceDoc } from "../ask-resources";
import { teamupsLoginFailure } from "../friendly-error";
import { getLocale, t, type MessageKey } from "../i18n";
import {
  listInstalledAskAgents,
  openBrowserUrl,
  polishSchedulePrompt,
  proactiveGateCheck,
  startTeamupsLogin,
  teamupsChannelClientId,
  teamupsChannelPref,
  teamupsChannelSetEnabled,
  teamupsClockOffsetMs,
  teamupsComputers,
  teamupsCreateSchedule,
  teamupsDecideProactivePlan,
  teamupsDeleteSchedule,
  teamupsProactivePlans,
  teamupsRunSchedule,
  teamupsSchedules,
  teamupsUpdateSchedule,
  type TeamupsComputer,
  type TeamupsSchedule,
} from "../ipc";
import {
  alignOnceHhmmToServer,
  CLOCK_SKEW_THRESHOLD_MS,
  displayTimeFromServerMs,
  formatRelativeCountdown,
} from "./schedule-clock";
import {
  closeKnowledgePage,
  closeResourcesMainPage,
  closeSchedulePage,
  isSchedulePageOpen,
  leaveChatOverlayPages,
  syncWorkspaceModeTabs,
} from "./overlay-pages";
import { closeChatSettings } from "./settings-page";
import {
  SCHEDULE_SCENES,
  scheduleSceneIntro,
  scheduleScenePreset,
  scheduleSceneTitle,
  scheduleSceneWhen,
  type ScheduleScene,
  type ScheduleScenePreset,
} from "./schedule-prompts";
import { channelSessionWaiting } from "./channel-ask";
import { backgroundChoiceCount, isChatRunning } from "./live-runs";
import {
  collectRecentDoneRuns,
  collectWaitingSchedules,
  sortSchedulesForFlow,
  summarizeSchedulePrompt,
} from "./schedule-flow";
import {
  appendAutonomyCheck,
  applyAutonomyPreset,
  buildAutonomyPrinciplesPrompt,
  decideAutoTrigger,
  defaultCharterForLocale,
  detectAutonomyPreset,
  formatAutonomyCheckSentence,
  loadAutonomyConfig,
  loadAutonomyLog,
  loadAutonomyState,
  localDateStamp,
  saveAutonomyConfig,
  saveAutonomyLog,
  saveAutonomyState,
  type AutonomyCheckEntry,
  type AutonomyPreset,
} from "./proactive/autonomy";
import { proactiveMemoryPromptSection } from "./proactive/memory";
import { readProactiveLog } from "./proactive/memory-store";
import { buildProactivePrompt } from "./proactive/runner";
import {
  deleteScheduleBinding,
  getScheduleBinding,
  saveScheduleBinding,
} from "./proactive/schedule-bindings";
import {
  applyPlanDecision,
  approvedProposalsToTasks,
  parseDailyPlanReply,
  resolveProposalRisk,
} from "./proactive/plan";
import {
  clearPendingPlan,
  listPendingPlans,
  removeProposalFromPendingPlan,
  savePendingPlan,
  syncProposalDecisionToCloud,
} from "./proactive/plan-store";
import type { DailyPlan, TaskPermission, TaskProposal, TaskSpec } from "./proactive/types";
import { paintPendingPlans, type PlanCardDeps } from "./proactive/ui-plan-card";
import { sessionWorkspaceName } from "./session-workspace";
import type { ChatSession } from "./types";

type Deps = {
  activeSession: () => ChatSession;
  sessions: () => ChatSession[];
  workspaceDoc: () => WorkspaceDoc | null;
  switchSession: (id: string) => void;
  fillPrompt: (text: string) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "muted" | "error") => void;
  defaultModelPick?: () => {
    runtime: string;
    providerId: string | null;
    model: string | null;
  };
  sendFollowUp?: (sessionId: string, text: string) => Promise<boolean>;
  dispatchOneShotTask?: (opts: {
    prompt: string;
    projectName: string;
    runtime: string;
    permission?: TaskPermission;
  }) => Promise<string | null>;
};

const SELF_PLACEHOLDER = "__self__";
const TIME_PRESETS = ["08:00", "09:00", "12:00", "18:00", "21:00"] as const;

const shellEl = () => document.querySelector<HTMLElement>("#chat-shell");
const mainEl = () => document.querySelector<HTMLElement>("#chat-main");
const pageEl = () => document.querySelector<HTMLElement>("#chat-schedule");
const openEl = () => document.querySelector<HTMLButtonElement>("#chat-schedule-open");
const gridEl = () => document.querySelector<HTMLElement>("#chat-schedule-grid");
const guardEl = () => document.querySelector<HTMLElement>("#chat-schedules-guard");
const guardTextEl = () => document.querySelector<HTMLElement>("#chat-schedules-guard-text");
const guardActionEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-guard-action");
const listEl = () => document.querySelector<HTMLElement>("#chat-schedules-list");
const emptyEl = () => document.querySelector<HTMLElement>("#chat-schedules-empty");
const emptyTextEl = () => document.querySelector<HTMLElement>("#chat-schedules-empty-text");
const emptyNewEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-empty-new");
const newEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-new");
const formEl = () => document.querySelector<HTMLFormElement>("#chat-schedules-form");
const formTitleEl = () => document.querySelector<HTMLElement>("#chat-schedules-form-title");
const polishBtnEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-polish");
const polishLabelEl = () => document.querySelector<HTMLElement>("#chat-schedules-polish-label");
const polishUndoEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-polish-undo");
const promptEl = () => document.querySelector<HTMLTextAreaElement>("#chat-schedules-prompt");
const freqEl = () => document.querySelector<HTMLSelectElement>("#chat-schedules-freq");
const timePickerWrapEl = () => document.querySelector<HTMLElement>("#chat-schedules-timepicker");
const timeEl = () => document.querySelector<HTMLInputElement>("#chat-schedules-time");
const timeBtnEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-time-btn");
const timeLabelEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-label");
const timePopoverEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-popover");
const timePresetsEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-presets");
const timeHoursEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-hours");
const timeMinutesEl = () => document.querySelector<HTMLElement>("#chat-schedules-time-minutes");
const timeCustomEl = () => document.querySelector<HTMLInputElement>("#chat-schedules-time-custom");
const timeDoneEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-time-done");
const daysEl = () => document.querySelector<HTMLElement>("#chat-schedules-days");
const clientEl = () => document.querySelector<HTMLSelectElement>("#chat-schedules-client");
const saveEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-save");
const refreshEl = () => document.querySelector<HTMLButtonElement>("#chat-schedules-refresh");
const countEl = () => document.querySelector<HTMLElement>("#chat-schedules-count");
const runningStageEl = () => document.querySelector<HTMLElement>("#chat-schedule-stage-running");
const runningCountEl = () => document.querySelector<HTMLElement>("#chat-schedules-running-count");
const runningListEl = () => document.querySelector<HTMLElement>("#chat-schedules-running-list");
const runningEmptyEl = () => document.querySelector<HTMLElement>("#chat-schedules-running-empty");
const waitingListEl = () => document.querySelector<HTMLElement>("#chat-schedules-waiting");
const pendingColCountEl = () =>
  document.querySelector<HTMLElement>("#chat-schedules-pending-col-count");
const doneStageEl = () => document.querySelector<HTMLElement>("#chat-schedule-stage-done");
const doneCountEl = () => document.querySelector<HTMLElement>("#chat-schedules-done-count");
const doneListEl = () => document.querySelector<HTMLElement>("#chat-schedules-done-list");
const doneEmptyEl = () => document.querySelector<HTMLElement>("#chat-schedules-done-empty");
const viewToggleEl = () => document.querySelector<HTMLElement>("#chat-schedule-view-toggle");
const drawerEl = () => document.querySelector<HTMLElement>("#chat-schedule-drawer");
const drawerBackdropEl = () =>
  document.querySelector<HTMLElement>("#chat-schedule-drawer-backdrop");

type DrawerSelection =
  | { kind: "schedule"; scheduleId: string }
  | { kind: "session"; sessionId: string }
  | { kind: "proposal"; plan: DailyPlan; proposal: TaskProposal }
  | null;

let drawerSelection: DrawerSelection = null;
let drawerRunNote: { scheduleId: string; text: string; tone: "ok" | "warn" | "error" } | null = null;
let formMode: "schedule" | "oneshot" = "schedule";
let filterProject = "";
let filterRuntime = "";

const SCHEDULE_VIEW_KEY = "agent-doctor.schedule.view.v1";
let scheduleView: "board" | "list" = (() => {
  try {
    return localStorage.getItem(SCHEDULE_VIEW_KEY) === "list" ? "list" : "board";
  } catch {
    return "board";
  }
})();

function applyScheduleView(next: "board" | "list", persist = false): void {
  scheduleView = next;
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
    for (const btn of toggle.querySelectorAll<HTMLButtonElement>("[data-schedule-view]")) {
      const on = btn.dataset.scheduleView === next;
      btn.classList.toggle("is-on", on);
      btn.setAttribute("aria-selected", on ? "true" : "false");
    }
  }
  paintFlowSections();
}

let deps: Deps = {
  activeSession: () => {
    throw new Error("schedule page is not bound");
  },
  sessions: () => [],
  workspaceDoc: () => null,
  switchSession: () => {},
  fillPrompt: () => {},
  setStatus: () => {},
};

// ---- 排期管理：站点上那批排期，手机管的是同一份数据 ----

let schedulesCache: TeamupsSchedule[] = [];
let computersCache: TeamupsComputer[] = [];
let ownClientId = "";
let ownComputerName = "";
let schedulesLoaded = false;
let schedulesLoading = false;
let formSaving = false;
let polishing = false;
let prePolishDraft: string | null = null;
let editingSchedule: TeamupsSchedule | null = null;
/** `null` 表示跟随当前表单默认（新建=本机，编辑=原绑定），非 `null` 表示用户已明确选过。 */
let pickedClientId: string | null = null;
let channelSignedIn: boolean | null = null;
let channelEnabled = true;
let loginWaiting = false;
let planAskBusy = false;
let planAskNote = "";
let planWatchStarted = false;
const pickedDays = new Set<number>([1, 2, 3, 4, 5]);

function findScheduleSession(schedule: TeamupsSchedule): ChatSession | undefined {
  const key = `phone:${(schedule.chat || `sched-${schedule.id}`).replace(/^phone:/, "")}`;
  return deps.sessions().find((session) => (session.channelKey?.trim() ?? "") === key);
}

function openScheduleSession(session: ChatSession): void {
  closeSchedulePage();
  deps.switchSession(session.id);
}

function friendlyScheduleError(error: unknown, fallbackKey: MessageKey): string {
  const raw = error instanceof Error ? error.message.trim() : String(error ?? "").trim();
  if (!raw) return t(fallbackKey);
  if (raw.includes("登录已过期") || raw.includes("还没登录")) {
    channelSignedIn = false;
    return t("chat.schedulesGuardSignIn");
  }
  if (
    /https?:\/\//i.test(raw) ||
    /<(!doctype|html|body)/i.test(raw) ||
    /\b(404|500|502|503|504)\b/.test(raw) ||
    raw.length > 90
  ) {
    return t(fallbackKey);
  }
  return raw;
}

function effectiveSelectedClientId(): string {
  if (pickedClientId !== null) {
    return pickedClientId === SELF_PLACEHOLDER ? ownClientId : pickedClientId;
  }
  if (editingSchedule) return editingSchedule.client_id;
  return ownClientId;
}

function needsLocalChannelWarning(): boolean {
  if (channelSignedIn !== true || channelEnabled) return false;
  const formOpen = Boolean(formEl() && !formEl()!.hidden);
  if (formOpen) {
    const selected = clientEl()?.value ?? effectiveSelectedClientId();
    if (
      !selected ||
      selected === SELF_PLACEHOLDER ||
      (ownClientId && selected === ownClientId)
    ) {
      return true;
    }
  }
  return schedulesCache.some(
    (item) => item.enabled && (!item.client_id || (ownClientId && item.client_id === ownClientId)),
  );
}

function syncRefreshButton(): void {
  const btn = refreshEl();
  if (!btn) return;
  btn.disabled = schedulesLoading;
  btn.classList.toggle("is-loading", schedulesLoading);
}

function paintGuard(): void {
  const box = guardEl();
  const text = guardTextEl();
  const action = guardActionEl();
  if (!box || !text || !action) return;

  if (channelSignedIn === false) {
    box.hidden = false;
    text.textContent = loginWaiting
      ? t("chat.schedulesGuardSigningIn")
      : t("chat.schedulesGuardSignIn");
    action.textContent = t("chat.schedulesGuardSignInAction");
    action.disabled = loginWaiting;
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

function isSettledOnceSchedule(schedule: TeamupsSchedule): boolean {
  return (
    schedule.freq === "once" &&
    !schedule.enabled &&
    ["done", "failed", "missed"].includes(schedule.last_status)
  );
}

function runningStartMs(session: ChatSession | undefined, fallbackMs = 0): number {
  if (session) {
    for (let i = session.messages.length - 1; i >= 0; i -= 1) {
      if (session.messages[i].role === "user" && session.messages[i].at) {
        return session.messages[i].at;
      }
    }
    if (session.updatedAt) return session.updatedAt;
  }
  return fallbackMs;
}

function formatRunningElapsed(startedAt: number): string {
  if (!startedAt) return "";
  const sec = Math.max(1, Math.floor((Date.now() - startedAt) / 1000));
  const zh = getLocale() !== "en";
  if (sec < 60) return zh ? `已运行 ${sec} 秒` : `${sec}s`;
  const mins = Math.floor(sec / 60);
  const rem = sec % 60;
  if (mins < 60) {
    return zh ? `已运行 ${mins} 分 ${rem} 秒` : `${mins}m ${rem}s`;
  }
  const hours = Math.floor(mins / 60);
  return zh ? `已运行 ${hours} 小时 ${mins % 60} 分` : `${hours}h ${mins % 60}m`;
}

let runningElapsedTimer: number | null = null;
function syncRunningElapsedTimer(active: boolean): void {
  if (active && isSchedulePageOpen()) {
    if (runningElapsedTimer === null) {
      runningElapsedTimer = window.setInterval(() => {
        if (!isSchedulePageOpen()) {
          syncRunningElapsedTimer(false);
          return;
        }
        paintSchedules();
      }, 5000);
    }
  } else if (runningElapsedTimer !== null) {
    window.clearInterval(runningElapsedTimer);
    runningElapsedTimer = null;
  }
}

function paintSchedules(): void {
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

  if (channelSignedIn === false) {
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
  const filteredSchedules = schedulesCache.filter((s) => {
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
    if (matched && isChatRunning(matched.id)) runningSchedules.push(s);
    else if (!isSettledOnceSchedule(s)) scheduledOnly.push(s);
  }

  const runningTotal = activeOneShots.length + runningSchedules.length;
  syncRunningElapsedTimer(runningTotal > 0);
  if (runningStage && runningList) {
    runningStage.classList.toggle("has-running", runningTotal > 0);
    runningStage.hidden = scheduleView === "list" && runningTotal === 0;
    runningList.hidden = runningTotal === 0;
    if (runningEmpty) {
      runningEmpty.hidden = !(scheduleView === "board" && runningTotal === 0);
    }
    if (runningCount) {
      runningCount.textContent = String(runningTotal);
      runningCount.hidden = runningTotal === 0;
    }
    for (const session of activeOneShots) {
      const row = document.createElement("div");
      row.className = "chat-schedules-row is-running";
      if (drawerSelection?.kind === "session" && drawerSelection.sessionId === session.id) {
        row.classList.add("is-selected");
      }
      row.addEventListener("click", (event) => {
        if ((event.target as HTMLElement).closest("button")) return;
        selectSessionCard(session.id);
      });
      const copy = document.createElement("div");
      copy.className = "chat-schedules-copy";
      const metaTop = document.createElement("div");
      metaTop.className = "chat-schedules-card-meta-top";
      const tag = document.createElement("span");
      tag.className = "chat-schedules-card-tag";
      tag.textContent = session.workspaceName?.trim() || t("chat.scheduleModeOnce");
      const status = document.createElement("span");
      status.className = "chat-schedules-status is-running";
      status.textContent = t("chat.schedulesRunningNow");
      metaTop.append(tag, status);
      const title = document.createElement("strong");
      title.textContent = session.title || t("chat.scheduleModeOnce");
      const foot = document.createElement("div");
      foot.className = "chat-schedules-card-foot";
      const owner = document.createElement("span");
      owner.className = "chat-schedules-card-owner";
      if (session.runtime) {
        owner.append(makeAgentBadge(session.runtime, runtimeDisplayLabel(session.runtime)));
      }
      const elapsed = document.createElement("span");
      elapsed.className = "chat-schedules-card-when";
      elapsed.textContent = formatRunningElapsed(runningStartMs(session));
      const viewBtn = document.createElement("button");
      viewBtn.type = "button";
      viewBtn.className = "chat-schedules-mini";
      viewBtn.textContent = t("chat.schedulesViewProgress");
      viewBtn.addEventListener("click", () => openScheduleSession(session));
      foot.append(owner, elapsed, viewBtn);
      copy.append(metaTop, title, foot);
      row.append(copy);
      runningList.append(row);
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

  if (schedulesLoading && !schedulesLoaded && runningTotal === 0) {
    list.hidden = true;
    empty.hidden = formOpen;
    if (emptyText) emptyText.textContent = t("chat.schedulesLoading");
    if (emptyCta) emptyCta.hidden = true;
    if (createBtn) createBtn.hidden = true;
    paintFlowSections();
    return;
  }

  if (scheduledTotal === 0) {
    list.hidden = true;
    empty.hidden = formOpen;
    if (emptyText) emptyText.textContent = t("chat.schedulesEmpty");
    if (emptyCta) emptyCta.hidden = formOpen;
    if (createBtn) createBtn.hidden = runningTotal === 0 ? true : formOpen;
    paintFlowSections();
    return;
  }

  empty.hidden = true;
  if (createBtn) createBtn.hidden = formOpen;
  list.hidden = false;
  const ordered = sortSchedulesForFlow(scheduledOnly, () => false);
  for (const schedule of ordered) list.append(scheduleRow(schedule));
  paintFlowSections();
  syncScenesSection();
}

function scheduleRow(schedule: TeamupsSchedule): HTMLElement {
  const row = document.createElement("div");
  row.className = "chat-schedules-row";
  const matchedSession = findScheduleSession(schedule);
  const running = Boolean(matchedSession && isChatRunning(matchedSession.id));
  if (!schedule.enabled && !running) row.classList.add("is-off");
  if (running) row.classList.add("is-running");
  if (editingSchedule?.id === schedule.id) row.classList.add("is-editing");
  if (drawerSelection?.kind === "schedule" && drawerSelection.scheduleId === schedule.id) {
    row.classList.add("is-selected");
  }
  row.addEventListener("click", (event) => {
    if ((event.target as HTMLElement).closest("button")) return;
    selectScheduleCard(schedule.id);
  });

  const labelText = isDailyPlanSchedule(schedule)
    ? t("chat.proactivePlanEmptyTitle")
    : schedule.title || schedule.prompt.slice(0, 32);

  const copy = document.createElement("div");
  copy.className = "chat-schedules-copy";

  const binding = getScheduleBinding(schedule.id, schedule.chat);
  const runtimeId = binding?.runtime || matchedSession?.runtime || "";
  const runtimeTag = runtimeId ? runtimeDisplayLabel(runtimeId) : "";
  const workspaceTag = binding?.projectName || matchedSession?.workspaceName?.trim() || "";

  const metaTop = document.createElement("div");
  metaTop.className = "chat-schedules-card-meta-top";
  const tag = document.createElement("span");
  tag.className = "chat-schedules-card-tag";
  tag.textContent = workspaceTag || freqSummary(schedule);
  const status = document.createElement("span");
  status.className = running
    ? "chat-schedules-status is-running"
    : `chat-schedules-status is-${schedule.last_status || "quiet"}`;
  status.textContent = running
    ? t("chat.schedulesRunningNow")
    : statusLabel(schedule.last_status, schedule.enabled, schedule.freq);
  metaTop.append(tag, status);
  copy.append(metaTop);

  const topline = document.createElement("div");
  topline.className = "chat-schedules-topline";
  const titleBtn = document.createElement("button");
  titleBtn.type = "button";
  titleBtn.className = "chat-schedules-title-btn";
  titleBtn.textContent = labelText;
  titleBtn.addEventListener("click", () => {
    if (scheduleView === "board") selectScheduleCard(schedule.id);
    else if (matchedSession) openScheduleSession(matchedSession);
    else selectScheduleCard(schedule.id);
  });
  topline.append(titleBtn);
  copy.append(topline);

  const promptPreview = summarizeSchedulePrompt(schedule.prompt);
  if (promptPreview && promptPreview !== labelText) {
    const desc = document.createElement("p");
    desc.className = "chat-schedules-desc";
    desc.textContent = promptPreview;
    copy.append(desc);
  }

  const cardFoot = document.createElement("div");
  cardFoot.className = "chat-schedules-card-foot";
  const owner = document.createElement("span");
  owner.className = "chat-schedules-card-owner";
  if (runtimeId) {
    owner.append(makeAgentBadge(runtimeId, runtimeTag));
  } else {
    owner.textContent = computerName(schedule.client_id, schedule.client_name);
  }
  const when = document.createElement("span");
  when.className = "chat-schedules-card-when";
  when.textContent = running
    ? formatRunningElapsed(runningStartMs(matchedSession, schedule.last_run_at))
    : scheduleTimeShort(schedule);
  cardFoot.append(owner, when);
  if (running && matchedSession) {
    const viewBtn = document.createElement("button");
    viewBtn.type = "button";
    viewBtn.className = "chat-schedules-mini";
    viewBtn.textContent = t("chat.schedulesViewProgress");
    viewBtn.addEventListener("click", () => openScheduleSession(matchedSession));
    cardFoot.append(viewBtn);
  }
  copy.append(cardFoot);

  const summary = document.createElement("span");
  summary.className = "chat-schedules-summary";
  summary.textContent = [
    workspaceTag,
    runtimeTag,
    freqSummary(schedule),
    scheduleTimeLabel(schedule),
    computerName(schedule.client_id, schedule.client_name),
  ]
    .filter(Boolean)
    .join(" · ");
  copy.append(summary);

  const actions = document.createElement("div");
  actions.className = "chat-schedules-actions";
  if (matchedSession) {
    const view = document.createElement("button");
    view.type = "button";
    view.className = "chat-schedules-mini";
    view.textContent = t("chat.schedulesOpenChat");
    view.addEventListener("click", () => openScheduleSession(matchedSession));
    actions.append(view);
  }
  const run = document.createElement("button");
  run.type = "button";
  run.className = "chat-schedules-mini";
  run.textContent = t("chat.schedulesRunNow");
  run.addEventListener("click", () => void runNow(schedule, run));
  const edit = document.createElement("button");
  edit.type = "button";
  edit.className = "chat-schedules-mini";
  edit.textContent = t("chat.schedulesEdit");
  edit.addEventListener("click", () => openForm(schedule));
  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "chat-schedules-mini";
  toggle.textContent = schedule.enabled
    ? t("chat.schedulesDisable")
    : t("chat.schedulesEnable");
  toggle.addEventListener("click", () => void toggleSchedule(schedule, toggle));
  const del = document.createElement("button");
  del.type = "button";
  del.className = "chat-schedules-mini is-danger";
  del.textContent = t("chat.schedulesDelete");
  del.addEventListener("click", () => void removeSchedule(schedule));
  actions.append(run, edit, toggle, del);

  row.append(copy, actions);
  return row;
}

function freqSummary(schedule: TeamupsSchedule): string {
  const clock = schedule.hhmm;
  if (schedule.freq === "once") return t("chat.schedulesOnceAt", { time: clock });
  if (schedule.freq === "weekly") {
    const days = String(schedule.weekdays || "")
      .split(",")
      .map((part) => Number(part.trim()))
      .filter((day) => day >= 1 && day <= 7)
      .sort((a, b) => a - b);
    const key = days.join(",");
    if (key === "1,2,3,4,5") return t("chat.schedulesWeekdaysAt", { time: clock });
    if (key === "6,7") return t("chat.schedulesWeekendsAt", { time: clock });
    const names = days.map((day) => weekdayLabel(day)).join("·");
    return `${t("chat.schedulesWeeklyAt", { time: clock })}${names ? ` ${names}` : ""}`;
  }
  return t("chat.schedulesDailyAt", { time: clock });
}

function weekdayLabel(isoDay: number): string {
  // weekdays 里 1=周一…7=周日；narrow 名随界面语言走。
  const anchor = new Date(Date.UTC(2024, 0, 1 + ((isoDay - 1) % 7)));
  try {
    return new Intl.DateTimeFormat(getLocale() === "en" ? "en-US" : "zh-CN", {
      weekday: "short",
      timeZone: "UTC",
    }).format(anchor);
  } catch {
    return String(isoDay);
  }
}

let serverClockOffsetMs = 0;

function nextRunText(at: number, allowRelative = false): string {
  if (!at) return "—";
  const nowMs = Date.now();
  if (allowRelative) {
    const rel = formatRelativeCountdown(at, nowMs, serverClockOffsetMs, getLocale() !== "en");
    if (rel) return rel;
  }
  const adjustedAt = displayTimeFromServerMs(at, serverClockOffsetMs);
  const date = new Date(adjustedAt);
  const now = new Date(nowMs);
  const clock = date.toLocaleTimeString(getLocale() === "en" ? "en-US" : "zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
  if (date.toDateString() === now.toDateString()) return clock;
  return `${date.getMonth() + 1}/${date.getDate()} ${clock}`;
}

function computerName(clientId: string, savedName = ""): string {
  if (!clientId) return t("chat.schedulesDefaultComputer");
  const found = computersCache.find((item) => item.id === clientId);
  if (found) return found.name;
  const trimmed = savedName.trim();
  if (ownClientId && clientId === ownClientId) {
    return trimmed || ownComputerName || t("chat.schedulesThisComputer");
  }
  if (trimmed) {
    return t("chat.schedulesNamedOffline", { name: trimmed });
  }
  return t("chat.schedulesGoneComputer");
}

function scheduleTimeShort(schedule: TeamupsSchedule): string {
  if (schedule.enabled) return nextRunText(schedule.next_run_at, true);
  if (schedule.last_run_at) return nextRunText(schedule.last_run_at, false);
  return "";
}

function scheduleTimeLabel(schedule: TeamupsSchedule): string {
  if (schedule.enabled) return `${t("chat.schedulesNext")} ${nextRunText(schedule.next_run_at, true)}`;
  if (schedule.last_run_at) return `${t("chat.schedulesLast")} ${nextRunText(schedule.last_run_at, false)}`;
  return "";
}

function statusLabel(lastStatus: string, enabled: boolean, freq = ""): string {
  const settledOnce =
    !enabled &&
    freq === "once" &&
    ["done", "failed", "missed", "sent", "queued"].includes(lastStatus);
  if (!enabled && !settledOnce) return t("chat.schedulesDisabled");
  switch (lastStatus) {
    case "sent":
      return t("chat.schedulesStSent");
    case "queued":
      return t("chat.schedulesStQueued");
    case "done":
      return t("chat.schedulesStDone");
    case "failed":
      return t("chat.schedulesStFailed");
    case "missed":
      return t("chat.schedulesStMissed");
    default:
      return t("chat.schedulesStWaiting");
  }
}

async function ensureOwnClientInfo(): Promise<string> {
  if (ownClientId && ownComputerName) return ownClientId;
  const pref = await teamupsChannelPref().catch(() => null);
  if (pref) {
    if (pref.client_id?.trim()) ownClientId = pref.client_id.trim();
    if (pref.computer_name?.trim()) ownComputerName = pref.computer_name.trim();
    channelSignedIn = pref.signed_in;
    channelEnabled = pref.enabled;
  }
  if (!ownClientId) {
    const id = (await teamupsChannelClientId().catch(() => "")).trim();
    if (id) ownClientId = id;
  }
  return ownClientId;
}

async function loadSchedules(opts: { silent?: boolean } = {}): Promise<void> {
  if (schedulesLoading) return;
  schedulesLoading = true;
  syncRefreshButton();
  if (!opts.silent) paintSchedules();
  try {
    const pref = await teamupsChannelPref().catch(() => null);
    if (pref) {
      if (pref.client_id?.trim()) ownClientId = pref.client_id.trim();
      if (pref.computer_name?.trim()) ownComputerName = pref.computer_name.trim();
      channelSignedIn = pref.signed_in;
      channelEnabled = pref.enabled;
      if (pref.signed_in) loginWaiting = false;
    } else {
      await ensureOwnClientInfo();
    }
    if (channelSignedIn === false) {
      schedulesCache = [];
      computersCache = [];
      schedulesLoaded = false;
      return;
    }
    const [schedResult, compResult] = await Promise.allSettled([
      teamupsSchedules(),
      teamupsComputers(),
    ]);
    if (compResult.status === "fulfilled") {
      computersCache = compResult.value;
    }
    if (schedResult.status === "fulfilled") {
      schedulesCache = schedResult.value;
      for (const item of schedulesCache) {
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
      schedulesLoaded = true;
      const offset = await teamupsClockOffsetMs().catch(() => null);
      if (typeof offset === "number" && Number.isFinite(offset)) {
        serverClockOffsetMs = offset;
      }
    } else if (!opts.silent) {
      deps.setStatus(
        friendlyScheduleError(schedResult.reason, "chat.schedulesLoadFailed"),
        "warn",
      );
    }
  } catch (error) {
    if (!opts.silent) {
      deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
    }
  } finally {
    schedulesLoading = false;
    syncRefreshButton();
    paintClientSelect();
    paintSchedules();
    paintPlans();
    if (isSchedulePageOpen()) paint();
  }
}

async function handleGuardAction(): Promise<void> {
  const mode = guardActionEl()?.dataset.mode;
  if (mode === "signin") {
    if (loginWaiting) return;
    loginWaiting = true;
    paintGuard();
    try {
      const started = await startTeamupsLogin();
      await openBrowserUrl(started.verification_url);
    } catch (error) {
      loginWaiting = false;
      paintGuard();
      deps.setStatus(teamupsLoginFailure(error), "warn");
    }
    return;
  }
  if (mode === "channel") {
    try {
      await teamupsChannelSetEnabled(true);
      channelEnabled = true;
      const settingsSwitch = document.querySelector<HTMLInputElement>(
        "#chat-settings-channel-switch",
      );
      if (settingsSwitch && !settingsSwitch.checked) {
        settingsSwitch.checked = true;
        settingsSwitch.dispatchEvent(new Event("change"));
      }
      paintGuard();
      deps.setStatus(t("chat.schedulesChannelTurnedOn"), "ok");
    } catch (error) {
      deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
    }
  }
}

async function runNow(schedule: TeamupsSchedule, button: HTMLButtonElement): Promise<void> {
  const zh = getLocale() === "zh";
  const prevText = button.textContent || "";
  button.disabled = true;
  button.textContent = zh ? "正在派发…" : "Starting…";
  drawerRunNote = {
    scheduleId: schedule.id,
    text: zh ? "正在向电脑派发这次执行…" : "Dispatching to your computer…",
    tone: "ok",
  };
  paintScheduleDrawer();

  const targetsThisPc = !schedule.client_id || schedule.client_id === ownClientId;
  const runLocally = async (): Promise<boolean> => {
    const matched = findScheduleSession(schedule);
    if (matched && deps.sendFollowUp) {
      const ok = await deps.sendFollowUp(matched.id, schedule.prompt);
      if (ok) return true;
    }
    if (deps.dispatchOneShotTask) {
      const binding = getScheduleBinding(schedule.id, schedule.chat);
      const sessionId = await deps.dispatchOneShotTask({
        prompt: schedule.prompt,
        projectName: binding?.projectName || schedule.project_name || "",
        runtime: binding?.runtime || schedule.runtime || "",
      });
      if (sessionId) {
        drawerSelection = { kind: "session", sessionId };
        return true;
      }
    }
    return false;
  };

  try {
    const outcome = await teamupsRunSchedule(schedule.id);
    if (!outcome.sent && targetsThisPc) {
      const localStarted = await runLocally();
      if (localStarted) {
        drawerRunNote = {
          scheduleId: schedule.id,
          text: zh ? "已在本机直接开始执行。" : "Started directly on this computer.",
          tone: "ok",
        };
        deps.setStatus(t("chat.schedulesRunSent"), "ok");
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
    drawerRunNote = {
      scheduleId: schedule.id,
      text: msg,
      tone: outcome.sent ? "ok" : "warn",
    };
    deps.setStatus(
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
        drawerRunNote = {
          scheduleId: schedule.id,
          text: zh ? "已在本机直接开始执行。" : "Started directly on this computer.",
          tone: "ok",
        };
        deps.setStatus(t("chat.schedulesRunSent"), "ok");
        paintSchedules();
        return;
      }
    }
    const errText = friendlyScheduleError(error, "chat.schedulesLoadFailed");
    drawerRunNote = {
      scheduleId: schedule.id,
      text: errText,
      tone: "error",
    };
    deps.setStatus(errText, "error");
    paintScheduleDrawer();
  } finally {
    button.disabled = false;
    button.textContent = prevText;
  }
}

async function toggleSchedule(schedule: TeamupsSchedule, button: HTMLButtonElement): Promise<void> {
  button.disabled = true;
  try {
    const updated = await teamupsUpdateSchedule(schedule.id, {
      enabled: !schedule.enabled,
    });
    schedulesCache = schedulesCache.map((item) => (item.id === updated.id ? updated : item));
    paintSchedules();
  } catch (error) {
    deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
  } finally {
    button.disabled = false;
  }
}

async function removeSchedule(schedule: TeamupsSchedule): Promise<void> {
  if (!window.confirm(t("chat.schedulesDeleteConfirm"))) return;
  try {
    await teamupsDeleteSchedule(schedule.id);
    deleteScheduleBinding(schedule.id, schedule.chat);
    schedulesCache = schedulesCache.filter((item) => item.id !== schedule.id);
    if (editingSchedule?.id === schedule.id) closeForm();
    paintSchedules();
    deps.setStatus(t("chat.schedulesDeleted"), "ok");
  } catch (error) {
    deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "warn");
  }
}

function paintDays(): void {
  const box = daysEl();
  if (!box) return;
  box.replaceChildren();
  for (let isoDay = 1; isoDay <= 7; isoDay += 1) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = pickedDays.has(isoDay)
      ? "chat-schedules-day is-on"
      : "chat-schedules-day";
    button.textContent = weekdayLabel(isoDay);
    button.addEventListener("click", () => {
      if (pickedDays.has(isoDay)) pickedDays.delete(isoDay);
      else pickedDays.add(isoDay);
      paintDays();
    });
    box.append(button);
  }
}

export type ScheduleClientOptionsResult = {
  options: { value: string; label: string }[];
  selected: string;
};

export function buildScheduleClientOptions(params: {
  ownClientId: string;
  ownComputerName: string;
  computers: TeamupsComputer[];
  editingSchedule: Pick<TeamupsSchedule, "client_id" | "client_name"> | null;
  pickedClientId: string | null;
}): ScheduleClientOptionsResult {
  const { ownClientId: ownId, ownComputerName: ownName, computers, editingSchedule: editing, pickedClientId: picked } = params;
  const options: { value: string; label: string }[] = [];

  const ownOnline = ownId ? computers.find((item) => item.id === ownId) : undefined;
  const rawOwnName = (ownOnline?.name || ownName).trim();
  const genericOwn = t("chat.schedulesThisComputer");
  const selfLabel =
    rawOwnName && rawOwnName !== genericOwn && rawOwnName !== "这台电脑" && rawOwnName !== "This computer"
      ? t("chat.schedulesNamedThisComputer", { name: rawOwnName })
      : genericOwn;
  const selfValue = ownId || SELF_PLACEHOLDER;
  options.push({ value: selfValue, label: selfLabel });

  for (const pc of computers) {
    if (ownId && pc.id === ownId) continue;
    options.push({ value: pc.id, label: pc.name || pc.id });
  }

  if (
    editing?.client_id &&
    editing.client_id !== ownId &&
    !computers.some((pc) => pc.id === editing.client_id)
  ) {
    const trimmed = (editing.client_name || "").trim();
    const offlineLabel = trimmed
      ? t("chat.schedulesNamedOffline", { name: trimmed })
      : t("chat.schedulesGoneComputer");
    options.push({ value: editing.client_id, label: offlineLabel });
  }

  const defaultPc = computers.find((item) => item.default);
  const defaultName = defaultPc?.name?.trim() || "";
  const defaultLabel =
    defaultName && (!ownId || defaultPc!.id !== ownId)
      ? t("chat.schedulesFollowNamedDefault", { name: defaultName })
      : t("chat.schedulesFollowDefault");
  options.push({ value: "", label: defaultLabel });

  let desired: string;
  if (picked !== null) {
    desired = picked === SELF_PLACEHOLDER ? selfValue : picked;
  } else if (editing) {
    desired = editing.client_id;
  } else {
    desired = selfValue;
  }

  const selected = options.some((opt) => opt.value === desired) ? desired : selfValue;
  return { options, selected };
}

function paintClientSelect(): void {
  const select = clientEl();
  if (!select) return;
  select.replaceChildren();

  const { options, selected } = buildScheduleClientOptions({
    ownClientId,
    ownComputerName,
    computers: computersCache,
    editingSchedule,
    pickedClientId,
  });

  for (const item of options) {
    const opt = document.createElement("option");
    opt.value = item.value;
    opt.textContent = item.label;
    select.append(opt);
  }
  select.value = selected;
}

function resizePromptTextarea(): void {
  const prompt = promptEl();
  if (!prompt) return;
  prompt.style.height = "auto";
  const next = Math.min(Math.max(prompt.scrollHeight, 76), 200);
  prompt.style.height = `${next}px`;
}

export function normalizeScheduleHhmm(raw: string): string | null {
  const cleaned = raw.trim().replace(/：/g, ":");
  const colonMatch = /^(\d{1,2}):(\d{1,2})$/.exec(cleaned);
  if (colonMatch) {
    const h = Number(colonMatch[1]);
    const m = Number(colonMatch[2]);
    if (h >= 0 && h <= 23 && m >= 0 && m <= 59) {
      return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
    }
    return null;
  }
  const compactMatch = /^(\d{2})(\d{2})$/.exec(cleaned);
  if (compactMatch) {
    const h = Number(compactMatch[1]);
    const m = Number(compactMatch[2]);
    if (h >= 0 && h <= 23 && m >= 0 && m <= 59) {
      return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
    }
  }
  return null;
}

function currentHhmm(): string {
  return normalizeScheduleHhmm(timeEl()?.value || "") || "08:00";
}

function syncOnceQuickPills(show: boolean): void {
  const host = document.querySelector<HTMLElement>("#chat-schedules-once-quick");
  if (!host) return;
  if (!show) {
    host.hidden = true;
    host.replaceChildren();
    return;
  }
  const zh = getLocale() !== "en";
  host.hidden = false;
  host.replaceChildren();
  const options = [
    { mins: 5, label: zh ? "5 分钟后" : "In 5m" },
    { mins: 30, label: zh ? "30 分钟后" : "In 30m" },
    { mins: 60, label: zh ? "1 小时后" : "In 1h" },
  ];
  for (const opt of options) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-schedules-once-pill";
    btn.textContent = opt.label;
    btn.addEventListener("click", () => {
      const target = new Date(Date.now() + opt.mins * 60_000);
      const hh = String(target.getHours()).padStart(2, "0");
      const mm = String(target.getMinutes()).padStart(2, "0");
      setScheduleTime(`${hh}:${mm}`);
    });
    host.append(btn);
  }
}

function syncOnceTimeHint(): void {
  const hint = document.querySelector<HTMLElement>("#chat-schedules-time-hint");
  const freq = freqEl()?.value || "daily";
  const showOnce = freq === "once" && formMode === "schedule";
  syncOnceQuickPills(showOnce);
  if (!hint) return;
  if (!showOnce) {
    hint.hidden = true;
    hint.textContent = "";
    return;
  }
  if (Math.abs(serverClockOffsetMs) >= CLOCK_SKEW_THRESHOLD_MS) {
    const mins = Math.max(1, Math.round(Math.abs(serverClockOffsetMs) / 60_000));
    hint.hidden = false;
    hint.textContent = t("chat.schedulesClockSkewHint", { mins: String(mins) });
    return;
  }
  const [h, m] = currentHhmm().split(":").map(Number);
  if (!Number.isFinite(h) || !Number.isFinite(m)) {
    hint.hidden = true;
    return;
  }
  const now = new Date();
  const target = new Date(now.getFullYear(), now.getMonth(), now.getDate(), h, m, 0, 0);
  const diffMin = (target.getTime() - now.getTime()) / 60_000;
  const soon = diffMin >= -5 && diffMin <= 5;
  hint.hidden = !soon;
  hint.textContent = soon ? t("chat.schedulesOnceSoonHint") : "";
}

function setScheduleTime(raw: string): void {
  const hhmm = normalizeScheduleHhmm(raw) || "08:00";
  const input = timeEl();
  if (input) input.value = hhmm;
  const label = timeLabelEl();
  if (label) label.textContent = hhmm;
  const custom = timeCustomEl();
  if (custom && document.activeElement !== custom) custom.value = hhmm;
  syncTimePopoverSelection(hhmm);
  syncOnceTimeHint();
}

function syncTimePopoverSelection(hhmm: string): void {
  const [hourStr, minStr] = hhmm.split(":");
  timePresetsEl()
    ?.querySelectorAll<HTMLButtonElement>("[data-preset-time]")
    .forEach((btn) => {
      btn.classList.toggle("is-on", btn.dataset.presetTime === hhmm);
    });
  timeHoursEl()
    ?.querySelectorAll<HTMLButtonElement>("[data-hour]")
    .forEach((btn) => {
      btn.classList.toggle("is-on", btn.dataset.hour === hourStr);
    });
  timeMinutesEl()
    ?.querySelectorAll<HTMLButtonElement>("[data-minute]")
    .forEach((btn) => {
      btn.classList.toggle("is-on", btn.dataset.minute === minStr);
    });
}

function ensureTimePopoverBuilt(): void {
  const presets = timePresetsEl();
  const hours = timeHoursEl();
  const minutes = timeMinutesEl();
  if (!presets || !hours || !minutes) return;
  if (hours.childElementCount > 0) return;

  for (const preset of TIME_PRESETS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-timepicker-preset";
    btn.dataset.presetTime = preset;
    btn.textContent = preset;
    btn.addEventListener("click", () => {
      setScheduleTime(preset);
      closeTimePicker();
    });
    presets.append(btn);
  }

  for (let h = 0; h < 24; h += 1) {
    const hh = String(h).padStart(2, "0");
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-timepicker-cell";
    btn.dataset.hour = hh;
    btn.textContent = hh;
    btn.addEventListener("click", () => {
      const [, mm] = currentHhmm().split(":");
      setScheduleTime(`${hh}:${mm}`);
    });
    hours.append(btn);
  }

  for (let m = 0; m < 60; m += 1) {
    const mm = String(m).padStart(2, "0");
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = m % 5 === 0 ? "chat-timepicker-cell is-step" : "chat-timepicker-cell";
    btn.dataset.minute = mm;
    btn.textContent = mm;
    btn.addEventListener("click", () => {
      const [hh] = currentHhmm().split(":");
      setScheduleTime(`${hh}:${mm}`);
    });
    minutes.append(btn);
  }
}

function openTimePicker(): void {
  const popover = timePopoverEl();
  const btn = timeBtnEl();
  if (!popover || !btn) return;
  ensureTimePopoverBuilt();
  const hhmm = currentHhmm();
  const custom = timeCustomEl();
  if (custom) custom.value = hhmm;
  syncTimePopoverSelection(hhmm);

  const rect = btn.getBoundingClientRect();
  const spaceBelow = window.innerHeight - rect.bottom;
  popover.classList.toggle("is-up", spaceBelow < 290 && rect.top > 290);

  popover.hidden = false;
  btn.setAttribute("aria-expanded", "true");
  btn.classList.add("is-open");

  window.requestAnimationFrame(() => {
    timeHoursEl()
      ?.querySelector<HTMLElement>(".chat-timepicker-cell.is-on")
      ?.scrollIntoView({ block: "center" });
    timeMinutesEl()
      ?.querySelector<HTMLElement>(".chat-timepicker-cell.is-on")
      ?.scrollIntoView({ block: "center" });
  });
}

function closeTimePicker(): void {
  const popover = timePopoverEl();
  const btn = timeBtnEl();
  const custom = timeCustomEl();
  if (custom && custom.value.trim()) {
    const parsed = normalizeScheduleHhmm(custom.value);
    if (parsed) setScheduleTime(parsed);
  }
  if (popover) popover.hidden = true;
  if (btn) {
    btn.setAttribute("aria-expanded", "false");
    btn.classList.remove("is-open");
  }
}

function toggleTimePicker(): void {
  const popover = timePopoverEl();
  if (!popover) return;
  if (popover.hidden) openTimePicker();
  else closeTimePicker();
}

function syncPolishControls(): void {
  const btn = polishBtnEl();
  const label = polishLabelEl();
  const undo = polishUndoEl();
  const prompt = promptEl();
  if (btn) {
    btn.disabled = polishing || formSaving;
    btn.classList.toggle("is-loading", polishing);
  }
  if (label) {
    label.textContent = polishing ? t("chat.schedulesPolishing") : t("chat.schedulesPolish");
  }
  if (undo) {
    undo.hidden = polishing || prePolishDraft === null;
    undo.disabled = polishing || formSaving;
    undo.textContent = t("chat.schedulesPolishUndo");
  }
  if (prompt) {
    prompt.readOnly = polishing;
    prompt.classList.toggle("is-polishing", polishing);
  }
}

async function runPolishDraft(): Promise<void> {
  if (polishing || formSaving) return;
  const prompt = promptEl();
  const draft = (prompt?.value || "").trim();
  if (!draft) {
    deps.setStatus(t("chat.schedulesPolishNeedText"), "warn");
    prompt?.focus();
    return;
  }

  polishing = true;
  syncPolishControls();
  try {
    const pick = deps.defaultModelPick?.();
    const polished = await polishSchedulePrompt({
      prompt: draft,
      runtime: pick?.runtime ?? null,
      providerId: pick?.providerId ?? null,
      model: pick?.model ?? null,
      locale: getLocale(),
    });
    const next = polished.trim();
    if (next && prompt) {
      prePolishDraft = draft;
      prompt.value = next;
      resizePromptTextarea();
      prompt.focus();
      const end = prompt.value.length;
      prompt.setSelectionRange(end, end);
      deps.setStatus(t("chat.schedulesPolished"), "ok");
    }
  } catch (error) {
    const raw = error instanceof Error ? error.message : String(error ?? "");
    if (raw.includes("no_model_ready") || raw.includes("official_provider_missing")) {
      deps.setStatus(t("chat.schedulesPolishNoModel"), "warn");
    } else {
      deps.setStatus(friendlyScheduleError(error, "chat.schedulesPolishFailed"), "warn");
    }
  } finally {
    polishing = false;
    syncPolishControls();
  }
}

function undoPolishDraft(): void {
  if (prePolishDraft === null) return;
  const prompt = promptEl();
  if (prompt) {
    prompt.value = prePolishDraft;
    resizePromptTextarea();
    prompt.focus();
  }
  prePolishDraft = null;
  syncPolishControls();
  deps.setStatus(t("chat.schedulesPolishRestored"), "muted");
}

function applyFormMode(mode: "schedule" | "oneshot"): void {
  formMode = editingSchedule ? "schedule" : mode;
  const toggle = document.querySelector<HTMLElement>("#chat-schedules-mode-toggle");
  if (toggle) {
    toggle.hidden = Boolean(editingSchedule);
    toggle.querySelectorAll<HTMLButtonElement>("[data-form-mode]").forEach((btn) => {
      const on = btn.dataset.formMode === formMode;
      btn.classList.toggle("is-on", on);
      btn.setAttribute("aria-selected", on ? "true" : "false");
    });
  }
  const whenField = document.querySelector<HTMLElement>("#chat-schedules-when-field");
  const clientField = document.querySelector<HTMLElement>("#chat-schedules-client-field");
  const days = daysEl();
  const isOnce = formMode === "oneshot";
  if (whenField) whenField.hidden = isOnce;
  if (clientField) clientField.hidden = isOnce;
  if (days) days.hidden = isOnce || (freqEl()?.value || "daily") !== "weekly";
  syncFormHeaderAndSave();
}

function syncFormHeaderAndSave(): void {
  const title = formTitleEl();
  if (title) {
    title.textContent = editingSchedule
      ? t("chat.schedulesFormEditTitle")
      : formMode === "oneshot"
        ? t("chat.scheduleModeOnce")
        : t("chat.schedulesFormNewTitle");
  }
  const save = saveEl();
  if (save) {
    save.disabled = formSaving || polishing;
    save.textContent = formSaving
      ? t("chat.schedulesSaving")
      : formMode === "oneshot"
        ? t("chat.scheduleOneShotSubmit")
        : t("chat.schedulesSave");
  }
  syncPolishControls();
}

const projectSelectEl = () =>
  document.querySelector<HTMLSelectElement>("#chat-schedules-project");
const runtimeInputEl = () =>
  document.querySelector<HTMLInputElement>("#chat-schedules-runtime");
const runtimeChipsEl = () =>
  document.querySelector<HTMLElement>("#chat-schedules-runtime-chips");

let installedAgentsCache: Array<{ id: string; label: string }> = [];
let installedAgentsLoaded = false;

async function ensureInstalledAgents(): Promise<void> {
  if (installedAgentsLoaded) return;
  installedAgentsLoaded = true;
  try {
    installedAgentsCache = await listInstalledAskAgents();
  } catch {
    installedAgentsCache = [];
  }
}

function makeAgentBadge(runtimeId: string, label: string): HTMLElement {
  const wrap = document.createElement("span");
  wrap.className = "chat-schedules-agent-badge";
  if (runtimeId) {
    const icon = document.createElement("span");
    icon.className = "chat-schedules-agent-icon";
    setAgentBrandIcon(icon, runtimeId);
    wrap.append(icon);
  }
  const text = document.createElement("span");
  text.textContent = label;
  wrap.append(text);
  return wrap;
}

function paintBindingSelects(selectedProject: string, selectedRuntime: string): void {
  const projEl = projectSelectEl();
  if (projEl) {
    projEl.replaceChildren();
    const defOpt = document.createElement("option");
    defOpt.value = "";
    defOpt.textContent = t("chat.schedulesProjectFollowDefault");
    projEl.append(defOpt);
    const names = Object.keys(deps.workspaceDoc()?.workspaces ?? {}).sort((a, b) =>
      a.localeCompare(b),
    );
    for (const name of names) {
      const opt = document.createElement("option");
      opt.value = name;
      opt.textContent = name;
      projEl.append(opt);
    }
    if (selectedProject && !names.includes(selectedProject)) {
      const extra = document.createElement("option");
      extra.value = selectedProject;
      extra.textContent = selectedProject;
      projEl.append(extra);
    }
    projEl.value = selectedProject;
  }

  const hiddenInput = runtimeInputEl();
  if (hiddenInput) hiddenInput.value = selectedRuntime;
  const chipsHost = runtimeChipsEl();
  if (chipsHost) {
    chipsHost.replaceChildren();
    const seen = new Set<string>();
    const choices: Array<{ id: string; label: string }> = [
      { id: "", label: t("chat.schedulesRuntimeFollowDefault") },
      ...installedAgentsCache,
    ];
    if (!choices.some((c) => c.id === "doctor")) {
      choices.push({ id: "doctor", label: runtimeDisplayLabel("doctor") });
    }
    if (selectedRuntime && !choices.some((c) => c.id === selectedRuntime)) {
      choices.push({ id: selectedRuntime, label: runtimeDisplayLabel(selectedRuntime) });
    }
    for (const item of choices) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      const chip = document.createElement("button");
      chip.type = "button";
      chip.className = "chat-schedules-runtime-chip";
      const active = item.id === selectedRuntime;
      chip.classList.toggle("is-on", active);
      chip.setAttribute("role", "radio");
      chip.setAttribute("aria-checked", active ? "true" : "false");
      if (item.id) {
        const icon = document.createElement("span");
        icon.className = "chat-schedules-agent-icon";
        setAgentBrandIcon(icon, item.id);
        chip.append(icon);
      }
      const text = document.createElement("span");
      text.textContent = item.label || runtimeDisplayLabel(item.id);
      chip.append(text);
      chip.addEventListener("click", () => {
        paintBindingSelects(projectSelectEl()?.value ?? "", item.id);
      });
      chipsHost.append(chip);
    }
  }
}

function openForm(schedule?: TeamupsSchedule, preset?: ScheduleScenePreset): void {
  editingSchedule = schedule ?? null;
  pickedClientId = schedule ? schedule.client_id : null;
  prePolishDraft = null;
  closeTimePicker();
  const prompt = promptEl();
  const freq = freqEl();
  const days = daysEl();

  if (schedule) {
    if (prompt) prompt.value = schedule.prompt;
    if (freq) freq.value = schedule.freq || "daily";
    setScheduleTime(schedule.hhmm || "08:00");
    pickedDays.clear();
    const parsed = String(schedule.weekdays || "")
      .split(",")
      .map((part) => Number(part.trim()))
      .filter((day) => day >= 1 && day <= 7);
    for (const day of parsed.length > 0 ? parsed : [1, 2, 3, 4, 5]) pickedDays.add(day);
  } else if (preset) {
    if (prompt) prompt.value = preset.prompt;
    if (freq) freq.value = preset.freq;
    setScheduleTime(preset.hhmm);
    pickedDays.clear();
    for (const day of preset.weekdays.length > 0 ? preset.weekdays : [1, 2, 3, 4, 5]) {
      pickedDays.add(day);
    }
  } else {
    if (prompt) prompt.value = "";
    if (freq) freq.value = "daily";
    setScheduleTime("08:00");
    pickedDays.clear();
    for (const day of [1, 2, 3, 4, 5]) pickedDays.add(day);
  }

  if (days) {
    days.hidden = (freq?.value || "daily") !== "weekly";
  }
  applyFormMode("schedule");
  paintDays();
  paintClientSelect();

  const existingBinding = schedule ? getScheduleBinding(schedule.id, schedule.chat) : null;
  const matchedForForm = schedule ? findScheduleSession(schedule) : undefined;
  const initialProject = schedule
    ? (existingBinding?.projectName ?? matchedForForm?.workspaceName?.trim() ?? "")
    : (sessionWorkspaceName(deps.activeSession(), deps.workspaceDoc()) ?? "");
  const initialRuntime = schedule
    ? (existingBinding?.runtime ?? matchedForForm?.runtime ?? "")
    : (deps.activeSession().runtime ?? "");
  paintBindingSelects(initialProject, initialRuntime);
  if (!installedAgentsLoaded) {
    void ensureInstalledAgents().then(() => {
      paintBindingSelects(
        projectSelectEl()?.value ?? initialProject,
        runtimeInputEl()?.value ?? initialRuntime,
      );
    });
  }

  formEl()?.removeAttribute("hidden");
  paintSchedules();
  resizePromptTextarea();
  formEl()?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  prompt?.focus();

  if (!ownClientId || !ownComputerName) {
    void ensureOwnClientInfo().then(() => {
      paintClientSelect();
      paintGuard();
    });
  }
}

function closeForm(): void {
  editingSchedule = null;
  pickedClientId = null;
  prePolishDraft = null;
  closeTimePicker();
  formEl()?.setAttribute("hidden", "true");
  const prompt = promptEl();
  if (prompt) {
    prompt.value = "";
    prompt.style.height = "";
  }
  syncPolishControls();
  paintSchedules();
}

async function submitForm(event: Event): Promise<void> {
  event.preventDefault();
  if (formSaving) return;
  const prompt = (promptEl()?.value || "").trim();
  if (!prompt) {
    deps.setStatus(t("chat.schedulesNeedPrompt"), "warn");
    promptEl()?.focus();
    return;
  }

  if (!editingSchedule && formMode === "oneshot") {
    const boundProject = (projectSelectEl()?.value || "").trim();
    const boundRuntime = (runtimeInputEl()?.value || "").trim();
    formSaving = true;
    syncFormHeaderAndSave();
    try {
      const sessionId = await deps.dispatchOneShotTask?.({
        prompt,
        projectName: boundProject,
        runtime: boundRuntime,
      });
      closeForm();
      if (sessionId) {
        deps.setStatus(t("chat.scheduleOneShotStarted"), "ok");
        selectSessionCard(sessionId);
      }
    } catch (error) {
      deps.setStatus(friendlyScheduleError(error, "chat.schedulesSaveFailed"), "error");
    } finally {
      formSaving = false;
      syncFormHeaderAndSave();
    }
    return;
  }

  const freq = freqEl()?.value || "daily";
  if (freq === "weekly" && pickedDays.size === 0) {
    deps.setStatus(t("chat.schedulesNeedDay"), "warn");
    return;
  }
  const hhmm = currentHhmm();
  const weekdays = freq === "weekly" ? [...pickedDays].sort((a, b) => a - b).join(",") : "";
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";

  formSaving = true;
  syncFormHeaderAndSave();
  try {
    await ensureOwnClientInfo();
    const select = clientEl();
    const rawValue = select ? select.value : effectiveSelectedClientId();
    const clientId = rawValue === SELF_PLACEHOLDER ? ownClientId : rawValue;
    const pickedPc = clientId ? computersCache.find((pc) => pc.id === clientId) : undefined;
    const clientName =
      pickedPc?.name ||
      (clientId && clientId === ownClientId ? ownComputerName : "") ||
      (editingSchedule && editingSchedule.client_id === clientId
        ? editingSchedule.client_name
        : "");

    const boundProject = (projectSelectEl()?.value || "").trim();
    const boundRuntime = (runtimeInputEl()?.value || "").trim();
    const effectiveHhmm =
      freq === "once" ? alignOnceHhmmToServer(hhmm, Date.now(), serverClockOffsetMs) : hhmm;

    if (editingSchedule) {
      const updated = await teamupsUpdateSchedule(editingSchedule.id, {
        prompt,
        freq,
        hhmm: effectiveHhmm,
        weekdays,
        tz,
        clientId,
        ...(clientId && clientName ? { clientName } : {}),
        projectName: boundProject,
        runtime: boundRuntime,
      });
      saveScheduleBinding(
        updated.id,
        { projectName: boundProject, runtime: boundRuntime },
        updated.chat,
      );
      schedulesCache = schedulesCache.map((item) => (item.id === updated.id ? updated : item));
      closeForm();
      deps.setStatus(t("chat.schedulesUpdated"), "ok");
    } else {
      const created = await teamupsCreateSchedule({
        prompt,
        freq,
        hhmm: effectiveHhmm,
        weekdays,
        tz,
        client_id: clientId,
        ...(clientId && clientName ? { client_name: clientName } : {}),
        project_name: boundProject,
        runtime: boundRuntime,
      });
      saveScheduleBinding(
        created.id,
        { projectName: boundProject, runtime: boundRuntime },
        created.chat,
      );
      closeForm();
      deps.setStatus(t("chat.schedulesSaved"), "ok");
    }
    void loadSchedules({ silent: true });
  } catch (error) {
    deps.setStatus(friendlyScheduleError(error, "chat.schedulesSaveFailed"), "error");
    paintSchedules();
  } finally {
    formSaving = false;
    syncFormHeaderAndSave();
  }
}

function paintManageChrome(): void {
  const bind = document.querySelector<HTMLElement>("#chat-schedules-bind");
  if (bind) bind.textContent = t("chat.schedulesRunOn");
  const promptBox = promptEl();
  if (promptBox) promptBox.placeholder = t("chat.schedulesPromptPlaceholder");
  syncFormHeaderAndSave();
  paintClientSelect();
}

// ---- 场景模板（原有能力） ----

function paint(): void {
  const grid = gridEl();
  if (!grid) return;
  const planExists = hasDailyPlanSchedule();
  grid.replaceChildren();
  for (const scene of SCHEDULE_SCENES) {
    const button = document.createElement("button");
    button.type = "button";
    button.className =
      scene === "plan" && !planExists ? "chat-schedule-card is-plan" : "chat-schedule-card";
    button.dataset.scheduleScene = scene;
    const when = document.createElement("span");
    when.className = "chat-schedule-card-when";
    when.textContent = scheduleSceneWhen(scene);
    if (scene === "plan") {
      const mark = document.createElement("em");
      if (planExists) {
        mark.className = "is-added";
        mark.textContent = t("chat.scheduleScenesAdded");
      } else {
        mark.textContent = t("chat.scheduleScenesRecommended");
      }
      when.append(mark);
    }
    const title = document.createElement("strong");
    title.textContent = scheduleSceneTitle(scene);
    const intro = document.createElement("span");
    intro.textContent = scheduleSceneIntro(scene);
    button.append(when, title, intro);
    grid.append(button);
  }
  const customBtn = document.createElement("button");
  customBtn.type = "button";
  customBtn.className = "chat-schedule-card is-custom";
  customBtn.addEventListener("click", () => openForm());
  const customWhen = document.createElement("span");
  customWhen.className = "chat-schedule-card-when";
  customWhen.textContent = t("chat.scheduleCustomWhen");
  const customTitle = document.createElement("strong");
  customTitle.textContent = t("chat.scheduleCustom");
  const customIntro = document.createElement("span");
  customIntro.textContent = t("chat.scheduleCustomIntro");
  customBtn.append(customWhen, customTitle, customIntro);
  grid.append(customBtn);
}

function isDailyPlanSchedule(item: TeamupsSchedule): boolean {
  const what = t("chat.schedulePlanWhat");
  const prompt = item.prompt.trim();
  const title = item.title.trim();
  return (
    prompt === what ||
    prompt.includes("等我确认后再执行") ||
    prompt.includes("wait for my confirmation") ||
    title.includes("今日计划") ||
    title.toLowerCase().includes("daily plan")
  );
}

function hasDailyPlanSchedule(): boolean {
  return schedulesCache.some(isDailyPlanSchedule);
}

function planCardDeps(): PlanCardDeps {
  return {
    projectPathFor: (projectName) => {
      if (!projectName) return null;
      return deps.workspaceDoc()?.workspaces[projectName]?.path?.trim() || null;
    },
    planScheduled: hasDailyPlanSchedule(),
    onCreatePlan: () => useScene("plan"),
    onAskPlan: () => void askTodayPlan(),
    onOpenRun: () => openDailyPlanRun(),
    asking: planAskBusy,
    askNote: planAskNote,
    waitingChoice: dailyPlanWaitingChoice(),
    selectedProposalId:
      drawerSelection?.kind === "proposal" ? drawerSelection.proposal.proposalId : null,
    onSelectProposal: (proposal, plan) => {
      selectProposalCard(proposal, plan);
    },
    onApproved: (tasks) => {
      if (tasks.length === 0) return;
      const target = latestSessionInSelectedProject(
        deps.activeSession(),
        deps.sessions(),
        deps.workspaceDoc(),
      );
      const combined = tasks
        .map((task, idx) => `${idx + 1}. ${task.title}：${task.prompt}`)
        .join("\n");
      closeSchedulePage();
      deps.switchSession(target.id);
      deps.fillPrompt(`请按顺序完成我确认的今日计划，并在结束后简要汇报结果：\n${combined}`);
    },
    setStatus: (text, tone) => deps.setStatus(text, tone),
  };
}

const RECOVER_KEY = "agent-doctor.proactive.recovered.v1";

function paintHint(hint: HTMLElement | null, kind: "count" | "text" | "dot" | "", text: string): void {
  if (!hint) return;
  if (!kind) {
    hint.hidden = true;
    hint.textContent = "";
    delete hint.dataset.kind;
    return;
  }
  hint.hidden = false;
  hint.dataset.kind = kind;
  hint.textContent = text;
}

let localPlanSessionId: string | null = null;
let dismissedToastPlanKey = "";
let notifiedSystemPlanKey = "";

function paintProactiveToast(pending: DailyPlan[], count: number): void {
  const toast = document.querySelector<HTMLElement>("#chat-proactive-toast");
  const textEl = document.querySelector<HTMLElement>("#chat-proactive-toast-text");
  const planKey = pending.map((p) => p.planId).join(",");

  if (count > 0 && planKey && planKey !== notifiedSystemPlanKey) {
    notifiedSystemPlanKey = planKey;
    if (
      typeof document !== "undefined" &&
      document.hidden &&
      typeof Notification !== "undefined" &&
      Notification.permission === "granted"
    ) {
      try {
        const notice = new Notification(t("chat.autonomyTitle"), {
          body: t("chat.proactiveToastReady", { count: String(count) }),
        });
        notice.onclick = () => {
          window.focus();
          openSchedule();
          notice.close();
        };
      } catch {
        /* ignore platform notification errors */
      }
    }
  }

  if (!toast || !textEl) return;
  const shouldShow =
    count > 0 && !isSchedulePageOpen() && Boolean(planKey) && planKey !== dismissedToastPlanKey;
  toast.hidden = !shouldShow;
  if (shouldShow) {
    toast.dataset.planKey = planKey;
    textEl.textContent = t("chat.proactiveToastReady", { count: String(count) });
  }
}

function paintScheduleHint(): void {
  const button = openEl();
  const pending = listPendingPlans();
  const count = pending.reduce((sum, plan) => sum + plan.proposals.length, 0);
  const waiting = dailyPlanWaitingChoice();
  const active = count > 0 || planAskBusy || waiting;
  let label = t("chat.schedule");
  let kind: "count" | "text" | "dot" | "" = "";
  let text = "";
  if (count > 0) {
    kind = "count";
    text = String(count);
    label = t("chat.proactivePlanNavReady", { count: String(count) });
  } else if (waiting) {
    kind = "text";
    text = t("chat.proactivePlanNavChoice");
    label = t("chat.proactivePlanAskWaitingChoice");
  } else if (planAskBusy) {
    kind = "text";
    text = t("chat.proactivePlanNavLooking");
    label = t("chat.proactivePlanAsking");
  }
  if (button) {
    button.classList.toggle("has-plan", active);
    paintHint(button.querySelector<HTMLElement>(".chat-schedule-hint"), kind, text);
    button.title = label;
    button.setAttribute("aria-label", label);
  }
  const collapsed = document.querySelector("#chat-shell")?.classList.contains("is-side-collapsed") ?? false;
  document.querySelectorAll<HTMLButtonElement>(".chat-side-expand").forEach((expand) => {
    const show = collapsed && active;
    expand.classList.toggle("has-plan", show);
    let hint = expand.querySelector<HTMLElement>(".chat-schedule-hint");
    if (!show) {
      hint?.remove();
      return;
    }
    if (!hint) {
      hint = document.createElement("span");
      hint.className = "chat-schedule-hint";
      hint.setAttribute("aria-hidden", "true");
      expand.append(hint);
    }
    paintHint(hint, count > 0 ? "count" : "dot", count > 0 ? String(count) : "");
  });
  paintProactiveToast(pending, count);
}

function dailyPlanSession(): ChatSession | undefined {
  const schedule = schedulesCache.find(isDailyPlanSchedule);
  const remote = schedule ? findScheduleSession(schedule) : undefined;
  if (remote) return remote;
  if (localPlanSessionId) {
    return deps.sessions().find((item) => item.id === localPlanSessionId);
  }
  return undefined;
}

function dailyPlanWaitingChoice(): boolean {
  const session = dailyPlanSession();
  return Boolean(session && channelSessionWaiting(session.id));
}

function openDailyPlanRun(): void {
  const session = dailyPlanSession();
  if (!session) return;
  openScheduleSession(session);
}

function recoverFinishedPlan(): void {
  if (listPendingPlans().length > 0) return;
  const schedule = schedulesCache.find(isDailyPlanSchedule);
  const remoteSession = schedule ? findScheduleSession(schedule) : undefined;
  const localSession =
    !remoteSession && localPlanSessionId
      ? deps.sessions().find((item) => item.id === localPlanSessionId)
      : undefined;
  const session = remoteSession ?? localSession;
  if (!session) return;
  if (isChatRunning(session.id) || channelSessionWaiting(session.id)) return;
  const last = [...session.messages]
    .reverse()
    .find((message) => message.role === "assistant" && message.content.trim());
  if (!last) return;
  const stamp = `${session.id}:${last.at}`;
  try {
    if (sessionStorage.getItem(RECOVER_KEY) === stamp) return;
  } catch {
    /* ignore */
  }
  const plan = parseDailyPlanReply({
    rawReply: last.content,
    planId: `plan-recover-${session.id}`,
    clientId: schedule?.client_id ?? ownClientId,
    computerName: schedule?.client_name ?? ownComputerName,
    projectName: session.workspaceName?.trim() || null,
    runtime: session.runtime ?? null,
    now: new Date(),
  });
  try {
    sessionStorage.setItem(RECOVER_KEY, stamp);
  } catch {
    /* ignore */
  }
  if (!plan) {
    if (!planAskBusy && !planAskNote) planAskNote = t("chat.proactivePlanAskEmpty");
    return;
  }
  const channelKey = remoteSession && schedule
    ? schedule.chat || `sched-${schedule.id}`
    : "local-daily-plan";
  savePendingPlan(channelKey, plan);
  planAskNote = "";
}

function runtimeDisplayLabel(runtime: string): string {
  switch (runtime) {
    case "claude-code":
      return "Claude Code";
    case "codex":
      return "Codex";
    case "workbuddy":
      return "WorkBuddy";
    case "qoder":
      return "Qoder";
    case "cursor":
      return "Cursor";
    case "zcode":
      return "ZCode";
    case "deepseek-harness":
      return "DeepSeek";
    case "hermes":
      return "Hermes";
    case "openclaw":
      return "OpenClaw";
    case "antigravity":
      return "Antigravity";
    case "pi":
      return "Pi";
    case "doctor":
      return "Agent Doctor";
    default:
      return runtime;
  }
}

function isScheduleWaiting(sessionId: string): boolean {
  return channelSessionWaiting(sessionId) || backgroundChoiceCount(sessionId) > 0;
}

function formatDoneTime(atMs: number): string {
  if (!atMs) return "";
  const now = new Date();
  const date = new Date(atMs);
  const diffMin = Math.max(0, Math.round((now.getTime() - atMs) / 60_000));
  const zh = getLocale() === "zh";
  if (diffMin < 1) return zh ? "刚刚" : "Just now";
  if (diffMin < 60) return zh ? `${diffMin} 分钟前` : `${diffMin}m ago`;
  const hhmm = `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) return zh ? `今天 ${hhmm}` : `Today ${hhmm}`;
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (
    date.getFullYear() === yesterday.getFullYear() &&
    date.getMonth() === yesterday.getMonth() &&
    date.getDate() === yesterday.getDate()
  ) {
    return zh ? `昨天 ${hhmm}` : `Yesterday ${hhmm}`;
  }
  return `${date.getMonth() + 1}/${date.getDate()} ${hhmm}`;
}

function paintFlowSections(): void {
  const pendingPlans = listPendingPlans();
  const waitingRuns = collectWaitingSchedules({
    schedules: schedulesCache,
    findSession: findScheduleSession,
    isWaiting: isScheduleWaiting,
    skipSchedule: (schedule) => isDailyPlanSchedule(schedule),
  });
  const doneRuns = collectRecentDoneRuns({
    schedules: schedulesCache,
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
      if (drawerSelection?.kind === "schedule" && drawerSelection.scheduleId === item.schedule.id) {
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
  const settledOnceWithoutRun = schedulesCache.filter((s) => {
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
    const showEmptyInBoard = scheduleView === "board" && totalDone === 0;
    doneStage.hidden = scheduleView === "list" && totalDone === 0;
    doneList.hidden = totalDone === 0;
    if (doneEmpty) doneEmpty.hidden = !showEmptyInBoard;
    if (doneCount) {
      doneCount.textContent = String(totalDone);
      doneCount.hidden = totalDone === 0;
    }
    for (const session of doneOneShots) {
      const row = document.createElement("div");
      row.className = "chat-schedules-done-row";
      if (drawerSelection?.kind === "session" && drawerSelection.sessionId === session.id) {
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
      const tag = document.createElement("span");
      tag.className = "chat-schedules-card-tag";
      tag.textContent = session.workspaceName?.trim() || t("chat.scheduleModeOnce");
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
      if (session.runtime) {
        owner.append(makeAgentBadge(session.runtime, runtimeDisplayLabel(session.runtime)));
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
      if (drawerSelection?.kind === "schedule" && drawerSelection.scheduleId === run.schedule.id) {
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
        if (scheduleView === "board") selectScheduleCard(run.schedule.id);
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
      if (drawerSelection?.kind === "schedule" && drawerSelection.scheduleId === schedule.id) {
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
      summary.textContent = summarizeSchedulePrompt(schedule.prompt);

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

function syncProposalSelectionHighlight(): void {
  const selectedId =
    drawerSelection?.kind === "proposal" ? drawerSelection.proposal.proposalId : null;
  document.querySelectorAll<HTMLElement>(".chat-proactive-plan-item").forEach((el) => {
    el.classList.toggle("is-selected", selectedId !== null && el.dataset.proposalId === selectedId);
  });
}

function selectScheduleCard(scheduleId: string): void {
  drawerSelection =
    drawerSelection?.kind === "schedule" && drawerSelection.scheduleId === scheduleId
      ? null
      : { kind: "schedule", scheduleId };
  syncProposalSelectionHighlight();
  paintSchedules();
}

function selectSessionCard(sessionId: string): void {
  drawerSelection =
    drawerSelection?.kind === "session" && drawerSelection.sessionId === sessionId
      ? null
      : { kind: "session", sessionId };
  syncProposalSelectionHighlight();
  paintSchedules();
}

function selectProposalCard(proposal: TaskProposal, plan: DailyPlan): void {
  drawerSelection =
    drawerSelection?.kind === "proposal" &&
    drawerSelection.proposal.proposalId === proposal.proposalId
      ? null
      : { kind: "proposal", plan, proposal };
  syncProposalSelectionHighlight();
  paintSchedules();
}

function closeScheduleDrawer(): void {
  if (drawerSelection === null) return;
  drawerSelection = null;
  drawerRunNote = null;
  syncProposalSelectionHighlight();
  paintSchedules();
}

function oneShotTaskSessions(): ChatSession[] {
  return deps
    .sessions()
    .filter((s) => (s.channelKey?.trim() ?? "").startsWith("phone:task-"))
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

function matchesActiveFilter(projectName: string, runtimeId: string): boolean {
  if (filterProject && projectName !== filterProject) return false;
  if (filterRuntime && runtimeId !== filterRuntime) return false;
  return true;
}

let openFilterMenu: "project" | "runtime" | null = null;

function makeFolderIcon(): HTMLElement {
  const span = document.createElement("span");
  span.className = "chat-schedule-filter-icon";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML =
    '<svg width="13" height="13" viewBox="0 0 16 16" fill="none"><path d="M2 4.25A1.25 1.25 0 0 1 3.25 3h3.1c.36 0 .7.16.94.44l.9 1.06h4.56A1.25 1.25 0 0 1 14 5.75v6A1.25 1.25 0 0 1 12.75 13h-9.5A1.25 1.25 0 0 1 2 11.75v-7.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/></svg>';
  return span;
}

function makeBotIcon(): HTMLElement {
  const span = document.createElement("span");
  span.className = "chat-schedule-filter-icon";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML =
    '<svg width="13" height="13" viewBox="0 0 16 16" fill="none"><rect x="2.5" y="4.5" width="11" height="8.5" rx="2.2" stroke="currentColor" stroke-width="1.25"/><path d="M8 2v2.5M5.75 8.5h.01M10.25 8.5h.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>';
  return span;
}

function makeChevronIcon(): HTMLElement {
  const span = document.createElement("span");
  span.className = "chat-schedule-filter-chevron";
  span.setAttribute("aria-hidden", "true");
  span.innerHTML =
    '<svg width="11" height="11" viewBox="0 0 12 12" fill="none"><path d="M2.5 4.5L6 8l3.5-3.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  return span;
}

function paintFilterBar(): void {
  const host = document.querySelector<HTMLElement>("#chat-schedule-filters");
  if (!host) return;
  const projects = new Set<string>(Object.keys(deps.workspaceDoc()?.workspaces ?? {}));
  const runtimes = new Set<string>(installedAgentsCache.map((a) => a.id).filter(Boolean));
  for (const s of schedulesCache) {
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
    filterProject = "";
    filterRuntime = "";
    openFilterMenu = null;
    host.hidden = true;
    host.replaceChildren();
    return;
  }

  if (filterProject && !projects.has(filterProject)) filterProject = "";
  if (filterRuntime && !runtimes.has(filterRuntime)) filterRuntime = "";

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
    const isOpen = openFilterMenu === opts.kind;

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
      openFilterMenu = isOpen ? null : opts.kind;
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
          openFilterMenu = null;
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
        activeValue: filterProject,
        triggerIcon: makeFolderIcon(),
        triggerLabel: filterProject
          ? `${zh ? "项目：" : "Project: "}${filterProject}`
          : zh
            ? "项目：全部"
            : "Project: All",
        items: [
          { value: "", label: zh ? "全部项目" : "All projects" },
          ...[...projects].sort().map((p) => ({ value: p, label: p })),
        ],
        onPick: (val) => {
          filterProject = val;
          paintSchedules();
        },
      }),
    );
  }

  if (runtimes.size > 0) {
    let rtIcon: HTMLElement;
    if (filterRuntime) {
      rtIcon = document.createElement("span");
      rtIcon.className = "chat-schedules-agent-icon";
      setAgentBrandIcon(rtIcon, filterRuntime);
    } else {
      rtIcon = makeBotIcon();
    }
    host.append(
      buildDropdown({
        kind: "runtime",
        activeValue: filterRuntime,
        triggerIcon: rtIcon,
        triggerLabel: filterRuntime
          ? `${zh ? "助手：" : "Agent: "}${runtimeDisplayLabel(filterRuntime)}`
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
          filterRuntime = val;
          paintSchedules();
        },
      }),
    );
  }

  if (filterProject || filterRuntime) {
    const clearBtn = document.createElement("button");
    clearBtn.type = "button";
    clearBtn.className = "chat-schedule-filter-clear";
    clearBtn.textContent = zh ? "清除筛选" : "Clear";
    clearBtn.addEventListener("click", () => {
      filterProject = "";
      filterRuntime = "";
      openFilterMenu = null;
      paintSchedules();
    });
    host.append(clearBtn);
  }
}

function buildDrawerFollowUpBar(sessionId: string, running: boolean): HTMLElement {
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
    void deps
      .sendFollowUp?.(sessionId, text)
      .then((ok) => {
        if (ok) {
          input.value = "";
          deps.setStatus(t("chat.scheduleDrawerFollowSent"), "ok");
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

function paintScheduleDrawer(): void {
  const box = drawerEl();
  const backdrop = drawerBackdropEl();
  if (!box) return;
  if (drawerSelection === null) {
    box.hidden = true;
    if (backdrop) backdrop.hidden = true;
    box.replaceChildren();
    return;
  }

  const zh = getLocale() === "zh";

  if (drawerSelection.kind === "proposal") {
    const { plan, proposal } = drawerSelection;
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
          .then(() => deps.setStatus(zh ? "草稿已复制到剪贴板。" : "Draft copied.", "ok"))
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
      deps.setStatus(zh ? "已跳过这条建议。" : "Skipped this proposal.", "muted");
    });
    foot.append(discardBtn);

    box.append(head, body, foot);
    return;
  }

  if (drawerSelection.kind === "session") {
    const targetSessionId = drawerSelection.sessionId;
    const session = deps.sessions().find((item) => item.id === targetSessionId);
    if (!session) {
      drawerSelection = null;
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

  const targetId = drawerSelection.kind === "schedule" ? drawerSelection.scheduleId : null;
  const schedule = schedulesCache.find((item) => item.id === targetId);
  if (!schedule) {
    drawerSelection = null;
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

  if (running && drawerRunNote?.scheduleId === schedule.id) {
    drawerRunNote = null;
  }
  const activeRunNote = drawerRunNote?.scheduleId === schedule.id ? drawerRunNote : null;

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
  promptBlock.textContent = schedule.prompt;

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

  if (matchedSession && deps.sendFollowUp) {
    box.append(head, body, buildDrawerFollowUpBar(matchedSession.id, running), foot);
  } else {
    box.append(head, body, foot);
  }
}

function paintPlans(): void {
  recoverFinishedPlan();
  paintPendingPlans(planCardDeps());
  paintFlowSections();
  paintScheduleHint();
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, ms));
}

async function runLocalTodayPlan(): Promise<boolean> {
  if (!deps.dispatchOneShotTask) return false;
  const locale = getLocale() === "en" ? "en" : "zh";
  const preset = scheduleScenePreset("plan");
  const active = deps.activeSession();
  const doc = deps.workspaceDoc();
  const projectName = sessionWorkspaceName(active, doc) || "";
  const projectPath = projectName && doc ? doc.workspaces[projectName]?.path?.trim() || null : null;
  const runtime = deps.defaultModelPick?.().runtime || active.runtime || "doctor";

  const spec: TaskSpec = {
    id: "local-daily-plan",
    title: t("chat.schedulePlan"),
    mode: "plan",
    prompt: preset.prompt,
    schedule: {
      kind: "once",
      freq: "once",
      hhmm: preset.hhmm,
      weekdays: "",
      tz: Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai",
    },
    target: {
      clientId: ownClientId,
      projectName: projectName || null,
      runtime,
    },
    gate: { kind: "none" },
    permission: "readonly",
    notify: { enabled: false, channel: "none", respectQuietHours: false },
  };

  const logMarkdown = await readProactiveLog(projectPath).catch(() => "");
  const memorySection = proactiveMemoryPromptSection(logMarkdown);
  const principlesSection = buildAutonomyPrinciplesPrompt(loadAutonomyConfig(locale));
  const prompt = buildProactivePrompt({ spec, memorySection, principlesSection });

  const sessionId = await deps.dispatchOneShotTask({
    prompt,
    projectName,
    runtime,
    permission: "readonly",
  });
  if (!sessionId) {
    planAskNote = t("chat.proactivePlanAskFailed");
    return false;
  }
  localPlanSessionId = sessionId;

  const started = Date.now();
  while (Date.now() - started < 12 * 60_000) {
    recoverFinishedPlan();
    if (listPendingPlans().length > 0) {
      planAskNote = "";
      return true;
    }
    const session = deps.sessions().find((item) => item.id === sessionId);
    const waiting = Boolean(session && channelSessionWaiting(session.id));
    const running = Boolean(session && isChatRunning(session.id));
    if (waiting) {
      planAskNote = t("chat.proactivePlanAskWaitingChoice");
      return true;
    }
    if (session && !running && Date.now() - started > 2500) break;
    await sleep(800);
  }
  recoverFinishedPlan();
  if (listPendingPlans().length > 0) {
    planAskNote = "";
    return true;
  }
  planAskNote = t("chat.proactivePlanAskEmpty");
  return true;
}

async function askTodayPlan(): Promise<void> {
  if (planAskBusy) return;
  planAskNote = "";
  planAskBusy = true;
  paintPlans();
  try {
    const pref = await teamupsChannelPref().catch(() => null);
    if (pref) {
      channelSignedIn = pref.signed_in;
      channelEnabled = pref.enabled;
      if (pref.client_id?.trim()) ownClientId = pref.client_id.trim();
      if (pref.computer_name?.trim()) ownComputerName = pref.computer_name.trim();
    }
    if (channelSignedIn !== true) {
      if (deps.dispatchOneShotTask) {
        await runLocalTodayPlan();
        return;
      }
      planAskNote = t("chat.proactivePlanAskSignIn");
      openSchedule();
      return;
    }
    if (!channelEnabled) {
      await teamupsChannelSetEnabled(true);
      channelEnabled = true;
    }
    await ensureOwnClientInfo();
    const latest = await teamupsSchedules();
    schedulesCache = latest;
    schedulesLoaded = true;
    let schedule = latest.find(isDailyPlanSchedule);
    if (!schedule) {
      const preset = scheduleScenePreset("plan");
      const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
      schedule = await teamupsCreateSchedule({
        prompt: preset.prompt,
        freq: preset.freq,
        hhmm: preset.hhmm,
        weekdays: preset.weekdays.join(","),
        tz,
        client_id: ownClientId,
        ...(ownComputerName ? { client_name: ownComputerName } : {}),
      });
      schedulesCache = [...schedulesCache, schedule];
      paintSchedules();
    }
    await teamupsRunSchedule(schedule.id);
    const started = Date.now();
    while (Date.now() - started < 12 * 60_000) {
      recoverFinishedPlan();
      if (listPendingPlans().length > 0) {
        planAskNote = "";
        return;
      }
      const session = findScheduleSession(schedule);
      const waiting = Boolean(session && channelSessionWaiting(session.id));
      const running = Boolean(session && isChatRunning(session.id));
      if (waiting) {
        planAskNote = t("chat.proactivePlanAskWaitingChoice");
        return;
      }
      if (session && !running && Date.now() - started > 2500) break;
      await sleep(800);
    }
    recoverFinishedPlan();
    if (listPendingPlans().length > 0) {
      planAskNote = "";
      return;
    }
    planAskNote = t("chat.proactivePlanAskEmpty");
  } catch (error) {
    planAskNote = friendlyScheduleError(error, "chat.proactivePlanAskFailed");
    deps.setStatus(planAskNote, "warn");
  } finally {
    planAskBusy = false;
    paintPlans();
    if (isSchedulePageOpen()) paintSchedules();
  }
}

const SCENES_OPEN_KEY = "agent-doctor.schedule.scenes-open.v1";

function loadScenesPref(): boolean | null {
  try {
    const raw = localStorage.getItem(SCENES_OPEN_KEY);
    if (raw === "1") return true;
    if (raw === "0") return false;
  } catch {
    /* ignore storage errors */
  }
  return null;
}

function saveScenesPref(open: boolean): void {
  try {
    localStorage.setItem(SCENES_OPEN_KEY, open ? "1" : "0");
  } catch {
    /* ignore storage errors */
  }
}

let autonomyEvaluating = false;
let scenesManualOpen: boolean | null = loadScenesPref();
let scenesSessionDefault: boolean | null = null;

function syncScenesSection(): void {
  const wrap = document.querySelector<HTMLElement>("#chat-schedules-scenes");
  const toggle = document.querySelector<HTMLButtonElement>("#chat-schedules-scenes-toggle");
  const grid = gridEl();
  const label = document.querySelector<HTMLElement>("#chat-schedules-scenes-toggle-label");
  if (!wrap || !toggle || !grid) return;

  if (scenesManualOpen === null && scenesSessionDefault === null && schedulesLoaded) {
    scenesSessionDefault = schedulesCache.length === 0;
  }
  const shouldOpen =
    scenesManualOpen !== null
      ? scenesManualOpen
      : (scenesSessionDefault ?? schedulesCache.length === 0);
  wrap.classList.toggle("is-collapsed", !shouldOpen);
  grid.hidden = !shouldOpen;
  toggle.setAttribute("aria-expanded", shouldOpen ? "true" : "false");
  if (label) {
    const zh = getLocale() !== "en";
    label.textContent = shouldOpen ? (zh ? "收起" : "Hide") : zh ? "展开模板" : "Templates";
  }
}

function activeWorkspacePath(): string | null {
  try {
    const active = deps.activeSession();
    const doc = deps.workspaceDoc();
    const name = sessionWorkspaceName(active, doc);
    if (!name || !doc) return null;
    return doc.workspaces[name]?.path?.trim() || null;
  } catch {
    return null;
  }
}

function fitAutonomyTextareas(): void {
  for (const id of [
    "#chat-autonomy-worldview",
    "#chat-autonomy-values",
    "#chat-autonomy-conduct",
  ]) {
    const el = document.querySelector<HTMLTextAreaElement>(id);
    if (!el) continue;
    el.style.height = "auto";
    if (el.scrollHeight > 0) {
      el.style.height = `${el.scrollHeight + 2}px`;
    }
  }
}

function paintAutonomyCard(): void {
  const card = document.querySelector<HTMLElement>("#chat-autonomy-card");
  if (!card) return;
  const locale = getLocale() === "en" ? "en" : "zh";
  const cfg = loadAutonomyConfig(locale);
  card.classList.toggle("is-on", cfg.enabled);

  const badge = document.querySelector<HTMLElement>("#chat-autonomy-badge");
  if (badge) {
    badge.textContent = cfg.enabled ? t("chat.autonomyOnBadge") : t("chat.autonomyOffBadge");
  }
  const summary = document.querySelector<HTMLElement>("#chat-autonomy-summary");
  if (summary) {
    const latest = loadAutonomyLog().find((entry) => entry.reason !== "disabled");
    summary.textContent =
      cfg.enabled && latest
        ? formatAutonomyCheckSentence(latest, locale === "zh")
        : cfg.enabled
          ? t("chat.autonomyOnSummary")
          : t("chat.autonomyOffSummary");
  }
  paintAutonomyLog(locale === "zh");
  const toggle = document.querySelector<HTMLButtonElement>("#chat-autonomy-toggle");
  if (toggle) {
    toggle.setAttribute("aria-checked", cfg.enabled ? "true" : "false");
  }

  const activePreset = detectAutonomyPreset(cfg);
  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-preset]").forEach((btn) => {
    const matched = btn.dataset.autonomyPreset === activePreset;
    btn.classList.toggle("is-on", matched);
    btn.setAttribute("aria-checked", matched ? "true" : "false");
  });
  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-trust]").forEach((btn) => {
    const matched = btn.dataset.autonomyTrust === cfg.trustLevel;
    btn.classList.toggle("is-on", matched);
    btn.setAttribute("aria-checked", matched ? "true" : "false");
  });

  const dailyBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-daily");
  if (dailyBox) dailyBox.checked = cfg.triggers.dailyFirstActive;
  const wsBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-workspace");
  if (wsBox) wsBox.checked = cfg.triggers.workspaceChanges;
  const quietBox = document.querySelector<HTMLInputElement>("#chat-autonomy-quiet");
  if (quietBox) quietBox.checked = cfg.quietHours.enabled;
  const worldviewEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-worldview");
  if (worldviewEl && document.activeElement !== worldviewEl) {
    worldviewEl.value = cfg.charter.worldview.join("\n");
  }
  const valuesEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-values");
  if (valuesEl && document.activeElement !== valuesEl) {
    valuesEl.value = cfg.charter.values.join("\n");
  }
  const conductEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-conduct");
  if (conductEl && document.activeElement !== conductEl) {
    conductEl.value = cfg.charter.conduct.join("\n");
  }
  const noteEl = document.querySelector<HTMLInputElement>("#chat-autonomy-note");
  if (noteEl && document.activeElement !== noteEl) {
    noteEl.value = cfg.customNote;
  }
  fitAutonomyTextareas();
}

function paintAutonomyLog(zh: boolean): void {
  const list = document.querySelector<HTMLElement>("#chat-autonomy-log-list");
  const empty = document.querySelector<HTMLElement>("#chat-autonomy-log-empty");
  if (!list) return;
  const entries = loadAutonomyLog();
  list.replaceChildren();
  list.hidden = entries.length === 0;
  if (empty) empty.hidden = entries.length > 0;
  for (const entry of entries) {
    const item = document.createElement("li");
    item.textContent = formatAutonomyCheckSentence(entry, zh);
    list.append(item);
  }
}

function noteAutonomyCheck(entry: AutonomyCheckEntry): void {
  saveAutonomyLog(appendAutonomyCheck(loadAutonomyLog(), entry));
  paintAutonomyCard();
}

function bindAutonomyControls(): void {
  const toggle = document.querySelector<HTMLButtonElement>("#chat-autonomy-toggle");
  const configBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-config-btn");
  const panel = document.querySelector<HTMLElement>("#chat-autonomy-panel");
  const saveBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-save");
  const resetBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-reset");

  for (const id of [
    "#chat-autonomy-worldview",
    "#chat-autonomy-values",
    "#chat-autonomy-conduct",
  ]) {
    document.querySelector<HTMLTextAreaElement>(id)?.addEventListener("input", () => {
      fitAutonomyTextareas();
    });
  }

  document.querySelector<HTMLDetailsElement>("#chat-autonomy-advanced")?.addEventListener("toggle", () => {
    window.requestAnimationFrame(() => fitAutonomyTextareas());
  });

  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-preset]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const preset = btn.dataset.autonomyPreset as AutonomyPreset | undefined;
      if (preset !== "quiet" && preset !== "daily" && preset !== "watchful") return;
      const locale = getLocale() === "en" ? "en" : "zh";
      const next = applyAutonomyPreset(loadAutonomyConfig(locale), preset);
      saveAutonomyConfig(next);
      paintAutonomyCard();
      deps.setStatus(t("chat.autonomySaved"), "ok");
      if (next.enabled) {
        void evaluateAutonomyTriggers();
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-autonomy-trust]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const trust = btn.dataset.autonomyTrust;
      if (trust !== "propose_only" && trust !== "draft_ready") return;
      const locale = getLocale() === "en" ? "en" : "zh";
      const current = loadAutonomyConfig(locale);
      saveAutonomyConfig({ ...current, trustLevel: trust });
      paintAutonomyCard();
      deps.setStatus(
        trust === "draft_ready"
          ? locale === "en"
            ? "Draft-ready mode enabled."
            : "已切换为「先备草稿，一键采纳」模式。"
          : locale === "en"
            ? "Propose-only mode enabled."
            : "已切换为「只提建议」模式。",
        "ok",
      );
    });
  });

  document.querySelector<HTMLButtonElement>("#chat-proactive-toast-open")?.addEventListener("click", () => {
    const toast = document.querySelector<HTMLElement>("#chat-proactive-toast");
    if (toast) toast.hidden = true;
    openSchedule();
  });

  document.querySelector<HTMLButtonElement>("#chat-proactive-toast-dismiss")?.addEventListener("click", () => {
    const toast = document.querySelector<HTMLElement>("#chat-proactive-toast");
    if (toast?.dataset.planKey) dismissedToastPlanKey = toast.dataset.planKey;
    if (toast) toast.hidden = true;
  });

  toggle?.addEventListener("click", () => {
    const locale = getLocale() === "en" ? "en" : "zh";
    const cfg = loadAutonomyConfig(locale);
    cfg.enabled = !cfg.enabled;
    saveAutonomyConfig(cfg);
    paintAutonomyCard();
    deps.setStatus(
      cfg.enabled ? t("chat.autonomyTurnedOn") : t("chat.autonomyTurnedOff"),
      cfg.enabled ? "ok" : "muted",
    );
    if (cfg.enabled) {
      void evaluateAutonomyTriggers();
    }
  });

  configBtn?.addEventListener("click", () => {
    if (!panel) return;
    const nextOpen = panel.hidden;
    panel.hidden = !nextOpen;
    configBtn.setAttribute("aria-expanded", nextOpen ? "true" : "false");
    if (nextOpen) {
      paintAutonomyCard();
      window.requestAnimationFrame(() => fitAutonomyTextareas());
    }
  });

  resetBtn?.addEventListener("click", () => {
    const locale = getLocale() === "en" ? "en" : "zh";
    const fresh = defaultCharterForLocale(locale);
    const worldviewEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-worldview");
    const valuesEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-values");
    const conductEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-conduct");
    if (worldviewEl) worldviewEl.value = fresh.worldview.join("\n");
    if (valuesEl) valuesEl.value = fresh.values.join("\n");
    if (conductEl) conductEl.value = fresh.conduct.join("\n");
    fitAutonomyTextareas();
  });

  saveBtn?.addEventListener("click", () => {
    const locale = getLocale() === "en" ? "en" : "zh";
    const cfg = loadAutonomyConfig(locale);
    const fresh = defaultCharterForLocale(locale);
    const dailyBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-daily");
    const wsBox = document.querySelector<HTMLInputElement>("#chat-autonomy-trigger-workspace");
    const quietBox = document.querySelector<HTMLInputElement>("#chat-autonomy-quiet");
    const worldviewEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-worldview");
    const valuesEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-values");
    const conductEl = document.querySelector<HTMLTextAreaElement>("#chat-autonomy-conduct");
    const noteEl = document.querySelector<HTMLInputElement>("#chat-autonomy-note");

    const splitLines = (raw: string | undefined, fallback: string[]) => {
      const list = (raw || "")
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean);
      return list.length > 0 ? list : fallback;
    };

    cfg.triggers.dailyFirstActive = dailyBox ? dailyBox.checked : cfg.triggers.dailyFirstActive;
    cfg.triggers.workspaceChanges = wsBox ? wsBox.checked : cfg.triggers.workspaceChanges;
    cfg.quietHours.enabled = quietBox ? quietBox.checked : cfg.quietHours.enabled;
    cfg.charter = {
      worldview: splitLines(worldviewEl?.value, fresh.worldview),
      values: splitLines(valuesEl?.value, fresh.values),
      conduct: splitLines(conductEl?.value, fresh.conduct),
    };
    cfg.customNote = (noteEl?.value || "").trim();
    saveAutonomyConfig(cfg);
    paintAutonomyCard();
    if (panel) panel.hidden = true;
    configBtn?.setAttribute("aria-expanded", "false");
    deps.setStatus(t("chat.autonomySaved"), "ok");
    if (cfg.enabled) {
      void evaluateAutonomyTriggers();
    }
  });
}

async function evaluateAutonomyTriggers(): Promise<void> {
  if (autonomyEvaluating || planAskBusy) return;
  const locale = getLocale() === "en" ? "en" : "zh";
  const cfg = loadAutonomyConfig(locale);
  const now = new Date();
  if (!cfg.enabled) {
    noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason: "disabled" });
    return;
  }
  if (channelSignedIn === false && !deps.dispatchOneShotTask) {
    noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason: "not_signed_in" });
    return;
  }

  autonomyEvaluating = true;
  try {
    const state = loadAutonomyState();
    const hasPendingPlan = listPendingPlans().length > 0;

    let decision = decideAutoTrigger({
      config: cfg,
      state,
      now,
      hasPendingPlan,
      busy: planAskBusy,
      workspaceChanged: false,
    });

    if (!decision.shouldRun && decision.reason === "idle" && cfg.triggers.workspaceChanges) {
      const wsPath = activeWorkspacePath();
      if (!wsPath) {
        noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason: "no_project" });
        return;
      }
      const signal = await proactiveGateCheck({
        taskId: "autonomy-workspace-watch",
        kind: "git_diff",
        workspacePath: wsPath,
      }).catch(() => null);
      if (signal?.changed) {
        decision = decideAutoTrigger({
          config: cfg,
          state,
          now,
          hasPendingPlan,
          busy: planAskBusy,
          workspaceChanged: true,
        });
      } else {
        noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason: "unchanged" });
        return;
      }
    }

    if (!decision.shouldRun) {
      const reason =
        decision.reason === "quiet_hours"
          ? "quiet_hours"
          : decision.reason === "pending_plan_exists"
            ? "pending_plan"
            : decision.reason === "workspace_cooldown"
              ? "workspace_cooldown"
              : decision.reason === "busy"
                ? "busy"
                : "already_today";
      noteAutonomyCheck({ atMs: now.getTime(), kind: "look", reason });
      return;
    }

    noteAutonomyCheck({
      atMs: now.getTime(),
      kind: "scan",
      reason: decision.trigger === "daily_first_active" ? "scan_daily" : "scan_workspace",
    });
    const nextState = {
      ...state,
      lastTriggerKind: decision.trigger,
      lastTriggerAtMs: now.getTime(),
      ...(decision.trigger === "daily_first_active"
        ? { lastDailyDate: localDateStamp(now) }
        : { lastWorkspaceTriggerMs: now.getTime() }),
    };
    saveAutonomyState(nextState);
    await askTodayPlan();
    const finishedAt = Date.now();
    if (listPendingPlans().length > 0) {
      noteAutonomyCheck({ atMs: finishedAt, kind: "scan", reason: "scan_ok" });
    } else if (planAskNote === t("chat.proactivePlanAskEmpty")) {
      noteAutonomyCheck({ atMs: finishedAt, kind: "scan", reason: "scan_empty" });
    } else if (planAskNote === t("chat.proactivePlanAskWaitingChoice")) {
      noteAutonomyCheck({ atMs: finishedAt, kind: "look", reason: "pending_plan" });
    } else if (planAskNote) {
      noteAutonomyCheck({
        atMs: finishedAt,
        kind: "scan",
        reason: "scan_failed",
        detail: planAskNote,
      });
    } else {
      noteAutonomyCheck({ atMs: finishedAt, kind: "scan", reason: "scan_empty" });
    }
  } finally {
    autonomyEvaluating = false;
  }
}

const dispatchedCloudProposals = new Set<string>();
let cloudPlanSyncInFlight = false;

async function syncCloudProactivePlans(): Promise<void> {
  if (cloudPlanSyncInFlight) return;
  cloudPlanSyncInFlight = true;
  try {
    const plans = await teamupsProactivePlans();
    let changed = false;
    for (const plan of plans) {
      const targetsThisPc = !plan.clientId || !ownClientId || plan.clientId === ownClientId;
      for (const proposal of plan.proposals) {
        const key = `${plan.id}:${proposal.proposalId}`;
        if (proposal.status === "rejected") {
          if (removeProposalFromPendingPlan(plan.id, proposal.proposalId)) {
            changed = true;
          }
          continue;
        }
        if (proposal.status !== "approved" || !targetsThisPc) continue;
        if (dispatchedCloudProposals.has(key)) continue;
        dispatchedCloudProposals.add(key);

        void teamupsDecideProactivePlan(plan.id, proposal.proposalId, "dispatched").catch(() => {});
        if (removeProposalFromPendingPlan(plan.id, proposal.proposalId)) {
          changed = true;
        }
        if (deps.dispatchOneShotTask) {
          const runPrompt = proposal.draftContent
            ? `请直接按我确认采纳的以下草稿落地执行，不需要重新调研；完成后用一句话说明结果：\n\n${proposal.draftContent}`
            : proposal.prompt;
          void deps
            .dispatchOneShotTask({
              prompt: runPrompt,
              projectName: plan.projectName || "",
              runtime: plan.runtime || "",
            })
            .then(() => {
              deps.setStatus(
                getLocale() === "zh"
                  ? `已按手机/网页确认开始执行：${proposal.title}`
                  : `Started remotely approved task: ${proposal.title}`,
                "ok",
              );
              paintPlans();
              if (isSchedulePageOpen()) paintSchedules();
            })
            .catch(() => {});
        }
      }
    }
    if (changed) {
      paintPlans();
      if (isSchedulePageOpen()) paintSchedules();
    }
  } catch {
    /* Offline or signed out — skip silently. */
  } finally {
    cloudPlanSyncInFlight = false;
  }
}

function startPlanWatch(): void {
  if (planWatchStarted) return;
  planWatchStarted = true;
  let last = "";
  window.setInterval(() => {
    const pending = listPendingPlans();
    if (pending.length > 0 && planAskNote) planAskNote = "";
    const collapsed = document.querySelector("#chat-shell")?.classList.contains("is-side-collapsed") ? "1" : "0";
    const flowSig = schedulesCache
      .map((s) => {
        const m = findScheduleSession(s);
        if (!m) return `${s.id}:0`;
        const r = isChatRunning(m.id) ? "r" : "";
        const w = isScheduleWaiting(m.id) ? "w" : "";
        return `${s.id}:${r}${w}:${m.updatedAt}`;
      })
      .join(",");
    const key = `${pending.map((plan) => plan.planId).join(",")}|${planAskBusy}|${planAskNote}|${dailyPlanWaitingChoice()}|${collapsed}|${flowSig}`;
    if (key === last) return;
    last = key;
    paintPlans();
    if (isSchedulePageOpen()) paintSchedules();
  }, 1200);

  window.setTimeout(() => {
    void evaluateAutonomyTriggers();
    void syncCloudProactivePlans();
  }, 8000);
  window.setInterval(() => {
    void evaluateAutonomyTriggers();
  }, 60_000);
  window.setInterval(() => {
    void syncCloudProactivePlans();
  }, 20_000);
}

function openSchedule(): void {
  closeKnowledgePage();
  closeResourcesMainPage();
  closeChatSettings();
  shellEl()?.classList.add("is-schedule");
  mainEl()?.classList.add("is-schedule");
  const page = pageEl();
  if (page) {
    page.hidden = false;
    page.setAttribute("aria-hidden", "false");
  }
  openEl()?.classList.add("is-on");
  openEl()?.setAttribute("aria-pressed", "true");
  syncWorkspaceModeTabs();
  paint();
  paintAutonomyCard();
  paintFilterBar();
  paintPlans();
  paintManageChrome();
  paintSchedules();
  void loadSchedules({ silent: schedulesLoaded });
}

export function refreshProactiveSurfaces(): void {
  recoverFinishedPlan();
  if (listPendingPlans().length === 0 && !dailyPlanWaitingChoice() && !planAskBusy) {
    const session = dailyPlanSession();
    if (session && !isChatRunning(session.id)) {
      planAskNote = planAskNote || t("chat.proactivePlanAskEmpty");
    }
  }
  paintPlans();
}

/** Latest chat in the project that is open in the main window. */
export function latestSessionInSelectedProject(
  active: ChatSession,
  sessions: ChatSession[],
  doc: WorkspaceDoc | null,
): ChatSession {
  const project = sessionWorkspaceName(active, doc);
  const inProject = sessions.filter((session) => sessionWorkspaceName(session, doc) === project);
  inProject.sort((left, right) => right.updatedAt - left.updatedAt);
  return inProject[0] ?? active;
}

function useScene(scene: ScheduleScene): void {
  const preset = scheduleScenePreset(scene);
  if (channelSignedIn === false) {
    paintGuard();
    guardEl()?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    deps.setStatus(t("chat.schedulesGuardSignIn"), "warn");
    return;
  }
  openForm(undefined, preset);
  deps.setStatus(t("chat.scheduleFilled"), "ok");
}

export function syncScheduleLabels(): void {
  paintAutonomyCard();
  paintPlans();
  if (isSchedulePageOpen()) {
    paint();
    paintManageChrome();
    paintSchedules();
    if (daysEl() && !daysEl()!.hidden) paintDays();
  }
}

export function bindSchedule(next: Deps): void {
  deps = next;
  void ensureOwnClientInfo().then(() => {
    paintClientSelect();
  });
  void ensureInstalledAgents().then(() => {
    if (isSchedulePageOpen()) paintFilterBar();
  });
  document.querySelector<HTMLButtonElement>("#chat-mode-chat")?.addEventListener("click", () => {
    leaveChatOverlayPages();
    syncWorkspaceModeTabs();
  });
  document
    .querySelector<HTMLButtonElement>("#chat-schedule-back-chat")
    ?.addEventListener("click", () => {
      closeSchedulePage();
    });
  openEl()?.addEventListener("click", () => {
    if (!isSchedulePageOpen()) openSchedule();
  });
  document.querySelector<HTMLElement>("#chat-schedules-mode-toggle")?.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-form-mode]");
    const next = btn?.dataset.formMode;
    if (next === "schedule" || next === "oneshot") {
      applyFormMode(next);
    }
  });
  document
    .querySelector<HTMLButtonElement>("#chat-schedules-col-add")
    ?.addEventListener("click", () => openForm());
  drawerBackdropEl()?.addEventListener("click", () => closeScheduleDrawer());
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && drawerSelection !== null && isSchedulePageOpen()) {
      closeScheduleDrawer();
    }
  });
  viewToggleEl()?.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-schedule-view]");
    const next = btn?.dataset.scheduleView;
    if (next === "board" || next === "list") {
      applyScheduleView(next, true);
    }
  });
  applyScheduleView(scheduleView);
  syncWorkspaceModeTabs();
  gridEl()?.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-schedule-scene]");
    const scene = button?.dataset.scheduleScene;
    if (!scene || !SCHEDULE_SCENES.includes(scene as ScheduleScene)) return;
    useScene(scene as ScheduleScene);
  });
  guardActionEl()?.addEventListener("click", () => void handleGuardAction());
  refreshEl()?.addEventListener("click", () => void loadSchedules());
  newEl()?.addEventListener("click", () => openForm());
  emptyNewEl()?.addEventListener("click", () => openForm());
  document
    .querySelector("#chat-schedules-cancel")
    ?.addEventListener("click", () => closeForm());
  polishBtnEl()?.addEventListener("click", () => void runPolishDraft());
  polishUndoEl()?.addEventListener("click", () => undoPolishDraft());
  timeBtnEl()?.addEventListener("click", (event) => {
    event.stopPropagation();
    toggleTimePicker();
  });
  timeDoneEl()?.addEventListener("click", () => closeTimePicker());
  timeCustomEl()?.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      const parsed = normalizeScheduleHhmm(timeCustomEl()?.value || "");
      if (parsed) {
        setScheduleTime(parsed);
        closeTimePicker();
      }
    } else if (event.key === "Escape") {
      event.preventDefault();
      closeTimePicker();
    }
  });
  timeCustomEl()?.addEventListener("blur", () => {
    const parsed = normalizeScheduleHhmm(timeCustomEl()?.value || "");
    if (parsed) setScheduleTime(parsed);
    else if (timeCustomEl()) timeCustomEl()!.value = currentHhmm();
  });
  document.addEventListener("pointerdown", (event) => {
    const popover = timePopoverEl();
    if (!popover || popover.hidden) return;
    const wrap = timePickerWrapEl();
    if (wrap && !wrap.contains(event.target as Node)) {
      closeTimePicker();
    }
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && timePopoverEl() && !timePopoverEl()!.hidden) {
      event.stopPropagation();
      closeTimePicker();
    }
  });
  promptEl()?.addEventListener("input", () => resizePromptTextarea());
  promptEl()?.addEventListener("keydown", (event) => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      formEl()?.requestSubmit();
    } else if (event.key === "Escape" && !(promptEl()?.value || "").trim()) {
      event.preventDefault();
      closeForm();
    }
  });
  freqEl()?.addEventListener("change", () => {
    const box = daysEl();
    if (box) {
      if (freqEl()?.value === "weekly") {
        box.hidden = false;
        paintDays();
      } else {
        box.hidden = true;
      }
    }
    syncOnceTimeHint();
  });
  clientEl()?.addEventListener("change", () => {
    pickedClientId = clientEl()?.value ?? null;
    paintGuard();
  });
  formEl()?.addEventListener("submit", (event) => void submitForm(event));
  void listen("teamups-account-changed", () => {
    loginWaiting = false;
    schedulesLoaded = false;
    if (isSchedulePageOpen()) void loadSchedules();
  });
  document.querySelector<HTMLButtonElement>("#chat-schedules-scenes-toggle")?.addEventListener("click", () => {
    const currentlyOpen =
      scenesManualOpen !== null
        ? scenesManualOpen
        : (scenesSessionDefault ?? schedulesCache.length === 0);
    scenesManualOpen = !currentlyOpen;
    saveScenesPref(scenesManualOpen);
    syncScenesSection();
  });
  document.addEventListener("click", () => {
    if (openFilterMenu !== null) {
      openFilterMenu = null;
      paintFilterBar();
    }
  });
  document.addEventListener("ad-sidebar-collapsed", () => paintPlans());
  bindAutonomyControls();
  paintAutonomyCard();
  syncScenesSection();
  paintPlans();
  startPlanWatch();
  void loadSchedules({ silent: true });
}
