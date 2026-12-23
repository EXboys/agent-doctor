import { t } from "../i18n";
import { confirmAppQuit, dismissQuitPrompt, quitPromptPending } from "../ipc";
import { askConfirm } from "./confirm-dialog";

let asking = false;

export async function showQuitPromptIfNeeded(): Promise<void> {
  if (asking) return;
  let pending = false;
  try {
    pending = await quitPromptPending();
  } catch {
    return;
  }
  if (!pending) return;
  asking = true;
  try {
    const quit = await askConfirm({
      title: t("chat.quitWhileRunningTitle"),
      body: t("chat.quitWhileRunningBody"),
      confirmLabel: t("chat.quitNow"),
      cancelLabel: t("chat.quitKeepWaiting"),
    });
    if (quit) await confirmAppQuit();
    else await dismissQuitPrompt();
  } finally {
    asking = false;
  }
}
