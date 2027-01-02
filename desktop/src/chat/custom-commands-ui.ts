/**
 * Wires user quick commands (~/.agent-doctor/custom/commands/*.md) into the
 * chat: the "/" slash picker, composer and sidebar quick buttons.
 *
 * The slash picker (AskMentionMenuController) is left untouched: custom rows
 * are appended to its list after each render, and a capture-phase key handler
 * moves into them only past the last built-in option, so existing "/",
 * skill and phrase behaviour is unchanged.
 */
import { listCustomCommands } from "../ipc/settings";
import type { AskMentionMenuController, MentionRef } from "../ask-resources";
import { getLocale } from "../i18n";
import {
  fillComposerWithCommand,
  matchSlashCommands,
  normalizeCustomCommands,
  renderSlotButtons,
  skillMentionForCommand,
  type CustomCommand,
} from "./custom-commands";

type Deps = {
  promptEl: HTMLTextAreaElement;
  menuEl: HTMLElement;
  mentionMenu: AskMentionMenuController;
  mentionCandidates: () => MentionRef[];
  upsertMention: (mention: MentionRef) => void;
};

let deps: Deps | null = null;
let commands: CustomCommand[] = [];
let composerHost: HTMLElement | null = null;
let sidebarHost: HTMLElement | null = null;
let slashMatches: CustomCommand[] = [];
let slashCursor: number | null = null;
let reloadTimer = 0;
let inflight: Promise<void> | null = null;

async function fetchCommands(): Promise<CustomCommand[]> {
  try {
    return normalizeCustomCommands(await listCustomCommands());
  } catch {
    return [];
  }
}

function pick(command: CustomCommand, range?: { start: number; end: number }): void {
  if (!deps) return;
  fillComposerWithCommand(deps.promptEl, command, range);
  const mention = skillMentionForCommand(command, deps.mentionCandidates());
  if (mention) deps.upsertMention(mention);
}

function ensureHosts(): void {
  if (!composerHost) {
    const box = document.querySelector<HTMLElement>(".chat-composer-box");
    if (box?.parentElement) {
      composerHost = document.createElement("div");
      composerHost.id = "chat-custom-commands-composer";
      composerHost.className = "chat-custom-commands is-composer";
      composerHost.hidden = true;
      box.parentElement.insertBefore(composerHost, box);
    }
  }
  if (!sidebarHost) {
    const foot = document.querySelector<HTMLElement>(".chat-side .chat-side-foot");
    if (foot?.parentElement) {
      sidebarHost = document.createElement("div");
      sidebarHost.id = "chat-custom-commands-sidebar";
      sidebarHost.className = "chat-custom-commands is-sidebar";
      sidebarHost.hidden = true;
      foot.parentElement.insertBefore(sidebarHost, foot);
    }
  }
}

function paintSlots(): void {
  ensureHosts();
  if (composerHost) renderSlotButtons(composerHost, commands, "composer", (command) => pick(command));
  if (sidebarHost) renderSlotButtons(sidebarHost, commands, "sidebar", (command) => pick(command));
}

export function reloadCustomCommands(): Promise<void> {
  if (inflight) return inflight;
  inflight = fetchCommands()
    .then((next) => {
      const changed = JSON.stringify(next) !== JSON.stringify(commands);
      commands = next;
      if (changed) {
        paintSlots();
        if (deps && deps.mentionMenu.isSlashMenuOpen()) decorateSlashMenu();
      } else {
        paintSlots();
      }
    })
    .finally(() => {
      inflight = null;
    });
  return inflight;
}

function scheduleReload(delay = 120): void {
  window.clearTimeout(reloadTimer);
  reloadTimer = window.setTimeout(() => void reloadCustomCommands(), delay);
}

function slashQuery(): string | null {
  if (!deps || !deps.mentionMenu.isSlashMenuOpen()) return null;
  const query = deps.mentionMenu.mentionQuery;
  if (!query || query.trigger !== "slash") return null;
  return query.q;
}

function setSlashActive(): void {
  if (!deps) return;
  const rows = [...deps.menuEl.querySelectorAll<HTMLElement>("[data-custom-command-row]")];
  rows.forEach((row, index) => row.classList.toggle("is-active", index === slashCursor));
  if (slashCursor != null) {
    deps.menuEl
      .querySelectorAll<HTMLElement>(".chat-mention-option.is-active")
      .forEach((el) => el.classList.remove("is-active"));
    rows[slashCursor]?.scrollIntoView({ block: "nearest" });
  }
}

function decorateSlashMenu(): void {
  if (!deps) return;
  deps.menuEl.querySelectorAll("[data-custom-command-group]").forEach((el) => el.remove());
  const q = slashQuery();
  slashMatches = q == null ? [] : matchSlashCommands(commands, q);
  if (!slashMatches.length) {
    slashCursor = null;
    return;
  }
  const builtinCount = deps.mentionMenu.filteredMentionOptions().length;
  if (slashCursor != null && slashCursor >= slashMatches.length) slashCursor = slashMatches.length - 1;
  if (builtinCount === 0 && slashCursor == null) slashCursor = 0;

  const group = document.createElement("div");
  group.className = "chat-slash-custom";
  group.dataset.customCommandGroup = "1";
  group.setAttribute("role", "group");
  const heading = document.createElement("div");
  heading.className = "chat-slash-group-title";
  heading.textContent = getLocale() === "en" ? "Custom commands" : "自定义命令";
  group.appendChild(heading);
  slashMatches.forEach((command, index) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-mention-option chat-slash-custom-option";
    btn.dataset.customCommandRow = command.id;
    btn.setAttribute("role", "option");
    const title = document.createElement("strong");
    title.textContent = (command.icon ? command.icon + " " : "") + command.title;
    const sub = document.createElement("span");
    sub.textContent = command.description ? "/" + command.id + " · " + command.description : "/" + command.id;
    btn.append(title, sub);
    btn.addEventListener("mousedown", (event) => {
      event.preventDefault();
      applySlashCommand(index);
    });
    group.appendChild(btn);
  });
  const list = deps.menuEl.querySelector<HTMLElement>(".chat-slash-list");
  (list ?? deps.menuEl).appendChild(group);
  setSlashActive();
}

function applySlashCommand(index: number): void {
  if (!deps) return;
  const command = slashMatches[index];
  const query = deps.mentionMenu.mentionQuery;
  if (!command || !query) return;
  const range = { start: query.start, end: query.end };
  deps.mentionMenu.hideMentionMenu();
  slashCursor = null;
  pick(command, range);
}

function onKeydown(event: KeyboardEvent): void {
  if (!deps || event.isComposing || slashQuery() == null || !slashMatches.length) return;
  const builtinCount = deps.mentionMenu.filteredMentionOptions().length;
  const key = event.key;
  if (slashCursor == null) {
    const atLast = builtinCount === 0 || deps.mentionMenu.mentionMenuIndex >= builtinCount - 1;
    if (key === "ArrowDown" && atLast) slashCursor = 0;

    else return;
    event.preventDefault();
    event.stopImmediatePropagation();
    setSlashActive();
    return;
  }
  if (key === "ArrowDown") {
    slashCursor = slashCursor + 1 < slashMatches.length ? slashCursor + 1 : null;
    if (slashCursor == null) deps.mentionMenu.mentionMenuIndex = 0;
  } else if (key === "ArrowUp") {
    if (slashCursor > 0) slashCursor -= 1;
    else {
      slashCursor = null;
      deps.mentionMenu.mentionMenuIndex = Math.max(builtinCount - 1, 0);
    }
  } else if ((key === "Enter" && !event.shiftKey) || key === "Tab") {
    event.preventDefault();
    event.stopImmediatePropagation();
    applySlashCommand(slashCursor);
    return;
  } else if (key === "Escape") {
    slashCursor = null;
    return;
  } else {
    if (key.length === 1 || key === "Backspace" || key === "Delete") slashCursor = null;
    return;
  }
  event.preventDefault();
  event.stopImmediatePropagation();
  deps.mentionMenu.renderMentionMenu();
}

export function bindCustomCommands(next: Deps): void {
  deps = next;
  const menu = next.mentionMenu;
  const originalRender = menu.renderMentionMenu.bind(menu);
  menu.renderMentionMenu = () => {
    originalRender();
    decorateSlashMenu();
  };
  next.promptEl.addEventListener("keydown", onKeydown, true);
  next.promptEl.addEventListener("input", () => {
    if (slashCursor != null && slashQuery() == null) slashCursor = null;
  });

  window.addEventListener("focus", () => scheduleReload());
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") scheduleReload();
  });
  // Reload when an agent turn finishes, so a command the agent just wrote shows up.
  const box = document.querySelector<HTMLElement>(".chat-composer-box");
  if (box && typeof MutationObserver !== "undefined") {
    let wasRunning = box.classList.contains("is-running");
    new MutationObserver(() => {
      const running = box.classList.contains("is-running");
      if (wasRunning && !running) scheduleReload(300);
      wasRunning = running;
    }).observe(box, { attributes: true, attributeFilter: ["class"] });
  }
  void reloadCustomCommands();
}
