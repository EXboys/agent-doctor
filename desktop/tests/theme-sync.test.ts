import assert from "node:assert/strict";
import { describe, it, beforeEach } from "node:test";
import { parseHTML } from "linkedom";

const { document, window } = parseHTML("<html><body></body></html>");
(globalThis as any).document = document;
(globalThis as any).window = window;

const storage = new Map<string, string>();
Object.defineProperty(window, "localStorage", {
  configurable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => void storage.set(key, value),
    removeItem: (key: string) => void storage.delete(key),
  },
});

let systemDark = false;
const mediaListeners = new Set<() => void>();
Object.defineProperty(window, "matchMedia", {
  configurable: true,
  value: (query: string) => ({
    matches: query.includes("dark") ? systemDark : false,
    addEventListener: (_: string, fn: () => void) => mediaListeners.add(fn),
    removeEventListener: (_: string, fn: () => void) => mediaListeners.delete(fn),
  }),
});

const theme = await import("../src/theme");
const chatTheme = await import("../src/chat/theme");

beforeEach(() => {
  storage.clear();
  systemDark = false;
  delete document.documentElement.dataset.theme;
});

describe("shared app theme", () => {
  it("keeps the Ask storage key so an existing choice carries over", () => {
    assert.equal(theme.APP_THEME_KEY, "ad.ask.theme");
    storage.set("ad.ask.theme", "dark");
    assert.equal(theme.readThemePreference(), "dark");
    assert.equal(chatTheme.readThemePreference(), "dark");
  });

  it("falls back to system for missing or unknown values", () => {
    assert.equal(theme.readThemePreference(), "system");
    storage.set("ad.ask.theme", "sepia");
    assert.equal(theme.readThemePreference(), "system");
    assert.equal(theme.normalizeThemePreference(null), "system");
  });

  it("resolves system from the OS and explicit choices directly", () => {
    assert.equal(theme.resolveTheme("system", true), "dark");
    assert.equal(theme.resolveTheme("system", false), "light");
    assert.equal(theme.resolveTheme("light", true), "light");
    assert.equal(theme.resolveTheme("dark", false), "dark");
  });

  it("paints the resolved theme and saves the preference", () => {
    systemDark = true;
    theme.applyThemePreference("system");
    assert.equal(document.documentElement.dataset.theme, "dark");
    assert.equal(storage.get("ad.ask.theme"), "system");

    theme.applyThemePreference("light");
    assert.equal(document.documentElement.dataset.theme, "light");
    assert.equal(storage.get("ad.ask.theme"), "light");
    assert.equal(document.documentElement.style.colorScheme, "light");
  });

  it("follows a change saved by another window without writing it back", () => {
    theme.applyThemePreference("light");
    storage.set("ad.ask.theme", "dark");
    theme.syncThemeFromStorage();
    assert.equal(document.documentElement.dataset.theme, "dark");
    assert.equal(storage.get("ad.ask.theme"), "dark");
  });

  it("toggles to the opposite of what is on screen", () => {
    assert.equal(theme.nextToggledTheme("dark"), "light");
    assert.equal(theme.nextToggledTheme("light"), "dark");
  });

  it("marks the Ask settings choice for the shared preference", () => {
    document.body.innerHTML = ["light", "dark", "system"]
      .map((value) => '<button data-settings-theme="' + value + '"></button>')
      .join("");
    theme.applyThemePreference("dark");
    const on = Array.from(document.querySelectorAll<HTMLElement>("[data-settings-theme]"))
      .filter((button) => button.classList.contains("is-on"))
      .map((button) => button.dataset.settingsTheme);
    assert.deepEqual(on, ["dark"]);
  });

  it("keeps the Ask theme helpers compatible", () => {
    chatTheme.applyThemePreference("dark");
    assert.equal(chatTheme.currentChatTheme(), "dark");
    assert.equal(chatTheme.readStoredChatTheme(), "dark");
    chatTheme.applyChatTheme("light", null);
    assert.equal(document.documentElement.dataset.theme, "light");
    assert.equal(storage.get("ad.ask.theme"), "light");
    chatTheme.applyThemePreference("system");
    assert.equal(chatTheme.readStoredChatTheme(), null);
  });
});
