/**
 * Pure helpers for the 3-stage schedule flow:
 *   1. Waiting for you (pending daily plans + schedules waiting for a choice)
 *   2. Running & scheduled (running tasks pinned first, then active/paused schedules)
 *   3. Finished (one-off tasks only; a repeating task stays one upcoming row)
 */

import type { TeamupsSchedule } from "../../ipc";
import type { ChatMessage, ChatSession } from "../types";

export interface WaitingScheduleRun {
  schedule: TeamupsSchedule;
  session: ChatSession;
}

/**
 * Turn the latest assistant message in a schedule chat into a clean multi-line
 * summary for the "Recent results" board card (no raw markdown noise).
 */
export function summarizeAssistantReply(messages: ChatMessage[], maxLen = 180): string {
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const msg = messages[i];
    if (!msg || msg.role !== "assistant") continue;
    const raw = (msg.content || "").trim();
    if (!raw) continue;
    const cleanLines = (source: string) =>
      source
        .split(/\r?\n/)
        .map((line) =>
          line
            .replace(/^```[\w-]*\s*$/, "")
            .replace(/`([^`]+)`/g, "$1")
            .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
            .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
            .replace(/^\s{0,3}#{1,6}\s+/g, "")
            .replace(/^\s*[-*+>]\s+/g, "")
            .replace(/^\s*\|\s*|\s*\|\s*$/g, "")
            .replace(/\s*\|\s*/g, " · ")
            .replace(/[*_~]+/g, "")
            .replace(/\s+/g, " ")
            .trim(),
        )
        .filter((line) => line.length > 0 && !/^[-:|·\s]+$/.test(line));

    let lines = cleanLines(raw.replace(/```[\s\S]*?```/g, "\n"));
    if (lines.length === 0) {
      lines = cleanLines(raw);
    }
    if (lines.length === 0) continue;
    const joined =
      lines.length > 1 && lines[0]!.length <= 28
        ? `${lines[0]}：${lines.slice(1).join(" ")}`
        : lines.join(" ");
    if (joined.length <= maxLen) return joined;
    return `${joined.slice(0, Math.max(1, maxLen - 1)).trimEnd()}…`;
  }
  return "";
}

/** Clean 2-line preview of what a schedule prompt asks the agent to do. */
export function summarizeSchedulePrompt(prompt: string, maxLen = 120): string {
  const cleaned = (prompt || "")
    .replace(/\s+/g, " ")
    .trim();
  if (!cleaned) return "";
  if (cleaned.length <= maxLen) return cleaned;
  return `${cleaned.slice(0, Math.max(1, maxLen - 1)).trimEnd()}…`;
}

/**
 * Pin currently running schedules first, then enabled schedules, then paused ones.
 */
export function sortSchedulesForFlow(
  schedules: TeamupsSchedule[],
  isRunning: (schedule: TeamupsSchedule) => boolean,
): TeamupsSchedule[] {
  const rank = (schedule: TeamupsSchedule): number => {
    if (isRunning(schedule)) return 0;
    if (schedule.enabled) return 1;
    return 2;
  };
  return schedules
    .map((item, idx) => ({ item, idx, r: rank(item) }))
    .sort((a, b) => a.r - b.r || a.idx - b.idx)
    .map((entry) => entry.item);
}

/**
 * Schedules whose linked chat is currently waiting for a user choice or approval.
 */
export function collectWaitingSchedules(params: {
  schedules: TeamupsSchedule[];
  findSession: (schedule: TeamupsSchedule) => ChatSession | undefined;
  isWaiting: (sessionId: string) => boolean;
  skipSchedule?: (schedule: TeamupsSchedule) => boolean;
}): WaitingScheduleRun[] {
  const out: WaitingScheduleRun[] = [];
  for (const schedule of params.schedules) {
    if (params.skipSchedule?.(schedule)) continue;
    const session = params.findSession(schedule);
    if (!session) continue;
    if (!params.isWaiting(session.id)) continue;
    out.push({ schedule, session });
  }
  return out;
}
