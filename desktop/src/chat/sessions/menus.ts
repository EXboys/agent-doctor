import type { AskRuntime } from "../../ask-resources";
import { setAgentBrandIcon } from "../../agent-brand";
import { t } from "../../i18n";
import { listInstalledAskAgents, setLinkedAgentPlace } from "../../ipc";
import { isAskRuntime, runtimeDisplayName } from "../runtime";
import { projectDisplayLabel } from "../session-workspace";
import { isChatRunning } from "../live-runs";
import type { ChatSession } from "../types";
import type {
  InstalledAgent,
  MenuAnchor,
  SessionsDeps,
  SessionsSharedState,
} from "./types";

export type SessionMenuCallbacks = {
  renderSessionList: () => void;
  deleteSession: (id: string) => Promise<void>;
  archiveSession: (id: string) => void;
  restoreSession: (id: string) => void;
  startNewSession: (workspaceName?: string | null, runtime?: AskRuntime) => void;
};

export function createSessionMenus(
  deps: SessionsDeps,
  state: SessionsSharedState,
  callbacks: SessionMenuCallbacks,
) {
  let projectMenu: HTMLElement | null = null;
  /** Bumped whenever a menu closes, so a slow install scan cannot open late. */
  let agentPickToken = 0;
  let installedAgentsCache: { at: number; agents: InstalledAgent[] } | null = null;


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
        callbacks.renderSessionList();
        return;
      }
      const next = input.value.trim().replace(/\s+/g, " ");
      if ([...next].length > 40) {
        deps.setStatus(t("chat.projectRenameTooLong"), "warn");
        callbacks.renderSessionList();
        return;
      }
      if (next === current) {
        callbacks.renderSessionList();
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
            callbacks.renderSessionList();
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
      if (session.archivedAt) callbacks.restoreSession(session.id);
      else callbacks.archiveSession(session.id);
    });
    addItem(t("chat.deleteSession"), () => {
      void callbacks.deleteSession(session.id);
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
    callbacks.renderSessionList();
    deps.setStatus(session.pinnedAt ? t("chat.sessionPinned") : t("chat.sessionUnpinned"), "muted");
  }

  function beginSessionRename(id: string): void {
    closeProjectMenu();
    state.setRenamingSessionId(id);
    callbacks.renderSessionList();
    const input = deps.sessionListEl.querySelector<HTMLInputElement>(
      `.chat-session[data-session-id="${CSS.escape(id)}"] .chat-session-rename`,
    );
    if (!input) {
      state.setRenamingSessionId(null);
      return;
    }
    input.focus();
    input.select();
    // select() scrolls a long name to the end, so the start disappears.
    input.scrollLeft = 0;
  }

  function commitSessionRename(session: ChatSession, input: HTMLInputElement): void {
    if (state.getRenamingSessionId() !== session.id) return;
    state.setRenamingSessionId(null);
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
    callbacks.renderSessionList();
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
        callbacks.startNewSession(projectName, agent.id);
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
      callbacks.startNewSession(projectName);
      return;
    }
    if (agents.length === 0) {
      deps.setStatus(t("chat.noInstalledAgent"), "warn");
      return;
    }
    if (agents.length === 1) {
      callbacks.startNewSession(projectName, agents[0].id);
      return;
    }
    openAgentPickMenu(anchor, projectName, agents);
  }


  return {
    closeProjectMenu,
    beginProjectRename,
    openProjectMenu,
    openSessionMenu,
    toggleSessionPin,
    beginSessionRename,
    commitSessionRename,
    refreshInstalledAgents,
    placeMenu,
    openAgentPickMenu,
    beginNewSessionInProject,
  };
}

export type SessionMenus = ReturnType<typeof createSessionMenus>;
