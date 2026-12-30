import { isPersonalEdition } from "../edition";
import { getLocale, t } from "../i18n";
import {
  computerUseAccess,
  type ComputerUseAccess,
  islandEnabled,
  islandHideWhenIdle,
  islandSetEnabled,
  islandSetHideWhenIdle,
  sandboxConfig,
  setSandboxEnabled,
  teamupsAccountStatus,
  voiceCloudReady,
  wireBrowserMcp,
} from "../ipc";
import { openUrl } from "@tauri-apps/plugin-opener";
import { publishLocale } from "../locale-sync";
import { checkForAppUpdates, readAppVersion } from "../updater";
import { isMac, openMacAccessibility } from "./computer-grant";
import { bindComputerSettings, syncComputerSettings } from "./computer-settings";
import { readAutoApproveDefault, writeAutoApproveDefault } from "./confirm-pref";
import { readImageTextEnabled, setReadImageTextEnabled } from "./image-text";
import {
  addPhrase,
  paintPhraseMenu,
  phrasesEnabled,
  readPhrases,
  removePhrase,
  setPhrasesEnabled,
} from "./phrases";
import { applyReadComfort, readComfortEnabled, setReadComfortEnabled } from "./read-comfort";
import { enterSends, setEnterSends } from "./send-keys";
import { bindKnowledgeSyncSettings, refreshVisibleKnowledgeSync } from "./knowledge-sync";
import {
  readBrowserToolsEnabled,
  readComputerUseEnabled,
  writeBrowserToolsEnabled,
  writeComputerUseEnabled,
} from "./hands-pref";
import { readKnowledgeSyncEnabled, writeKnowledgeSyncEnabled } from "./knowledge-sync-pref";
import { readVoiceRoute, writeVoiceRoute, type VoiceRoute } from "./voice/route";
import {
  closeKnowledgePage,
  closeResourcesMainPage,
  closeSchedulePage,
  isKnowledgePageOpen,
} from "./overlay-pages";
import {
  applyThemePreference,
  readThemePreference,
  type ChatThemePreference,
} from "./theme";
import {
  bindUiCustomSettings,
  currentUiCustomization,
  setOnUiCustomizationApplied,
} from "./ui-custom";
import {
  collectVisibleSettingsSearchText,
  visibleSettingsNavIds,
  type SettingsNavId,
} from "./settings-shell";

const shellEl = () => document.querySelector<HTMLElement>("#chat-shell");
const mainEl = () => document.querySelector<HTMLElement>("#chat-main");
const pageEl = () => document.querySelector<HTMLElement>("#chat-settings");
const openEl = () => document.querySelector<HTMLButtonElement>("#chat-settings-open");
const backEl = () => document.querySelector<HTMLButtonElement>("#chat-settings-back");
const searchEl = () => document.querySelector<HTMLInputElement>("#chat-settings-search");
const headingEl = () => document.querySelector<HTMLElement>("#chat-settings-heading");
const emptyEl = () => document.querySelector<HTMLElement>("#chat-settings-empty");
function markChoice(attr: "settingsTheme" | "settingsLocale", value: string): void {
  const name = attr === "settingsTheme" ? "settings-theme" : "settings-locale";
  document.querySelectorAll<HTMLButtonElement>(`[data-${name}]`).forEach((button) => {
    const on = button.dataset[attr] === value;
    button.classList.toggle("is-on", on);
    button.setAttribute("aria-selected", on ? "true" : "false");
  });
}

const SECTIONS = ["appearance", "conversation", "voice", "phrases", "control", "phone", "language", "archive", "feedback", "about"] as const;
type SettingsSection = (typeof SECTIONS)[number];

let activeSection: SettingsSection = "appearance";

export function isChatSettingsOpen(): boolean {
  return mainEl()?.classList.contains("is-settings") ?? false;
}

export function closeChatSettings(): void {
  shellEl()?.classList.remove("is-settings");
  mainEl()?.classList.remove("is-settings");
  const page = pageEl();
  if (page) {
    page.hidden = true;
    page.setAttribute("aria-hidden", "true");
  }
  openEl()?.classList.remove("is-on");
  openEl()?.setAttribute("aria-pressed", "false");
}

export function openChatSettings(
  section?: SettingsSection,
  focus?: "knowledge" | "browser" | "computer" | "live",
): void {
  if (section) {
    activeSection = section;
    const search = searchEl();
    if (search) search.value = "";
  }
  if (isKnowledgePageOpen()) closeKnowledgePage();
  closeResourcesMainPage();
  closeSchedulePage();
  syncChatSettings();
  shellEl()?.classList.add("is-settings");
  mainEl()?.classList.add("is-settings");
  const page = pageEl();
  if (page) {
    page.hidden = false;
    page.setAttribute("aria-hidden", "false");
  }
  openEl()?.classList.add("is-on");
  openEl()?.setAttribute("aria-pressed", "true");
  if (section === "phone") {
    document.querySelector<HTMLInputElement>("#chat-settings-channel-switch")?.focus();
  } else if (section === "control") {
    const focusId = focus === "computer" ? "#chat-settings-computer" : "#chat-settings-browser";
    document.querySelector<HTMLInputElement>(focusId)?.focus();
  } else if (section === "conversation" && focus === "knowledge") {
    document.querySelector<HTMLInputElement>("#chat-settings-knowledge-sync")?.focus();
  } else if (section === "voice" && focus === "live") {
    const liveRow = document.querySelector<HTMLElement>('[data-settings-item="computer_live_duplex"]');
    liveRow?.scrollIntoView({ behavior: "smooth", block: "center" });
    document.querySelector<HTMLInputElement>("#chat-settings-live-enabled")?.focus();
  } else searchEl()?.focus();
}

function sectionTitle(section: SettingsSection): string {
  if (section === "language") return t("chat.settingsLanguage");
  if (section === "archive") return t("chat.settingsArchive");
  if (section === "conversation") return t("chat.settingsConversation");
  if (section === "voice") return t("chat.settingsVoice");
  if (section === "phrases") return t("chat.settingsPhrases");
  if (section === "control") return t("chat.settingsControl");
  if (section === "phone") return t("chat.settingsChannel");
  if (section === "feedback") return t("chat.feedbackTitle");
  if (section === "about") return t("chat.settingsAbout");
  return t("chat.settingsAppearance");
}

function sectionMatches(section: SettingsSection, query: string): boolean {
  if (!query) return true;
  const nav = document.querySelector<HTMLElement>(`[data-settings-nav="${section}"]`);
  const panel = document.querySelector<HTMLElement>(`[data-settings-panel="${section}"]`);
  return collectVisibleSettingsSearchText(nav, panel).toLowerCase().includes(query);
}

function showSection(section: SettingsSection): void {
  activeSection = section;
  const query = searchEl()?.value.trim().toLowerCase() ?? "";
  const allowed = new Set(
    visibleSettingsNavIds(currentUiCustomization()) as readonly SettingsNavId[],
  );
  const visible = SECTIONS.filter(
    (id) => allowed.has(id) && sectionMatches(id, query),
  );
  document.querySelectorAll<HTMLButtonElement>("[data-settings-nav]").forEach((button) => {
    const id = button.dataset.settingsNav as SettingsSection | undefined;
    const customizationHidden = button.dataset.settingsNavHidden === "1";
    const shown = Boolean(id && visible.includes(id) && !customizationHidden);
    button.hidden = !shown;
    const on = shown && id === activeSection;
    button.classList.toggle("is-on", on);
    if (on) button.setAttribute("aria-current", "page");
    else button.removeAttribute("aria-current");
  });
  document.querySelectorAll<HTMLElement>("[data-settings-panel]").forEach((panel) => {
    const id = panel.dataset.settingsPanel as SettingsSection | undefined;
    const shown = id === activeSection && visible.includes(activeSection);
    panel.hidden = !shown;
  });
  const heading = headingEl();
  const empty = emptyEl();
  if (visible.length === 0) {
    if (heading) heading.hidden = true;
    if (empty) empty.hidden = false;
    return;
  }
  if (!visible.includes(activeSection)) {
    showSection(visible[0]!);
    return;
  }
  if (heading) {
    heading.hidden = false;
    heading.textContent = sectionTitle(activeSection);
  }
  if (empty) empty.hidden = true;
}

const islandEl = () => document.querySelector<HTMLInputElement>("#chat-settings-island");
const islandIdleEl = () => document.querySelector<HTMLInputElement>("#chat-settings-island-idle");
const versionEl = () => document.querySelector<HTMLElement>("#chat-settings-version");
const autoApproveDefaultEl = () => document.querySelector<HTMLInputElement>("#chat-settings-auto-approve");
const sandboxEl = () => document.querySelector<HTMLInputElement>("#chat-settings-sandbox");
const sandboxHintEl = () => document.querySelector<HTMLElement>("#chat-settings-sandbox-hint");
const readImageEl = () => document.querySelector<HTMLInputElement>("#chat-settings-read-image");
const readComfortEl = () => document.querySelector<HTMLInputElement>("#chat-settings-read-comfort");
const phrasesEl = () => document.querySelector<HTMLInputElement>("#chat-settings-phrases");
const browserEl = () => document.querySelector<HTMLInputElement>("#chat-settings-browser");
const browserHintEl = () => document.querySelector<HTMLElement>("#chat-settings-browser-hint");
const computerEl = () => document.querySelector<HTMLInputElement>("#chat-settings-computer");
const computerHintEl = () => document.querySelector<HTMLElement>("#chat-settings-computer-hint");
let offeredScreenGrant = false;
const knowledgeSyncEl = () => document.querySelector<HTMLInputElement>("#chat-settings-knowledge-sync");
const knowledgeSyncRowEl = () => document.querySelector<HTMLElement>("#chat-settings-knowledge-sync-row");
const voiceHintEl = () => document.querySelector<HTMLElement>("#chat-settings-voice-hint");
let voiceLoggedOut = false;

export function refreshConfirmCopy(): void {
  const input = autoApproveDefaultEl();
  if (!input) return;
  input.checked = readAutoApproveDefault();
  input.setAttribute("aria-label", t("chat.settingsAutoApproveSwitch"));
}

function refreshReadImage(): void {
  const input = readImageEl();
  if (!input) return;
  input.checked = readImageTextEnabled();
  input.setAttribute("aria-label", t("chat.readImageText"));
}

function refreshReadComfort(): void {
  const input = readComfortEl();
  if (!input) return;
  input.checked = readComfortEnabled();
  input.setAttribute("aria-label", t("chat.settingsReadComfort"));
  applyReadComfort();
}

function markEnterChoice(): void {
  const send = enterSends();
  document.querySelectorAll<HTMLButtonElement>("[data-settings-enter]").forEach((button) => {
    const on = (button.dataset.settingsEnter === "send") === send;
    button.classList.toggle("is-on", on);
    button.setAttribute("aria-selected", on ? "true" : "false");
  });
}

function paintPhraseSettings(): void {
  const input = phrasesEl();
  if (input) {
    input.checked = phrasesEnabled();
    input.setAttribute("aria-label", t("chat.settingsPhrases"));
  }
  const block = document.querySelector<HTMLElement>("#chat-settings-phrases-block");
  if (block) block.hidden = !phrasesEnabled();
  const list = document.querySelector<HTMLElement>("#chat-settings-phrases-list");
  if (!list) return;
  list.replaceChildren();
  const phrases = readPhrases();
  if (phrases.length === 0) {
    const empty = document.createElement("div");
    empty.className = "chat-settings-phrase-empty";
    empty.textContent = t("chat.phrasesEmpty");
    list.append(empty);
  }
  for (const phrase of phrases) {
    const row = document.createElement("div");
    row.className = "chat-settings-phrase-row";
    const text = document.createElement("span");
    text.className = "chat-settings-phrase-text";
    text.textContent = phrase;
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "chat-phrase-remove";
    remove.textContent = t("chat.settingsPhraseRemove");
    remove.addEventListener("click", () => {
      removePhrase(phrase);
      paintPhraseSettings();
      paintPhraseMenu();
    });
    row.append(text, remove);
    list.append(row);
  }
  const addInput = document.querySelector<HTMLInputElement>("#chat-settings-phrase-input");
  if (addInput) addInput.placeholder = t("chat.settingsPhrasePlaceholder");
}

function sandboxHintText(blocker: string | null | undefined, enabled: boolean): string {
  switch (blocker) {
    case "unsupported_os":
      return t("chat.settingsSandboxBlockedOs");
    case "no_skilllite":
      return t("chat.settingsSandboxBlockedSkilllite");
    case "no_account":
      return t("chat.settingsSandboxBlockedNoAccount");
    case "no_proxy":
      return t("chat.settingsSandboxBlockedNoProxy");
    case "no_login":
      return t("chat.settingsSandboxBlockedNoLogin");
    default:
      return enabled ? t("chat.settingsSandboxReady") : t("chat.settingsSandboxHint");
  }
}

function paintSandboxHint(blocker: string | null | undefined, enabled: boolean): void {
  const hint = sandboxHintEl();
  if (!hint) return;
  const blocked = Boolean(blocker);
  hint.textContent = sandboxHintText(blocker, enabled);
  hint.classList.toggle("is-warn", blocked);
}

function syncSandboxSwitch(): void {
  const input = sandboxEl();
  if (!input) return;
  input.setAttribute("aria-label", t("chat.settingsSandbox"));
  void sandboxConfig()
    .then((cfg) => {
      input.checked = cfg.enabled;
      paintSandboxHint(cfg.blocker, cfg.enabled);
    })
    .catch(() => {
      paintSandboxHint(null, Boolean(input.checked));
    });
}

function syncIslandSwitch(): void {
  const input = islandEl();
  const idle = islandIdleEl();
  if (input) input.setAttribute("aria-label", t("chat.settingsIsland"));
  if (idle) idle.setAttribute("aria-label", t("chat.settingsHideIdle"));
  void Promise.all([islandEnabled(), islandHideWhenIdle()])
    .then(([on, hide]) => {
      if (input) input.checked = on;
      if (idle) {
        idle.checked = hide;
        idle.disabled = !on;
      }
    })
    .catch(() => {
      if (input) input.checked = true;
      if (idle) idle.disabled = false;
    });
}

function syncAbout(): void {
  const version = versionEl();
  if (!version) return;
  void readAppVersion().then((value) => {
    version.textContent = t("update.version", { version: value });
  });
}

function markVoice(route: VoiceRoute, cloudEnabled: boolean): void {
  document.querySelectorAll<HTMLButtonElement>("[data-settings-voice]").forEach((button) => {
    const value = button.dataset.settingsVoice;
    const on = value === route;
    button.classList.toggle("is-on", on);
    button.setAttribute("aria-selected", on ? "true" : "false");
    button.disabled = value === "cloud" && !cloudEnabled;
    button.textContent =
      value === "cloud" ? t("chat.settingsVoiceCloud") : t("chat.settingsVoiceLocal");
  });
  const hint = voiceHintEl();
  if (!hint) return;
  if (voiceLoggedOut) hint.textContent = t("chat.settingsVoiceLoggedOut");
  else if (!cloudEnabled && route !== "cloud") {
    hint.textContent = t("chat.settingsVoiceSignedOut");
  } else if (route === "cloud") hint.textContent = t("chat.settingsVoiceCloudHint");
  else hint.textContent = t("chat.settingsVoiceLocalHint");
}

function syncVoiceChoice(): void {
  void Promise.all([teamupsAccountStatus().catch(() => null), voiceCloudReady().catch(() => false)]).then(
    ([account, ready]) => {
      const signedIn = account?.signed_in === true;
      if (account && !account.signed_in && readVoiceRoute() === "cloud") {
        writeVoiceRoute("local");
        voiceLoggedOut = true;
      } else if (signedIn) {
        voiceLoggedOut = false;
      }
      const cloudEnabled = signedIn && ready;
      if (!cloudEnabled && readVoiceRoute() === "cloud") {
        writeVoiceRoute("local");
      }
      const route = readVoiceRoute();
      if (signedIn && !ready && !voiceLoggedOut) {
        const hint = voiceHintEl();
        markVoice(route, false);
        if (hint) hint.textContent = t("chat.settingsVoiceUnready");
        return;
      }
      markVoice(route, cloudEnabled);
    },
  );
}

function syncKnowledgeSwitch(): void {
  const row = knowledgeSyncRowEl();
  const input = knowledgeSyncEl();
  if (row) row.hidden = !isPersonalEdition();
  if (!input) return;
  input.checked = readKnowledgeSyncEnabled();
  input.setAttribute("aria-label", t("chat.settingsKnowledgeSyncSwitch"));
}

export function applyBrowserTools(on: boolean): void {
  writeBrowserToolsEnabled(on);
  syncBrowserSwitch();
  if (!on) return;
  void wireBrowserMcp()
    .then((report) => {
      if (!browserHintEl() || !readBrowserToolsEnabled()) return;
      const failed = report.results.find((item) => !item.ok);
      if (failed) browserHintEl()!.textContent = t("chat.settingsBrowserFailed");
    })
    .catch(() => {
      if (browserHintEl() && readBrowserToolsEnabled()) {
        browserHintEl()!.textContent = t("chat.settingsBrowserFailed");
      }
    });
}

let onPrewarmChat: (() => void) | null = null;

export function applyComputerUse(on: boolean): void {
  writeComputerUseEnabled(on);
  onPrewarmChat?.();
  if (!on) {
    offeredScreenGrant = false;
    void syncComputerSwitch();
    return;
  }
  void syncComputerSwitch().then((access) => {
    if (!readComputerUseEnabled()) return;
    openComputerGrant(access);
  });
}

function syncBrowserSwitch(): void {
  const input = browserEl();
  const hint = browserHintEl();
  if (input) {
    input.checked = readBrowserToolsEnabled();
    input.setAttribute("aria-label", t("chat.settingsBrowserSwitch"));
  }
  if (hint) {
    hint.textContent = input?.checked ? t("chat.settingsBrowserReady") : t("chat.settingsBrowserHint");
  }
}

function openComputerGrant(access: ComputerUseAccess | null): void {
  if (access?.trusted) return;
  if (!access || access.step === "accessibility" || (isMac() && access.step !== "screen")) {
    const hint = computerHintEl();
    if (hint) hint.textContent = t("chat.settingsComputerGuideAccessibility");
    void openMacAccessibility().catch(() => {
      if (computerHintEl()) computerHintEl()!.textContent = t("chat.handsSystemFailed");
    });
    return;
  }
  const url = access.settings_url;
  if (!url) return;
  if (access.step === "screen") offeredScreenGrant = true;
  void openUrl(url).catch(() => {
    const hint = computerHintEl();
    if (hint) hint.textContent = t("chat.handsSystemFailed");
  });
}

function computerHint(access: ComputerUseAccess | null, on: boolean): string {
  if (access?.platform === "linux") return t("chat.settingsComputerUnsupportedLinux");
  if (!on) {
    if (access?.platform === "windows") return t("chat.settingsComputerHintWindows");
    if (access?.platform === "macos") return t("chat.settingsComputerHintMac");
    return t("chat.settingsComputerHint");
  }
  if (!access) return isMac() ? t("chat.settingsComputerGuideAccessibility") : t("chat.settingsComputerHint");
  if (access.step === "accessibility") return t("chat.settingsComputerGuideAccessibility");
  if (access.step === "screen") return t("chat.settingsComputerGuideScreen");
  if (access.platform === "windows") return t("chat.settingsComputerReadyWindows");
  if (!access.trusted) return t("chat.settingsComputerGuideAccessibility");
  return t("chat.settingsComputerReady");
}

async function syncComputerSwitch(): Promise<ComputerUseAccess | null> {
  const input = computerEl();
  const hint = computerHintEl();
  if (input) {
    input.checked = readComputerUseEnabled();
    input.setAttribute("aria-label", t("chat.settingsComputerSwitch"));
  }
  let access: ComputerUseAccess | null = null;
  try {
    access = await computerUseAccess();
  } catch {
    access = null;
  }
  if (input && access?.platform === "linux") {
    input.checked = false;
    input.disabled = true;
  }
  if (hint) hint.textContent = computerHint(access, Boolean(input?.checked));
  return access;
}

function syncChatSettings(): void {
  const search = searchEl();
  if (search) search.placeholder = t("chat.settingsSearch");
  markChoice("settingsTheme", readThemePreference());
  markChoice("settingsLocale", getLocale());
  refreshConfirmCopy();
  syncSandboxSwitch();
  refreshReadImage();
  refreshReadComfort();
  markEnterChoice();
  paintPhraseSettings();
  syncBrowserSwitch();
  void syncComputerSwitch();
  void syncComputerSettings();
  syncKnowledgeSwitch();
  syncVoiceChoice();
  syncIslandSwitch();
  syncAbout();
  document.querySelector("#chat-settings-phone-qr")?.setAttribute("aria-label", t("chat.settingsPhoneDownload"));
  document.dispatchEvent(new Event("chat-settings-sync"));
  showSection(activeSection);
}

/** Re-apply nav visibility after a UI customization (avoids a blank settings page). */
export function refreshChatSettingsAfterCustom(): void {
  if (!isChatSettingsOpen()) return;
  showSection(activeSection);
}

export function bindChatSettings(applyI18n: () => void, onPrewarm?: () => void): void {
  onPrewarmChat = onPrewarm ?? null;
  setOnUiCustomizationApplied(refreshChatSettingsAfterCustom);
  const open = openEl();
  if (open?.dataset.settingsBound === "1") {
    syncChatSettings();
    return;
  }
  if (open) open.dataset.settingsBound = "1";
  open?.addEventListener("click", () => {
    if (isChatSettingsOpen()) closeChatSettings();
    else openChatSettings();
  });
  document.querySelector("#chat-phone-open")?.addEventListener("click", () => {
    openChatSettings("phone");
  });
  backEl()?.addEventListener("click", () => closeChatSettings());
  document.querySelector(".chat-settings-menu")?.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-settings-nav]");
    const next = button?.dataset.settingsNav;
    if (next && (SECTIONS as readonly string[]).includes(next)) showSection(next as SettingsSection);
  });
  searchEl()?.addEventListener("input", () => showSection(activeSection));
  islandEl()?.addEventListener("change", () => {
    const input = islandEl();
    if (!input) return;
    const on = input.checked;
    const idle = islandIdleEl();
    if (idle) idle.disabled = !on;
    void islandSetEnabled(on).catch(() => {
      input.checked = !on;
      if (idle) idle.disabled = on;
    });
  });
  islandIdleEl()?.addEventListener("change", () => {
    const input = islandIdleEl();
    if (!input) return;
    const hide = input.checked;
    void islandSetHideWhenIdle(hide).catch(() => {
      input.checked = !hide;
    });
  });
  document.querySelector("[data-settings-panel='conversation']")?.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-settings-voice]");
    const next = button?.dataset.settingsVoice;
    if (button?.disabled) return;
    if (next === "local" || next === "cloud") {
      writeVoiceRoute(next);
      voiceLoggedOut = false;
      syncVoiceChoice();
    }
  });
  browserEl()?.addEventListener("change", () => {
    const input = browserEl();
    if (!input) return;
    applyBrowserTools(input.checked);
  });
  computerEl()?.addEventListener("change", () => {
    const input = computerEl();
    if (!input) return;
    applyComputerUse(input.checked);
  });
  bindComputerSettings(() => openChatSettings("control", "computer"));
  window.addEventListener("focus", () => {
    if (!isChatSettingsOpen()) return;
    void syncComputerSettings();
    if (!readComputerUseEnabled()) return;
    void syncComputerSwitch().then((access) => {
      if (access?.step === "screen" && !offeredScreenGrant) openComputerGrant(access);
    });
  });
  autoApproveDefaultEl()?.addEventListener("change", () => {
    const input = autoApproveDefaultEl();
    if (!input) return;
    writeAutoApproveDefault(input.checked);
  });
  sandboxEl()?.addEventListener("change", () => {
    const input = sandboxEl();
    if (!input) return;
    const on = input.checked;
    input.disabled = true;
    void setSandboxEnabled(on)
      .then((cfg) => {
        input.checked = cfg.enabled;
        paintSandboxHint(cfg.blocker, cfg.enabled);
      })
      .catch(() => {
        input.checked = !on;
        paintSandboxHint(null, Boolean(input.checked));
      })
      .finally(() => {
        input.disabled = false;
      });
  });
  readImageEl()?.addEventListener("change", () => {
    const input = readImageEl();
    if (!input) return;
    setReadImageTextEnabled(input.checked);
  });
  readComfortEl()?.addEventListener("change", () => {
    const input = readComfortEl();
    if (!input) return;
    setReadComfortEnabled(input.checked);
  });
  document.querySelector("[data-settings-panel='conversation']")?.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-settings-enter]");
    const next = button?.dataset.settingsEnter;
    if (next !== "send" && next !== "newline") return;
    setEnterSends(next === "send");
    markEnterChoice();
    document.dispatchEvent(new Event("chat-composer-pref"));
  });
  phrasesEl()?.addEventListener("change", () => {
    const input = phrasesEl();
    if (!input) return;
    setPhrasesEnabled(input.checked);
    paintPhraseSettings();
    paintPhraseMenu();
  });
  const addPhraseFromSettings = () => {
    const input = document.querySelector<HTMLInputElement>("#chat-settings-phrase-input");
    if (!input) return;
    addPhrase(input.value);
    input.value = "";
    paintPhraseSettings();
    paintPhraseMenu();
  };
  document.querySelector("#chat-settings-phrase-add")?.addEventListener("click", addPhraseFromSettings);
  document.querySelector("#chat-settings-phrase-input")?.addEventListener("keydown", (event) => {
    const ke = event as KeyboardEvent;
    if (ke.isComposing || ke.keyCode === 229 || ke.key !== "Enter") return;
    event.preventDefault();
    addPhraseFromSettings();
  });
  bindKnowledgeSyncSettings(() => openChatSettings("conversation"));
  knowledgeSyncEl()?.addEventListener("change", () => {
    const input = knowledgeSyncEl();
    if (!input) return;
    writeKnowledgeSyncEnabled(input.checked);
    refreshVisibleKnowledgeSync();
  });
  document.querySelector("#chat-settings-update")?.addEventListener("click", () => {
    void checkForAppUpdates({ interactive: true });
  });
  document.querySelector("[data-settings-panel='appearance']")?.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-settings-theme]");
    const next = button?.dataset.settingsTheme;
    if (next === "light" || next === "dark" || next === "system") {
      applyThemePreference(next as ChatThemePreference);
      markChoice("settingsTheme", next);
    }
  });
  document.querySelector("[data-settings-panel='language']")?.addEventListener("click", (event) => {
    const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-settings-locale]");
    const next = button?.dataset.settingsLocale;
    if (next === "zh" || next === "en") {
      void publishLocale(next).then(() => {
        applyI18n();
        syncChatSettings();
      });
    }
  });
  bindUiCustomSettings();
  syncChatSettings();
}
