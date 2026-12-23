import { t } from "../i18n";
import {
  closeResourcesWindow,
  companionWindowsState,
  focusMainTab,
  hideMainWindow,
  openResourcesWindow,
} from "../ipc";

type Presence = { main: boolean; resources: boolean };

let last: Presence = { main: false, resources: false };
let watching = false;

function paint(): void {
  const manageButtons = [
    document.querySelector<HTMLButtonElement>("#chat-open-resources"),
    document.querySelector<HTMLButtonElement>("#chat-resources-page-manage"),
  ];
  for (const button of manageButtons) {
    if (!button) continue;
    button.classList.toggle("is-on", last.resources);
    button.setAttribute("aria-pressed", last.resources ? "true" : "false");
    const label = last.resources ? t("chat.closeResourcesWindow") : t("chat.openResources");
    button.textContent = label;
    button.title = last.resources ? t("chat.closeResourcesWindowHint") : t("chat.openResourcesHint");
  }
  const hint = document.querySelector<HTMLElement>("#chat-workspace-hint");
  if (hint) {
    hint.classList.toggle("is-main-open", last.main);
    hint.title = last.main ? t("chat.closeMainWindowHint") : t("chat.openMainWindowHint");
  }
}

export async function refreshWindowPresence(): Promise<void> {
  try {
    last = await companionWindowsState();
  } catch {
    last = { main: false, resources: false };
  }
  paint();
}

export async function toggleResourcesWindow(): Promise<void> {
  await refreshWindowPresence();
  try {
    if (last.resources) await closeResourcesWindow({ destroy: false });
    else await openResourcesWindow({ section: "catalog" });
  } catch {
    /* the next refresh will show the real state */
  }
  await refreshWindowPresence();
}

export async function toggleMainWindow(): Promise<void> {
  await refreshWindowPresence();
  try {
    if (last.main) await hideMainWindow();
    else await focusMainTab({ tab: "workspace" });
  } catch {
    /* the next refresh will show the real state */
  }
  await refreshWindowPresence();
}

export function bindWindowPresence(): void {
  if (watching) {
    void refreshWindowPresence();
    return;
  }
  watching = true;
  window.addEventListener("focus", () => {
    void refreshWindowPresence();
  });
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) void refreshWindowPresence();
  });
  void refreshWindowPresence();
}
