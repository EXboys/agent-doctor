import { getLocale, setCustomCopyOverrides, t, type MessageKey } from "../i18n";
import {
  type PendingUiUpdate,
  type UiCustomization,
  type UiCustomState,
  type UiThemePalette,
  uiCustomAgentMerge,
  uiCustomApplyPrompt,
  uiCustomLoad,
  uiCustomReset,
  uiCustomResolveUpdate,
  uiCustomSave,
  uiCustomUndo,
} from "../ipc";
import { readAppVersion } from "../updater";
import { applySettingsShellToDom, officialSettingsShell } from "./settings-shell";
import { currentChatTheme } from "./theme";

/** Called after a customization is applied so an open settings page can re-filter nav. */
let onUiCustomizationApplied: (() => void) | null = null;

export function setOnUiCustomizationApplied(cb: (() => void) | null): void {
  onUiCustomizationApplied = cb;
}

const SETTINGS_NAV_I18N: Record<string, MessageKey> = {
  appearance: "chat.settingsAppearance",
  conversation: "chat.settingsConversation",
  phrases: "chat.settingsPhrases",
  control: "chat.settingsControl",
  phone: "chat.settingsChannel",
  language: "chat.settingsLanguage",
  archive: "chat.settingsArchive",
  feedback: "chat.feedbackTitle",
  about: "chat.settingsAbout",
};

const SETTINGS_ITEM_I18N: Record<string, MessageKey> = {
  theme: "chat.settingsTheme",
  island: "chat.settingsIsland",
  island_idle: "chat.settingsHideIdle",
  read_comfort: "chat.settingsReadComfort",
  custom_shell: "chat.customTitle",
  voice: "chat.settingsVoice",
  enter_send: "chat.settingsEnterSend",
  phrases: "chat.settingsPhrases",
  phrases_list: "chat.settingsPhrases",
  import_chat: "chat.importHistory",
  archived: "chat.settingsArchive",
  read_image: "chat.readImageText",
  auto_approve: "chat.settingsAutoApprove",
  knowledge_sync: "chat.settingsKnowledgeSync",
  computer: "chat.settingsComputer",
  browser: "chat.settingsBrowser",
  phone_qr: "chat.settingsPhoneDownload",
  phone_channel: "chat.settingsChannel",
  phone_node: "chat.settingsNode",
  phone_node_relax: "chat.settingsNodeRelax",
  phone_transcript: "chat.settingsTranscript",
  language: "chat.settingsLanguageLabel",
  about_version: "chat.settingsVersion",
  feedback: "chat.feedbackTitle",
};

/** Map a conflict field path to one beginner-facing label. */
export function plainConflictLabel(field: string): string {
  const f = field.trim();
  if (f.includes(".accent")) return t("chat.customAccent");
  if (f.endsWith(".bg") || f.includes(".bg.")) return t("chat.customFieldBg");
  if (f.includes(".text") || f.includes(".muted") || f.includes("user_bubble")) {
    return t("chat.customFieldText");
  }
  if (f.includes("radius_px")) return t("chat.customFieldRadius");
  if (f.includes("font_scale")) return t("chat.customFieldFont");
  if (f.includes("side_width")) return t("chat.customSideWidth");
  if (f.includes("content_width")) return t("chat.customFieldContentWidth");
  if (f.includes("density")) return t("chat.customDensity");
  if (f.startsWith("copy_")) return t("chat.customFieldCopy");

  const nav = f.match(/^settings\.nav\.([^.]+)/);
  if (nav?.[1]) {
    const key = SETTINGS_NAV_I18N[nav[1]];
    const name = key ? t(key) : nav[1];
    return t("chat.customFieldSettingsNav", { name });
  }
  const item = f.match(/^settings\.items\.([^.]+)/);
  if (item?.[1]) {
    const key = SETTINGS_ITEM_I18N[item[1]];
    const name = key ? t(key) : item[1];
    return t("chat.customFieldSettingsItem", { name });
  }
  return t("chat.customFieldOther");
}

/** Unique plain labels for a conflict list, joined for the update card. */
export function describeConflictItems(fields: string[]): string {
  const seen = new Set<string>();
  const labels: string[] = [];
  for (const field of fields) {
    const label = plainConflictLabel(field);
    if (seen.has(label)) continue;
    seen.add(label);
    labels.push(label);
    if (labels.length >= 4) break;
  }
  if (!labels.length) return "";
  const join = getLocale() === "en" ? ", " : "、";
  return labels.join(join);
}

/** Official defaults matching `styles/chat/base.css` (used as 3-way merge baseline). */
export function officialUiDefaults(appVersion = ""): UiCustomization {
  return {
    schema_version: 1,
    base_app_version: appVersion,
    appearance: {
      light: {
        bg: "#f8f8f8",
        panel: "#ffffff",
        side_bg: "#f5f5f5",
        composer_bg: "#ffffff",
        text: "#262626",
        muted: "#737373",
        accent: "#2f6fed",
        user_bubble: "#ececec",
      },
      dark: {
        bg: "#171717",
        panel: "#1f1f1f",
        side_bg: "#232323",
        composer_bg: "#262626",
        text: "#d4d4d4",
        muted: "#9d9d9d",
        accent: "#8eb4ff",
        user_bubble: "#262626",
      },
      radius_px: 14,
      font_scale: 1,
    },
    layout: {
      side_width_px: 250,
      content_width_px: 1080,
      density: "comfortable",
    },
    settings: officialSettingsShell(),
    copy_zh: {},
    copy_en: {},
  };
}

const PALETTE_VAR_MAP: Array<[keyof UiThemePalette, string]> = [
  ["bg", "--bg"],
  ["bg", "--main-bg"],
  ["panel", "--panel"],
  ["side_bg", "--side-bg"],
  ["composer_bg", "--composer-bg"],
  ["text", "--text"],
  ["muted", "--muted"],
  ["accent", "--accent"],
  ["user_bubble", "--user-bubble"],
];

let currentState: UiCustomState | null = null;
let cachedVersion = "";
let i18nRefreshCb: (() => void) | null = null;
let themeObserver: MutationObserver | null = null;

function setOrClearVar(root: HTMLElement, name: string, value: string | null | undefined): void {
  if (value && value.trim()) {
    root.style.setProperty(name, value.trim());
  } else {
    root.style.removeProperty(name);
  }
}

/** Apply customization tokens to `document.documentElement` and i18n dictionary. */
export function applyUiCustomization(
  custom: UiCustomization,
  theme: "light" | "dark" = currentChatTheme(),
  onI18nRefresh?: (() => void) | null,
): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  const palette = theme === "dark" ? custom.appearance.dark : custom.appearance.light;
  const defaults = officialUiDefaults(custom.base_app_version);
  const defaultPalette = theme === "dark" ? defaults.appearance.dark : defaults.appearance.light;

  for (const [key, cssVar] of PALETTE_VAR_MAP) {
    const val = palette[key];
    // Only override CSS custom property when it differs from official default so
    // native theme switching / media queries stay clean for untouched tokens.
    if (val && val !== defaultPalette[key]) {
      setOrClearVar(root, cssVar, val);
    } else {
      root.style.removeProperty(cssVar);
    }
  }

  if (
    typeof custom.appearance.radius_px === "number" &&
    custom.appearance.radius_px !== defaults.appearance.radius_px
  ) {
    root.style.setProperty("--radius", `${custom.appearance.radius_px}px`);
  } else {
    root.style.removeProperty("--radius");
  }

  if (
    typeof custom.appearance.font_scale === "number" &&
    Math.abs(custom.appearance.font_scale - 1) > 0.005
  ) {
    root.style.fontSize = `${Math.round(custom.appearance.font_scale * 100)}%`;
  } else {
    root.style.removeProperty("font-size");
  }

  if (
    typeof custom.layout.side_width_px === "number" &&
    custom.layout.side_width_px !== defaults.layout.side_width_px
  ) {
    root.style.setProperty("--chat-side-w", `${custom.layout.side_width_px}px`);
  } else {
    root.style.removeProperty("--chat-side-w");
  }

  if (
    typeof custom.layout.content_width_px === "number" &&
    custom.layout.content_width_px !== defaults.layout.content_width_px
  ) {
    root.style.setProperty("--chat-content-w", `${custom.layout.content_width_px}px`);
  } else {
    root.style.removeProperty("--chat-content-w");
  }

  const density = custom.layout.density;
  if (density === "compact" || density === "spacious") {
    root.dataset.density = density;
  } else {
    delete root.dataset.density;
  }

  setCustomCopyOverrides(custom.copy_zh ?? {}, custom.copy_en ?? {});
  applySettingsShellToDom(custom);
  onI18nRefresh?.();
}

export function currentUiCustomization(): UiCustomization | null {
  return currentState?.active ?? null;
}

function ensureThemeWatcher(): void {
  if (themeObserver || typeof MutationObserver === "undefined") return;
  themeObserver = new MutationObserver(() => {
    if (currentState) {
      applyUiCustomization(currentState.active, currentChatTheme(), null);
    }
  });
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme"],
  });
}

function applyState(state: UiCustomState): void {
  currentState = state;
  applyUiCustomization(state.active, currentChatTheme(), i18nRefreshCb);
  renderCustomControls(state);
  void import("./user-css").then((m) => m.syncUserCssFromState(state));
  onUiCustomizationApplied?.();
}

/** Re-read manifest + CSS from disk after an L1 hot-reload event. */
export async function reloadUiCustomizationFromDisk(): Promise<void> {
  if (!i18nRefreshCb) return;
  try {
    const state = await uiCustomLoad(officialUiDefaults(cachedVersion));
    applyState(state);
  } catch {
    // Keep the last applied tokens when the file is momentarily invalid.
  }
}

/** Load customization from `~/.agent-doctor/custom/` and reconcile on version upgrades. */
export async function bootUiCustomization(onI18nRefresh: () => void): Promise<void> {
  i18nRefreshCb = onI18nRefresh;
  ensureThemeWatcher();
  try {
    cachedVersion = await readAppVersion().catch(() => "");
    const state = await uiCustomLoad(officialUiDefaults(cachedVersion));
    applyState(state);
  } catch {
    // Never block app boot if custom directory is unavailable.
  }
}

/** Apply a natural-language UI customization directly from the main chat box. */
export async function applyUiCustomFromChat(prompt: string): Promise<{ summary: string }> {
  const base = currentState?.active ?? officialUiDefaults(cachedVersion);
  try {
    const res = await uiCustomApplyPrompt(
      officialUiDefaults(cachedVersion),
      base,
      prompt,
      getLocale(),
    );
    applyState(res.state);
    return { summary: res.summary || t("chat.customSaved") };
  } catch (error) {
    throw new Error(formatCustomError(error));
  }
}

/** Undo the previous UI customization directly from a chat reply button or prompt. */
export async function undoUiCustomFromChat(): Promise<void> {
  try {
    const next = await uiCustomUndo(officialUiDefaults(cachedVersion));
    applyState(next);
  } catch (error) {
    throw new Error(formatCustomError(error));
  }
}

/** Reset UI customization back to official defaults from the main chat box. */
export async function resetUiCustomFromChat(): Promise<void> {
  try {
    const next = await uiCustomReset(officialUiDefaults(cachedVersion));
    applyState(next);
  } catch (error) {
    throw new Error(formatCustomError(error));
  }
}

function formatCustomError(error: unknown): string {
  const raw = String(error instanceof Error ? error.message : error);
  if (/not found/i.test(raw) && /ui_custom_/i.test(raw)) {
    return getLocale() === "en"
      ? "Restart the app once to finish enabling UI customization saving."
      : "客户端后端还没重启，重新打开应用后即可持久化保存定制。";
  }
  return raw;
}

function showStatus(message: string, isError = false): void {
  const el = document.querySelector<HTMLElement>("#chat-custom-status");
  if (!el) return;
  el.textContent = message;
  el.hidden = !message;
  el.classList.toggle("is-error", isError);
}

function renderPendingUpdate(pending: PendingUiUpdate | null | undefined): void {
  const box = document.querySelector<HTMLElement>("#chat-custom-update");
  if (!box) return;
  if (!pending || !pending.conflicts.length) {
    box.hidden = true;
    return;
  }
  box.hidden = false;
  const hint = box.querySelector<HTMLElement>("#chat-custom-update-hint");
  if (hint) {
    const items = describeConflictItems(pending.conflicts.map((c) => c.field));
    hint.textContent = items
      ? t("chat.customUpdateHint", { items })
      : t("chat.customUpdateHintFallback");
  }
  const draftBox = box.querySelector<HTMLElement>("#chat-custom-update-draft");
  const draftSummary = box.querySelector<HTMLElement>("#chat-custom-update-draft-summary");
  if (draftBox && draftSummary) {
    if (pending.agent_draft && pending.agent_summary) {
      draftBox.hidden = false;
      draftSummary.textContent = pending.agent_summary;
    } else {
      draftBox.hidden = true;
      draftSummary.textContent = "";
    }
  }
}

function renderCustomControls(state: UiCustomState): void {
  const theme = currentChatTheme();
  const palette = theme === "dark" ? state.active.appearance.dark : state.active.appearance.light;
  const accentVal = (palette.accent ?? (theme === "dark" ? "#8eb4ff" : "#2f6fed")).toLowerCase();
  const accentInput = document.querySelector<HTMLInputElement>("#chat-custom-accent");
  if (accentInput && /^#[0-9a-f]{6}$/i.test(accentVal)) {
    accentInput.value = accentVal;
  }
  document.querySelectorAll<HTMLButtonElement>("[data-custom-swatch]").forEach((btn) => {
    const on = (btn.dataset.customSwatch ?? "").toLowerCase() === accentVal;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-checked", on ? "true" : "false");
  });

  const sideInput = document.querySelector<HTMLInputElement>("#chat-custom-side-width");
  const sideVal = document.querySelector<HTMLElement>("#chat-custom-side-width-val");
  const width = state.active.layout.side_width_px ?? 250;
  if (sideInput) sideInput.value = String(width);
  if (sideVal) sideVal.textContent = `${width}px`;

  const density = state.active.layout.density ?? "comfortable";
  document.querySelectorAll<HTMLButtonElement>("[data-custom-density]").forEach((btn) => {
    const on = btn.dataset.customDensity === density;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  });

  const undoBtn = document.querySelector<HTMLButtonElement>("#chat-custom-undo");
  if (undoBtn) {
    undoBtn.disabled = state.undo_count <= 0;
  }
  const resetBtn = document.querySelector<HTMLButtonElement>("#chat-custom-reset");
  if (resetBtn) {
    resetBtn.disabled = !state.has_customization;
  }

  renderPendingUpdate(state.pending_update);
  if (state.recovery_notice) {
    showStatus(state.recovery_notice, true);
  }
}

/** Bind controls inside Settings → Appearance → Custom appearance. */
export function bindUiCustomSettings(): void {
  const card = document.querySelector<HTMLElement>(".chat-custom-card");
  if (card?.dataset.uiCustomBound === "1") return;
  if (card) card.dataset.uiCustomBound = "1";
  const promptInput = document.querySelector<HTMLInputElement>("#chat-custom-prompt");
  const promptBtn = document.querySelector<HTMLButtonElement>("#chat-custom-prompt-apply");
  const accentInput = document.querySelector<HTMLInputElement>("#chat-custom-accent");
  const sideInput = document.querySelector<HTMLInputElement>("#chat-custom-side-width");
  const sideVal = document.querySelector<HTMLElement>("#chat-custom-side-width-val");
  const undoBtn = document.querySelector<HTMLButtonElement>("#chat-custom-undo");
  const resetBtn = document.querySelector<HTMLButtonElement>("#chat-custom-reset");

  const runPrompt = async () => {
    const text = promptInput?.value.trim() ?? "";
    if (!text || !promptBtn) return;
    const base = currentState?.active ?? officialUiDefaults(cachedVersion);
    promptBtn.disabled = true;
    const orig = promptBtn.textContent ?? "";
    promptBtn.textContent = t("chat.customPromptWorking");
    showStatus("");
    try {
      const res = await uiCustomApplyPrompt(
        officialUiDefaults(cachedVersion),
        base,
        text,
        getLocale(),
      );
      applyState(res.state);
      if (promptInput) promptInput.value = "";
      showStatus(res.summary || t("chat.customSaved"));
    } catch (error) {
      showStatus(formatCustomError(error), true);
    } finally {
      promptBtn.disabled = false;
      promptBtn.textContent = orig || t("chat.customPromptApply");
    }
  };

  promptBtn?.addEventListener("click", () => {
    void runPrompt();
  });
  promptInput?.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.isComposing) {
      event.preventDefault();
      void runPrompt();
    }
  });

  const applyAccent = (color: string) => {
    const base = structuredClone(currentState?.active ?? officialUiDefaults(cachedVersion));
    const theme = currentChatTheme();
    if (theme === "dark") {
      base.appearance.dark.accent = color;
    } else {
      base.appearance.light.accent = color;
    }
    applyUiCustomization(base, theme, null);
    document.querySelectorAll<HTMLButtonElement>("[data-custom-swatch]").forEach((btn) => {
      const on = (btn.dataset.customSwatch ?? "").toLowerCase() === color.toLowerCase();
      btn.classList.toggle("is-on", on);
      btn.setAttribute("aria-checked", on ? "true" : "false");
    });
    void uiCustomSave(
      officialUiDefaults(cachedVersion),
      base,
      `调整主题强调色为 ${color}`,
      `强调色改为 ${color}`,
    )
      .then((next) => {
        applyState(next);
        showStatus(t("chat.customSaved"));
      })
      .catch((error) => showStatus(formatCustomError(error), true));
  };

  accentInput?.addEventListener("change", () => {
    applyAccent(accentInput.value);
  });
  document.querySelectorAll<HTMLButtonElement>("[data-custom-swatch]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const color = btn.dataset.customSwatch;
      if (color) applyAccent(color);
    });
  });

  sideInput?.addEventListener("input", () => {
    const width = Number(sideInput.value);
    if (sideVal) sideVal.textContent = `${width}px`;
    document.documentElement.style.setProperty("--chat-side-w", `${width}px`);
  });

  sideInput?.addEventListener("change", () => {
    const width = Number(sideInput.value);
    const base = structuredClone(currentState?.active ?? officialUiDefaults(cachedVersion));
    base.layout.side_width_px = width;
    applyUiCustomization(base, currentChatTheme(), null);
    void uiCustomSave(
      officialUiDefaults(cachedVersion),
      base,
      `侧栏宽度调整为 ${width}px`,
      `侧栏宽度设为 ${width}px`,
    )
      .then((next) => {
        applyState(next);
        showStatus(t("chat.customSaved"));
      })
      .catch((error) => showStatus(formatCustomError(error), true));
  });

  document.querySelectorAll<HTMLButtonElement>("[data-custom-density]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const density = btn.dataset.customDensity;
      if (density !== "compact" && density !== "comfortable" && density !== "spacious") return;
      const base = structuredClone(currentState?.active ?? officialUiDefaults(cachedVersion));
      base.layout.density = density;
      applyUiCustomization(base, currentChatTheme(), null);
      void uiCustomSave(
        officialUiDefaults(cachedVersion),
        base,
        `界面松紧度设为 ${density}`,
        `界面松紧度改为 ${density}`,
      )
        .then((next) => {
          applyState(next);
          showStatus(t("chat.customSaved"));
        })
        .catch((error) => showStatus(formatCustomError(error), true));
    });
  });

  undoBtn?.addEventListener("click", () => {
    void uiCustomUndo(officialUiDefaults(cachedVersion))
      .then((next) => {
        applyState(next);
        showStatus(t("chat.customUndoDone"));
      })
      .catch((error) => showStatus(formatCustomError(error), true));
  });

  resetBtn?.addEventListener("click", () => {
    void uiCustomReset(officialUiDefaults(cachedVersion))
      .then((next) => {
        applyState(next);
        showStatus(t("chat.customResetDone"));
      })
      .catch((error) => showStatus(formatCustomError(error), true));
  });

  // Update conflict resolution actions
  const agentMergeBtn = document.querySelector<HTMLButtonElement>("#chat-custom-update-agent");
  agentMergeBtn?.addEventListener("click", async () => {
    if (!agentMergeBtn) return;
    agentMergeBtn.disabled = true;
    const orig = agentMergeBtn.textContent ?? "";
    agentMergeBtn.textContent = t("chat.customUpdateAgentWorking");
    showStatus("");
    try {
      const updated = await uiCustomAgentMerge(getLocale());
      if (currentState) {
        currentState.pending_update = updated;
      }
      renderPendingUpdate(updated);
      if (updated.agent_draft) {
        // Live preview the merged draft right away.
        applyUiCustomization(updated.agent_draft, currentChatTheme(), i18nRefreshCb);
      }
    } catch (error) {
      showStatus(formatCustomError(error), true);
    } finally {
      agentMergeBtn.disabled = false;
      agentMergeBtn.textContent = orig || t("chat.customUpdateAgent");
    }
  });

  const bindResolve = (selector: string, choice: "keep_user" | "use_incoming" | "apply_draft") => {
    document.querySelector<HTMLButtonElement>(selector)?.addEventListener("click", () => {
      void uiCustomResolveUpdate(choice)
        .then((next) => {
          applyState(next);
          showStatus(t("chat.customUpdateResolved"));
        })
        .catch((error) => showStatus(formatCustomError(error), true));
    });
  };
  bindResolve("#chat-custom-update-keep", "keep_user");
  bindResolve("#chat-custom-update-incoming", "use_incoming");
  bindResolve("#chat-custom-update-apply-draft", "apply_draft");
}
