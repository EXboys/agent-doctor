/**
 * L1 hot-reload events from the desktop file watcher.
 */
import { listen } from "@tauri-apps/api/event";
import { reloadCustomCommands } from "./chat/custom-commands-ui";
import { reloadUserCss, USER_CSS_CHANGED_EVENT } from "./chat/user-css";

export const L1_RELOAD_EVENT = "l1-assets-reloaded";
export const L1_RELOAD_ERROR_EVENT = "l1-assets-reload-error";
const FRONTEND_BUNDLE_RELOAD_EVENT = "frontend-bundle-reload";

async function reloadUiManifest(): Promise<void> {
  const { reloadUiCustomizationFromDisk } = await import("./chat/ui-custom");
  await reloadUiCustomizationFromDisk();
}

function reloadSkillsInventory(): void {
  window.dispatchEvent(new CustomEvent("ad-l1-skills-changed"));
}

export function bindL1HotReload(): void {
  void listen<{ kind?: string }>(L1_RELOAD_EVENT, (event) => {
    const kind = event.payload?.kind ?? "";
    if (kind === "user_css" || kind === "all") void reloadUserCss();
    if (kind === "manifest" || kind === "all") void reloadUiManifest();
    if (kind === "commands" || kind === "all") void reloadCustomCommands();
    if (kind === "skills" || kind === "all") void reloadSkillsInventory();
  }).catch(() => undefined);

  // Tray / IPC paths may still emit the legacy user-css event.
  void listen(USER_CSS_CHANGED_EVENT, () => {
    void reloadUserCss();
  }).catch(() => undefined);

  void listen(FRONTEND_BUNDLE_RELOAD_EVENT, () => {
    window.location.reload();
  }).catch(() => undefined);

  void listen<{ path?: string; message?: string }>(L1_RELOAD_ERROR_EVENT, (event) => {
    const message = event.payload?.message;
    if (!message) return;
    const el = document.querySelector<HTMLElement>("#chat-custom-status");
    if (!el) return;
    el.textContent = message;
    el.hidden = false;
    el.classList.add("is-error");
  }).catch(() => undefined);
}