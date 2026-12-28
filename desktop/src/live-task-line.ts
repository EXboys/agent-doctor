import { t } from "./i18n";
import type { LiveSnapshot } from "./ipc";

const SHOWN_CHARS = 24;

/** The job the call is working on, in one line. Empty when there is none to show. */
export function liveTaskLine(task: LiveSnapshot["task"] | undefined): string {
  const words = (task?.text ?? "").replace(/\s+/g, " ").trim();
  const text = words.length > SHOWN_CHARS ? `${words.slice(0, SHOWN_CHARS)}…` : words;
  if (task?.state === "running") return t("live.taskRunning", { text });
  if (task?.state === "needs_you") return t("live.taskNeedsYou");
  return "";
}
