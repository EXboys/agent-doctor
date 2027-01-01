import type { AskRuntime } from "../../ask-resources";
import { t } from "../../i18n";
import { formatTime } from "../copy-ui";
import { isChatRunning } from "../live-runs";
import { runtimeDisplayName } from "../runtime";
import { isTaskSession } from "../task-link";
import type { ChatSession } from "../types";
import type { SessionsDeps } from "./types";

export type SessionArchiveCallbacks = {
  renderSessionList: () => void;
  switchSession: (id: string, focus?: boolean) => void;
  deleteSession: (id: string) => Promise<void>;
  startNewSession: (workspaceName?: string | null, runtime?: AskRuntime) => void;
};

export function createSessionArchive(
  deps: SessionsDeps,
  callbacks: SessionArchiveCallbacks,
) {
  function listedSessions(): ChatSession[] {
    return deps.getStore().sessions.filter((session) => !session.archivedAt && !isTaskSession(session));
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
      if (visible[0]) callbacks.switchSession(visible[0].id);
      else callbacks.startNewSession();
    }
    deps.saveStore();
    callbacks.renderSessionList();
    paintArchivedSettings();
    deps.setStatus(t("chat.sessionArchived"), "muted");
  }

  function restoreSession(id: string): void {
    const session = deps.getStore().sessions.find((item) => item.id === id);
    if (!session) return;
    session.archivedAt = null;
    deps.saveStore();
    callbacks.renderSessionList();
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
          callbacks.switchSession(session.id);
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
          void callbacks.deleteSession(session.id);
        });

        actions.append(open, restore, del);
        row.append(main, actions);
        card.append(row);
      }

      host.append(card);
    }
  }


  return {
    listedSessions,
    archiveSession,
    restoreSession,
    syncArchiveRestore,
    paintArchivedSettings,
  };
}
