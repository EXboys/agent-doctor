/**
 * The small bridge between the task list and the chat list.
 * The task page loads later than the chats, so neither side imports the other:
 * the page registers a resolver and says which chat its open task belongs to.
 */

import type { TaskState } from "./task-state";

/** Fired when the open task, the task page, or the task data changes. */
export const TASK_LINK_EVENT = "ad-task-link";

export interface TaskLink {
  /** Short text beside the chat title, e.g. the next run time. */
  label: string;
  /** Full task name for hover and screen readers. */
  title: string;
  /** What the task list shows for this task; null when it has not run. */
  state: TaskState | null;
  open: () => void;
}

type TaskLinkResolver = (sessionId: string) => TaskLink | null;

let resolver: TaskLinkResolver | null = null;
let focusedSessionId: string | null = null;

export function announceTaskLink(): void {
  if (typeof document === "undefined") return;
  document.dispatchEvent?.(new Event(TASK_LINK_EVENT));
}

export function setTaskLinkResolver(next: TaskLinkResolver): void {
  resolver = next;
  announceTaskLink();
}

export function taskLinkFor(sessionId: string): TaskLink | null {
  return resolver?.(sessionId) ?? null;
}

/** The chat behind the task whose details are open. */
export function setTaskFocus(sessionId: string | null): void {
  if (focusedSessionId === sessionId) return;
  focusedSessionId = sessionId;
  announceTaskLink();
}

/**
 * Which chat row to highlight. On the task page the open chat is not on screen,
 * so the highlight follows the selected task instead.
 */
export function highlightedSessionId(activeId: string, taskPageOpen: boolean): string | null {
  return taskPageOpen ? focusedSessionId : activeId;
}

export function scheduleChannelKey(schedule: { id: string | number; chat?: string }): string {
  return `phone:${(schedule.chat || `sched-${schedule.id}`).replace(/^phone:/, "")}`;
}

/** Chats started by a task rather than typed by the person. */
export function isTaskSession(session: { channelKey?: string | null }): boolean {
  return /^phone:(sched|task)-/.test(session.channelKey?.trim() ?? "");
}
