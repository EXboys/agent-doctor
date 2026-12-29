/**
 * Watchdog that recovers chats wedged in "running" state after sleep, dropped
 * IPC events, or a silent backend worker exit.
 */

import { cancelPromptSession } from "../ipc";
import { t } from "../i18n";
import { endLiveRun, findStaleRuns, STALE_RUN_IDLE_MS } from "./live-runs";

export const WATCHDOG_POLL_MS = 30_000;

export interface RunWatchdogHooks {
  isForegroundChat: (chatId: string) => boolean;
  releaseForegroundChat: (chatId: string, notice: string) => void;
  releaseBackgroundChat: (chatId: string) => void;
  cancelBackend?: (chatId: string) => Promise<boolean>;
  idleThresholdMs?: number;
}

/** Check once and release any stale runs. Returns the chat IDs that were reaped. */
export function reapStaleRuns(
  hooks: RunWatchdogHooks,
  nowMs = Date.now(),
): string[] {
  const threshold = hooks.idleThresholdMs ?? STALE_RUN_IDLE_MS;
  const stale = findStaleRuns(nowMs, threshold);
  if (stale.length === 0) return [];

  const cancel = hooks.cancelBackend ?? ((chatId: string) => cancelPromptSession(chatId));
  const notice = t("chat.staleRunRecovered");
  const reaped: string[] = [];

  for (const run of stale) {
    const chatId = run.chatSessionId;
    reaped.push(chatId);
    void cancel(chatId).catch(() => false);
    if (hooks.isForegroundChat(chatId)) {
      endLiveRun(chatId);
      hooks.releaseForegroundChat(chatId, notice);
    } else {
      endLiveRun(chatId);
      hooks.releaseBackgroundChat(chatId);
    }
  }
  return reaped;
}

/** Attach periodic + sleep/focus-resume stale-run checks. Returns an uninstall fn. */
export function installRunWatchdog(hooks: RunWatchdogHooks): () => void {
  const check = () => {
    reapStaleRuns(hooks);
  };
  const timer = window.setInterval(check, WATCHDOG_POLL_MS);
  const onVisibility = () => {
    if (document.visibilityState === "visible") check();
  };
  window.addEventListener("focus", check);
  document.addEventListener("visibilitychange", onVisibility);

  return () => {
    window.clearInterval(timer);
    window.removeEventListener("focus", check);
    document.removeEventListener("visibilitychange", onVisibility);
  };
}
