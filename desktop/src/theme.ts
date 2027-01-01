/**
 * One Light / Dark / System preference shared by the toolbox, the Ask window
 * and the side capsule. The key is the one Ask already used ("ad.ask.theme"),
 * so an existing choice carries over. Each window paints
 * html[data-theme="light" | "dark"] (resolved when the preference is "system").
 * A missing or unknown value starts in dark.
 */
export const APP_THEME_KEY = "ad.ask.theme";
export const APP_THEME_EVENT = "app-theme-changed";

export type ThemePreference = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";

export const DEFAULT_THEME_PREFERENCE: ThemePreference = "dark";

export function normalizeThemePreference(value: unknown): ThemePreference {
  return value === "light" || value === "dark" || value === "system" ? value : DEFAULT_THEME_PREFERENCE;
}

export function resolveTheme(preference: ThemePreference, systemDark: boolean): ResolvedTheme {
  if (preference === "system") return systemDark ? "dark" : "light";
  return preference;
}

/** Sun / moon button: switch to the opposite of what is on screen now. */
export function nextToggledTheme(current: ResolvedTheme): ResolvedTheme {
  return current === "dark" ? "light" : "dark";
}

export function readThemePreference(): ThemePreference {
  try {
    return normalizeThemePreference(window.localStorage.getItem(APP_THEME_KEY));
  } catch {
    return DEFAULT_THEME_PREFERENCE;
  }
}

export function systemPrefersDark(): boolean {
  try {
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch {
    return false;
  }
}

export function systemTheme(): ResolvedTheme {
  return systemPrefersDark() ? "dark" : "light";
}

export function readStoredTheme(): ResolvedTheme | null {
  const saved = readThemePreference();
  return saved === "system" ? null : saved;
}

export function currentTheme(): ResolvedTheme {
  return document.documentElement.dataset.theme === "dark" ? "dark" : "light";
}

type ThemeListener = (preference: ThemePreference, resolved: ResolvedTheme) => void;
const listeners = new Set<ThemeListener>();

export function onThemeApplied(listener: ThemeListener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function paint(preference: ThemePreference): ResolvedTheme {
  const theme = resolveTheme(preference, systemPrefersDark());
  document.documentElement.dataset.theme = theme;
  document.documentElement.style.colorScheme = theme;
  syncSettingsChoices(preference);
  for (const listener of listeners) listener(preference, theme);
  return theme;
}

function hasTauri(): boolean {
  return Boolean((window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__);
}

function syncNativeChrome(preference: ThemePreference): void {
  // Only the toolbox pins a light macOS appearance; it asks the backend to
  // follow the shared preference. Plain browsers (tests) have no Tauri.
  if (!hasTauri()) return;
  void import("./ipc/settings")
    .then(({ setAppTheme }) => setAppTheme(preference))
    .catch(() => {});
}

function broadcast(preference: ThemePreference): void {
  if (!hasTauri()) return;
  void import("@tauri-apps/api/event")
    .then(({ emit }) => emit(APP_THEME_EVENT, { preference }))
    .catch(() => {});
}

/** Paint this window; with persist, save the choice and tell every other window. */
export function applyThemePreference(preference: ThemePreference, persist = true): void {
  paint(preference);
  syncNativeChrome(preference);
  if (!persist) return;
  try {
    window.localStorage.setItem(APP_THEME_KEY, preference);
  } catch {
    /* ignore */
  }
  broadcast(preference);
}

/** Re-read the saved preference and repaint without writing it back. */
export function syncThemeFromStorage(): void {
  const preference = readThemePreference();
  paint(preference);
  syncNativeChrome(preference);
}

/** Ask settings -> appearance shows the shared preference, wherever it changed. */
function syncSettingsChoices(preference: ThemePreference): void {
  document.querySelectorAll<HTMLElement>("[data-settings-theme]").forEach((button) => {
    const on = button.dataset.settingsTheme === preference;
    button.classList.toggle("is-on", on);
    button.setAttribute("aria-selected", on ? "true" : "false");
  });
}

let systemListener: (() => void) | null = null;

export function watchSystemTheme(): void {
  let media: MediaQueryList;
  try {
    media = window.matchMedia("(prefers-color-scheme: dark)");
  } catch {
    return;
  }
  if (systemListener) media.removeEventListener("change", systemListener);
  systemListener = () => {
    if (readThemePreference() === "system") syncThemeFromStorage();
  };
  media.addEventListener("change", systemListener);
}

let bound = false;

/**
 * Boot one window: paint the saved preference, follow system changes, and
 * follow changes made in the other windows (storage event + Tauri event,
 * because separate WKWebView windows do not always deliver storage events).
 */
export function bindAppTheme(): void {
  syncThemeFromStorage();
  if (bound) return;
  bound = true;
  watchSystemTheme();
  window.addEventListener("storage", (event) => {
    if (event.key && event.key !== APP_THEME_KEY) return;
    syncThemeFromStorage();
  });
  if (!hasTauri()) return;
  void import("@tauri-apps/api/event")
    .then(({ listen }) => listen(APP_THEME_EVENT, () => syncThemeFromStorage()))
    .catch(() => {});
}
