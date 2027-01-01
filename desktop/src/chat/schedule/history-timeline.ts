/**
 * Tasks tab → "History" (历史记录) Timeline view.
 *
 * Displays scheduled, proactive, and one-shot background runs in reverse
 * chronological order grouped by day, with consecutive silent (`no_change`)
 * checks collapsed into calm streak nodes and non-silent runs showing
 * expandable details plus a one-click jump into the underlying chat.
 */
import { getLocale } from "../../i18n";
import { loadChatSession } from "../../ipc/chat";
import { projectDisplayLabel } from "../session-workspace";
import { isSilentReply } from "../proactive/delivery";
import { isTaskSession, scheduleChannelKey } from "../task-link";
import type { ChatMessage, ChatSession } from "../types";
import {
  buildUnifiedTaskTimeline,
  loadProactiveRunHistory,
  type TaskRunHistoryEntry,
  type TaskRunStatus,
  type TimelineItem,
} from "../proactive/run-history";
import { scheduleState, type TaskListTab } from "./state";

export type TimelineDrawerOpener = {
  openSchedule: (scheduleId: string) => void;
  openSession: (sessionId: string) => void;
};

let drawerOpener: TimelineDrawerOpener | null = null;

export function setTimelineDrawerOpener(opener: TimelineDrawerOpener): void {
  drawerOpener = opener;
}

/** Friendly drawer copy: never leak raw `NO_REPLY` into the "last result" card. */
export function formatDrawerReplyText(raw: string, maxLen: number, zh: boolean): string {
  const trimmed = raw.trim();
  if (isSilentReply(trimmed)) {
    return zh ? "这次看过了，没有值得打扰你的新变化。" : "Checked — nothing new worth interrupting you for.";
  }
  return trimmed.slice(0, maxLen);
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatClock(ms: number): string {
  const d = new Date(ms);
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function formatDayHeading(dayStartMs: number, zh: boolean): string {
  const now = new Date();
  const todayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const yesterdayStart = todayStart - 86_400_000;
  if (dayStartMs === todayStart) return zh ? "今天" : "Today";
  if (dayStartMs === yesterdayStart) return zh ? "昨天" : "Yesterday";
  const d = new Date(dayStartMs);
  return zh ? `${d.getMonth() + 1}月${d.getDate()}日` : d.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

function statusBadgeMeta(status: TaskRunStatus, zh: boolean): { label: string; cls: string } {
  switch (status) {
    case "alert":
      return { label: zh ? "有新发现" : "Alert", cls: "is-alert" };
    case "digest":
      return { label: zh ? "定期汇报" : "Digest", cls: "is-digest" };
    case "plan_ready":
      return { label: zh ? "今日建议" : "Daily plan", cls: "is-plan" };
    case "failed":
      return { label: zh ? "未完成" : "Failed", cls: "is-failed" };
    case "no_change":
      return { label: zh ? "无新变化" : "No change", cls: "is-silent" };
    default:
      return { label: zh ? "已完成" : "Done", cls: "is-done" };
  }
}

function openDrawerFromTimeline(entry: TaskRunHistoryEntry, sessionId: string | null): void {
  if (entry.channelKey) {
    const matchedSchedule = scheduleState.schedulesCache.find(
      (s) => scheduleChannelKey(s) === entry.channelKey,
    );
    if (matchedSchedule && drawerOpener) {
      drawerOpener.openSchedule(matchedSchedule.id);
      return;
    }
  }
  if (sessionId && drawerOpener) {
    drawerOpener.openSession(sessionId);
    return;
  }
  if (sessionId) {
    scheduleState.deps?.switchSession(sessionId);
  }
}

function resolveSessionId(entry: TaskRunHistoryEntry): string | null {
  const sessions = scheduleState.deps?.sessions() ?? [];
  if (entry.sessionId && sessions.some((s) => s.id === entry.sessionId)) return entry.sessionId;
  if (entry.channelKey) {
    const match = sessions.find((s) => s.channelKey?.trim() === entry.channelKey);
    if (match) return match.id;
  }
  return null;
}

function buildEntryNode(entry: TaskRunHistoryEntry, zh: boolean): HTMLElement {
  const row = document.createElement("div");
  const badge = statusBadgeMeta(entry.status, zh);
  row.className = `chat-history-item ${badge.cls}`;

  const rail = document.createElement("div");
  rail.className = "chat-history-rail";
  const dot = document.createElement("span");
  dot.className = `chat-history-dot ${badge.cls}`;
  rail.append(dot);

  const card = document.createElement("div");
  card.className = "chat-history-card";

  const head = document.createElement("div");
  head.className = "chat-history-card-head";

  const time = document.createElement("span");
  time.className = "chat-history-time";
  time.textContent = formatClock(entry.at);

  const title = document.createElement("span");
  title.className = "chat-history-title";
  title.textContent = entry.taskTitle;

  const pill = document.createElement("span");
  pill.className = `chat-history-badge ${badge.cls}`;
  pill.textContent = badge.label;

  head.append(time, title, pill);

  const doc = scheduleState.deps?.workspaceDoc() ?? null;
  if (entry.projectName && doc?.workspaces[entry.projectName]) {
    const proj = document.createElement("span");
    proj.className = "chat-history-project";
    proj.textContent = projectDisplayLabel(entry.projectName, doc);
    head.append(proj);
  }

  const sessionId = resolveSessionId(entry);
  if (sessionId || entry.channelKey) {
    const openBtn = document.createElement("button");
    openBtn.type = "button";
    openBtn.className = "chat-history-open";
    openBtn.textContent = zh ? "查看详情" : "Details";
    openBtn.addEventListener("click", () => openDrawerFromTimeline(entry, sessionId));
    head.append(openBtn);
  }

  card.append(head);

  if (entry.headline) {
    const summary = document.createElement("p");
    summary.className = "chat-history-summary";
    summary.textContent = entry.headline;
    card.append(summary);
  }

  const detail = entry.detailMarkdown.trim();
  if (detail && detail !== entry.headline.trim() && detail.length > entry.headline.trim().length + 12) {
    const details = document.createElement("details");
    details.className = "chat-history-details";
    const sum = document.createElement("summary");
    sum.textContent = zh ? "展开完整内容" : "Show full report";
    const pre = document.createElement("div");
    pre.className = "chat-history-details-body";
    pre.textContent = detail;
    details.append(sum, pre);
    card.append(details);
  }

  row.append(rail, card);
  return row;
}

function buildSilentStreakNode(
  item: Extract<TimelineItem, { kind: "silent_streak" }>,
  zh: boolean,
): HTMLElement {
  const row = document.createElement("div");
  row.className = "chat-history-item is-silent";

  const rail = document.createElement("div");
  rail.className = "chat-history-rail";
  const dot = document.createElement("span");
  dot.className = "chat-history-dot is-silent";
  rail.append(dot);

  const details = document.createElement("details");
  details.className = "chat-history-silent-streak";

  const summary = document.createElement("summary");
  summary.className = "chat-history-silent-summary";
  const span =
    item.count > 1
      ? `${formatClock(item.earliestAt)} – ${formatClock(item.latestAt)}`
      : formatClock(item.latestAt);
  const label =
    item.count > 1
      ? zh
        ? `${span} · 连续 ${item.count} 次巡检无新变化`
        : `${span} · ${item.count} quiet checks with no changes`
      : zh
        ? `${span} · ${item.entries[0]?.taskTitle || "定时巡检"} 无新变化`
        : `${span} · ${item.entries[0]?.taskTitle || "Check"} · no changes`;
  summary.textContent = label;
  details.append(summary);

  const list = document.createElement("ul");
  list.className = "chat-history-silent-list";
  for (const entry of item.entries) {
    const li = document.createElement("li");
    li.textContent = `${formatClock(entry.at)} · ${entry.taskTitle}`;
    list.append(li);
  }
  details.append(list);

  row.append(rail, details);
  return row;
}

let stickyObserverBound = false;

function bindStickyTabbarOffset(): void {
  if (stickyObserverBound || typeof ResizeObserver === "undefined") return;
  const page = document.querySelector<HTMLElement>("#chat-schedule");
  const sticky = page?.querySelector<HTMLElement>(".chat-schedule-sticky");
  if (!page || !sticky) return;
  stickyObserverBound = true;
  const sync = () => {
    const h = Math.round(sticky.getBoundingClientRect().height);
    page.style.setProperty("--schedule-sticky-h", `${h}px`);
  };
  sync();
  new ResizeObserver(sync).observe(sticky);
}

export function syncHistoryStageVisibility(tab: TaskListTab): void {
  bindStickyTabbarOffset();
  const stage = document.querySelector<HTMLElement>("#chat-schedule-stage-history");
  if (!stage) return;
  stage.hidden = tab !== "history";
}

const hydratingSessionIds = new Set<string>();

function hydrateUnloadedTaskSessions(sessions: readonly ChatSession[]): void {
  const unloaded = sessions
    .filter((s) => isTaskSession(s) && s.bodyLoaded === false && !hydratingSessionIds.has(s.id))
    .slice(0, 24);
  if (unloaded.length === 0) return;

  for (const session of unloaded) {
    hydratingSessionIds.add(session.id);
    void loadChatSession(session.id)
      .then((raw) => {
        if (raw) {
          const parsed = JSON.parse(raw) as { messages?: ChatMessage[] };
          if (Array.isArray(parsed.messages)) {
            session.messages = parsed.messages;
            session.messageCount = parsed.messages.length;
          }
        }
        session.bodyLoaded = true;
      })
      .catch(() => {
        session.bodyLoaded = true;
      })
      .finally(() => {
        hydratingSessionIds.delete(session.id);
        paintHistoryTimeline();
      });
  }
}

export function paintHistoryTimeline(): void {
  const listEl = document.querySelector<HTMLElement>("#chat-schedules-history-list");
  const emptyEl = document.querySelector<HTMLElement>("#chat-schedules-history-empty");
  const countBadge = document.querySelector<HTMLElement>("#chat-task-tab-count-history");
  const colCount = document.querySelector<HTMLElement>("#chat-schedules-history-count");
  if (!listEl) return;

  const zh = getLocale() !== "en";
  const sessions = scheduleState.deps?.sessions() ?? [];
  hydrateUnloadedTaskSessions(sessions);
  const stored = loadProactiveRunHistory();
  const { days, totalCount } = buildUnifiedTaskTimeline(stored, sessions);

  if (countBadge) {
    countBadge.textContent = String(totalCount);
    countBadge.hidden = totalCount === 0;
  }
  if (colCount) {
    colCount.textContent = String(totalCount);
    colCount.hidden = totalCount === 0;
  }

  listEl.replaceChildren();
  if (days.length === 0) {
    if (emptyEl) {
      emptyEl.hidden = hydratingSessionIds.size > 0;
      const titleEl = emptyEl.querySelector<HTMLElement>(".chat-history-empty-title");
      const descEl = emptyEl.querySelector<HTMLElement>(".chat-history-empty-desc");
      if (titleEl) titleEl.textContent = zh ? "还没有任务执行记录" : "No task runs yet";
      if (descEl) {
        descEl.textContent = zh
          ? "定时或主动任务跑完后，会按时间线记录在这里。"
          : "Scheduled and proactive runs will appear here in chronological order.";
      }
    }
    return;
  }
  if (emptyEl) emptyEl.hidden = true;

  for (const day of days) {
    const group = document.createElement("div");
    group.className = "chat-history-day";

    const heading = document.createElement("div");
    heading.className = "chat-history-day-head";
    heading.textContent = formatDayHeading(day.dayStartMs, zh);
    group.append(heading);

    const track = document.createElement("div");
    track.className = "chat-history-track";
    for (const item of day.items) {
      track.append(
        item.kind === "silent_streak"
          ? buildSilentStreakNode(item, zh)
          : buildEntryNode(item.entry, zh),
      );
    }
    group.append(track);
    listEl.append(group);
  }
}
