/**
 * Free-form `user.css` layer (`~/.agent-doctor/custom/user.css`).
 *
 * The stylesheet is injected as `<style id="ad-user-css">` at the end of
 * `<head>`, after the app styles and the manifest tokens. Stable
 * `data-ad="..."` attributes mark the regions users may target.
 */
import { listen } from "@tauri-apps/api/event";
import { getLocale } from "../i18n";
import {
  type UiCustomization,
  type UiCustomState,
  uiCustomClearUserCss,
  uiCustomLoad,
  uiCustomSetUserCssEnabled,
} from "../ipc";

export const USER_CSS_STYLE_ID = "ad-user-css";
export const USER_CSS_CHANGED_EVENT = "ui-custom-user-css-changed";

/** Stable selectors promised to users and to the built-in agent. */
export const USER_CSS_HOOKS: readonly string[] = [
  "app",
  "shell",
  "sidebar",
  "sessions",
  "resources",
  "main",
  "topbar",
  "messages",
  "message-user",
  "message-assistant",
  "bubble-user",
  "bubble-assistant",
  "composer",
  "composer-box",
  "composer-input",
  "settings",
  "settings-button",
];

const USER_CSS_LABELS = {
  zh: {
    title: "自定义样式（user.css）",
    hint: "进阶布局和样式写在 ~/.agent-doctor/custom/user.css，可以直接让助手帮你写。关掉后内容会保留；如果样式把设置藏起来了，可以从托盘菜单关闭自定义样式。",
    clear: "清空样式",
    cleared: "已清空自定义样式。",
    on: "已启用自定义样式。",
    off: "已关闭自定义样式，内容已保留。",
  },
  en: {
    title: "Custom styles (user.css)",
    hint: "Advanced layout and styling live in ~/.agent-doctor/custom/user.css; you can ask the assistant to write it. Turning it off keeps the file. If a style hides Settings, turn custom styles off from the tray menu.",
    clear: "Clear styles",
    cleared: "Custom styles cleared.",
    on: "Custom styles enabled.",
    off: "Custom styles disabled; the file is kept.",
  },
} as const;

function label(key: keyof (typeof USER_CSS_LABELS)["zh"]): string {
  return USER_CSS_LABELS[getLocale() === "en" ? "en" : "zh"][key];
}

function renderUserCssLabels(): void {
  if (typeof document === "undefined") return;
  const row = document.querySelector<HTMLElement>("#chat-custom-user-css-row");
  if (!row) return;
  const title = row.querySelector<HTMLElement>(".chat-settings-copy strong");
  const hint = row.querySelector<HTMLElement>(".chat-settings-copy span");
  const clear = row.querySelector<HTMLElement>("#chat-custom-user-css-clear");
  if (title) title.textContent = label("title");
  if (hint) hint.textContent = label("hint");
  if (clear) clear.textContent = label("clear");
}

let lastApplied: string | null = null;

/** Inject, update or remove the user stylesheet. Disabled or empty CSS removes it. */
export function applyUserCss(
  css: string | null | undefined,
  enabled: boolean,
  doc: Document | undefined = typeof document === "undefined" ? undefined : document,
): void {
  if (!doc) return;
  const text = enabled && css && css.trim() ? css : "";
  const existing = doc.getElementById(USER_CSS_STYLE_ID) as HTMLStyleElement | null;
  if (!text) {
    existing?.remove();
    lastApplied = "";
    return;
  }
  const style = existing ?? doc.createElement("style");
  if (!existing) {
    style.id = USER_CSS_STYLE_ID;
    (doc.head ?? doc.documentElement).appendChild(style);
  } else if (style.parentNode === doc.head && doc.head && doc.head.lastElementChild !== style) {
    // Keep it last so it wins over app styles added later.
    doc.head.appendChild(style);
  }
  if (style.textContent !== text) style.textContent = text;
  lastApplied = text;
}

/** Called from `applyState` after every load, save, undo, reset or chat edit. */
export function syncUserCssFromState(state: Pick<UiCustomState, "user_css" | "user_css_enabled">): void {
  applyUserCss(state.user_css ?? "", state.user_css_enabled ?? true);
  renderUserCssControls(state);
}

function renderUserCssControls(state: Pick<UiCustomState, "user_css" | "user_css_enabled">): void {
  if (typeof document === "undefined") return;
  const toggle = document.querySelector<HTMLInputElement>("#chat-custom-user-css-toggle");
  const hasCss = Boolean(state.user_css && state.user_css.trim());
  if (toggle) {
    toggle.checked = state.user_css_enabled ?? true;
    toggle.disabled = !hasCss;
  }
  const clear = document.querySelector<HTMLButtonElement>("#chat-custom-user-css-clear");
  if (clear) clear.disabled = !hasCss;
}

function showStatus(message: string, isError = false): void {
  const el = document.querySelector<HTMLElement>("#chat-custom-status");
  if (!el) return;
  el.textContent = message;
  el.hidden = !message;
  el.classList.toggle("is-error", isError);
}

async function official(): Promise<UiCustomization> {
  const { officialUiDefaults } = await import("./ui-custom");
  return officialUiDefaults("");
}

/** Re-read `user.css` from disk (tray escape hatch, external edits by the agent). */
export async function reloadUserCss(): Promise<void> {
  try {
    const state = await uiCustomLoad(await official());
    syncUserCssFromState(state);
  } catch {
    // Keep whatever is currently applied if the backend is unavailable.
  }
}

export function bindUserCss(): void {
  renderUserCssLabels();
  const toggle = document.querySelector<HTMLInputElement>("#chat-custom-user-css-toggle");
  toggle?.addEventListener("change", () => {
    const enabled = toggle.checked;
    void official()
      .then((o) => uiCustomSetUserCssEnabled(o, enabled))
      .then((state) => {
        syncUserCssFromState(state);
        showStatus(label(enabled ? "on" : "off"));
      })
      .catch((error) => {
        toggle.checked = !enabled;
        showStatus(String(error instanceof Error ? error.message : error), true);
      });
  });
  document
    .querySelector<HTMLButtonElement>("#chat-custom-user-css-clear")
    ?.addEventListener("click", () => {
      void official()
        .then((o) => uiCustomClearUserCss(o))
        .then((state) => {
          syncUserCssFromState(state);
          showStatus(label("cleared"));
        })
        .catch((error) => showStatus(String(error instanceof Error ? error.message : error), true));
    });

  void listen(USER_CSS_CHANGED_EVENT, () => {
    void reloadUserCss();
  }).catch(() => undefined);

  // The built-in agent may edit user.css directly on disk; pick it up when the
  // window regains focus instead of polling.
  if (typeof window !== "undefined") {
    window.addEventListener("focus", () => {
      void reloadUserCss();
    });
  }
}

/** Test helper: last CSS text applied through `applyUserCss`. */
export function lastAppliedUserCss(): string | null {
  return lastApplied;
}
