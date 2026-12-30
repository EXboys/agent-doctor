import type { AskRuntime, WorkspaceDoc } from "../ask-resources";
import { setAgentBrandIcon } from "../agent-brand";
import { t } from "../i18n";
import { listInstalledAskAgents, setLinkedAgentPlace } from "../ipc";
import { isAskRuntime, runtimeDisplayName } from "./runtime";
import { createEmptySession, noteSessionDropped } from "./store";
import {
  clearSessionDraft,
  readSessionDraft,
  writeSessionDraft,
  type SessionDraftMention,
} from "./session-drafts";
import {
  defaultWorkspaceName,
  listProjectGroupsForSidebar,
  projectDisplayLabel,
  sessionWorkspaceName,
} from "./session-workspace";
import { attachProjectReorderPointer, consumeProjectDragClick } from "./project-drag";
import {
  orderedProjectNames,
  reorderProjectKeys,
  saveProjectOrder,
} from "./project-order";
import {
  SESSIONS_MORE_STEP,
  SESSIONS_PREVIEW_COUNT,
  shouldUseProjectSidebar,
  sidebarGroupKey,
  sessionListFooter,
  sidebarSessionRank,
  visibleSessionsForGroup,
} from "./session-sidebar";
import { askDeleteChat } from "./confirm-dialog";
import { loadCollapsedProjects, saveCollapsedProjects } from "./project-collapse";
import { captureReadingAnchor, forgetReadingAnchor, saveReadingAnchor } from "./reading-position";
import { formatTime } from "./copy-ui";
import { isSchedulePageOpen, leaveChatOverlayPages } from "./overlay-pages";
import { TASK_STATE_ICONS } from "./task-icons";
import { highlightedSessionId, isTaskSession, TASK_LINK_EVENT, taskLinkFor } from "./task-link";
import { taskState } from "./task-state";
import { syncSubagentNames } from "./resources-page";
import { closeChatSettings } from "./settings-page";
import { backgroundChoiceCount, isChatRunning, runningCount } from "./live-runs";
import {
  COMPACT_KEEP_TURNS,
  type ChatAttachment,
  type ChatSession,
  type PendingPermission,
  type SessionStore,
} from "./types";

export type SessionsDeps = {
  sessionListEl: HTMLElement;
  /** Sidebar footer entry: the Claude Code transcript importer. */
  renderImportEntry?: (listEl: HTMLElement) => void;
  titleEl: HTMLElement;
  promptEl: HTMLTextAreaElement;
  logEl: HTMLElement;
  getStore: () => SessionStore;
  setStore: (store: SessionStore) => void;
  getBusy: () => boolean;
  getRunningChatSessionId: () => string | null;
  getPendingPermissionBatch: () => PendingPermission[];
  getUnseenCompletedSessionIds: () => Set<string>;
  getCurrentRuntime: () => AskRuntime;
  selectedRuntime: () => AskRuntime;
  sessionTitle: (session: ChatSession) => string;
  activeSession: () => ChatSession;
  saveStore: () => void;
  setCurrentRuntime: (runtime: AskRuntime, opts?: { syncSession?: boolean }) => void;
  /** The chat on screen changed. Start its assistant if the folder is known. */
  noteChatShown?: (session: ChatSession) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  syncComposerUi: () => void;
  updateContextMeter: () => void;
  closeContextPopover: () => void;
  hideDecisionDock: () => void;
  flushPendingTextSync: () => void;
  scheduleStorePersist: (delayMs?: number) => void;
  updateAssistantMessage: (id: string, content: string, opts?: { persist?: boolean }) => void;
  setAssistantMarkdown: (bubble: HTMLElement, markdown: string) => void;
  syncAssistantCopyButton: (bubble: HTMLElement) => void;
  appendBubble: (
    kind: "assistant" | "user" | "meta" | "permission",
    text: string,
    opts?: { id?: string; persist?: boolean },
  ) => HTMLElement;
  pushActivity: (phase: string, message: string) => void;
  schedulePaintLivePermissionBatch: () => void;
  renderActiveMessages: () => void;
  ensureSessionBody?: (id: string) => Promise<void>;
  renderPendingAttachments: () => void;
  isViewingRunningSession: () => boolean;
  getAssistantBubble: () => HTMLElement | null;
  setAssistantBubble: (el: HTMLElement | null) => void;
  getAssistantMessageId: () => string | null;
  setAssistantMessageId: (id: string | null) => void;
  getAssistantRaw: () => string;
  setAssistantRaw: (raw: string) => void;
  getPendingText: () => string;
  setPendingText: (text: string) => void;
  getTurnHadAssistantText: () => boolean;
  setTurnHadAssistantText: (v: boolean) => void;
  getActivityEl: () => HTMLElement | null;
  setActivityEl: (el: HTMLElement | null) => void;
  getLifecycleActivityEl: () => HTMLElement | null;
  setLifecycleActivityEl: (el: HTMLElement | null) => void;
  getToolGroupEl: () => HTMLDetailsElement | null;
  setToolGroupEl: (el: HTMLDetailsElement | null) => void;
  getPendingAttachments: () => ChatAttachment[];
  setPendingAttachments: (items: ChatAttachment[]) => void;
  autoResizePrompt?: () => void;
  getMentions?: () => SessionDraftMention[];
  setMentions?: (items: SessionDraftMention[]) => void;
  touchSession: (session: ChatSession) => void;
  isComposerLocked: () => boolean;
  getWorkspaceDoc: () => WorkspaceDoc | null;
  syncSessionWorkspaceUi: () => void;
  captureRunningView: () => void;
  restoreRunningView: () => void;
  addProject: () => void;
  removeProject: (name: string) => void;
  renameProject: (name: string, title: string) => void;
  syncAskChrome: (hasProjects: boolean) => void;
};

export type SessionsApi = ReturnType<typeof createSessionsController>;

export function createSessionsController(deps: SessionsDeps) {
  /** Whole project folder collapsed (Cursor-style). */
  const collapsedProjects = loadCollapsedProjects();
  const persistCollapsed = () => saveCollapsedProjects(collapsedProjects);
  /** How many chats each project currently shows. Missing means the preview. */
  const expandedSessionLists = new Map<string, number>();
  /** Chats opened from the island, so they sit at the top until a newer update. */
  const surfacedAt = new Map<string, number>();
  /** Sidebar row currently showing its rename input. */
  let renamingSessionId: string | null = null;

  /** Pinned chats first (latest pin on top), then the usual recency rank. */
  function compareSessionsForSidebar(a: ChatSession, b: ChatSession): number {
    const pinA = a.pinnedAt ?? 0;
    const pinB = b.pinnedAt ?? 0;
    if ((pinA > 0) !== (pinB > 0)) return pinA > 0 ? -1 : 1;
    if (pinA > 0 && pinB > 0 && pinA !== pinB) return pinB - pinA;
    return (
      sidebarSessionRank(b.updatedAt, surfacedAt.get(b.id) ?? 0) -
      sidebarSessionRank(a.updatedAt, surfacedAt.get(a.id) ?? 0)
    );
  }

  function commitProjectReorder(
    from: string,
    to: string,
    position: "before" | "after" = "before",
  ): void {
    const doc = deps.getWorkspaceDoc();
    if (!doc) return;
    const order = orderedProjectNames(doc);
    saveProjectOrder(reorderProjectKeys(order, from, to, position));
    renderSessionList();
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

  let shownHighlight: string | null = null;

  function syncTaskHighlight(): void {
    syncTaskLink();
    if (!renamingSessionId) {
      for (const row of deps.sessionListEl.querySelectorAll<HTMLElement>(".chat-session.is-task")) {
        const session = deps.getStore().sessions.find((item) => item.id === row.dataset.sessionId);
        if (session) refreshSessionRowFace(row, session);
      }
    }
    const id = highlightedId();
    if (id === shownHighlight || renamingSessionId) return;
    shownHighlight = id;
    const onScreen = (rowId: string) =>
      deps.sessionListEl.querySelector<HTMLElement>(`.chat-session[data-session-id="${CSS.escape(rowId)}"]`);
    // A task's chat may sit under "more"; redraw so it gets its own row.
    if (id && !onScreen(id)) {
      renderSessionList();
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
    const renaming = renamingSessionId === session.id;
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
      input.addEventListener("blur", () => commitSessionRename(session, input));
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
          : runtimeDisplayName(session.runtime);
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
      openSessionMenu(event.clientX, event.clientY, session);
    });
    row.addEventListener("keydown", (event) => {
      if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        event.preventDefault();
        const box = row.getBoundingClientRect();
        openSessionMenu(box.left + 12, box.bottom, session);
        return;
      }
      if (event.key === "Delete") {
        event.preventDefault();
        void deleteSession(session.id);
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

  let projectMenu: HTMLElement | null = null;
  /** Bumped whenever a menu closes, so a slow install scan cannot open late. */
  let agentPickToken = 0;
  let installedAgentsCache: { at: number; agents: InstalledAgent[] } | null = null;

  type InstalledAgent = { id: AskRuntime; label: string };
  type MenuAnchor = HTMLElement | { x: number; y: number };

  function closeProjectMenu(): void {
    projectMenu?.remove();
    projectMenu = null;
    agentPickToken += 1;
  }

  // Focus precedes every click, and each scan stats every PATH directory per
  // runtime (hundreds of stats — slow under Windows Defender). A minute-old
  // list stays warm: a menu miss falls through to the same lookup anyway.
  const INSTALLED_AGENTS_SCAN_TTL_MS = 60_000;
  window.addEventListener("focus", () => {
    if (
      installedAgentsCache &&
      Date.now() - installedAgentsCache.at < INSTALLED_AGENTS_SCAN_TTL_MS
    ) {
      return;
    }
    void refreshInstalledAgents();
  });
  void refreshInstalledAgents();

  function beginProjectRename(label: HTMLElement, name: string): void {
    if (label.querySelector("input")) return;
    const current = projectDisplayLabel(name, deps.getWorkspaceDoc());
    const input = document.createElement("input");
    input.type = "text";
    input.className = "chat-session-group-rename";
    input.value = current;
    input.maxLength = 40;
    input.setAttribute("aria-label", t("chat.projectMenuRename"));
    input.spellcheck = false;
    const stop = (event: Event) => event.stopPropagation();
    input.addEventListener("pointerdown", stop);
    input.addEventListener("mousedown", stop);
    input.addEventListener("click", stop);
    input.addEventListener("dblclick", stop);
    input.addEventListener("contextmenu", (event) => {
      event.stopPropagation();
    });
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
    let finished = false;
    input.addEventListener("blur", () => {
      if (finished) return;
      finished = true;
      if (input.dataset.cancel === "1") {
        renderSessionList();
        return;
      }
      const next = input.value.trim().replace(/\s+/g, " ");
      if ([...next].length > 40) {
        deps.setStatus(t("chat.projectRenameTooLong"), "warn");
        renderSessionList();
        return;
      }
      if (next === current) {
        renderSessionList();
        return;
      }
      deps.renameProject(name, next === name ? "" : next);
    });
    label.replaceChildren(input);
    input.focus();
    input.select();
    // select() scrolls a long folder name to the end, so the start disappears.
    input.scrollLeft = 0;
  }

  function openProjectMenu(x: number, y: number, name: string, sessions: ChatSession[]): void {
    closeProjectMenu();
    const menu = document.createElement("div");
    menu.className = "chat-project-menu";
    menu.setAttribute("role", "menu");

    const addItem = (label: string, onPick: () => void) => {
      const item = document.createElement("button");
      item.type = "button";
      item.className = "chat-project-menu-item";
      item.setAttribute("role", "menuitem");
      item.textContent = label;
      item.addEventListener("click", (event) => {
        event.stopPropagation();
        closeProjectMenu();
        onPick();
      });
      menu.append(item);
    };

    addItem(t("chat.projectMenuNew"), () => {
      void beginNewSessionInProject(name, { x, y });
    });
    addItem(t("chat.projectMenuRename"), () => {
      const label = deps.sessionListEl.querySelector(
        `.chat-session-group[data-project-name="${CSS.escape(name)}"] .chat-session-group-label`,
      );
      if (label instanceof HTMLElement) beginProjectRename(label, name);
    });
    const remote = Boolean(deps.getWorkspaceDoc()?.workspaces[name]?.hostId?.trim());
    if (remote) {
      const place = deps.getWorkspaceDoc()?.workspaces[name]?.agentPlace === "remote" ? "remote" : "local";
      addItem(place === "remote" ? t("chat.projectMenuUseHere") : t("chat.projectMenuUseThere"), () => {
        if (sessions.some((session) => isChatRunning(session.id))) {
          deps.setStatus(t("chat.projectAgentPlaceBusy"), "warn");
          return;
        }
        const next = place === "remote" ? "local" : "remote";
        void setLinkedAgentPlace({ workspaceKey: name, place: next })
          .then(() => {
            const doc = deps.getWorkspaceDoc();
            if (doc?.workspaces[name]) doc.workspaces[name]!.agentPlace = next;
            renderSessionList();
            deps.syncSessionWorkspaceUi();
            deps.setStatus(
              next === "remote" ? t("chat.projectAgentPlaceThere") : t("chat.projectAgentPlaceHere"),
              "ok",
            );
          })
          .catch(() => {
            deps.setStatus(t("chat.projectAgentPlaceFailed"), "error");
          });
      });
    }
    addItem(t("chat.projectMenuRemove"), () => {
      if (sessions.some((session) => isChatRunning(session.id))) {
        deps.setStatus(t("chat.removeProjectBusy"), "warn");
        return;
      }
      const shown = projectDisplayLabel(name, deps.getWorkspaceDoc());
      if (!window.confirm(t("chat.removeProjectConfirm", { name: shown }))) return;
      deps.removeProject(name);
    });

    document.body.append(menu);
    const rect = menu.getBoundingClientRect();
    const left = Math.min(x, window.innerWidth - rect.width - 8);
    const top = Math.min(y, window.innerHeight - rect.height - 8);
    menu.style.left = `${Math.max(8, left)}px`;
    menu.style.top = `${Math.max(8, top)}px`;
    projectMenu = menu;
  }

  function openSessionMenu(x: number, y: number, session: ChatSession): void {
    closeProjectMenu();
    const menu = document.createElement("div");
    menu.className = "chat-project-menu";
    menu.setAttribute("role", "menu");

    const addItem = (label: string, onPick: () => void) => {
      const item = document.createElement("button");
      item.type = "button";
      item.className = "chat-project-menu-item";
      item.setAttribute("role", "menuitem");
      item.textContent = label;
      item.addEventListener("click", (event) => {
        event.stopPropagation();
        closeProjectMenu();
        onPick();
      });
      menu.append(item);
    };

    addItem(session.pinnedAt ? t("chat.sessionMenuUnpin") : t("chat.sessionMenuPin"), () => {
      toggleSessionPin(session);
    });
    addItem(t("chat.sessionMenuRename"), () => {
      beginSessionRename(session.id);
    });
    addItem(session.archivedAt ? t("chat.archiveRestore") : t("chat.sessionMenuArchive"), () => {
      if (session.archivedAt) restoreSession(session.id);
      else archiveSession(session.id);
    });
    addItem(t("chat.deleteSession"), () => {
      void deleteSession(session.id);
    });

    document.body.append(menu);
    const rect = menu.getBoundingClientRect();
    const left = Math.min(x, window.innerWidth - rect.width - 8);
    const top = Math.min(y, window.innerHeight - rect.height - 8);
    menu.style.left = `${Math.max(8, left)}px`;
    menu.style.top = `${Math.max(8, top)}px`;
    projectMenu = menu;
  }

  function toggleSessionPin(session: ChatSession): void {
    session.pinnedAt = session.pinnedAt ? null : Date.now();
    deps.saveStore();
    renderSessionList();
    deps.setStatus(session.pinnedAt ? t("chat.sessionPinned") : t("chat.sessionUnpinned"), "muted");
  }

  function beginSessionRename(id: string): void {
    closeProjectMenu();
    renamingSessionId = id;
    renderSessionList();
    const input = deps.sessionListEl.querySelector<HTMLInputElement>(
      `.chat-session[data-session-id="${CSS.escape(id)}"] .chat-session-rename`,
    );
    if (!input) {
      renamingSessionId = null;
      return;
    }
    input.focus();
    input.select();
    // select() scrolls a long name to the end, so the start disappears.
    input.scrollLeft = 0;
  }

  function commitSessionRename(session: ChatSession, input: HTMLInputElement): void {
    if (renamingSessionId !== session.id) return;
    renamingSessionId = null;
    const next = input.value.trim().replace(/\s+/g, " ");
    if (input.dataset.cancel !== "1" && next && next !== deps.sessionTitle(session)) {
      if ([...next].length > 40) {
        deps.setStatus(t("chat.projectRenameTooLong"), "warn");
      } else {
        session.title = next;
        deps.saveStore();
        deps.setStatus(t("chat.sessionRenameDone", { name: next }), "ok");
      }
    }
    renderSessionList();
    if (session.id === deps.getStore().activeId) {
      deps.titleEl.textContent = deps.sessionTitle(deps.activeSession());
    }
  }

  document.addEventListener("pointerdown", (event) => {
    if (!projectMenu) return;
    const target = event.target;
    if (!(target instanceof Node) || projectMenu.contains(target)) return;
    if (
      projectMenu.dataset.kind === "agent-pick" &&
      target instanceof Element &&
      target.closest(".chat-session-group-new")
    ) {
      return;
    }
    closeProjectMenu();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeProjectMenu();
  });

  function renderEmptyProjects(): HTMLElement {
    const card = document.createElement("div");
    card.className = "chat-empty-projects";
    const title = document.createElement("p");
    title.className = "chat-empty-projects-title";
    title.textContent = t("chat.emptyProjectsTitle");
    const hint = document.createElement("p");
    hint.className = "chat-empty-projects-hint";
    hint.textContent = t("chat.emptyProjectsHint");
    const button = document.createElement("button");
    button.type = "button";
    button.className = "chat-empty-projects-action";
    button.textContent = t("chat.emptyProjectsAction");
    button.addEventListener("click", () => deps.addProject());
    card.append(title, hint, button);
    return card;
  }

  let projectRowFoldKey = "";
  let projectRowFoldAt = 0;

  /**
   * Folding a project forgets how far its chat list was opened.
   * The head stays put (double-click rename); only the rows go back to the preview.
   */
  function trimGroupToPreview(key: string, block: HTMLElement): void {
    expandedSessionLists.delete(key);
    const list = block.querySelector<HTMLElement>(".chat-session-group-list");
    if (!list) return;
    const rows = [...list.children].filter(
      (el): el is HTMLElement => el instanceof HTMLElement && el.classList.contains("chat-session"),
    );
    const hadHidden = [...list.querySelectorAll("button")].some(
      (button) => button.textContent === t("chat.sessionShowMore"),
    );
    for (const row of rows.slice(SESSIONS_PREVIEW_COUNT)) row.remove();
    list.querySelector(".chat-session-group-more-row")?.remove();
    if (!hadHidden && rows.length <= SESSIONS_PREVIEW_COUNT) return;
    const row = document.createElement("div");
    row.className = "chat-session-group-more-row";
    const more = document.createElement("button");
    more.type = "button";
    more.className = "chat-session-group-more";
    more.textContent = t("chat.sessionShowMore");
    more.addEventListener("click", () => {
      expandedSessionLists.set(key, SESSIONS_PREVIEW_COUNT + SESSIONS_MORE_STEP);
      renderSessionList();
    });
    row.append(more);
    list.append(row);
  }

  function toggleProjectCollapsed(key: string): void {
    const collapsed = !collapsedProjects.has(key);
    if (collapsed) collapsedProjects.add(key);
    else collapsedProjects.delete(key);
    persistCollapsed();
    const block = deps.sessionListEl.querySelector<HTMLElement>(
      `.chat-session-group[data-group-key="${CSS.escape(key)}"]`,
    );
    if (!block) {
      expandedSessionLists.delete(key);
      renderSessionList();
      return;
    }
    // Opening a project always starts at the 3-row preview, even after「展开」.
    if (collapsed) {
      if (expandedSessionLists.has(key)) trimGroupToPreview(key, block);
    } else {
      trimGroupToPreview(key, block);
    }
    block.classList.toggle("is-collapsed", collapsed);
    const fold = block.querySelector<HTMLButtonElement>(".chat-session-group-fold");
    if (!fold) return;
    fold.setAttribute("aria-expanded", collapsed ? "false" : "true");
    fold.title = collapsed ? t("chat.sessionGroupExpand") : t("chat.sessionGroupFold");
    fold.replaceChildren(groupFoldIcon(collapsed));
  }

  /** One click on the project row folds it. A second click right away renames it. */
  function onProjectRowActivate(key: string, rename: (() => void) | null): void {
    const now = Date.now();
    if (rename && projectRowFoldKey === key && now - projectRowFoldAt < 400) {
      projectRowFoldAt = 0;
      projectRowFoldKey = "";
      toggleProjectCollapsed(key);
      rename();
      return;
    }
    projectRowFoldAt = now;
    projectRowFoldKey = key;
    toggleProjectCollapsed(key);
  }

  function renderSessionList(): void {
    shownHighlight = highlightedId();
    syncTaskLink();
    deps.sessionListEl.replaceChildren();
    deps.renderImportEntry?.(deps.sessionListEl);
    const doc = deps.getWorkspaceDoc();
    const sessions = listedSessions();
    const workspaceCount = doc ? Object.keys(doc.workspaces).length : 0;
    deps.syncAskChrome(workspaceCount > 0 || doc == null);
    const groups = listProjectGroupsForSidebar(sessions, doc, t("chat.sessionGroupOther"));
    if (doc && workspaceCount === 0) {
      deps.sessionListEl.appendChild(renderEmptyProjects());
      for (const session of [...sessions].sort(compareSessionsForSidebar)) {
        if (
          !session.messages.some((message) => message.role === "user" || message.role === "assistant") &&
          (session.messageCount ?? 0) === 0
        ) {
          continue;
        }
        deps.sessionListEl.appendChild(renderSessionRow(session));
      }
      return;
    }
    if (!shouldUseProjectSidebar(workspaceCount)) {
      for (const session of [...listedSessions()].sort(compareSessionsForSidebar)) {
        deps.sessionListEl.appendChild(renderSessionRow(session));
      }
      return;
    }

    for (const group of groups) {
      group.sessions.sort(compareSessionsForSidebar);
      const key = sidebarGroupKey(group.name);
      const projectCollapsed = collapsedProjects.has(key);
      const block = document.createElement("section");
      block.className = `chat-session-group${projectCollapsed ? " is-collapsed" : ""}`;
      block.dataset.groupKey = key;
      if (group.name) {
        block.dataset.projectName = group.name;
      }

      const head = document.createElement("div");
      head.className = "chat-session-group-head";

      const fold = document.createElement("button");
      fold.type = "button";
      fold.className = "chat-session-group-fold";
      fold.setAttribute("aria-expanded", projectCollapsed ? "false" : "true");
      fold.title = projectCollapsed ? t("chat.sessionGroupExpand") : t("chat.sessionGroupFold");
      fold.append(groupFoldIcon(projectCollapsed));
      fold.addEventListener("click", (event) => {
        event.stopPropagation();
        if (consumeProjectDragClick()) return;
        projectRowFoldAt = 0;
        projectRowFoldKey = "";
        toggleProjectCollapsed(key);
      });

      const label = document.createElement("span");
      label.className = "chat-session-group-label";
      label.textContent = group.label;
      if (group.name) {
        label.title = t("chat.projectRenameHint");
        const projectName = group.name;
        label.addEventListener("dblclick", (event) => {
          event.preventDefault();
          event.stopPropagation();
          projectRowFoldAt = 0;
          projectRowFoldKey = "";
          beginProjectRename(label, projectName);
        });
      }

      head.append(fold, label);

      const hostLabel = group.name ? doc?.workspaces[group.name]?.hostLabel?.trim() : "";
      const hostId = group.name ? doc?.workspaces[group.name]?.hostId?.trim() : "";
      if (hostLabel || hostId) {
        const badge = document.createElement("span");
        badge.className = "chat-host-badge";
        const place =
          group.name && doc?.workspaces[group.name]?.agentPlace === "remote"
            ? t("remote.agentThereBadge")
            : t("remote.agentHereBadge");
        const host = hostLabel || hostId || t("remote.hostBadgeOffline");
        badge.textContent = `${host} · ${place}`;
        badge.title = `${host} · ${place}`;
        head.append(badge);
      }

      if (group.name) {
        const projectName = group.name;
        head.addEventListener("contextmenu", (event) => {
          event.preventDefault();
          event.stopPropagation();
          openProjectMenu(event.clientX, event.clientY, projectName, group.sessions);
        });
        attachProjectReorderPointer(
          deps.sessionListEl,
          head,
          projectName,
          commitProjectReorder,
          () => onProjectRowActivate(key, () => beginProjectRename(label, projectName)),
        );

        const add = document.createElement("button");
        add.type = "button";
        add.className = "chat-session-group-new";
        add.title = t("chat.newSessionInProject");
        add.setAttribute("aria-label", t("chat.newSessionInProject"));
        add.innerHTML = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/></svg>`;
        add.setAttribute("aria-haspopup", "menu");
        add.addEventListener("click", (event) => {
          event.stopPropagation();
          void beginNewSessionInProject(projectName, add);
        });
        head.append(add);
      } else {
        head.addEventListener("click", (event) => {
          const target = event.target;
          if (target instanceof Element && target.closest("button")) return;
          onProjectRowActivate(key, null);
        });
      }

      block.append(head);

      {
        const shown = expandedSessionLists.get(key) ?? SESSIONS_PREVIEW_COUNT;
        const preview = visibleSessionsForGroup(group.sessions, shown).visible;
        // The highlighted chat always has a row, even when it sits under "more".
        const focused = group.sessions.find((session) => session.id === highlightedId());
        const visible = focused && !preview.includes(focused) ? [...preview, focused] : preview;
        const list = document.createElement("div");
        list.className = "chat-session-group-list";
        list.setAttribute("role", "list");
        for (const session of visible) {
          list.appendChild(renderSessionRow(session, "compact"));
        }
        const footer = sessionListFooter(group.sessions.length, shown);
        if (footer !== "none") {
          const row = document.createElement("div");
          row.className = "chat-session-group-more-row";
          if (footer === "more" || footer === "both") {
            const more = document.createElement("button");
            more.type = "button";
            more.className = "chat-session-group-more";
            more.textContent = t("chat.sessionShowMore");
            more.addEventListener("click", () => {
              expandedSessionLists.set(key, shown + SESSIONS_MORE_STEP);
              renderSessionList();
            });
            row.append(more);
          }
          if (footer === "less" || footer === "both") {
            const less = document.createElement("button");
            less.type = "button";
            less.className = "chat-session-group-more";
            less.textContent = t("chat.sessionShowLess");
            less.addEventListener("click", () => {
              expandedSessionLists.delete(key);
              renderSessionList();
            });
            row.append(less);
          }
          list.append(row);
        }
        block.append(list);
      }

      deps.sessionListEl.appendChild(block);
    }
  }

  /**
   * Show this chat at the top of its project without changing its last-activity time.
   * Same temporary pin the island uses, so a session hidden under「更多」becomes visible.
   */
  function bringSessionToFront(id: string): void {
    const sessions = deps.getStore().sessions;
    const index = sessions.findIndex((session) => session.id === id);
    if (index < 0) return;
    const session = sessions[index]!;
    surfacedAt.set(id, Date.now());
    collapsedProjects.delete(
      sidebarGroupKey(sessionWorkspaceName(session, deps.getWorkspaceDoc())),
    );
    persistCollapsed();
    if (index > 0) {
      sessions.splice(index, 1);
      sessions.unshift(session);
      // Reorder only moves memory; the debounced save lands right after the
      // switch's own one, and `beforeunload` flushes both.
      deps.scheduleStorePersist();
    }
    renderSessionList();
    deps.sessionListEl
      .querySelector<HTMLElement>(`.chat-session[data-session-id="${CSS.escape(id)}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }

  function detachLiveDom(): void {
    deps.flushPendingTextSync();
    if (deps.getAssistantMessageId() && deps.getAssistantRaw()) {
      deps.updateAssistantMessage(deps.getAssistantMessageId()!, deps.getAssistantRaw(), { persist: false });
      deps.scheduleStorePersist();
    }
    deps.setAssistantBubble(null);
    deps.setActivityEl(null);
    deps.setLifecycleActivityEl(null);
    deps.setToolGroupEl(null);
    deps.hideDecisionDock();
  }

  function reattachLiveUi(): void {
    if (!deps.isViewingRunningSession()) return;
    if (deps.getAssistantMessageId()) {
      const messageId = deps.getAssistantMessageId()!;
      const bubble = deps.logEl.querySelector<HTMLElement>(
        `.chat-bubble.assistant[data-message-id="${CSS.escape(messageId)}"]`,
      );
      if (bubble) {
        deps.setAssistantBubble(bubble);
        bubble.classList.add("is-streaming");
        if (deps.getAssistantRaw().trim()) {
          deps.setAssistantMarkdown(bubble, deps.getAssistantRaw());
        }
        deps.syncAssistantCopyButton(bubble);
      } else if (deps.getAssistantRaw().trim() || deps.getTurnHadAssistantText()) {
        const bubble = deps.appendBubble("assistant", deps.getAssistantRaw(), {
          id: deps.getAssistantMessageId() ?? undefined,
          persist: false,
        });
        deps.setAssistantBubble(bubble);
        bubble.classList.add("is-streaming");
      }
    }
    for (const item of deps.getPendingPermissionBatch()) {
      deps.logEl
        .querySelectorAll<HTMLElement>(
          `.chat-permission[data-request-id="${CSS.escape(item.requestId)}"]`,
        )
        .forEach((el) => el.remove());
    }
    if (deps.getPendingPermissionBatch().length > 0) {
      deps.setStatus(t("chat.needYourChoice"), "warn");
      deps.schedulePaintLivePermissionBatch();
    } else {
      deps.setStatus("", "muted");
      deps.pushActivity("think", t("chat.typing"));
    }
    deps.logEl.dataset.pin = "1";
    deps.logEl.scrollTop = deps.logEl.scrollHeight;
  }

  /** The chat opened from the island belongs at the top, still showing its last activity time. */
  function openSessionFromIsland(id: string): void {
    if (!deps.getStore().sessions.some((session) => session.id === id)) return;
    bringSessionToFront(id);
    switchSession(id);
    deps.sessionListEl
      .querySelector<HTMLElement>(`.chat-session[data-session-id="${CSS.escape(id)}"]`)
      ?.scrollIntoView({ block: "nearest" });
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
        awaitingConfirm || isRunning || doneUnseen ? metaText : runtimeDisplayName(session.runtime);
    }
    const when = row.querySelector(".chat-session-when");
    if (when) when.textContent = awaitingConfirm || isRunning || doneUnseen ? "" : formatTime(session.updatedAt);
  }

  /** Move the open mark onto a row that is already on screen. False when the list must be rebuilt. */
  function markSessionOpen(id: string): boolean {
    if (renamingSessionId) return false;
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

  function snapshotComposer() {
    return {
      text: deps.promptEl.value,
      attachments: deps.getPendingAttachments().map((item) => ({ ...item })),
      mentions: (deps.getMentions?.() ?? []).map((item) => ({ ...item })),
    };
  }

  function saveComposerDraft(sessionId = deps.getStore().activeId): void {
    if (!sessionId) return;
    writeSessionDraft(sessionId, snapshotComposer());
  }

  function restoreComposerDraft(sessionId = deps.getStore().activeId): void {
    const draft = sessionId ? readSessionDraft(sessionId) : { text: "", attachments: [], mentions: [] };
    deps.promptEl.value = draft.text;
    deps.setPendingAttachments(draft.attachments.map((item) => ({ ...item })));
    deps.setMentions?.(draft.mentions.map((item) => ({ ...item })));
    deps.renderPendingAttachments();
    deps.autoResizePrompt?.();
  }

  function switchSession(id: string, focus = true): void {
    const hadOverlay = leaveChatOverlayPages();
    closeChatSettings();
    if (id === deps.getStore().activeId) {
      if (hadOverlay) {
        deps.renderActiveMessages();
        deps.syncComposerUi();
        deps.syncSessionWorkspaceUi();
        renderSessionList();
        if (focus) deps.promptEl.focus();
      }
      return;
    }
    const session = deps.getStore().sessions.find((s) => s.id === id);
    if (!session) return;
    saveComposerDraft(deps.getStore().activeId);
    const leavingAnchor = captureReadingAnchor(deps.logEl);
    if (leavingAnchor) saveReadingAnchor(deps.getStore().activeId, leavingAnchor);

    const leavingRunning = isChatRunning(deps.getStore().activeId);
    const enteringRunning = isChatRunning(id);

    if (leavingRunning) {
      deps.captureRunningView();
      detachLiveDom();
    } else {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setPendingText("");
      deps.setTurnHadAssistantText(false);
      deps.setActivityEl(null);
      deps.setLifecycleActivityEl(null);
      deps.setToolGroupEl(null);
    }

    deps.getStore().activeId = id;
    deps.setCurrentRuntime(session.runtime);
    if (deps.getUnseenCompletedSessionIds().delete(id)) {
      // Opened after finishing elsewhere — clear 【完成】 badge.
    }
    if (!markSessionOpen(id)) renderSessionList();
    shownHighlight = highlightedId();
    syncTaskLink();
    deps.renderActiveMessages();
    if (session.bodyLoaded === false && deps.ensureSessionBody) {
      void deps.ensureSessionBody(id).then(() => {
        if (deps.getStore().activeId !== id) return;
        deps.renderActiveMessages();
        deps.titleEl.textContent = deps.sessionTitle(session);
        deps.updateContextMeter();
      });
    }
    // A click must not pay for a whole-store serialization: the durable side
    // already coalesces the switch into an activeId patch, and the mirror is
    // flushed by `beforeunload` if the window closes before the timer lands.
    deps.scheduleStorePersist();
    void syncSubagentNames(sessionWorkspaceName(session, deps.getWorkspaceDoc()) ?? "");
    if (enteringRunning) {
      deps.restoreRunningView();
      reattachLiveUi();
    } else if (runningCount() > 0) {
      deps.setStatus(t("chat.otherSessionRunningHint"), "muted");
    } else {
      deps.setStatus("");
    }
    restoreComposerDraft(id);
    deps.syncComposerUi();
    deps.syncSessionWorkspaceUi();
    deps.titleEl.textContent = deps.sessionTitle(session);
    deps.updateContextMeter();
    syncArchiveRestore();
    if (focus) deps.promptEl.focus();
    deps.noteChatShown?.(session);
  }

  async function deleteSession(id: string): Promise<void> {
    if (isChatRunning(id)) {
      deps.setStatus(t("chat.cannotDeleteRunning"), "warn");
      return;
    }
    const target = deps.getStore().sessions.find((session) => session.id === id);
    const name = target ? deps.sessionTitle(target) : t("chat.searchChats");
    if (!(await askDeleteChat(name))) return;
    const deletingActive = deps.getStore().activeId === id;
    if (!deletingActive) saveComposerDraft(deps.getStore().activeId);
    noteSessionDropped(id);
    forgetReadingAnchor(id);
    clearSessionDraft(id);
    deps.getUnseenCompletedSessionIds().delete(id);
    const remaining = deps.getStore().sessions.filter((s) => s.id !== id);
    const visible = remaining.filter((session) => !session.archivedAt);
    if (visible.length === 0) {
      const session = createEmptySession(deps.getCurrentRuntime());
      deps.setStore({ activeId: session.id, sessions: [session, ...remaining] });
    } else {
      deps.getStore().sessions = remaining;
      if (deps.getStore().activeId === id) {
        deps.getStore().activeId = visible[0].id;
      }
    }
    deps.saveStore();
    const active = deps.activeSession();
    deps.setCurrentRuntime(active.runtime);
    if (!deps.getBusy()) {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setPendingText("");
      deps.setTurnHadAssistantText(false);
    } else {
      deps.setAssistantBubble(null);
    }
    if (deletingActive) restoreComposerDraft(deps.getStore().activeId);
    deps.setActivityEl(null);
    deps.setLifecycleActivityEl(null);
    deps.setToolGroupEl(null);
    deps.renderActiveMessages();
    if (deps.isViewingRunningSession()) {
      reattachLiveUi();
    }
    deps.syncComposerUi();
    deps.syncSessionWorkspaceUi();
    renderSessionList();
    deps.titleEl.textContent = deps.sessionTitle(active);
    deps.setStatus("");
    deps.promptEl.focus();
    deps.noteChatShown?.(active);
    syncArchiveRestore();
    paintArchivedSettings();
  }

  function listedSessions(): ChatSession[] {
    return deps.getStore().sessions.filter((session) => !session.archivedAt);
  }

  function archiveSession(id: string): void {
    if (isChatRunning(id)) {
      deps.setStatus(t("chat.cannotDeleteRunning"), "warn");
      return;
    }
    const session = deps.getStore().sessions.find((item) => item.id === id);
    if (!session) return;
    session.archivedAt = Date.now();
    session.pinnedAt = null;
    const visible = listedSessions();
    if (deps.getStore().activeId === id) {
      if (visible[0]) switchSession(visible[0].id);
      else startNewSession();
    }
    deps.saveStore();
    renderSessionList();
    paintArchivedSettings();
    deps.setStatus(t("chat.sessionArchived"), "muted");
  }

  function restoreSession(id: string): void {
    const session = deps.getStore().sessions.find((item) => item.id === id);
    if (!session) return;
    session.archivedAt = null;
    deps.saveStore();
    renderSessionList();
    paintArchivedSettings();
    syncArchiveRestore();
    deps.setStatus(t("chat.sessionRestored"), "ok");
  }

  function syncArchiveRestore(): void {
    const button = document.querySelector<HTMLButtonElement>("#chat-archive-restore");
    if (!button) return;
    const archived = Boolean(deps.activeSession().archivedAt);
    button.hidden = !archived;
    button.textContent = t("chat.archiveRestore");
  }

  function paintArchivedSettings(): void {
    const allArchived = deps
      .getStore()
      .sessions.filter((session) => session.archivedAt)
      .sort((a, b) => (b.archivedAt ?? b.updatedAt) - (a.archivedAt ?? a.updatedAt));

    const badge = document.querySelector<HTMLElement>("#chat-settings-archive-badge");
    if (badge) {
      if (allArchived.length > 0) {
        badge.textContent = allArchived.length > 99 ? "99+" : String(allArchived.length);
        badge.hidden = false;
      } else {
        badge.textContent = "";
        badge.hidden = true;
      }
    }

    const search = document.querySelector<HTMLInputElement>("#chat-settings-archive-search");
    if (search) {
      search.placeholder = t("chat.archivedSearchPlaceholder");
      if (search.dataset.bound !== "1") {
        search.dataset.bound = "1";
        search.addEventListener("input", () => paintArchivedSettings());
      }
    }

    const query = search?.value.trim().toLowerCase() ?? "";
    const matched = query
      ? allArchived.filter((session) => {
          const project = session.workspaceName?.trim() || t("chat.archivedOtherProject");
          const hay = [
            deps.sessionTitle(session),
            project,
            runtimeDisplayName(session.runtime),
            session.model ?? "",
          ]
            .join(" ")
            .toLowerCase();
          return hay.includes(query);
        })
      : allArchived;

    const countEl = document.querySelector<HTMLElement>("#chat-settings-archive-count");
    if (countEl) {
      countEl.textContent = t("chat.archivedCount", { count: String(matched.length) });
    }

    const host = document.querySelector<HTMLElement>("#chat-settings-archived");
    if (!host) return;
    host.replaceChildren();

    if (allArchived.length === 0) {
      const emptyCard = document.createElement("div");
      emptyCard.className = "chat-settings-card chat-archive-empty";
      const title = document.createElement("strong");
      title.textContent = t("chat.archivedEmpty");
      const hint = document.createElement("span");
      hint.textContent = t("chat.archivedHint");
      emptyCard.append(title, hint);
      host.append(emptyCard);
      return;
    }

    if (matched.length === 0) {
      const emptyCard = document.createElement("div");
      emptyCard.className = "chat-settings-card chat-archive-empty";
      const title = document.createElement("strong");
      title.textContent = t("chat.archivedSearchEmpty");
      emptyCard.append(title);
      host.append(emptyCard);
      return;
    }

    const groups = new Map<string, ChatSession[]>();
    for (const session of matched) {
      const project = session.workspaceName?.trim() || t("chat.archivedOtherProject");
      const list = groups.get(project) ?? [];
      list.push(session);
      groups.set(project, list);
    }

    for (const [project, list] of groups) {
      const card = document.createElement("div");
      card.className = "chat-settings-card chat-archive-group";

      const head = document.createElement("div");
      head.className = "chat-archive-group-head";
      const name = document.createElement("strong");
      name.textContent = project;
      const num = document.createElement("span");
      num.className = "chat-archive-group-count";
      num.textContent = String(list.length);
      head.append(name, num);
      card.append(head);

      for (const session of list) {
        const row = document.createElement("div");
        row.className = "chat-archive-row";

        const main = document.createElement("div");
        main.className = "chat-archive-row-main";
        const title = document.createElement("div");
        title.className = "chat-archive-row-title";
        title.textContent = deps.sessionTitle(session);
        const meta = document.createElement("div");
        meta.className = "chat-archive-row-meta";
        const model = session.model?.trim();
        meta.textContent = [
          runtimeDisplayName(session.runtime),
          model || "",
          formatTime(session.updatedAt),
        ]
          .filter(Boolean)
          .join(" · ");
        main.append(title, meta);

        const actions = document.createElement("div");
        actions.className = "chat-archive-row-actions";

        const open = document.createElement("button");
        open.type = "button";
        open.className = "chat-archive-btn";
        open.textContent = t("chat.archivedOpen");
        open.addEventListener("click", () => {
          switchSession(session.id);
        });

        const restore = document.createElement("button");
        restore.type = "button";
        restore.className = "chat-archive-btn";
        restore.textContent = t("chat.archivedUnarchive");
        restore.addEventListener("click", () => restoreSession(session.id));

        const del = document.createElement("button");
        del.type = "button";
        del.className = "chat-archive-btn is-danger";
        del.textContent = t("chat.archivedDelete");
        del.addEventListener("click", () => {
          void deleteSession(session.id);
        });

        actions.append(open, restore, del);
        row.append(main, actions);
        card.append(row);
      }

      host.append(card);
    }
  }

  function forgetCollapsedProject(name: string): void {
    collapsedProjects.delete(sidebarGroupKey(name));
    persistCollapsed();
  }

  function ensureRuntimeSession(runtime: AskRuntime): void {
    deps.setCurrentRuntime(runtime);
    const active = deps.activeSession();
    if (active.runtime === runtime) {
      bringSessionToFront(active.id);
      return;
    }
    // Prefer the most recently updated session for this agent.
    const existing = listedSessions()
      .filter((s) => s.runtime === runtime)
      .sort((a, b) => b.updatedAt - a.updatedAt)[0];
    if (existing) {
      bringSessionToFront(existing.id);
      switchSession(existing.id);
      return;
    }
    startNewSession();
  }

  async function refreshInstalledAgents(): Promise<InstalledAgent[] | null> {
    try {
      const listed = await listInstalledAskAgents();
      const agents: InstalledAgent[] = [];
      const seen = new Set<string>();
      for (const agent of listed) {
        if (!isAskRuntime(agent.id) || seen.has(agent.id)) continue;
        seen.add(agent.id);
        agents.push({
          id: agent.id,
          label: agent.label.trim() || runtimeDisplayName(agent.id),
        });
      }
      installedAgentsCache = { at: Date.now(), agents };
      return agents;
    } catch (error) {
      console.warn("Ask: failed to list installed agents", error);
      return null;
    }
  }

  function placeMenu(menu: HTMLElement, anchor: MenuAnchor): void {
    document.body.append(menu);
    const menuRect = menu.getBoundingClientRect();
    let left: number;
    let top: number;
    if (anchor instanceof HTMLElement) {
      const rect = anchor.getBoundingClientRect();
      left = rect.right - menuRect.width;
      top = rect.bottom + 6;
      if (top + menuRect.height > window.innerHeight - 8) {
        top = rect.top - menuRect.height - 6;
      }
    } else {
      left = anchor.x;
      top = anchor.y;
    }
    left = Math.min(Math.max(8, left), Math.max(8, window.innerWidth - menuRect.width - 8));
    top = Math.min(Math.max(8, top), Math.max(8, window.innerHeight - menuRect.height - 8));
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(top)}px`;
  }

  function openAgentPickMenu(anchor: MenuAnchor, projectName: string, agents: InstalledAgent[]): void {
    closeProjectMenu();
    const menu = document.createElement("div");
    menu.className = "chat-project-menu";
    menu.dataset.kind = "agent-pick";
    menu.dataset.project = projectName;
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", t("chat.pickAgent"));

    const heading = document.createElement("div");
    heading.className = "chat-project-menu-label";
    heading.textContent = t("chat.pickAgent");
    menu.append(heading);

    for (const agent of agents) {
      const item = document.createElement("button");
      item.type = "button";
      item.className = "chat-project-menu-item chat-agent-pick-item";
      item.setAttribute("role", "menuitem");
      const icon = document.createElement("span");
      icon.className = "chat-agent-pick-icon";
      setAgentBrandIcon(icon, agent.id);
      const label = document.createElement("span");
      label.textContent = agent.label;
      item.append(icon, label);
      item.addEventListener("click", (event) => {
        event.stopPropagation();
        closeProjectMenu();
        startNewSession(projectName, agent.id);
      });
      menu.append(item);
    }

    placeMenu(menu, anchor);
    projectMenu = menu;
  }

  /** One installed agent starts immediately. Several agents open a picker first. */
  async function beginNewSessionInProject(projectName: string, anchor: MenuAnchor): Promise<void> {
    if (
      projectMenu?.dataset.kind === "agent-pick" &&
      projectMenu.dataset.project === projectName
    ) {
      closeProjectMenu();
      return;
    }
    const token = ++agentPickToken;
    // The list is warmed with the window and re-scanned on focus after the
    // TTL. A stale cache is refreshed here instead of trusted: the menu must
    // show agents installed since the last scan. A miss falls through to the
    // same lookup, which only checks that the program exists.
    const cached = installedAgentsCache;
    const agents =
      cached && Date.now() - cached.at < INSTALLED_AGENTS_SCAN_TTL_MS
        ? cached.agents
        : await refreshInstalledAgents();
    if (token !== agentPickToken) return;
    if (!agents) {
      startNewSession(projectName);
      return;
    }
    if (agents.length === 0) {
      deps.setStatus(t("chat.noInstalledAgent"), "warn");
      return;
    }
    if (agents.length === 1) {
      startNewSession(projectName, agents[0].id);
      return;
    }
    openAgentPickMenu(anchor, projectName, agents);
  }

  function startNewSession(workspaceName?: string | null, runtime?: AskRuntime): void {
    createAndActivateSession(workspaceName, runtime);
  }

  /** A separate voice job starts clean, with the settings of the chat it came from. */
  function startNewVoiceSession(fromId: string): string {
    const previous = deps.getStore().sessions.find((session) => session.id === fromId);
    if (!previous) throw new Error("Chat session not found");
    return createAndActivateSession(previous.workspaceName, previous.runtime, previous);
  }

  function createAndActivateSession(
    workspaceName?: string | null,
    runtime?: AskRuntime,
    voiceFrom?: ChatSession,
  ): string {
    // The live voice studio is part of the task page. Stay there while voice starts a job.
    const keepVoicePage = voiceFrom !== undefined && isSchedulePageOpen();
    if (!keepVoicePage) {
      leaveChatOverlayPages();
      closeChatSettings();
    }
    const chosen = runtime ?? deps.selectedRuntime();
    if (chosen !== deps.getCurrentRuntime()) {
      deps.setCurrentRuntime(chosen);
    }
    if (isChatRunning(deps.getStore().activeId)) {
      deps.captureRunningView();
      detachLiveDom();
    } else {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setPendingText("");
      deps.setTurnHadAssistantText(false);
    }
    const pinned =
      workspaceName?.trim() ||
      defaultWorkspaceName(deps.getWorkspaceDoc()) ||
      undefined;
    saveComposerDraft(deps.getStore().activeId);
    const session = createEmptySession(chosen, pinned);
    if (voiceFrom) {
      session.workspaceName = voiceFrom.workspaceName ?? null;
      if (voiceFrom.providerId !== undefined) session.providerId = voiceFrom.providerId;
      if (voiceFrom.providerTag !== undefined) session.providerTag = voiceFrom.providerTag;
      if (voiceFrom.model !== undefined) session.model = voiceFrom.model;
      // A missing value means off; do not turn on auto-approval from a global default.
      session.autoApprove = voiceFrom.autoApprove === true;
    }
    deps.getStore().sessions.unshift(session);
    deps.getStore().activeId = session.id;
    deps.saveStore();
    restoreComposerDraft(session.id);
    deps.setActivityEl(null);
    deps.setLifecycleActivityEl(null);
    deps.setToolGroupEl(null);
    deps.renderActiveMessages();
    deps.syncComposerUi();
    deps.syncSessionWorkspaceUi();
    renderSessionList();
    deps.titleEl.textContent = deps.sessionTitle(session);
    if (runningCount() > 0) {
      deps.setStatus(t("chat.otherSessionRunningHint"), "muted");
    } else {
      deps.setStatus(t("chat.newSessionReady"), "ok");
    }
    deps.updateContextMeter();
    if (!keepVoicePage) deps.promptEl.focus();
    deps.noteChatShown?.(session);
    return session.id;
  }

  function clearActiveSession(): void {
    if (deps.isViewingRunningSession()) {
      deps.setStatus(t("chat.cannotClearRunning"), "warn");
      return;
    }
    if (deps.getBusy() && deps.getStore().activeId === deps.getRunningChatSessionId()) return;
    const session = deps.activeSession();
    session.messages = [];
    session.title = "";
    session.runtimeThreadId = null;
    session.interrupted = null;
    session.updatedAt = Date.now();
    deps.saveStore();
    if (!deps.getBusy()) {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setTurnHadAssistantText(false);
    } else {
      deps.setAssistantBubble(null);
    }
    deps.setActivityEl(null);
    clearSessionDraft(session.id);
    restoreComposerDraft(session.id);
    deps.renderActiveMessages();
    renderSessionList();
    deps.titleEl.textContent = deps.sessionTitle(session);
    deps.setStatus("");
  }

  function compactActiveSession(): void {
    if (deps.isComposerLocked()) return;
    const session = deps.activeSession();
    if (session.bodyLoaded === false && deps.ensureSessionBody) {
      void deps.ensureSessionBody(session.id).then(() => {
        if (session.bodyLoaded === false) return;
        compactActiveSession();
      });
      return;
    }
    const turns = session.messages.filter((m) => m.role === "user" || m.role === "assistant");
    if (turns.length <= COMPACT_KEEP_TURNS) {
      deps.setStatus(t("chat.contextCompactNeedMore"), "muted");
      return;
    }
    const keep = turns.slice(-COMPACT_KEEP_TURNS);
    const pendingPermissions = session.messages.filter(
      (m) => m.role === "permission" && m.permission?.allowed == null,
    );
    session.messages = [...pendingPermissions, ...keep];
    session.runtimeThreadId = null;
    session.interrupted = null;
    session.lastContextUsage = null;
    deps.touchSession(session);
    deps.saveStore();
    deps.closeContextPopover();
    deps.renderActiveMessages();
    renderSessionList();
    deps.updateContextMeter();
    deps.setStatus(t("chat.contextCompactDone"), "ok");
  }


  document.addEventListener(TASK_LINK_EVENT, syncTaskHighlight);

  document.querySelector("#chat-archive-restore")?.addEventListener("click", () => {
    restoreSession(deps.getStore().activeId);
  });

  if (deps.sessionListEl.dataset.sessionNavBound !== "1") {
    deps.sessionListEl.dataset.sessionNavBound = "1";
    deps.sessionListEl.addEventListener("click", (event) => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      if (
        target.closest(
          ".chat-session-group-fold, .chat-session-group-new, .chat-session-group-more",
        )
      ) {
        return;
      }
      const main = target.closest(".chat-session-main");
      if (!main) return;
      const id = main.closest<HTMLElement>(".chat-session[data-session-id]")?.dataset.sessionId;
      if (!id) return;
      switchSession(id);
    });
  }

  return {
    renderSessionList,
    detachLiveDom,
    reattachLiveUi,
    switchSession,
    openSessionFromIsland,
    deleteSession,
    restoreSession,
    forgetCollapsedProject,
    paintArchivedSettings,
    syncArchiveRestore,
    ensureRuntimeSession,
    startNewSession,
    startNewVoiceSession,
    clearActiveSession,
    compactActiveSession,
    ensureSessionBody: (id: string) => deps.ensureSessionBody?.(id) ?? Promise.resolve(),
    saveComposerDraft,
    restoreComposerDraft,
  };
}
