/** State icons shared by the task list and the chat list. */

import type { TaskState } from "./task-state";

export const svg = (body: string): string =>
  `<svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">${body}</svg>`;

export const TASK_STATE_ICONS: Record<TaskState, string> = {
  waiting: svg(
    '<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.5"/><circle cx="8" cy="8" r="2.5" fill="currentColor"/>',
  ),
  running: svg(
    '<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.5" opacity="0.25"/><path d="M8 1.75A6.25 6.25 0 0 1 14.25 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>',
  ),
  scheduled: svg(
    '<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.4"/><path d="M8 4.75V8l2.2 1.4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>',
  ),
  done: svg(
    '<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.4"/><path d="m5.4 8.2 1.8 1.8 3.5-3.8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>',
  ),
  failed: svg(
    '<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.5"/><path d="M8 4.9v3.5M8 10.9h.01" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>',
  ),
  stopped: svg(
    '<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.4"/><path d="M6.1 6.1h3.8v3.8H6.1z" fill="currentColor"/>',
  ),
  paused: svg(
    '<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.4"/><path d="M6.6 6v4M9.4 6v4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>',
  ),
};
