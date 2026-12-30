/** Labels, clocks, and client-option helpers for the schedule overlay. */

import type { WorkspaceDoc } from "../../ask-resources";
import { channelSessionWaiting } from "../channel-ask";
import { sessionWorkspaceName } from "../session-workspace";
import type { TaskState } from "../task-state";
import type { ChatSession } from "../types";
import {
  type TeamupsComputer,
  type TeamupsSchedule,
} from "../../ipc";
import { getLocale, t, type MessageKey } from "../../i18n";
import {
  displayTimeFromServerMs,
  formatRelativeCountdown,
} from "./clock";
import { backgroundChoiceCount } from "../live-runs";
import { scheduleState, SELF_PLACEHOLDER } from "./state";

export function friendlyScheduleError(error: unknown, fallbackKey: MessageKey): string {
  const raw = error instanceof Error ? error.message.trim() : String(error ?? "").trim();
  if (!raw) return t(fallbackKey);
  if (raw.includes("登录已过期") || raw.includes("还没登录")) {
    scheduleState.channelSignedIn = false;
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


/** The words behind a state icon, the same in the list and in the details. */
export function taskStateLabel(state: TaskState, schedule?: TeamupsSchedule): string {
  switch (state) {
    case "waiting":
      return t("chat.sessionAwaitingConfirm");
    case "running":
      return t("chat.schedulesRunningNow");
    case "done":
      return t("chat.schedulesDoneOk");
    case "failed":
      return schedule?.last_status === "missed" ? t("chat.schedulesStMissed") : t("chat.schedulesStFailed");
    case "stopped":
      return t("chat.autonomyVoiceTaskStopped");
    case "paused":
      return t("chat.schedulesDisabled");
    default:
      return schedule && ["sent", "queued"].includes(schedule.last_status)
        ? statusLabel(schedule.last_status, schedule.enabled, schedule.freq)
        : t("chat.schedulesStWaiting");
  }
}

export function runningStartMs(session: ChatSession | undefined, fallbackMs = 0): number {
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

export function formatRunningElapsed(startedAt: number): string {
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

export function freqSummary(schedule: TeamupsSchedule): string {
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

export function weekdayLabel(isoDay: number): string {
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


export function nextRunText(at: number, allowRelative = false): string {
  if (!at) return "—";
  const nowMs = Date.now();
  if (allowRelative) {
    const rel = formatRelativeCountdown(at, nowMs, scheduleState.serverClockOffsetMs, getLocale() !== "en");
    if (rel) return rel;
  }
  const adjustedAt = displayTimeFromServerMs(at, scheduleState.serverClockOffsetMs);
  const date = new Date(adjustedAt);
  const now = new Date(nowMs);
  const clock = date.toLocaleTimeString(getLocale() === "en" ? "en-US" : "zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
  if (date.toDateString() === now.toDateString()) return clock;
  const tomorrow = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
  if (date.toDateString() === tomorrow.toDateString()) {
    return getLocale() === "en" ? `Tomorrow ${clock}` : `明天 ${clock}`;
  }
  return `${date.getMonth() + 1}/${date.getDate()} ${clock}`;
}

export function computerName(clientId: string, savedName = ""): string {
  if (!clientId) return t("chat.schedulesDefaultComputer");
  const found = scheduleState.computersCache.find((item) => item.id === clientId);
  if (found) return found.name;
  const trimmed = savedName.trim();
  if (scheduleState.ownClientId && clientId === scheduleState.ownClientId) {
    return trimmed || scheduleState.ownComputerName || t("chat.schedulesThisComputer");
  }
  if (trimmed) {
    return t("chat.schedulesNamedOffline", { name: trimmed });
  }
  return t("chat.schedulesGoneComputer");
}

export function scheduleTimeShort(schedule: TeamupsSchedule): string {
  if (schedule.enabled) return nextRunText(schedule.next_run_at, true);
  if (schedule.last_run_at) return nextRunText(schedule.last_run_at, false);
  return "";
}

export function scheduleTimeLabel(schedule: TeamupsSchedule): string {
  if (schedule.enabled) return `${t("chat.schedulesNext")} ${nextRunText(schedule.next_run_at, true)}`;
  if (schedule.last_run_at) return `${t("chat.schedulesLast")} ${nextRunText(schedule.last_run_at, false)}`;
  return "";
}

export function statusLabel(lastStatus: string, enabled: boolean, freq = ""): string {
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


export type ScheduleClientOptionsResult = {
  options: { value: string; label: string }[];
  selected: string;
};

function computerLabel(pc: TeamupsComputer): string {
  const name = (pc.name || pc.id).trim();
  return pc.node ? t("chat.schedulesNodeMark", { name }) : name;
}

export function buildScheduleClientOptions(params: {
  ownClientId: string;
  ownComputerName: string;
  computers: TeamupsComputer[];
  editingSchedule: Pick<TeamupsSchedule, "client_id" | "client_name"> | null;
  pickedClientId: string | null;
  poolMode?: boolean;
}): ScheduleClientOptionsResult {
  const { ownClientId: ownId, ownComputerName: ownName, computers, editingSchedule: editing, pickedClientId: picked } = params;
  const poolMode = params.poolMode === true;
  const options: { value: string; label: string }[] = [];
  const listed = poolMode ? computers.filter((item) => item.node) : computers;

  if (poolMode) {
    options.push({ value: "", label: t("chat.schedulesPoolAuto") });
    for (const pc of listed) {
      options.push({ value: pc.id, label: computerLabel(pc) });
    }
  } else {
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
      options.push({ value: pc.id, label: computerLabel(pc) });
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
  }

  const selfValue = ownId || SELF_PLACEHOLDER;
  let desired: string;
  if (picked !== null) {
    desired = picked === SELF_PLACEHOLDER ? selfValue : picked;
  } else if (editing) {
    desired = editing.client_id;
  } else if (poolMode) {
    desired = "";
  } else {
    desired = selfValue;
  }

  const fallback = poolMode ? "" : selfValue;
  const selected = options.some((opt) => opt.value === desired) ? desired : fallback;
  return { options, selected };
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

export function dailyPlanPromptText(prompt: string): string {
  const text = prompt.trim();
  if (
    /1\s*到\s*3\s*条/.test(text) ||
    /1\s*to\s*3/i.test(text) ||
    text.includes("给出今天最值得做的") ||
    /propose\s+1\s+to\s+3/i.test(text)
  ) {
    return t("chat.schedulePlanWhat");
  }
  return prompt;
}

export function isDailyPlanSchedule(item: TeamupsSchedule): boolean {
  const what = t("chat.schedulePlanWhat");
  const prompt = item.prompt.trim();
  const title = item.title.trim();
  return (
    prompt === what ||
    prompt.includes("等我确认后再执行") ||
    prompt.includes("wait for my confirmation") ||
    prompt.includes("默认保持安静") ||
    prompt.includes("stay quiet unless") ||
    title.includes("今日计划") ||
    title.toLowerCase().includes("daily plan")
  );
}

export function hasDailyPlanSchedule(): boolean {
  return scheduleState.schedulesCache.some(isDailyPlanSchedule);
}


export function runtimeDisplayLabel(runtime: string): string {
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

export function isScheduleWaiting(sessionId: string): boolean {
  return (
    channelSessionWaiting(sessionId) ||
    backgroundChoiceCount(sessionId) > 0 ||
    Boolean(scheduleState.deps?.awaitingConfirm?.(sessionId))
  );
}

export function formatDoneTime(atMs: number): string {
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
