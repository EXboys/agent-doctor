/** One-line task row shared by every group in the task list. */

import { setAgentBrandIcon } from "../../agent-brand";
import { svg, TASK_STATE_ICONS } from "../task-icons";
import type { TaskState } from "../task-state";

export type TaskRowNoteTone = "muted" | "ok" | "warn" | "error";
export type TaskRowActionKind = "run" | "retry" | "open" | "enable";

const PLAY = svg(
  '<path d="M5.25 3.75 12 8l-6.75 4.25V3.75Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/>',
);

const ACTION_ICONS: Record<TaskRowActionKind, string> = {
  run: PLAY,
  enable: PLAY,
  retry: svg(
    '<path d="M13 8a5 5 0 1 1-1.35-3.4M13 2.75V5.5h-2.75" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>',
  ),
  open: svg(
    '<path d="M3 3.75h10v7H7.5L4.75 13v-2.25H3v-7Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>',
  ),
};

export function makeTaskIconBtn(opts: {
  kind: TaskRowActionKind;
  label: string;
  /** Keep the button visible without hovering, for rows that need attention. */
  pinned?: boolean;
  busy?: boolean;
  onClick: (btn: HTMLButtonElement) => void;
}): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "chat-task-icon-btn";
  btn.classList.toggle("is-pinned", Boolean(opts.pinned || opts.busy));
  btn.classList.toggle("is-busy", Boolean(opts.busy));
  btn.disabled = Boolean(opts.busy);
  btn.title = opts.label;
  btn.setAttribute("aria-label", opts.label);
  btn.innerHTML = ACTION_ICONS[opts.kind];
  btn.addEventListener("click", (event) => {
    event.stopPropagation();
    opts.onClick(btn);
  });
  return btn;
}

export function buildTaskRow(opts: {
  state: TaskState;
  /** Spoken and hover text for the state icon. */
  stateLabel: string;
  title: string;
  /** Shown only when there is something the icon alone cannot say. */
  note?: { text: string; tone: TaskRowNoteTone } | null;
  runtime?: { id: string; label: string } | null;
  project?: string;
  when?: string;
  action?: HTMLElement | null;
  selected?: boolean;
  onSelect: () => void;
}): HTMLElement {
  const row = document.createElement("div");
  row.className = `chat-task-row is-${opts.state}`;
  row.classList.toggle("is-selected", Boolean(opts.selected));
  row.addEventListener("click", (event) => {
    if ((event.target as HTMLElement).closest("button")) return;
    opts.onSelect();
  });

  const icon = document.createElement("span");
  icon.className = `chat-task-row-icon is-${opts.state}`;
  icon.setAttribute("role", "img");
  icon.setAttribute("aria-label", opts.stateLabel);
  icon.title = opts.stateLabel;
  icon.innerHTML = TASK_STATE_ICONS[opts.state];

  const main = document.createElement("div");
  main.className = "chat-task-row-main";
  const title = document.createElement("button");
  title.type = "button";
  title.className = "chat-schedules-title-btn";
  title.textContent = opts.title;
  title.title = opts.title;
  title.addEventListener("click", opts.onSelect);
  main.append(title);
  if (opts.note?.text) {
    const note = document.createElement("span");
    note.className = `chat-task-row-note is-${opts.note.tone}`;
    note.textContent = opts.note.text;
    note.title = opts.note.text;
    main.append(note);
  }

  const side = document.createElement("div");
  side.className = "chat-task-row-side";
  if (opts.project) {
    const project = document.createElement("span");
    project.className = "chat-task-row-project";
    project.textContent = opts.project;
    project.title = opts.project;
    side.append(project);
  }
  if (opts.runtime?.id) {
    const agent = document.createElement("span");
    agent.className = "chat-schedules-agent-icon";
    agent.setAttribute("role", "img");
    agent.setAttribute("aria-label", opts.runtime.label);
    setAgentBrandIcon(agent, opts.runtime.id);
    agent.title = opts.runtime.label;
    side.append(agent);
  }
  const when = document.createElement("span");
  when.className = "chat-task-row-when";
  when.textContent = opts.when || "";
  side.append(when);

  const action = document.createElement("span");
  action.className = "chat-task-row-action";
  if (opts.action) action.append(opts.action);

  row.append(icon, main, side, action);
  return row;
}

/** Saved titles are cut short on purpose; show the full first line and let the row trim it. */
export function fullTaskTitle(title: string, prompt: string): string {
  const saved = title.trim();
  const firstLine = prompt.trim().split("\n")[0]?.trim() ?? "";
  if (!saved) return firstLine;
  const stem = saved.replace(/(…|\.{3})$/, "");
  return stem && firstLine.startsWith(stem) ? firstLine : saved;
}
