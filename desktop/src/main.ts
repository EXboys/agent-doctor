import "./platform";
import { mountWindowChrome, syncWindowControlLabels } from "./window-chrome";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { applyStaticI18n, getLocale, type Locale } from "./i18n";
import { bindLocaleSync, publishLocale } from "./locale-sync";
import { initUpdaterUi } from "./updater";
import { isTeamEdition } from "./edition";
import {
  appState,
  repairFilterByRuntime,
  repairPreviewByRuntime,
} from "./app-state";
import { initAgentsPanel } from "./agents-panel";
import { initWiringUi } from "./wiring-ui";
import { initWorkspaceUi } from "./workspace-ui";
import { initResourcesHub } from "./resources-hub";
import { initFirstRunUi } from "./first-run-ui";
import { bindL1HotReload } from "./l1-reload";
import { bindToolboxSnapshot, bindToolboxUnfold } from "./dock/toolbox-unfold";
import { bindToolboxAutofold } from "./dock/toolbox-autofold";
import { bindAppTheme } from "./theme";
import { bindThemeToggle } from "./theme-toggle";
import { cachedDoctorReport } from "./ipc";
import { loadRuntimeCatalog } from "./runtime-catalog";
import type { DoctorReport, MainTabId } from "./types";

await loadRuntimeCatalog();

// macOS overlays the system traffic lights. Windows draws its own caption buttons.
document.documentElement.classList.add("is-opaque-shell");
mountWindowChrome();
bindAppTheme();
bindThemeToggle();
bindL1HotReload();

const mainTabsEl = document.querySelector<HTMLElement>("#main-tabs")!;
const mainPanels = Array.from(document.querySelectorAll<HTMLElement>("[data-main-panel]"));
const langSwitchEl = document.querySelector<HTMLElement>(".lang-switch")!;
const widgetToolbarEl = document.querySelector<HTMLElement>(".widget-toolbar")!;
const mainWindow = getCurrentWindow();
const appVersionEl = document.querySelector<HTMLElement>("#app-version");
const checkUpdateEl = document.querySelector<HTMLButtonElement>("#check-update");

type ModuleRefs = {
  agents: ReturnType<typeof initAgentsPanel> | null;
  wiring: ReturnType<typeof initWiringUi> | null;
  workspace: ReturnType<typeof initWorkspaceUi> | null;
  resources: ReturnType<typeof initResourcesHub> | null;
  firstRun: ReturnType<typeof initFirstRunUi> | null;
};

const refs: ModuleRefs = {
  agents: null,
  wiring: null,
  workspace: null,
  resources: null,
  firstRun: null,
};

function setMainTab(tab: MainTabId) {
  mainTabsEl.querySelectorAll<HTMLButtonElement>("[data-main-tab]").forEach((button) => {
    const active = button.dataset.mainTab === tab;
    button.classList.toggle("is-active", active);
    button.setAttribute("aria-selected", active ? "true" : "false");
  });
  for (const panel of mainPanels) {
    const active = panel.dataset.mainPanel === tab;
    panel.classList.toggle("is-active", active);
    panel.hidden = !active;
  }
  if (tab === "resources") {
    void refs.resources?.loadResourcesHub();
  }
  if (tab === "provider") {
    void refs.wiring?.loadPersonalProviderStatus();
  }
  if (tab === "diagnose") {
    refs.firstRun?.onDiagnoseTabVisible();
  }
}

function updateLangButtons() {
  const current = getLocale();
  langSwitchEl.querySelectorAll<HTMLButtonElement>(".lang-btn").forEach((button) => {
    const active = button.dataset.lang === current;
    button.classList.toggle("is-active", active);
    button.setAttribute("aria-pressed", String(active));
  });
}

async function switchLocale(next: Locale) {
  if (next === getLocale()) {
    return;
  }
  await publishLocale(next);
  applyMainLocale();
}

function applyMainLocale() {
  updateLangButtons();
  applyStaticI18n();
  syncWindowControlLabels();
  if (refs.firstRun && refs.firstRun.getPhase() !== "hidden" && refs.firstRun.getPhase() !== "awaitingWiring") {
    refs.firstRun.renderFirstRunUi();
  }
  refs.workspace?.reloadLocale();
  refs.resources?.reloadLocale();
  void refs.agents?.reloadLocale();
  void refs.wiring?.reloadWiringLocale();
}

refs.agents = initAgentsPanel({
  setMainTab,
  loadWorkspaces: () => refs.workspace!.loadWorkspaces(),
  addProject: () => {
    setMainTab("workspace");
    void refs.workspace?.registerProject();
  },
  rewireCurrentMode: (hintEl) => refs.wiring!.rewireCurrentMode(hintEl),
  onDoctorReport: async (report) => {
    refs.resources?.updateResourcesHubSummary();
    if (refs.firstRun && refs.firstRun.getPhase() !== "hidden" && !refs.firstRun.isBusy()) {
      await refs.firstRun.evaluateFirstRunFromReport(report);
    }
  },
});

refs.wiring = initWiringUi({
  setMainTab: (tab) => setMainTab(tab),
  refresh: () => refs.agents!.refresh(),
  loadSkillsInventory: () => refs.resources!.loadSkillsInventory(),
  hideSkillsInventory: () => refs.resources!.hideSkillsInventory(),
});

refs.workspace = initWorkspaceUi({
  onWorkspacesChanged: () => {},
});

refs.resources = initResourcesHub();

refs.firstRun = initFirstRunUi({
  panelDiagnoseEl: refs.agents.panelDiagnoseEl,
  repairPreviewByRuntime,
  repairFilterByRuntime,
  getLastReport: () => appState.lastReport,
  renderReport: (report) => refs.agents!.renderReport(report),
  setLoading: (loading) => refs.agents!.setLoading(loading),
  setStatusBanner: (kind, message) => refs.agents!.setStatusBanner(kind, message),
  updateAgentsSecurityOverview: (report) => refs.agents!.updateAgentsSecurityOverview(report),
  setMainTab: (tab) => setMainTab(tab),
  openAskWindowForVerify: (runtime) => refs.agents!.openAskWindowForVerify(runtime),
  openAddProviderForm: () => refs.wiring!.openAddProviderForm(),
  beginOfficialPath: (path) => refs.wiring!.beginOfficialPath(path),
});

langSwitchEl.addEventListener("click", (event) => {
  const button = (event.target as HTMLElement).closest<HTMLButtonElement>(".lang-btn");
  const lang = button?.dataset.lang;
  if (lang === "en" || lang === "zh") {
    void switchLocale(lang);
  }
});

mainTabsEl.addEventListener("click", (event) => {
  const button = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-main-tab]");
  const tab = button?.dataset.mainTab;
  if (tab === "diagnose" || tab === "resources" || tab === "provider" || tab === "workspace") {
    setMainTab(tab);
  }
});

widgetToolbarEl.addEventListener("dblclick", (event) => {
  if (!(event.target as HTMLElement).closest("button")) {
    void mainWindow.toggleMaximize();
  }
});
document.querySelector(".status-bar")?.addEventListener("dblclick", (event) => {
  if (!(event.target as HTMLElement).closest("button")) {
    void mainWindow.toggleMaximize();
  }
});

void listen<DoctorReport>("doctor-report", (event) => {
  void (async () => {
    await refs.agents!.renderReport(event.payload);
    refs.resources?.updateResourcesHubSummary();
    if (refs.firstRun && refs.firstRun.getPhase() !== "hidden" && !refs.firstRun.isBusy()) {
      await refs.firstRun.evaluateFirstRunFromReport(event.payload);
    }
  })();
});

void listen<{ tab?: string }>("main-navigate", (event) => {
  const tab = event.payload?.tab;
  if (tab === "diagnose" || tab === "resources" || tab === "provider" || tab === "workspace") {
    setMainTab(tab);
  }
});

void listen("workspace-changed", () => {
  void refs.workspace!.loadWorkspaces();
  void refs.resources!.loadMcpStatus();
});

void listen("personal-provider-changed", () => {
  void refs.wiring?.loadPersonalProviderStatus();
  void refs.wiring?.loadModeStatus();
});

bindLocaleSync(() => applyMainLocale());
applyStaticI18n();
refs.wiring.syncProviderPanelToEdition();
refs.wiring.updateFooterCopy(isTeamEdition() ? "team" : "personal");
refs.wiring.updateWiringModeFootnote();
updateLangButtons();
refs.wiring.refreshPresetGroupLabels();
refs.wiring.applyProviderPreset("deepseek");
refs.wiring.showPersonalListView();

function afterFirstPaint(task: () => void): void {
  // A hidden toolbox (dock startup) may not get animation frames until it is
  // shown, so a timer also starts the boot work while the window stays hidden.
  let started = false;
  const run = () => {
    if (started) return;
    started = true;
    task();
  };
  requestAnimationFrame(() => {
    requestAnimationFrame(run);
  });
  window.setTimeout(run, 32);
}

bindToolboxUnfold();
bindToolboxSnapshot();
if ("__TAURI_INTERNALS__" in window && mainWindow.label === "main") {
  bindToolboxAutofold();
}

async function seedCachedDoctorReport(): Promise<void> {
  if (appState.lastReport) return;
  try {
    const cached = await cachedDoctorReport();
    if (cached && !appState.lastReport) await bootAgents.renderReport(cached);
  } catch {
    /* no cached scan yet */
  }
}

// A webview reload can preserve the native width from an open diagnose panel
// while resetting the frontend's detail state. Always restore compact startup.
void refs.agents.setMainWindowWidth(refs.agents.MAIN_COMPACT_WIDTH);
const bootAgents = refs.agents;
const bootWorkspace = refs.workspace;
const bootWiring = refs.wiring;
const bootFirstRun = refs.firstRun;
// Show chrome first. Workspace / doctor I/O can raise an OS folder prompt.
afterFirstPaint(() => {
  void bootAgents.loadProfiles();
  void bootWorkspace.loadWorkspaces();
  void bootWorkspace.loadRemoteProjects();
  void bootWiring.loadPersonalProviderStatus();
  if (isTeamEdition()) {
    void bootWiring.loadSubscriptionPool();
  }
  void bootWiring.loadModeStatus();
  // Do not call loadMcpStatus() on boot — discover_chrome / CDP probe must not
  // wake Chrome until the user opens Resources or clicks Browser smoke.
  // Local skill count is pure disk I/O, so populate the header badge quietly.
  void refs.resources?.loadSkillsInventory({ remoteStats: false });
  bootFirstRun.initPersonalFirstRun();
  if (bootFirstRun.getPhase() === "hidden") {
    void seedCachedDoctorReport().finally(() => {
      const quiet = Boolean(appState.lastReport);
      if (quiet) document.documentElement.dataset.doctorQuiet = "1";
      void bootAgents.refresh().finally(() => {
        delete document.documentElement.dataset.doctorQuiet;
      });
    });
  }
  void initUpdaterUi({ versionEl: appVersionEl, checkBtn: checkUpdateEl });
});

// TEMP(ad-debug): open the ask window on the doctor session so the boot
// self-test turn runs without any manual click. Opt in with ?ad-debug=1 on
// the main window URL; the ask window itself cannot take a query string
// (blank-window bug), so arm it via localStorage + event. Fires one second
// before the ask window's first self-test timer, and disarms afterwards.
if (
  import.meta.env.DEV &&
  new URLSearchParams(window.location.search).get("ad-debug") === "1"
) {
  window.setTimeout(async () => {
    try {
      const { adDebug, openAskWindow } = await import("./ipc");
      const { emit } = await import("@tauri-apps/api/event");
      localStorage.setItem("ad.debug.auto", "1");
      await adDebug("boot(main): armed ask self-test, opening ask window (doctor)");
      await openAskWindow({ runtime: "doctor" });
      await emit("ad-debug-arm");
      window.setTimeout(() => localStorage.removeItem("ad.debug.auto"), 30000);
    } catch (error) {
      console.error("[ad-debug] main boot open failed", error);
    }
  }, 5000);
}
