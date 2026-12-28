import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { getLocale, t } from "../i18n";
import {
  computerAddAppNote,
  computerGetAppNotes,
  computerGetCompanion,
  computerGetMode,
  computerGetPrivacy,
  computerGetReadiness,
  computerGetWhisperLocal,
  computerProbeWhisperLocal,
  computerRecentClocks,
  computerRemoveAppNote,
  computerSetCompanion,
  computerSetMode,
  computerSetPrivacy,
  computerSetWhisperLocal,
  type AppNotesConfig,
  type ComputerClockRecord,
  type ComputerCompanion,
  type ComputerMode,
  type ComputerPrivacy,
  type ComputerReadiness,
  type ReadinessProblem,
  type WhisperLocalConfig,
} from "../ipc";
import { openMacAccessibility } from "./computer-grant";
import { computerTakeoverApplies, paintComputerTakeoverRow } from "./computer-takeover";
import { readVoicePttAutoSpeak, writeVoicePttAutoSpeak } from "./voice/route";

const modeHintEl = () => document.querySelector<HTMLElement>("#chat-settings-computer-mode-hint");
const modeFeedbackEl = () => document.querySelector<HTMLElement>("#chat-settings-mode-feedback");
const readinessSummaryEl = () => document.querySelector<HTMLElement>("#chat-settings-readiness-summary");
const readinessListEl = () => document.querySelector<HTMLElement>("#chat-settings-readiness-list");
const readinessRefreshEl = () => document.querySelector<HTMLButtonElement>("#chat-settings-readiness-refresh");
const privacyDefaultsEl = () => document.querySelector<HTMLInputElement>("#chat-settings-privacy-defaults");
const privacyStrictEl = () => document.querySelector<HTMLInputElement>("#chat-settings-privacy-strict");
const privacyInputEl = () => document.querySelector<HTMLInputElement>("#chat-settings-privacy-input");
const privacyAddEl = () => document.querySelector<HTMLButtonElement>("#chat-settings-privacy-add");
const privacyFeedbackEl = () => document.querySelector<HTMLElement>("#chat-settings-privacy-feedback");
const privacyChipsEl = () => document.querySelector<HTMLElement>("#chat-settings-privacy-chips");
const noteAppEl = () => document.querySelector<HTMLInputElement>("#chat-settings-note-app");
const noteTextEl = () => document.querySelector<HTMLInputElement>("#chat-settings-note-text");
const noteSaveEl = () => document.querySelector<HTMLButtonElement>("#chat-settings-note-save");
const noteFeedbackEl = () => document.querySelector<HTMLElement>("#chat-settings-note-feedback");
const notesListEl = () => document.querySelector<HTMLElement>("#chat-settings-notes-list");
const voiceTtsEl = () => document.querySelector<HTMLInputElement>("#chat-settings-voice-tts");
const whisperEnabledEl = () =>
  document.querySelector<HTMLInputElement>("#chat-settings-whisper-enabled");
const whisperUrlEl = () => document.querySelector<HTMLInputElement>("#chat-settings-whisper-url");
const whisperSaveEl = () => document.querySelector<HTMLButtonElement>("#chat-settings-whisper-save");
const whisperProbeEl = () =>
  document.querySelector<HTMLButtonElement>("#chat-settings-whisper-probe");
const whisperFeedbackEl = () =>
  document.querySelector<HTMLElement>("#chat-settings-whisper-feedback");
const clocksRefreshEl = () =>
  document.querySelector<HTMLButtonElement>("#chat-settings-clocks-refresh");
const clocksStatsEl = () => document.querySelector<HTMLElement>("#chat-settings-clocks-stats");
const clocksListEl = () => document.querySelector<HTMLElement>("#chat-settings-clocks-list");
const bannerEl = () => document.querySelector<HTMLElement>("#chat-computer-banner");
const companionEl = () =>
  document.querySelector<HTMLInputElement>("#chat-settings-computer-companion");
const takeoverEl = () =>
  document.querySelector<HTMLInputElement>("#chat-settings-computer-takeover");
const companionFeedbackEl = () =>
  document.querySelector<HTMLElement>("#chat-settings-companion-feedback");

const BANNER_DISMISS_KEY = "agent-doctor.chat.computer-banner-dismissed";

let currentMode: ComputerMode = "background";
let currentCompanion: ComputerCompanion = {
  enabled: true,
  mouse_takeover: true,
};
let computerArmed = false;
let idleBannerDismissedMode: ComputerMode | null = readIdleBannerDismiss();
let armedBannerDismissed = false;
let openControlSettingsHandler: (() => void) | null = null;
let armedListenerBound = false;

let currentPrivacy: ComputerPrivacy = {
  use_default_excludes: true,
  exclude_apps: [],
  strict_single_app: false,
};

let currentWhisper: WhisperLocalConfig = {
  enabled: false,
  base_url: "http://127.0.0.1:8178/v1",
  language: null,
};

function modeHintText(mode: ComputerMode): string {
  switch (mode) {
    case "background":
      return t("chat.computerModeHintBackground");
    case "guide":
      return t("chat.computerModeHintGuide");
    case "dry-run":
      return t("chat.computerModeHintDryRun");
    default:
      return currentCompanion.mouse_takeover
        ? t("chat.computerModeHintDrive")
        : t("chat.computerModeHintDriveEsc");
  }
}

function readIdleBannerDismiss(): ComputerMode | null {
  try {
    const raw = localStorage.getItem(BANNER_DISMISS_KEY);
    if (raw === "drive" || raw === "background" || raw === "guide" || raw === "dry-run") {
      return raw;
    }
  } catch {
    // Private windows can refuse storage. The banner can still be closed for this visit.
  }
  return null;
}

function writeIdleBannerDismiss(mode: ComputerMode | null): void {
  idleBannerDismissedMode = mode;
  try {
    if (mode) localStorage.setItem(BANNER_DISMISS_KEY, mode);
    else localStorage.removeItem(BANNER_DISMISS_KEY);
  } catch {
    // Ignore storage failures; the in-memory close still hides the banner.
  }
}

function bannerText(mode: ComputerMode, armed: boolean): string | null {
  if (mode === "drive") {
    if (!armed) return null;
    return currentCompanion.mouse_takeover
      ? t("chat.computerBannerArmedDrive")
      : t("chat.computerBannerArmedDriveEsc");
  }
  const base =
    mode === "dry-run"
      ? t("chat.computerBannerDryRun")
      : mode === "guide"
        ? t("chat.computerBannerGuide")
        : t("chat.computerBannerBackground");
  return armed ? `${base}${t("chat.computerBannerEscHint")}` : base;
}

function renderBanner(): void {
  const el = bannerEl();
  if (!el) return;
  const text = bannerText(currentMode, computerArmed);
  if (!text) {
    el.hidden = true;
    el.classList.remove("is-armed");
    el.replaceChildren();
    return;
  }
  const dismissed = computerArmed
    ? armedBannerDismissed
    : idleBannerDismissedMode === currentMode;
  if (dismissed) {
    el.hidden = true;
    el.classList.remove("is-armed");
    el.replaceChildren();
    return;
  }
  el.hidden = false;
  el.classList.toggle("is-armed", computerArmed);

  const copy = document.createElement("span");
  copy.className = "chat-computer-banner-copy";
  const dot = document.createElement("span");
  dot.className = "chat-computer-banner-dot";
  dot.setAttribute("aria-hidden", "true");
  const label = document.createElement("span");
  label.textContent = text;
  copy.append(dot, label);

  const actions = document.createElement("span");
  actions.className = "chat-computer-banner-actions";
  if (currentMode !== "drive") {
    const reset = document.createElement("button");
    reset.type = "button";
    reset.className = "chat-computer-banner-btn";
    reset.textContent = t("chat.computerBannerBackToDrive");
    reset.addEventListener("click", () => {
      void computerSetMode("drive")
        .then((res) => {
          renderMode(res.effective_mode);
          if (res.env_override) {
            showFeedback(modeFeedbackEl(), t("chat.computerModeEnvOverride"));
            openControlSettingsHandler?.();
          } else {
            showFeedback(modeFeedbackEl(), null);
          }
        })
        .catch(() => {
          openControlSettingsHandler?.();
        });
    });
    actions.append(reset);
  }
  if (openControlSettingsHandler) {
    const open = document.createElement("button");
    open.type = "button";
    open.className = "chat-computer-banner-btn";
    open.textContent = t("chat.computerBannerSettings");
    open.addEventListener("click", () => openControlSettingsHandler?.());
    actions.append(open);
  }
  const close = document.createElement("button");
  close.type = "button";
  close.className = "chat-computer-banner-close";
  close.setAttribute("aria-label", t("chat.close"));
  close.textContent = "×";
  close.addEventListener("click", () => {
    if (computerArmed) armedBannerDismissed = true;
    else writeIdleBannerDismiss(currentMode);
    renderBanner();
  });
  actions.append(close);
  el.replaceChildren(copy, actions);
}

function renderCompanion(companion: ComputerCompanion): void {
  currentCompanion = companion;
  const overlay = companionEl();
  if (overlay) {
    overlay.checked = companion.enabled;
    overlay.setAttribute("aria-label", t("chat.computerCompanionSwitch"));
  }
  paintComputerTakeoverRow(currentMode, companion.mouse_takeover);
  const hint = modeHintEl();
  if (hint) hint.textContent = modeHintText(currentMode);
  renderBanner();
}

function saveCompanion(next: ComputerCompanion): void {
  const previous = currentCompanion;
  showFeedback(companionFeedbackEl(), null);
  renderCompanion(next);
  void computerSetCompanion(next)
    .then((res) => {
      renderCompanion(res.companion);
    })
    .catch(() => {
      renderCompanion(previous);
      showFeedback(companionFeedbackEl(), t("chat.computerCompanionSaveFailed"));
    });
}

function renderMode(mode: ComputerMode): void {
  currentMode = mode;
  document.querySelectorAll<HTMLButtonElement>("[data-computer-mode]").forEach((btn) => {
    const on = btn.dataset.computerMode === mode;
    btn.classList.toggle("is-on", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  });
  const hint = modeHintEl();
  if (hint) hint.textContent = modeHintText(mode);
  paintComputerTakeoverRow(mode, currentCompanion.mouse_takeover);
  renderBanner();
}

function showFeedback(el: HTMLElement | null, msg: string | null): void {
  if (!el) return;
  if (!msg) {
    el.hidden = true;
    el.textContent = "";
    return;
  }
  el.hidden = false;
  el.textContent = msg;
}

function readinessCopy(item: ReadinessProblem): { label: string; summary: string } {
  switch (item.id) {
    case "accessibility":
      return {
        label: t("chat.computerReadinessAccessibilityLabel"),
        summary: t("chat.computerReadinessAccessibilitySummary"),
      };
    case "screen_recording":
      return {
        label: t("chat.computerReadinessScreenRecordingLabel"),
        summary: t("chat.computerReadinessScreenRecordingSummary"),
      };
    case "input_monitoring":
      return {
        label: t("chat.computerReadinessInputMonitoringLabel"),
        summary: t("chat.computerReadinessInputMonitoringSummary"),
      };
    default:
      return { label: item.label, summary: item.summary };
  }
}

function renderReadiness(data: ComputerReadiness): void {
  const summary = readinessSummaryEl();
  const list = readinessListEl();
  if (summary) {
    summary.textContent = data.ready ? t("chat.computerReadinessOk") : "";
  }
  if (!list) return;
  list.replaceChildren();
  for (const item of data.problems) {
    const row = document.createElement("div");
    row.className = "chat-settings-readiness-item";

    const text = readinessCopy(item);
    const copy = document.createElement("div");
    const strong = document.createElement("strong");
    strong.textContent = text.label;
    const desc = document.createElement("span");
    desc.textContent = ` · ${text.summary}`;
    copy.append(strong, desc);
    row.append(copy);

    if (item.settings_url || item.id === "accessibility") {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "chat-settings-mini-btn";
      btn.textContent = t("chat.computerReadinessOpen");
      btn.addEventListener("click", () => {
        if (item.id === "accessibility") {
          void openMacAccessibility();
        } else if (item.settings_url) {
          void openUrl(item.settings_url);
        }
      });
      row.append(btn);
    }
    list.append(row);
  }
}

function renderPrivacy(privacy: ComputerPrivacy): void {
  currentPrivacy = privacy;
  const defaults = privacyDefaultsEl();
  const strict = privacyStrictEl();
  const input = privacyInputEl();
  const chips = privacyChipsEl();
  if (defaults) defaults.checked = privacy.use_default_excludes;
  if (strict) strict.checked = privacy.strict_single_app;
  if (input) input.placeholder = t("chat.computerPrivacyPlaceholder");
  if (!chips) return;
  chips.replaceChildren();
  for (const app of privacy.exclude_apps) {
    const chip = document.createElement("span");
    chip.className = "chat-settings-chip";
    const label = document.createElement("span");
    label.textContent = app;
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "×";
    remove.setAttribute("aria-label", app);
    remove.addEventListener("click", () => {
      const next: ComputerPrivacy = {
        ...currentPrivacy,
        exclude_apps: currentPrivacy.exclude_apps.filter((item) => item !== app),
      };
      savePrivacy(next);
    });
    chip.append(label, remove);
    chips.append(chip);
  }
}

function savePrivacy(next: ComputerPrivacy, onSuccess?: () => void): void {
  const previous = currentPrivacy;
  showFeedback(privacyFeedbackEl(), null);
  void computerSetPrivacy(next)
    .then((res) => {
      renderPrivacy(res.privacy);
      onSuccess?.();
    })
    .catch(() => {
      renderPrivacy(previous);
      showFeedback(privacyFeedbackEl(), t("chat.computerPrivacySaveFailed"));
    });
}

function showNoteFeedback(msg: string | null): void {
  showFeedback(noteFeedbackEl(), msg);
}

function renderNotes(cfg: AppNotesConfig): void {
  const appInput = noteAppEl();
  const textInput = noteTextEl();
  const list = notesListEl();
  if (appInput) appInput.placeholder = t("chat.computerNotesAppPlaceholder");
  if (textInput) textInput.placeholder = t("chat.computerNotesTextPlaceholder");
  if (!list) return;
  list.replaceChildren();
  const entries = Object.entries(cfg.apps).filter(([, notes]) => notes.length > 0);
  if (entries.length === 0) {
    const empty = document.createElement("span");
    empty.className = "chat-empty-projects-hint";
    empty.textContent = t("chat.computerNotesEmpty");
    list.append(empty);
    return;
  }
  for (const [app, notes] of entries) {
    notes.forEach((note, index) => {
      const row = document.createElement("div");
      row.className = "chat-settings-note-row";
      const copy = document.createElement("div");
      const strong = document.createElement("strong");
      strong.textContent = app;
      const span = document.createElement("span");
      span.textContent = `：${note}`;
      copy.append(strong, span);
      const del = document.createElement("button");
      del.type = "button";
      del.textContent = "×";
      del.setAttribute("aria-label", `${app} ${note}`);
      del.addEventListener("click", () => {
        showNoteFeedback(null);
        void computerRemoveAppNote(app, index)
          .then(renderNotes)
          .catch(() => showNoteFeedback(t("chat.computerNotesDeleteFailed")));
      });
      row.append(copy, del);
      list.append(row);
    });
  }
}

function formatDurationMs(ms: number): string {
  const safe = Math.max(0, Math.round(ms));
  if (safe < 1000) return `${safe} ms`;
  return `${(safe / 1000).toFixed(safe < 10_000 ? 2 : 1)} s`;
}

function clockToolLabel(tool: string, source: string, zh: boolean): string {
  if (source === "instant") return zh ? `快捷指令 · ${tool}` : `Instant · ${tool}`;
  const map: Record<string, [string, string]> = {
    screen_look: ["看屏幕", "Look"],
    screen_snapshot: ["截屏", "Snapshot"],
    screen_state: ["读界面", "Read UI"],
    screen_apps: ["查应用列表", "List apps"],
    screen_windows: ["查窗口列表", "List windows"],
    screen_menus: ["查菜单", "Read menus"],
    screen_open: ["打开应用", "Open app"],
    screen_click: ["点击", "Click"],
    screen_click_label: ["点击按钮", "Click control"],
    screen_set: ["填写内容", "Set field"],
    screen_type: ["输入文字", "Type text"],
    screen_press: ["按键", "Press key"],
    screen_scroll: ["滚动", "Scroll"],
    screen_menu: ["点菜单", "Click menu"],
    screen_point: ["指引位置", "Point"],
    agent_turn: ["整轮思考", "Turn"],
  };
  const pair = map[tool];
  return pair ? (zh ? pair[0] : pair[1]) : tool;
}

function clockBreakdown(rec: ComputerClockRecord, zh: boolean): string {
  const parts: string[] = [];
  if (typeof rec.observe_ms === "number" && rec.observe_ms > 0) {
    parts.push(`${zh ? "看屏" : "see"} ${formatDurationMs(rec.observe_ms)}`);
  }
  if (typeof rec.infer_ms === "number" && rec.infer_ms > 0) {
    parts.push(`${zh ? "思考" : "think"} ${formatDurationMs(rec.infer_ms)}`);
  }
  if (typeof rec.dispatch_ms === "number" && rec.dispatch_ms > 0) {
    parts.push(`${zh ? "执行" : "act"} ${formatDurationMs(rec.dispatch_ms)}`);
  }
  if (typeof rec.app_ms === "number" && rec.app_ms > 0) {
    parts.push(`${zh ? "响应" : "app"} ${formatDurationMs(rec.app_ms)}`);
  }
  return parts.join(" · ");
}

function renderClocks(records: ComputerClockRecord[]): void {
  const stats = clocksStatsEl();
  const list = clocksListEl();
  if (!stats || !list) return;
  const zh = getLocale() === "zh";
  stats.replaceChildren();
  list.replaceChildren();

  if (!records.length) {
    const empty = document.createElement("span");
    empty.className = "chat-settings-muted";
    empty.textContent = t("chat.computerClocksEmpty");
    list.append(empty);
    return;
  }

  const okCount = records.filter((r) => r.ok).length;
  const pct = Math.round((okCount / records.length) * 100);
  const avg = records.reduce((sum, r) => sum + (r.total_ms || 0), 0) / records.length;

  for (const label of [
    t("chat.computerClocksStatCount", { n: String(records.length) }),
    t("chat.computerClocksStatOk", { pct: String(pct) }),
    t("chat.computerClocksStatAvg", { ms: formatDurationMs(avg) }),
  ]) {
    const chip = document.createElement("span");
    chip.className = "chat-settings-chip";
    chip.textContent = label;
    stats.append(chip);
  }

  for (const rec of records.slice(-15).reverse()) {
    const row = document.createElement("div");
    row.className = "chat-settings-clock-row";

    const main = document.createElement("div");
    main.className = "chat-settings-clock-main";
    const name = document.createElement("span");
    name.className = "chat-settings-clock-name";
    name.textContent = clockToolLabel(rec.tool, rec.source, zh);
    main.append(name);

    const detail = clockBreakdown(rec, zh);
    if (detail) {
      const sub = document.createElement("span");
      sub.className = "chat-settings-clock-sub";
      sub.textContent = detail;
      main.append(sub);
    }

    const right = document.createElement("div");
    right.className = "chat-settings-clock-right";
    const dur = document.createElement("span");
    dur.textContent = formatDurationMs(rec.total_ms);
    const badge = document.createElement("span");
    badge.className = `chat-settings-clock-badge ${rec.ok ? "is-ok" : "is-fail"}`;
    badge.textContent = rec.ok ? t("chat.computerClocksOk") : t("chat.computerClocksFail");
    right.append(dur, badge);

    row.append(main, right);
    list.append(row);
  }
}

function showWhisperFeedback(text: string | null, ok = false): void {
  const el = whisperFeedbackEl();
  if (!el) return;
  el.classList.toggle("is-ok", ok);
  if (!text) {
    el.hidden = true;
    el.textContent = "";
  } else {
    el.hidden = false;
    el.textContent = text;
  }
}

function renderWhisper(cfg: WhisperLocalConfig): void {
  currentWhisper = { ...cfg };
  const enabled = whisperEnabledEl();
  const url = whisperUrlEl();
  if (enabled) enabled.checked = Boolean(cfg.enabled);
  if (url) url.value = cfg.base_url || "http://127.0.0.1:8178/v1";
}

function saveWhisper(): void {
  const next: WhisperLocalConfig = {
    enabled: Boolean(whisperEnabledEl()?.checked),
    base_url: whisperUrlEl()?.value.trim() || "http://127.0.0.1:8178/v1",
    language: currentWhisper.language ?? null,
  };
  showWhisperFeedback(null);
  void computerSetWhisperLocal(next)
    .then((res) => {
      renderWhisper(res.whisper_local);
      showWhisperFeedback(t("chat.computerWhisperSaved"), true);
    })
    .catch((err) => {
      showWhisperFeedback(String(err), false);
    });
}

function refreshClocks(): void {
  void computerRecentClocks(50)
    .then(renderClocks)
    .catch(() => {
      const list = clocksListEl();
      if (list) {
        const msg = document.createElement("span");
        msg.className = "chat-settings-muted";
        msg.textContent = t("chat.computerClocksLoadFailed");
        list.replaceChildren(msg);
      }
    });
}

export async function syncComputerSettings(): Promise<void> {
  const tts = voiceTtsEl();
  if (tts) tts.checked = readVoicePttAutoSpeak();
  await Promise.all([
    computerGetMode().then(renderMode).catch(() => {}),
    computerGetCompanion().then(renderCompanion).catch(() => {}),
    computerGetReadiness().then(renderReadiness).catch(() => {}),
    computerGetPrivacy().then(renderPrivacy).catch(() => {}),
    computerGetAppNotes().then(renderNotes).catch(() => {}),
    computerGetWhisperLocal().then(renderWhisper).catch(() => {}),
    computerRecentClocks(50).then(renderClocks).catch(() => {}),
  ]);
}

function addExcludedApp(): void {
  const input = privacyInputEl();
  const name = input?.value.trim() ?? "";
  if (!name) return;
  const next: ComputerPrivacy = {
    ...currentPrivacy,
    exclude_apps: [...currentPrivacy.exclude_apps, name],
  };
  savePrivacy(next, () => {
    if (input) input.value = "";
  });
}

function saveNote(): void {
  const appInput = noteAppEl();
  const textInput = noteTextEl();
  const app = appInput?.value.trim() ?? "";
  const note = textInput?.value.trim() ?? "";
  if (!app || !note) return;
  showNoteFeedback(null);
  void computerAddAppNote(app, note)
    .then((cfg) => {
      renderNotes(cfg);
      if (textInput) textInput.value = "";
    })
    .catch((err) => {
      showNoteFeedback(String(err));
    });
}

function bindArmedListener(): void {
  if (armedListenerBound) return;
  armedListenerBound = true;
  try {
    void listen<{ armed?: boolean }>("computer-control-armed", (event) => {
      const next = Boolean(event.payload?.armed);
      if (next && !computerArmed) armedBannerDismissed = false;
      computerArmed = next;
      renderBanner();
    }).catch(() => {});
    void listen<{ mode?: ComputerMode }>("computer-mode-changed", (event) => {
      const next = event.payload?.mode;
      if (next === "drive" || next === "background" || next === "guide" || next === "dry-run") {
        if (next !== currentMode) writeIdleBannerDismiss(null);
        renderMode(next);
      }
    }).catch(() => {});
    void listen<{ enabled?: boolean; mouseTakeover?: boolean }>(
      "computer-companion-changed",
      (event) => {
        renderCompanion({
          enabled: event.payload?.enabled !== false,
          mouse_takeover: event.payload?.mouseTakeover !== false,
        });
      },
    ).catch(() => {});
    void listen("island-open-computer-settings", () => {
      openControlSettingsHandler?.();
      void import("@tauri-apps/api/webviewWindow")
        .then(async ({ getCurrentWebviewWindow }) => {
          const win = getCurrentWebviewWindow();
          await win.show().catch(() => {});
          await win.unminimize().catch(() => {});
          await win.setFocus().catch(() => {});
        })
        .catch(() => {});
    }).catch(() => {});
  } catch {
    // Non-Tauri environments (e.g. unit tests) have no active Tauri runtime.
  }
}

export function bindComputerSettings(openControlSettings?: () => void): void {
  if (openControlSettings) openControlSettingsHandler = openControlSettings;
  bindArmedListener();
  void computerGetMode().then(renderMode).catch(() => {});
  void computerGetCompanion().then(renderCompanion).catch(() => {});

  const panel = document.querySelector<HTMLElement>("[data-settings-panel='control']");
  if (!panel || panel.dataset.computerExtraBound === "1") return;
  panel.dataset.computerExtraBound = "1";

  panel.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-computer-mode]");
    const next = btn?.dataset.computerMode as ComputerMode | undefined;
    if (!next) return;
    if (next !== currentMode) writeIdleBannerDismiss(null);
    renderMode(next);
    showFeedback(modeFeedbackEl(), null);
    void computerSetMode(next)
      .then((res) => {
        renderMode(res.effective_mode);
        if (res.env_override) {
          showFeedback(modeFeedbackEl(), t("chat.computerModeEnvOverride"));
        }
      })
      .catch(() => {
        showFeedback(modeFeedbackEl(), t("chat.computerModeSaveFailed"));
        void computerGetMode().then(renderMode).catch(() => {});
      });
  });

  readinessRefreshEl()?.addEventListener("click", () => {
    void computerGetReadiness()
      .then(renderReadiness)
      .catch(() => {
        const summary = readinessSummaryEl();
        if (summary) summary.textContent = t("chat.computerReadinessFailed");
      });
  });

  privacyDefaultsEl()?.addEventListener("change", () => {
    const checked = Boolean(privacyDefaultsEl()?.checked);
    savePrivacy({ ...currentPrivacy, use_default_excludes: checked });
  });

  privacyStrictEl()?.addEventListener("change", () => {
    const checked = Boolean(privacyStrictEl()?.checked);
    savePrivacy({ ...currentPrivacy, strict_single_app: checked });
  });

  privacyAddEl()?.addEventListener("click", addExcludedApp);
  privacyInputEl()?.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      addExcludedApp();
    }
  });

  noteSaveEl()?.addEventListener("click", saveNote);
  noteTextEl()?.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      saveNote();
    }
  });

  voiceTtsEl()?.addEventListener("change", () => {
    writeVoicePttAutoSpeak(Boolean(voiceTtsEl()?.checked));
  });

  companionEl()?.addEventListener("change", () => {
    saveCompanion({
      ...currentCompanion,
      enabled: Boolean(companionEl()?.checked),
    });
  });
  takeoverEl()?.addEventListener("change", () => {
    if (!computerTakeoverApplies(currentMode)) {
      paintComputerTakeoverRow(currentMode, currentCompanion.mouse_takeover);
      return;
    }
    saveCompanion({
      ...currentCompanion,
      mouse_takeover: Boolean(takeoverEl()?.checked),
    });
  });

  whisperEnabledEl()?.addEventListener("change", saveWhisper);
  whisperSaveEl()?.addEventListener("click", saveWhisper);
  whisperUrlEl()?.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      saveWhisper();
    }
  });
  whisperProbeEl()?.addEventListener("click", () => {
    showWhisperFeedback(t("chat.computerWhisperProbing"), false);
    const next: WhisperLocalConfig = {
      enabled: Boolean(whisperEnabledEl()?.checked),
      base_url: whisperUrlEl()?.value.trim() || "http://127.0.0.1:8178/v1",
      language: currentWhisper.language ?? null,
    };
    void computerSetWhisperLocal(next)
      .then((res) => {
        renderWhisper(res.whisper_local);
        return computerProbeWhisperLocal();
      })
      .then((msg) => showWhisperFeedback(msg, true))
      .catch((err) => showWhisperFeedback(String(err), false));
  });

  clocksRefreshEl()?.addEventListener("click", refreshClocks);
}

