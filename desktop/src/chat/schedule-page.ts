import { listen } from "@tauri-apps/api/event";
import type { WorkspaceDoc } from "../ask-resources";
import { teamupsLoginFailure } from "../friendly-error";
import { getLocale, t, type MessageKey } from "../i18n";
import {
  openBrowserUrl,
  polishSchedulePrompt,
  startTeamupsLogin,
  teamupsChannelClientId,
  teamupsChannelPref,
  teamupsChannelSetEnabled,
  teamupsComputers,
  teamupsCreateSchedule,
  teamupsDeleteSchedule,
  teamupsRunSchedule,
  teamupsSchedules,
  teamupsUpdateSchedule,
  type TeamupsComputer,
  type TeamupsSchedule,
} from "../ipc";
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
import { applyPlanDecision, approvedProposalsToTasks, parseDailyPlanReply } from "./proactive/plan";
import { clearPendingPlan, listPendingPlans, savePendingPlan } from "./proactive/plan-store";
import type { DailyPlan, TaskProposal } from "./proactive/types";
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
  | { kind: "proposal"; plan: DailyPlan; proposal: TaskProposal }
  | null;

let drawerSelection: DrawerSelection = null;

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

function paintSchedules(): void {
  paintGuard();
  const list = listEl();
  const empty = emptyEl();
  const emptyText = emptyTextEl();
  const emptyCta = emptyNewEl();
  const createBtn = newEl();
  const form = formEl();
  if (!list || !empty) return;
  list.replaceChildren();

  if (channelSignedIn === false) {
    list.hidden = true;
    empty.hidden = true;
    if (createBtn) createBtn.hidden = true;
    if (form) form.hidden = true;
    const count = countEl();
    if (count) count.hidden = true;
    paintFlowSections();
    return;
  }

  const formOpen = Boolean(form && !form.hidden);
  const count = countEl();
  if (count) {
    count.textContent = String(schedulesCache.length);
    count.hidden = schedulesCache.length === 0;
  }

  if (schedulesLoading && !schedulesLoaded) {
    list.hidden = true;
    empty.hidden = formOpen;
    if (emptyText) emptyText.textContent = t("chat.schedulesLoading");
    if (emptyCta) emptyCta.hidden = true;
    if (createBtn) createBtn.hidden = true;
    paintFlowSections();
    return;
  }

  if (schedulesCache.length === 0) {
    list.hidden = true;
    empty.hidden = formOpen;
    if (emptyText) emptyText.textContent = t("chat.schedulesEmpty");
    if (emptyCta) emptyCta.hidden = formOpen;
    if (createBtn) createBtn.hidden = true;
    paintFlowSections();
    return;
  }

  empty.hidden = true;
  if (createBtn) createBtn.hidden = formOpen;
  list.hidden = false;
  const ordered = sortSchedulesForFlow(schedulesCache, (schedule) => {
    const matched = findScheduleSession(schedule);
    return Boolean(matched && isChatRunning(matched.id));
  });
  for (const schedule of ordered) list.append(scheduleRow(schedule));
  paintFlowSections();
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

  const runtimeTag = matchedSession?.runtime ? runtimeDisplayLabel(matchedSession.runtime) : "";
  const workspaceTag = matchedSession?.workspaceName?.trim() || "";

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
    : statusLabel(schedule.last_status, schedule.enabled);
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
  owner.textContent = runtimeTag || computerName(schedule.client_id, schedule.client_name);
  const when = document.createElement("span");
  when.className = "chat-schedules-card-when";
  when.textContent = nextRunText(schedule.next_run_at);
  cardFoot.append(owner, when);
  copy.append(cardFoot);

  const summary = document.createElement("span");
  summary.className = "chat-schedules-summary";
  summary.textContent = [
    workspaceTag,
    runtimeTag,
    freqSummary(schedule),
    `${t("chat.schedulesNext")} ${nextRunText(schedule.next_run_at)}`,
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

function nextRunText(at: number): string {
  if (!at) return "—";
  const date = new Date(at);
  const now = new Date();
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

function statusLabel(lastStatus: string, enabled: boolean): string {
  if (!enabled) return t("chat.schedulesDisabled");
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
      schedulesLoaded = true;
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
  button.disabled = true;
  try {
    const outcome = await teamupsRunSchedule(schedule.id);
    deps.setStatus(
      outcome.sent
        ? t("chat.schedulesRunSent")
        : t("chat.schedulesRunQueued"),
      outcome.sent ? "ok" : "muted",
    );
    void loadSchedules({ silent: true });
    if (outcome.sent) {
      window.setTimeout(() => {
        if (isSchedulePageOpen()) paintSchedules();
      }, 700);
    }
  } catch (error) {
    deps.setStatus(friendlyScheduleError(error, "chat.schedulesLoadFailed"), "error");
  } finally {
    button.disabled = false;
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

function setScheduleTime(raw: string): void {
  const hhmm = normalizeScheduleHhmm(raw) || "08:00";
  const input = timeEl();
  if (input) input.value = hhmm;
  const label = timeLabelEl();
  if (label) label.textContent = hhmm;
  const custom = timeCustomEl();
  if (custom && document.activeElement !== custom) custom.value = hhmm;
  syncTimePopoverSelection(hhmm);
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

function syncFormHeaderAndSave(): void {
  const title = formTitleEl();
  if (title) {
    title.textContent = editingSchedule
      ? t("chat.schedulesFormEditTitle")
      : t("chat.schedulesFormNewTitle");
  }
  const save = saveEl();
  if (save) {
    save.disabled = formSaving || polishing;
    save.textContent = formSaving ? t("chat.schedulesSaving") : t("chat.schedulesSave");
  }
  syncPolishControls();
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
  syncFormHeaderAndSave();
  paintDays();
  paintClientSelect();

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

    if (editingSchedule) {
      const updated = await teamupsUpdateSchedule(editingSchedule.id, {
        prompt,
        freq,
        hhmm,
        weekdays,
        tz,
        clientId,
        ...(clientId && clientName ? { clientName } : {}),
      });
      schedulesCache = schedulesCache.map((item) => (item.id === updated.id ? updated : item));
      closeForm();
      deps.setStatus(t("chat.schedulesUpdated"), "ok");
    } else {
      await teamupsCreateSchedule({
        prompt,
        freq,
        hhmm,
        weekdays,
        tz,
        client_id: clientId,
        ...(clientId && clientName ? { client_name: clientName } : {}),
      });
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
}

function dailyPlanSession(): ChatSession | undefined {
  const schedule = schedulesCache.find(isDailyPlanSchedule);
  return schedule ? findScheduleSession(schedule) : undefined;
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
  const session = schedule ? findScheduleSession(schedule) : undefined;
  if (!schedule || !session) return;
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
    clientId: schedule.client_id,
    computerName: schedule.client_name,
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
  savePendingPlan(schedule.chat || `sched-${schedule.id}`, plan);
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

  const doneStage = doneStageEl();
  const doneList = doneListEl();
  const doneCount = doneCountEl();
  const doneEmpty = doneEmptyEl();
  if (doneStage && doneList) {
    doneList.replaceChildren();
    const showEmptyInBoard = scheduleView === "board" && doneRuns.length === 0;
    doneStage.hidden = scheduleView === "list" && doneRuns.length === 0;
    doneList.hidden = doneRuns.length === 0;
    if (doneEmpty) doneEmpty.hidden = !showEmptyInBoard;
    if (doneCount) {
      doneCount.textContent = String(doneRuns.length);
      doneCount.hidden = doneRuns.length === 0;
    }
    for (const run of doneRuns) {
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
      owner.textContent =
        (run.session.runtime ? runtimeDisplayLabel(run.session.runtime) : "") ||
        computerName(run.schedule.client_id, run.schedule.client_name);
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
  syncProposalSelectionHighlight();
  paintSchedules();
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
    const permChip = document.createElement("span");
    permChip.className = `chat-proactive-plan-perm is-${proposal.permission}`;
    permChip.textContent =
      proposal.permission === "write_with_backup"
        ? t("chat.proactivePlanWriteBackup")
        : t("chat.proactivePlanReadonly");
    chips.append(permChip);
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
    startOneBtn.textContent = zh ? "开始做这一项" : "Run this item";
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
      const tasks = approvedProposalsToTasks(applied.plan, tz, hhmm);
      if (plan.proposals.length <= 1) clearPendingPlan("", plan.planId);
      closeScheduleDrawer();
      planCardDeps().onApproved(tasks, applied.plan);
    });
    const cancelBtn = document.createElement("button");
    cancelBtn.type = "button";
    cancelBtn.className = "chat-schedules-mini";
    cancelBtn.textContent = zh ? "关闭" : "Close";
    cancelBtn.addEventListener("click", () => closeScheduleDrawer());
    foot.append(startOneBtn, cancelBtn);

    box.append(head, body, foot);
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
  const workspaceTag = matchedSession?.workspaceName?.trim() || "";
  const runtimeTag = matchedSession?.runtime ? runtimeDisplayLabel(matchedSession.runtime) : "";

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
    : statusLabel(schedule.last_status, schedule.enabled);
  chips.append(statusChip);

  for (const label of [
    freqSummary(schedule),
    `${t("chat.schedulesNext")} ${nextRunText(schedule.next_run_at)}`,
    runtimeTag,
    computerName(schedule.client_id, schedule.client_name),
  ].filter(Boolean)) {
    const chip = document.createElement("span");
    chip.className = "chat-schedule-drawer-chip";
    chip.textContent = label;
    chips.append(chip);
  }

  const promptBlock = document.createElement("p");
  promptBlock.className = "chat-schedule-drawer-prompt";
  promptBlock.textContent = schedule.prompt;

  body.append(heading, chips, promptBlock);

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

  box.append(head, body, foot);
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
    if (channelSignedIn === false) {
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
    if (!box) return;
    if (freqEl()?.value === "weekly") {
      box.hidden = false;
      paintDays();
    } else {
      box.hidden = true;
    }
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
  document.addEventListener("ad-sidebar-collapsed", () => paintPlans());
  paintPlans();
  startPlanWatch();
  void loadSchedules({ silent: true });
}
