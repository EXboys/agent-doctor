import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getLocale, t } from "../i18n";
import { notifyChatDone } from "../ipc";
import { subscribeTaskRuns, type TaskEvent } from "../task-runs-client";

const seen = new Set<string>();

const AGENT_BADGES: Record<string, string> = {
  "claude-code": "Claude",
  codex: "Codex",
  hermes: "Hermes",
  openclaw: "OpenClaw",
  "deepseek-harness": "DeepSeek",
  doctor: "Doctor",
  "node-pool": "Pool",
  pi: "Pi",
};

export function shouldNotifyChatDone(opts: {
  viewing: boolean;
  windowAway: boolean;
}): boolean {
  return !opts.viewing || opts.windowAway;
}

export function chatDoneNoticeKey(sessionId: string, turn: number | string): string {
  return `${sessionId}:${turn}`;
}

export function selectNotifiableTaskEvents(
  events: readonly TaskEvent[],
  seenIds: ReadonlySet<string>,
): TaskEvent[] {
  return events.filter(
    (ev) => (ev.kind === "completed" || ev.kind === "failed") && Boolean(ev.id) && !seenIds.has(ev.id),
  );
}

export function formatTaskEventNotice(
  event: TaskEvent,
  locale?: "zh" | "en",
): { title: string; body: string } {
  const en = (locale ?? getLocale()) === "en";
  const agent = AGENT_BADGES[event.runtime] ?? (event.runtime || "Agent");
  const project = event.workspace_name?.trim();
  const status =
    event.kind === "failed"
      ? event.status === "timed_out"
        ? en
          ? "Timed out"
          : "已超时"
        : en
          ? "Failed"
          : "执行失败"
      : en
        ? "Done"
        : "已完成";
  const prefix = [agent, project].filter(Boolean).join(" · ");
  const summary = event.summary.trim();
  const body = summary
    ? `${prefix} — ${summary.length > 96 ? `${summary.slice(0, 95)}…` : summary}`
    : `${prefix} · ${status}`;
  return {
    title: "Agent Doctor",
    body: body || t("chat.doneNotice"),
  };
}

export async function askWindowAway(): Promise<boolean> {
  try {
    const win = getCurrentWebviewWindow();
    const visible = await win.isVisible();
    const minimized = await win.isMinimized();
    const focused = await win.isFocused();
    return !visible || minimized || !focused;
  } catch {
    return document.hidden || !document.hasFocus();
  }
}

async function deliverDesktopNotice(title: string, body: string): Promise<void> {
  try {
    if (typeof Notification !== "undefined") {
      if (Notification.permission === "default") {
        await Notification.requestPermission();
      }
      if (Notification.permission === "granted") {
        const notice = new Notification(title, { body });
        notice.onclick = () => {
          window.focus();
          notice.close();
        };
        return;
      }
    }
  } catch {
    /* fall through to the desktop notice */
  }
  try {
    await notifyChatDone({ title, body });
  } catch {
    /* a missed notice must not fail the finished turn */
  }
}

/**
 * Subscribe to backend TaskRunRegistry events and deliver desktop notices for
 * newly completed/failed runs using their stable event IDs for deduplication.
 */
export async function startTaskEventNotifier(
  getActiveSessionId: () => string,
): Promise<() => void> {
  let seeded = false;
  return subscribeTaskRuns((snapshot) => {
    const events = snapshot.events ?? [];
    if (!seeded) {
      seeded = true;
      for (const ev of events) {
        if (ev.id) seen.add(ev.id);
      }
      return;
    }
    const pending = selectNotifiableTaskEvents(events, seen);
    if (!pending.length) return;
    for (const ev of pending) seen.add(ev.id);
    const activeId = getActiveSessionId();
    void askWindowAway().then(async (windowAway) => {
      for (const ev of pending) {
        const viewing = Boolean(activeId) && activeId === ev.run_id;
        if (!shouldNotifyChatDone({ viewing, windowAway })) continue;
        const { title, body } = formatTaskEventNotice(ev);
        await deliverDesktopNotice(title, body);
      }
    });
  });
}

/** Legacy helper kept for direct callers and tests. */
export async function maybeNotifyChatDone(
  sessionId: string,
  turn: number | string,
  viewing: boolean,
): Promise<void> {
  const key = chatDoneNoticeKey(sessionId, turn);
  if (seen.has(key)) return;
  const windowAway = await askWindowAway();
  if (!shouldNotifyChatDone({ viewing, windowAway })) return;
  seen.add(key);
  await deliverDesktopNotice("Agent Doctor", t("chat.doneNotice"));
}
