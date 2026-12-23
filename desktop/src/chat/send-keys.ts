import { t } from "../i18n";

const STORAGE_KEY = "ad.ask.enterSends";

/** Default: Enter sends, matching the current Ask box. */
export function enterSends(): boolean {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw == null || raw === "") return true;
    return raw !== "0" && raw !== "false";
  } catch {
    return true;
  }
}

export function setEnterSends(on: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, on ? "1" : "0");
  } catch {
    /* ignore */
  }
}

export function sendChordLabel(): string {
  const mac = typeof document !== "undefined" && document.documentElement.dataset.os === "macos";
  return mac ? "⌘Enter" : "Ctrl+Enter";
}

export function composerPlaceholder(busy: boolean): string {
  if (busy) {
    return enterSends()
      ? t("chat.placeholderBusy")
      : t("chat.placeholderBusyNewline", { send: sendChordLabel() });
  }
  return enterSends() ? t("chat.placeholder") : t("chat.placeholderNewline", { send: sendChordLabel() });
}

export function shouldSendOnEnter(event: {
  key: string;
  shiftKey: boolean;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  isComposing?: boolean;
  keyCode?: number;
  composing?: boolean;
}): boolean {
  if (event.key !== "Enter") return false;
  if (event.isComposing || event.keyCode === 229 || event.composing) return false;
  if (enterSends()) return !event.shiftKey;
  return (event.metaKey || event.ctrlKey) && !event.altKey;
}
