
import { AskResourcesController, type WorkspaceDoc } from "../ask-resources";
import { t } from "../i18n";
import { shortCwdLabel } from "./format";
import { useWorkspace } from "../ipc";
import { toggleMainWindow, toggleResourcesWindow } from "./window-presence";
import type { ChatSession } from "./types";
import { sessionWorkspaceName, sessionWorkspacePath } from "./session-workspace";

export type ShellUiEls = {
  shellEl: HTMLElement;
  cwdEl: HTMLElement;
  workspaceSelectEl: HTMLSelectElement;
  workspaceAddEl: HTMLButtonElement;
  workspaceActivateEl: HTMLButtonElement;
  workspaceHintEl: HTMLElement;
};

export type ShellUiDeps = ShellUiEls & {
  askResources: AskResourcesController;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  autoResizePrompt: () => void;
  setWorkspaceCwd: (cwd: string | null) => void;
  getWorkspaceDoc: () => WorkspaceDoc | null;
  setWorkspaceDoc: (doc: WorkspaceDoc | null) => void;
  setDisplayedCwd: (cwd: string) => void;
};

export type ShellUiApi = ReturnType<typeof createShellUiController>;

export function createShellUiController(deps: ShellUiDeps) {
  function toggleResourcesPanel(): void {
    deps.askResources.toggleResourcesPanel();
    // CSS grid handles the panel width inside the existing Ask window.
    // Avoid setSize/setPosition here — resizing the OS window while right-docked
    // caused vertical-drag lock and intermittent hitch on macOS.
    requestAnimationFrame(() => deps.autoResizePrompt());
  }

  function syncWorkspaceActivateButton(doc: WorkspaceDoc | null = deps.getWorkspaceDoc()): void {
    const selected = deps.workspaceSelectEl.value.trim();
    const isCurrent = Boolean(doc?.active && selected && doc.active === selected);
    deps.workspaceActivateEl.disabled =
      !selected || isCurrent || !doc || Object.keys(doc.workspaces).length === 0;
    deps.workspaceActivateEl.classList.toggle("is-current", isCurrent);
    deps.workspaceActivateEl.textContent = isCurrent
      ? t("ask.workspaceDefault")
      : t("ask.workspaceSetDefault");
  }

  function syncWorkspaceForSession(session: ChatSession): void {
    const doc = deps.getWorkspaceDoc();
    const name = sessionWorkspaceName(session, doc);
    if (name && doc?.workspaces[name]) {
      deps.workspaceSelectEl.value = name;
      const path = sessionWorkspacePath(session, doc);
      if (path) {
        deps.setDisplayedCwd(path);
      }
    }
    syncWorkspaceActivateButton(doc);
  }

  function renderWorkspaceSwitcher(doc: WorkspaceDoc): void {
    const names = Object.keys(doc.workspaces).sort();
    deps.workspaceSelectEl.setAttribute("aria-label", t("ask.workspaceSwitch"));
    deps.workspaceSelectEl.innerHTML = "";
    const empty = names.length === 0;
    deps.workspaceAddEl.hidden = !empty;
    deps.workspaceActivateEl.hidden = empty;
    if (empty) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = t("workspaces.none");
      deps.workspaceSelectEl.appendChild(opt);
      deps.workspaceSelectEl.disabled = true;
      syncWorkspaceActivateButton(doc);
      return;
    }

    deps.workspaceSelectEl.disabled = false;
    for (const name of names) {
      const opt = document.createElement("option");
      opt.value = name;
      const entry = doc.workspaces[name];
      const path = entry?.path ?? "";
      const label = entry?.title?.trim() || name;
      const host = entry?.hostLabel?.trim();
      const place =
        entry?.hostId?.trim()
          ? entry.agentPlace === "remote"
            ? t("remote.agentThereBadge")
            : t("remote.agentHereBadge")
          : "";
      opt.textContent = host
        ? `${host} · ${label}${place ? ` · ${place}` : ""}`
        : path
          ? `${label} · ${shortCwdLabel(path)}`
          : label;
      if (name === doc.active) {
        opt.selected = true;
      }
      deps.workspaceSelectEl.appendChild(opt);
    }
    if (!doc.active && names[0]) {
      deps.workspaceSelectEl.value = names[0];
    }
    syncWorkspaceActivateButton(doc);
  }

  async function loadAskResources(): Promise<void> {
    const result = await deps.askResources.loadAskResources({
      setStatus: deps.setStatus,
      renderWorkspaceSwitcher,
      cwdEl: deps.cwdEl,
      workspaceHintEl: deps.workspaceHintEl,
      setDisplayedCwd: deps.setDisplayedCwd,
    });
    deps.setWorkspaceCwd(result.workspaceCwd);
    deps.setWorkspaceDoc(result.workspaceDoc);
  }

  async function activateSelectedWorkspace(): Promise<void> {
    const name = deps.workspaceSelectEl.value.trim();
    if (!name) {
      deps.setStatus(t("ask.workspaceEmpty"), "warn");
      return;
    }
    deps.workspaceActivateEl.disabled = true;
    deps.setStatus(t("ask.workspaceActivating", { name }), "muted");
    try {
      await useWorkspace({ name });
      deps.setStatus(t("ask.workspaceActivated", { name }), "ok");
      await loadAskResources();
    } catch (error) {
      deps.setStatus(String(error), "error");
      syncWorkspaceActivateButton();
    }
  }

  async function openMainWorkspace(): Promise<void> {
    try {
      await toggleMainWindow();
    } catch (error) {
      deps.setStatus(String(error), "error");
    }
  }

  async function openMainResources(): Promise<void> {
    try {
      await toggleResourcesWindow();
    } catch (error) {
      deps.setStatus(String(error), "error");
    }
  }

  return {
    toggleResourcesPanel,
    syncWorkspaceActivateButton,
    syncWorkspaceForSession,
    renderWorkspaceSwitcher,
    loadAskResources,
    activateSelectedWorkspace,
    openMainWorkspace,
    openMainResources,
    updateResourcesSummary: () => deps.askResources.updateResourcesSummary(),
  };
}
