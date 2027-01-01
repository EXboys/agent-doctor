import { t } from "../../i18n";
import {
  listProjectGroupsForSidebar,
  sessionSidebarWorkspaceName,
} from "../session-workspace";
import { attachProjectReorderPointer, consumeProjectDragClick } from "../project-drag";
import {
  orderedProjectNames,
  reorderProjectKeys,
  saveProjectOrder,
} from "../project-order";
import {
  SESSIONS_MORE_STEP,
  SESSIONS_PREVIEW_COUNT,
  shouldUseProjectSidebar,
  sidebarGroupKey,
  sessionListFooter,
  visibleSessionsForGroup,
} from "../session-sidebar";
import type { ChatSession } from "../types";
import type { SessionMenus } from "./menus";
import type { SessionRowHelpers } from "./row";
import type { SessionsDeps, SessionsSharedState } from "./types";

export type SessionSidebarCallbacks = {
  listedSessions: () => ChatSession[];
};

export function createSessionSidebar(
  deps: SessionsDeps,
  state: SessionsSharedState,
  row: SessionRowHelpers,
  menus: SessionMenus,
  callbacks: SessionSidebarCallbacks,
) {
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
    state.expandedSessionLists.delete(key);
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
      state.expandedSessionLists.set(key, SESSIONS_PREVIEW_COUNT + SESSIONS_MORE_STEP);
      renderSessionList();
    });
    row.append(more);
    list.append(row);
  }

  function toggleProjectCollapsed(key: string): void {
    const collapsed = !state.collapsedProjects.has(key);
    if (collapsed) state.collapsedProjects.add(key);
    else state.collapsedProjects.delete(key);
    state.persistCollapsed();
    const block = deps.sessionListEl.querySelector<HTMLElement>(
      `.chat-session-group[data-group-key="${CSS.escape(key)}"]`,
    );
    if (!block) {
      state.expandedSessionLists.delete(key);
      renderSessionList();
      return;
    }
    // Opening a project always starts at the 3-row preview, even after「展开」.
    if (collapsed) {
      if (state.expandedSessionLists.has(key)) trimGroupToPreview(key, block);
    } else {
      trimGroupToPreview(key, block);
    }
    block.classList.toggle("is-collapsed", collapsed);
    const fold = block.querySelector<HTMLButtonElement>(".chat-session-group-fold");
    if (!fold) return;
    fold.setAttribute("aria-expanded", collapsed ? "false" : "true");
    fold.title = collapsed ? t("chat.sessionGroupExpand") : t("chat.sessionGroupFold");
    fold.replaceChildren(row.groupFoldIcon(collapsed));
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
    state.setShownHighlight(row.highlightedId());
    row.syncTaskLink();
    deps.sessionListEl.replaceChildren();
    deps.renderImportEntry?.(deps.sessionListEl);
    const doc = deps.getWorkspaceDoc();
    const sessions = callbacks.listedSessions();
    const workspaceCount = doc ? Object.keys(doc.workspaces).length : 0;
    deps.syncAskChrome(workspaceCount > 0 || doc == null);
    const groups = listProjectGroupsForSidebar(sessions, doc, t("chat.sessionGroupOther"));
    if (doc && workspaceCount === 0) {
      deps.sessionListEl.appendChild(renderEmptyProjects());
      for (const session of [...sessions].sort(row.compareSessionsForSidebar)) {
        if (
          !session.messages.some((message) => message.role === "user" || message.role === "assistant") &&
          (session.messageCount ?? 0) === 0
        ) {
          continue;
        }
        deps.sessionListEl.appendChild(row.renderSessionRow(session));
      }
      return;
    }
    if (!shouldUseProjectSidebar(workspaceCount)) {
      for (const session of [...callbacks.listedSessions()].sort(row.compareSessionsForSidebar)) {
        deps.sessionListEl.appendChild(row.renderSessionRow(session));
      }
      return;
    }

    for (const group of groups) {
      group.sessions.sort(row.compareSessionsForSidebar);
      const key = sidebarGroupKey(group.name);
      const projectCollapsed = state.collapsedProjects.has(key);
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
      fold.append(row.groupFoldIcon(projectCollapsed));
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
          menus.beginProjectRename(label, projectName);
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
          menus.openProjectMenu(event.clientX, event.clientY, projectName, group.sessions);
        });
        attachProjectReorderPointer(
          deps.sessionListEl,
          head,
          projectName,
          commitProjectReorder,
          () => onProjectRowActivate(key, () => menus.beginProjectRename(label, projectName)),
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
          void menus.beginNewSessionInProject(projectName, add);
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
        const shown = state.expandedSessionLists.get(key) ?? SESSIONS_PREVIEW_COUNT;
        const preview = visibleSessionsForGroup(group.sessions, shown).visible;
        // The highlighted chat always has a row, even when it sits under "more".
        const focused = group.sessions.find((session) => session.id === row.highlightedId());
        const visible = focused && !preview.includes(focused) ? [...preview, focused] : preview;
        const list = document.createElement("div");
        list.className = "chat-session-group-list";
        list.setAttribute("role", "list");
        for (const session of visible) {
          list.appendChild(row.renderSessionRow(session, "compact"));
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
              state.expandedSessionLists.set(key, shown + SESSIONS_MORE_STEP);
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
              state.expandedSessionLists.delete(key);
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
    state.surfacedAt.set(id, Date.now());
    state.collapsedProjects.delete(
      sidebarGroupKey(sessionSidebarWorkspaceName(session, deps.getWorkspaceDoc())),
    );
    state.persistCollapsed();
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


  function forgetCollapsedProject(name: string): void {
    state.collapsedProjects.delete(sidebarGroupKey(name));
    state.persistCollapsed();
  }


  return {
    commitProjectReorder,
    renderEmptyProjects,
    trimGroupToPreview,
    toggleProjectCollapsed,
    onProjectRowActivate,
    renderSessionList,
    bringSessionToFront,
    forgetCollapsedProject,
  };
}
