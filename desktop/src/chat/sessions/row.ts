import { t } from "../../i18n";
import { runtimeDisplayName } from "../runtime";
import { sidebarSessionRank } from "../session-sidebar";
import { formatTime } from "../copy-ui";
import { isSchedulePageOpen } from "../overlay-pages";
import { TASK_STATE_ICONS } from "../task-icons";
import { highlightedSessionId, isTaskSession, taskLinkFor } from "../task-link";
import { projectDisplayLabel, TASK_WORKSPACE_NAME } from "../session-workspace";
import { taskState } from "../task-state";
import { backgroundChoiceCount, isChatRunning } from "../live-runs";
import type { ChatSession } from "../types";
import type { SessionsDeps, SessionsSharedState } from "./types";

export type SessionRowCallbacks = {
  renderSessionList: () => void;
  openSessionMenu: (x: number, y: number, session: ChatSession) => void;
  commitSessionRename: (session: ChatSession, input: HTMLInputElement) => void;
  deleteSession: (id: string) => Promise<void>;
};

export function createSessionRowHelpers(
  deps: SessionsDeps,
  state: SessionsSharedState,
  callbacks: SessionRowCallbacks,
) {
  /** Pinned chats first (latest pin on top), then the usual recency rank. */
  function compareSessionsForSidebar(a: ChatSession, b: ChatSession): number {
    const pinA = a.pinnedAt ?? 0;
    const pinB = b.pinnedAt ?? 0;
    if ((pinA > 0) !== (pinB > 0)) return pinA > 0 ? -1 : 1;
    if (pinA > 0 && pinB > 0 && pinA !== pinB) return pinB - pinA;
    return (
      sidebarSessionRank(b.updatedAt, state.surfacedAt.get(b.id) ?? 0) -
      sidebarSessionRank(a.updatedAt, state.surfacedAt.get(a.id) ?? 0)
    );
  }


  function compactAgentSubtitle(session: ChatSession): string {
    const base = runtimeDisplayName(session.runtime);
    const doc = deps.getWorkspaceDoc();
    const bound = session.workspaceName?.trim();
    if (isTaskSession(session) && doc?.workspaces[TASK_WORKSPACE_NAME] && bound && bound !== TASK_WORKSPACE_NAME && doc.workspaces[bound]) {
      return `${projectDisplayLabel(bound, doc)} · ${base}`;
    }
    return base;
  }

  function sessionMetaLine(session: ChatSession, isRunning: boolean, awaitingConfirm: boolean, doneUnseen: boolean): string {
    if (awaitingConfirm) {
      return `${t("chat.sessionAwaitingConfirm")} · ${runtimeDisplayName(session.runtime)}`;
    }
    if (isRunning) {
      return `${t("chat.sessionRunning")} · ${runtimeDisplayName(session.runtime)}`;
    }
    if (doneUnseen) {
      return `${t("chat.sessionDoneUnseen")} · ${runtimeDisplayName(session.runtime)}`;
    }
    return `${runtimeDisplayName(session.runtime)} · ${formatTime(session.updatedAt)}`;
  }

  function createSessionPinIcon(): HTMLElement {
    const pin = document.createElement("span");
    pin.className = "chat-session-pin";
    pin.setAttribute("aria-hidden", "true");
    pin.innerHTML = `<svg width="10" height="10" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M9 3h6l-.7 6.3L17.5 12h-11l3.2-2.7L9 3zm3 9v9" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
    return pin;
  }

  function highlightedId(): string | null {
    return highlightedSessionId(deps.getStore().activeId, isSchedulePageOpen());
  }

  /** The way back from a chat to the task that produced it. */
  function syncTaskLink(): void {
    const button = document.querySelector<HTMLButtonElement>("#chat-task-link");
    if (!button) return;
    const link = taskLinkFor(deps.getStore().activeId);
    button.hidden = !link;
    if (!link) return;
    const label = button.querySelector<HTMLElement>("[data-task-link-label]");
    if (label) label.textContent = link.label;
    const hint = t("chat.taskLinkOpen", { name: link.title });
    button.title = hint;
    button.setAttribute("aria-label", hint);
    button.onclick = () => link.open();
  }


  function syncTaskHighlight(): void {
    syncTaskLink();
    if (!state.getRenamingSessionId()) {
      for (const row of deps.sessionListEl.querySelectorAll<HTMLElement>(".chat-session.is-task")) {
        const session = deps.getStore().sessions.find((item) => item.id === row.dataset.sessionId);
        if (session) refreshSessionRowFace(row, session);
      }
    }
    const id = highlightedId();
    if (id === state.getShownHighlight() || state.getRenamingSessionId()) return;
    state.setShownHighlight(id);
    const onScreen = (rowId: string) =>
      deps.sessionListEl.querySelector<HTMLElement>(`.chat-session[data-session-id="${CSS.escape(rowId)}"]`);
    // A task's chat may sit under "more"; redraw so it gets its own row.
    if (id && !onScreen(id)) {
      callbacks.renderSessionList();
    } else {
      for (const row of deps.sessionListEl.querySelectorAll<HTMLElement>(".chat-session")) {
        row.classList.toggle("is-active", row.dataset.sessionId === id);
      }
    }
    if (id && isSchedulePageOpen()) onScreen(id)?.scrollIntoView({ block: "nearest" });
  }

  /** Same icon as this task's row on the task page. */
  function paintTaskIcon(dot: HTMLElement, session: ChatSession, running: boolean, waiting: boolean): void {
    const link = taskLinkFor(session.id);
    const state = waiting
      ? "waiting"
      : ((link ? link.state : taskState({ session, running, waiting })) ?? "scheduled");
    if (dot.dataset.taskState === state) return;
    dot.dataset.taskState = state;
    dot.setAttribute("role", "img");
    dot.setAttribute("aria-label", t("chat.taskSessionHint"));
    dot.title = t("chat.taskSessionHint");
    dot.innerHTML = TASK_STATE_ICONS[state];
  }

  function renderSessionRow(session: ChatSession, layout: "default" | "compact" = "default"): HTMLElement {
    const isRunning = isChatRunning(session.id);
    const awaitingConfirm =
      isRunning &&
      (session.id === deps.getStore().activeId
        ? deps.getPendingPermissionBatch().length > 0
        : backgroundChoiceCount(session.id) > 0);
    const doneUnseen = !isRunning && deps.getUnseenCompletedSessionIds().has(session.id);
    const renaming = state.getRenamingSessionId() === session.id;
    const row = document.createElement("div");
    row.className = `chat-session${session.id === highlightedId() ? " is-active" : ""}${isTaskSession(session) ? " is-task" : ""}${
      awaitingConfirm ? " is-awaiting-confirm" : isRunning ? " is-running" : ""
    }${doneUnseen ? " is-done-unseen" : ""}${renaming ? " is-renaming" : ""}`;
    row.dataset.sessionId = session.id;

    // The rename input cannot live inside a <button>, so the row drops to a plain block while editing.
    const main = document.createElement(renaming ? "div" : "button");
    if (!renaming) {
      (main as HTMLButtonElement).type = "button";
    }
    main.className = "chat-session-main";

    const titleText = deps.sessionTitle(session);
    let title: HTMLElement;
    if (renaming) {
      const input = document.createElement("input");
      input.type = "text";
      input.className = `chat-session-title chat-session-rename${
        layout === "compact" ? " chat-session-title-inline" : ""
      }`;
      input.value = titleText;
      input.maxLength = 40;
      input.setAttribute("aria-label", t("chat.sessionMenuRename"));
      input.spellcheck = false;
      const stop = (event: Event) => event.stopPropagation();
      input.addEventListener("pointerdown", stop);
      input.addEventListener("mousedown", stop);
      input.addEventListener("click", stop);
      input.addEventListener("dblclick", stop);
      input.addEventListener("contextmenu", stop);
      input.addEventListener("keydown", (event) => {
        event.stopPropagation();
        if (event.key === "Enter") {
          event.preventDefault();
          input.blur();
        } else if (event.key === "Escape") {
          event.preventDefault();
          input.dataset.cancel = "1";
          input.blur();
        }
      });
      input.addEventListener("blur", () => callbacks.commitSessionRename(session, input));
      title = input;
    } else {
      const label = document.createElement("span");
      label.className = "chat-session-title";
      if (session.pinnedAt) {
        label.append(createSessionPinIcon(), document.createTextNode(titleText));
      } else {
        label.textContent = titleText;
      }
      title = label;
    }

    const metaText = sessionMetaLine(session, isRunning, awaitingConfirm, doneUnseen);

    if (layout === "compact") {
      row.classList.add("is-compact");
      const line = document.createElement("span");
      line.className = "chat-session-line";
      const dot = document.createElement("span");
      dot.className = "chat-session-dot";
      if (isTaskSession(session)) paintTaskIcon(dot, session, isRunning, awaitingConfirm);
      else dot.setAttribute("aria-hidden", "true");
      const when = document.createElement("span");
      when.className = "chat-session-when";
      when.textContent = awaitingConfirm || isRunning || doneUnseen ? "" : formatTime(session.updatedAt);
      title.classList.add("chat-session-title-inline");
      line.append(dot, title, when);
      const agent = document.createElement("span");
      agent.className = "chat-session-agent";
      agent.textContent =
        awaitingConfirm || isRunning || doneUnseen
          ? metaText
          : compactAgentSubtitle(session);
      main.append(line, agent);
    } else {
      const meta = document.createElement("span");
      meta.className = "chat-session-meta";
      meta.textContent = metaText;
      main.append(title, meta);
    }
    row.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      event.stopPropagation();
      callbacks.openSessionMenu(event.clientX, event.clientY, session);
    });
    row.addEventListener("keydown", (event) => {
      if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        event.preventDefault();
        const box = row.getBoundingClientRect();
        callbacks.openSessionMenu(box.left + 12, box.bottom, session);
        return;
      }
      if (event.key === "Delete") {
        event.preventDefault();
        void callbacks.deleteSession(session.id);
      }
    });

    row.append(main);
    return row;
  }

  function groupFoldIcon(collapsed: boolean): HTMLElement {
    const wrap = document.createElement("span");
    wrap.className = "chat-session-group-icon";
    wrap.setAttribute("aria-hidden", "true");
    const closed =
      "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z";
    const opened =
      "m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2";
    wrap.innerHTML = `<svg width="16" height="16" viewBox="0 0 24 24" fill="none"><path d="${collapsed ? closed : opened}" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
    return wrap;
  }


  function refreshSessionRowFace(row: HTMLElement, session: ChatSession): void {
    const isRunning = isChatRunning(session.id);
    const awaitingConfirm =
      isRunning &&
      (session.id === deps.getStore().activeId
        ? deps.getPendingPermissionBatch().length > 0
        : backgroundChoiceCount(session.id) > 0);
    const doneUnseen = !isRunning && deps.getUnseenCompletedSessionIds().has(session.id);
    row.classList.toggle("is-active", session.id === highlightedId());
    row.classList.toggle("is-awaiting-confirm", awaitingConfirm);
    row.classList.toggle("is-running", isRunning && !awaitingConfirm);
    row.classList.toggle("is-done-unseen", doneUnseen);
    const dot = row.querySelector<HTMLElement>(".chat-session-dot");
    if (dot && isTaskSession(session)) paintTaskIcon(dot, session, isRunning, awaitingConfirm);
    const metaText = sessionMetaLine(session, isRunning, awaitingConfirm, doneUnseen);
    const meta = row.querySelector(".chat-session-meta");
    if (meta) meta.textContent = metaText;
    const agent = row.querySelector(".chat-session-agent");
    if (agent) {
      agent.textContent =
        awaitingConfirm || isRunning || doneUnseen ? metaText : compactAgentSubtitle(session);
    }
    const when = row.querySelector(".chat-session-when");
    if (when) when.textContent = awaitingConfirm || isRunning || doneUnseen ? "" : formatTime(session.updatedAt);
  }

  /** Move the open mark onto a row that is already on screen. False when the list must be rebuilt. */
  function markSessionOpen(id: string): boolean {
    if (state.getRenamingSessionId()) return false;
    const next = deps.sessionListEl.querySelector<HTMLElement>(
      `.chat-session[data-session-id="${CSS.escape(id)}"]`,
    );
    if (!next) return false;
    const sessions = deps.getStore().sessions;
    for (const row of deps.sessionListEl.querySelectorAll<HTMLElement>(".chat-session")) {
      const session = sessions.find((item) => item.id === row.dataset.sessionId);
      if (session) refreshSessionRowFace(row, session);
    }
    return sessions.some((item) => item.id === id);
  }


  return {
    compareSessionsForSidebar,
    sessionMetaLine,
    createSessionPinIcon,
    highlightedId,
    syncTaskLink,
    syncTaskHighlight,
    paintTaskIcon,
    groupFoldIcon,
    renderSessionRow,
    refreshSessionRowFace,
    markSessionOpen,
  };
}

export type SessionRowHelpers = ReturnType<typeof createSessionRowHelpers>;
