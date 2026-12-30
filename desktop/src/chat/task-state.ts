/**
 * One answer to "how is this task doing", shared by the task list and the chat list.
 * Kept free of page code so the chat list can use it before the task page loads.
 */

import type { TeamupsSchedule } from "../ipc";
import type { ChatSession } from "./types";

export type TaskState = "waiting" | "running" | "scheduled" | "done" | "failed" | "stopped" | "paused";
export type TaskOutcome = "done" | "failed" | "stopped";

type RunFacts = Pick<ChatSession, "messages" | "interrupted">;
type ScheduleFacts = Pick<TeamupsSchedule, "freq" | "enabled" | "last_status" | "last_run_at">;

export function lastReplyAt(session: Pick<ChatSession, "messages"> | undefined): number {
  const messages = session?.messages ?? [];
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const message = messages[i]!;
    if (message.role === "assistant" && message.content.trim()) return message.at || 0;
  }
  return 0;
}

/** How the latest run ended. Null when nothing has finished yet. */
export function taskOutcome(session: RunFacts | undefined, schedule?: ScheduleFacts): TaskOutcome | null {
  const ranAt = schedule?.last_run_at ?? 0;
  const status = schedule?.last_status ?? "";
  const cut = session?.interrupted;
  // A later run may have succeeded on another computer.
  if (cut && !(status === "done" && ranAt > cut.at)) {
    return cut.status === "cancelled" ? "stopped" : "failed";
  }
  const repliedAt = lastReplyAt(session);
  // A reply newer than the failed run is a retry that worked.
  if (["failed", "missed", "error"].includes(status) && !(repliedAt > ranAt)) return "failed";
  return repliedAt || status === "done" ? "done" : null;
}

/** A one-time task that has had its run. Repeating tasks never finish. */
export function isFinishedOnce(schedule: ScheduleFacts, session?: RunFacts): boolean {
  return schedule.freq === "once" && !schedule.enabled && taskOutcome(session, schedule) !== null;
}

/** Null when a one-off chat has neither finished nor started. */
export function taskState(facts: {
  session?: RunFacts;
  schedule?: ScheduleFacts;
  running: boolean;
  waiting: boolean;
}): TaskState | null {
  const { session, schedule } = facts;
  if (facts.waiting) return "waiting";
  if (facts.running) return "running";
  const outcome = taskOutcome(session, schedule);
  if (!schedule || isFinishedOnce(schedule, session)) return outcome;
  if (!schedule.enabled) return "paused";
  return outcome === "failed" ? "failed" : "scheduled";
}
