import { loadCollapsedProjects, saveCollapsedProjects } from "./project-collapse";
import { TASK_LINK_EVENT } from "./task-link";
import { createSessionArchive } from "./sessions/archive";
import { createSessionLifecycle } from "./sessions/lifecycle";
import { createSessionMenus } from "./sessions/menus";
import { createSessionRowHelpers } from "./sessions/row";
import { createSessionSidebar } from "./sessions/sidebar";
import type { SessionsDeps, SessionsSharedState } from "./sessions/types";

export type { SessionsDeps } from "./sessions/types";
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
  let shownHighlight: string | null = null;

  const state: SessionsSharedState = {
    collapsedProjects,
    persistCollapsed,
    expandedSessionLists,
    surfacedAt,
    getRenamingSessionId: () => renamingSessionId,
    setRenamingSessionId: (id) => {
      renamingSessionId = id;
    },
    getShownHighlight: () => shownHighlight,
    setShownHighlight: (id) => {
      shownHighlight = id;
    },
  };

  const row = createSessionRowHelpers(deps, state, {
    renderSessionList: () => sidebar.renderSessionList(),
    openSessionMenu: (x, y, session) => menus.openSessionMenu(x, y, session),
    commitSessionRename: (session, input) => menus.commitSessionRename(session, input),
    deleteSession: (id) => lifecycle.deleteSession(id),
  });

  const menus = createSessionMenus(deps, state, {
    renderSessionList: () => sidebar.renderSessionList(),
    deleteSession: (id) => lifecycle.deleteSession(id),
    archiveSession: (id) => archive.archiveSession(id),
    restoreSession: (id) => archive.restoreSession(id),
    startNewSession: (workspaceName, runtime) => lifecycle.startNewSession(workspaceName, runtime),
  });

  const sidebar = createSessionSidebar(deps, state, row, menus, {
    listedSessions: () => archive.listedSessions(),
  });

  const archive = createSessionArchive(deps, {
    renderSessionList: () => sidebar.renderSessionList(),
    switchSession: (id, focus) => lifecycle.switchSession(id, focus),
    deleteSession: (id) => lifecycle.deleteSession(id),
    startNewSession: (workspaceName, runtime) => lifecycle.startNewSession(workspaceName, runtime),
  });

  const lifecycle = createSessionLifecycle(deps, state, {
    highlightedId: () => row.highlightedId(),
    syncTaskLink: () => row.syncTaskLink(),
    markSessionOpen: (id) => row.markSessionOpen(id),
    renderSessionList: () => sidebar.renderSessionList(),
    bringSessionToFront: (id) => sidebar.bringSessionToFront(id),
    listedSessions: () => archive.listedSessions(),
    syncArchiveRestore: () => archive.syncArchiveRestore(),
    paintArchivedSettings: () => archive.paintArchivedSettings(),
  });

  document.addEventListener(TASK_LINK_EVENT, row.syncTaskHighlight);

  document.querySelector("#chat-archive-restore")?.addEventListener("click", () => {
    archive.restoreSession(deps.getStore().activeId);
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
      lifecycle.switchSession(id);
    });
  }

  return {
    renderSessionList: sidebar.renderSessionList,
    detachLiveDom: lifecycle.detachLiveDom,
    reattachLiveUi: lifecycle.reattachLiveUi,
    switchSession: lifecycle.switchSession,
    openSessionFromIsland: lifecycle.openSessionFromIsland,
    deleteSession: lifecycle.deleteSession,
    restoreSession: archive.restoreSession,
    forgetCollapsedProject: sidebar.forgetCollapsedProject,
    paintArchivedSettings: archive.paintArchivedSettings,
    syncArchiveRestore: archive.syncArchiveRestore,
    ensureRuntimeSession: lifecycle.ensureRuntimeSession,
    startNewSession: lifecycle.startNewSession,
    startNewVoiceSession: lifecycle.startNewVoiceSession,
    clearActiveSession: lifecycle.clearActiveSession,
    compactActiveSession: lifecycle.compactActiveSession,
    ensureSessionBody: (id: string) => deps.ensureSessionBody?.(id) ?? Promise.resolve(),
    saveComposerDraft: lifecycle.saveComposerDraft,
    restoreComposerDraft: lifecycle.restoreComposerDraft,
  };
}
