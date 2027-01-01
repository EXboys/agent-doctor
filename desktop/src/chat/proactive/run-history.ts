/**
 * Lightweight timeline history store for scheduled, proactive, and one-shot
 * background task runs.
 *
 * - Persists every finalized proactive run (including silent `no_change` checks
 *   whose chat turns were pruned) so the Tasks → History timeline stays accurate.
 * - Merges historical completed turns from existing `isTaskSession` chats so
 *   users immediately see past runs without migration.
 * - Groups entries by calendar day and compresses consecutive silent checks
 *   into a single calm streak row.
 */
import type { ChatSession } from "../types";
import { isTaskSession } from "../task-link";
import { extractHeadline, isSilentReply } from "./delivery";

export type TaskRunStatus = "alert" | "digest" | "plan_ready" | "no_change" | "done" | "failed";

export interface TaskRunHistoryEntry {
  id: string;
  at: number;
  taskTitle: string;
  projectName: string | null;
  sessionId: string | null;
  channelKey: string;
  status: TaskRunStatus;
  headline: string;
  detailMarkdown: string;
}

export type TimelineItem =
  | { kind: "entry"; entry: TaskRunHistoryEntry }
  | {
      kind: "silent_streak";
      count: number;
      earliestAt: number;
      latestAt: number;
      entries: TaskRunHistoryEntry[];
    };

export interface TimelineDayGroup {
  dayKey: string;
  dayStartMs: number;
  items: TimelineItem[];
}

const STORAGE_KEY = "agent-doctor.proactive.runHistory.v1";
const MAX_ENTRIES = 200;

export function loadProactiveRunHistory(): TaskRunHistoryEntry[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((item): item is TaskRunHistoryEntry =>
        Boolean(item && typeof item === "object" && typeof (item as TaskRunHistoryEntry).at === "number"),
      )
      .sort((a, b) => b.at - a.at)
      .slice(0, MAX_ENTRIES);
  } catch {
    return [];
  }
}

export function recordProactiveRun(input: Omit<TaskRunHistoryEntry, "id"> & { id?: string }): void {
  const entry: TaskRunHistoryEntry = {
    id: input.id || `${input.channelKey || "task"}-${input.at}`,
    at: input.at,
    taskTitle: input.taskTitle.trim() || "定时任务",
    projectName: input.projectName?.trim() || null,
    sessionId: input.sessionId?.trim() || null,
    channelKey: input.channelKey.trim(),
    status: input.status,
    headline: input.headline.trim(),
    detailMarkdown: input.detailMarkdown.trim(),
  };
  const list = loadProactiveRunHistory();
  const minuteKey = `${entry.channelKey || entry.sessionId || entry.taskTitle}::${Math.floor(entry.at / 60_000)}`;
  const filtered = list.filter((item) => {
    const key = `${item.channelKey || item.sessionId || item.taskTitle}::${Math.floor(item.at / 60_000)}`;
    return key !== minuteKey;
  });
  filtered.unshift(entry);
  filtered.sort((a, b) => b.at - a.at);
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(filtered.slice(0, MAX_ENTRIES)));
  } catch {
    /* ignore storage quota errors */
  }
}

export function recordProactiveRunFromOutcome(
  opts: {
    spec: { title?: string; target: { projectName?: string | null } };
    jobId: string;
    channelKey: string;
    sessionId?: string | null;
  },
  outcome: { status: TaskRunStatus; headline: string; detailMarkdown: string },
  now: Date,
): void {
  recordProactiveRun({
    id: `${opts.channelKey || "sched"}-${opts.jobId}-${now.getTime()}`,
    at: now.getTime(),
    taskTitle: opts.spec.title || "定时任务",
    projectName: opts.spec.target.projectName ?? null,
    sessionId: opts.sessionId ?? null,
    channelKey: opts.channelKey,
    status: outcome.status,
    headline: outcome.headline,
    detailMarkdown: outcome.detailMarkdown,
  });
}

function entriesFromTaskSessions(sessions: readonly ChatSession[]): TaskRunHistoryEntry[] {
  const out: TaskRunHistoryEntry[] = [];
  for (const session of sessions) {
    if (!isTaskSession(session)) continue;
    const title = session.title.trim() || "定时任务";
    const projectName = session.workspaceName?.trim() || null;
    const channelKey = session.channelKey?.trim() || "";
    for (const msg of session.messages) {
      if (msg.role !== "assistant") continue;
      const content = msg.content.trim();
      if (!content) continue;
      const silent = isSilentReply(content);
      const headline = silent ? "" : extractHeadline(content) || content.slice(0, 80);
      out.push({
        id: `sess-${session.id}-${msg.id}`,
        at: typeof msg.at === "number" && msg.at > 0 ? msg.at : session.updatedAt,
        taskTitle: title,
        projectName,
        sessionId: session.id,
        channelKey,
        status: silent ? "no_change" : "done",
        headline,
        detailMarkdown: silent ? "" : content,
      });
    }
  }
  return out;
}

function dayKeyOf(at: number): { dayKey: string; dayStartMs: number } {
  const d = new Date(at);
  const start = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return { dayKey: `${y}-${m}-${day}`, dayStartMs: start };
}

/** Merge stored proactive runs with historical task-session turns and group into a daily timeline. */
export function buildUnifiedTaskTimeline(
  stored: readonly TaskRunHistoryEntry[],
  sessions: readonly ChatSession[],
): { days: TimelineDayGroup[]; totalCount: number } {
  const merged = new Map<string, TaskRunHistoryEntry>();
  const add = (entry: TaskRunHistoryEntry, prefer: boolean) => {
    const bucket = `${entry.sessionId || entry.channelKey || entry.taskTitle}::${Math.floor(entry.at / 60_000)}`;
    if (prefer || !merged.has(bucket)) {
      merged.set(bucket, entry);
    }
  };
  for (const entry of stored) add(entry, true);
  for (const entry of entriesFromTaskSessions(sessions)) add(entry, false);

  const sorted = [...merged.values()].sort((a, b) => b.at - a.at).slice(0, MAX_ENTRIES);

  const dayMap = new Map<string, { dayStartMs: number; entries: TaskRunHistoryEntry[] }>();
  for (const entry of sorted) {
    const { dayKey, dayStartMs } = dayKeyOf(entry.at);
    const group = dayMap.get(dayKey);
    if (group) group.entries.push(entry);
    else dayMap.set(dayKey, { dayStartMs, entries: [entry] });
  }

  const days: TimelineDayGroup[] = [...dayMap.entries()]
    .sort((a, b) => b[1].dayStartMs - a[1].dayStartMs)
    .map(([dayKey, { dayStartMs, entries }]) => {
      const items: TimelineItem[] = [];
      let silentBuf: TaskRunHistoryEntry[] = [];
      const flushSilent = () => {
        if (silentBuf.length === 0) return;
        const latestAt = silentBuf[0]!.at;
        const earliestAt = silentBuf[silentBuf.length - 1]!.at;
        items.push({
          kind: "silent_streak",
          count: silentBuf.length,
          earliestAt,
          latestAt,
          entries: silentBuf,
        });
        silentBuf = [];
      };
      for (const entry of entries) {
        if (entry.status === "no_change") {
          silentBuf.push(entry);
        } else {
          flushSilent();
          items.push({ kind: "entry", entry });
        }
      }
      flushSilent();
      return { dayKey, dayStartMs, items };
    });

  return { days, totalCount: sorted.length };
}
