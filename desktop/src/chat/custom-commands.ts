/**
 * User quick commands from ~/.agent-doctor/custom/commands/*.md.
 *
 * Pure helpers (filtering, slot selection, composer fill) live here so they
 * can be unit tested; DOM wiring is in custom-commands-ui.ts.
 */
import type { MentionRef } from "../ask-resources";

export type CustomCommandSlot = "slash" | "composer" | "sidebar";

export type CustomCommand = {
  id: string;
  title: string;
  description?: string | null;
  icon?: string | null;
  slots: CustomCommandSlot[];
  skill?: string | null;
  order: number;
  body: string;
};

const SLOTS: CustomCommandSlot[] = ["slash", "composer", "sidebar"];

/** Defensive normalization of whatever the backend returned. */
export function normalizeCustomCommands(raw: unknown): CustomCommand[] {
  if (!Array.isArray(raw)) return [];
  const out: CustomCommand[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") continue;
    const row = item as Record<string, unknown>;
    if (typeof row.id !== "string" || !row.id) continue;
    const slots = Array.isArray(row.slots)
      ? row.slots.filter((s): s is CustomCommandSlot => SLOTS.includes(s as CustomCommandSlot))
      : [];
    out.push({
      id: row.id,
      title: typeof row.title === "string" && row.title ? row.title : row.id,
      description: typeof row.description === "string" ? row.description : null,
      icon: typeof row.icon === "string" ? row.icon : null,
      slots: slots.length ? slots : ["slash"],
      skill: typeof row.skill === "string" && row.skill ? row.skill : null,
      order: typeof row.order === "number" ? row.order : 100,
      body: typeof row.body === "string" ? row.body : "",
    });
  }
  return out.sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

export function commandsForSlot(commands: readonly CustomCommand[], slot: CustomCommandSlot): CustomCommand[] {
  return commands.filter((command) => command.slots.includes(slot));
}

/** Slash-slot commands matching the typed /query (id, title or description). */
export function matchSlashCommands(commands: readonly CustomCommand[], query: string): CustomCommand[] {
  const q = query.trim().toLowerCase();
  return commandsForSlot(commands, "slash").filter((command) => {
    if (!q) return true;
    return (
      command.id.toLowerCase().includes(q) ||
      command.title.toLowerCase().includes(q) ||
      (command.description ?? "").toLowerCase().includes(q)
    );
  });
}

/** Text a command puts in the composer: its body, or its title when the body is empty. */
export function commandPromptText(command: CustomCommand): string {
  return command.body.trim() || command.title;
}

/**
 * Insert the command text at the caret (keeping any draft already typed) and
 * focus the composer. Never sends.
 */
export function fillComposerWithCommand(
  prompt: HTMLTextAreaElement,
  command: CustomCommand,
  range?: { start: number; end: number },
): void {
  const text = commandPromptText(command);
  const value = prompt.value;
  let start = range ? range.start : (prompt.selectionStart ?? value.length);
  let end = range ? range.end : (prompt.selectionEnd ?? value.length);
  start = Math.max(0, Math.min(start, value.length));
  end = Math.max(start, Math.min(end, value.length));
  // Swallow one separating space before a removed "/query" token.
  if (range && start > 0 && /\s/.test(value[start - 1] ?? "") && start < value.length && !/^\s/.test(value.slice(end))) {
    start -= 1;
  }
  const before = value.slice(0, start);
  const after = value.slice(end);
  const padBefore = before && !/\s$/.test(before) ? " " : "";
  const padAfter = after && !/^\s/.test(after) ? " " : "";
  const inserted = range ? text : padBefore + text + padAfter;
  prompt.value = before + inserted + after;
  const caret = before.length + inserted.length;
  prompt.focus();
  if (typeof prompt.setSelectionRange === "function") prompt.setSelectionRange(caret, caret);
  prompt.dispatchEvent(new Event("input", { bubbles: true }));
}

/** Find the skill a command references, by id or display name. */
export function skillMentionForCommand(
  command: CustomCommand,
  candidates: readonly MentionRef[],
): MentionRef | null {
  const skill = command.skill?.trim();
  if (!skill) return null;
  const lower = skill.toLowerCase();
  const found = candidates.find(
    (item) => item.kind === "skill" && (item.id.toLowerCase() === lower || item.label.toLowerCase() === lower),
  );
  return found ? { ...found } : { kind: "skill", id: skill, label: skill };
}

/** Render compact quick buttons for one slot; hides the container when empty. */
export function renderSlotButtons(
  container: HTMLElement,
  commands: readonly CustomCommand[],
  slot: "composer" | "sidebar",
  onPick: (command: CustomCommand) => void,
): number {
  const items = commandsForSlot(commands, slot);
  container.replaceChildren();
  container.hidden = items.length === 0;
  for (const command of items) {
    const btn = container.ownerDocument.createElement("button");
    btn.type = "button";
    btn.className = "chat-custom-command-btn";
    btn.dataset.customCommand = command.id;
    if (command.icon) {
      const icon = container.ownerDocument.createElement("span");
      icon.className = "chat-custom-command-icon";
      icon.setAttribute("aria-hidden", "true");
      icon.textContent = command.icon;
      btn.appendChild(icon);
    }
    const label = container.ownerDocument.createElement("span");
    label.className = "chat-custom-command-label";
    label.textContent = command.title;
    btn.appendChild(label);
    btn.title = command.description ? command.title + " — " + command.description : command.title;
    btn.addEventListener("click", (event) => {
      event.preventDefault();
      onPick(command);
    });
    container.appendChild(btn);
  }
  return items.length;
}
