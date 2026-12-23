import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { t } from "../i18n";
import { notifyChatDone } from "../ipc";

const seen = new Set<string>();

export function shouldNotifyChatDone(opts: {
  viewing: boolean;
  windowAway: boolean;
}): boolean {
  return !opts.viewing || opts.windowAway;
}

export function chatDoneNoticeKey(sessionId: string, turn: number | string): string {
  return `${sessionId}:${turn}`;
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

/** Tell the desktop only when the person cannot already see the finished chat. */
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
  const title = "Agent Doctor";
  const body = t("chat.doneNotice");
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
