import { t } from "../i18n";
import type { ChatTheme } from "./types";
import {
  applyThemePreference,
  currentTheme,
  readStoredTheme,
  readThemePreference,
  systemTheme,
  watchSystemTheme,
  type ThemePreference,
} from "../theme";

export type ChatThemePreference = ThemePreference;

export { applyThemePreference, readThemePreference, watchSystemTheme };

export function ensureChatThemeButton(): HTMLButtonElement | null {
  return document.querySelector<HTMLButtonElement>("#chat-theme");
}

export function readStoredChatTheme(): ChatTheme | null {
  return readStoredTheme();
}

export function systemChatTheme(): ChatTheme {
  return systemTheme();
}

export function currentChatTheme(): ChatTheme {
  return currentTheme();
}

export function applyChatTheme(
  theme: ChatTheme,
  themeEl: HTMLButtonElement | null,
  persist = true,
): void {
  applyThemePreference(theme, persist);
  if (themeEl) {
    const nextLabel = theme === "dark" ? t("chat.themeLight") : t("chat.themeDark");
    themeEl.setAttribute("aria-label", nextLabel);
    themeEl.title = nextLabel;
  }
}
