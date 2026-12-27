import "./platform";
import { mountWindowChrome } from "./window-chrome";
import { listen } from "@tauri-apps/api/event";
import { applyStaticI18n, getLocale, t } from "./i18n";
import { bindLocaleSync } from "./locale-sync";
import { accountBlockMessage, teamupsLoginFailure, withErrorDetail } from "./friendly-error";
import {
  computeDiagnoseScore,
  isPreviewHealthy,
  needsWiringFromPreview,
  pickInitialStep,
  scoreLooksGood,
  type DiagnoseStepId,
} from "./diagnose-flow";
import type {
  DoctorReport,
  RepairPreviewResponse,
  RuntimeDoctorResult,
} from "./types";
import { createDiagnoseActions, readProviderState } from "./diagnose/actions";
import { createDeepChat, type DeepPresetId } from "./diagnose/deep-chat";
import * as dom from "./diagnose/dom";
import { createDiagnosePaint } from "./diagnose/paint";
import { renderPresetChips } from "./diagnose/presets";
import {
  createDiagnoseSession,
  rememberDiagnoseRuntime,
  resolveInitialRuntime,
  type CheckFilter,
} from "./diagnose/session";
import { runRepairPreview, runDoctor } from "./ipc";
import { runtimeHasUsableSubscription } from "./subscription-ready";

declare global {
  interface Window {
    __AD_DIAGNOSE_RUNTIME__?: string;
    __AD_DIAGNOSE_APPLY_RUNTIME__?: (runtime: string) => void;
    __AD_DEFER_BOOT_SCAN__?: boolean;
    __AD_DIAGNOSE_ENSURE_LOADED__?: () => void;
  }
}

const session = createDiagnoseSession(resolveInitialRuntime());
rememberDiagnoseRuntime(session.runtimeId);
const deepChat = createDeepChat(session, {
  onRepaired: () => refreshState({ preferStep: "test" }),
  onAccountBlock: (kind) => {
    session.accountBlock = kind;
    paint.setResult("warn", accountBlockMessage(kind));
    if (session.activeStep === "test") {
      paint.paintAll();
    }
  },
});
const paint = createDiagnosePaint(session, deepChat);

function runtimeFromDoctor(report: DoctorReport): RuntimeDoctorResult | undefined {
  return report.runtimes.find((item) => item.id === session.runtimeId);
}

async function loadPreview(): Promise<RepairPreviewResponse> {
  return runRepairPreview({
    runtime: session.runtimeId,
  });
}

let diagnoseScanned = false;

function diagnoseBootDeferred(): boolean {
  if (window.__AD_DEFER_BOOT_SCAN__ !== true) return false;
  try {
    return sessionStorage.getItem("ad.diagnose.shown") !== "1";
  } catch {
    return true;
  }
}

function ensureDiagnoseLoaded(): void {
  try {
    sessionStorage.setItem("ad.diagnose.shown", "1");
  } catch {
    // sessionStorage can be blocked; the in-memory flag still gates the scan.
  }
  if (diagnoseScanned) return;
  void refreshState();
}

async function refreshState(opts?: { preferStep?: DiagnoseStepId }): Promise<void> {
  diagnoseScanned = true;
  paint.setBusy(true);
  paint.setResult("busy", t("diagnose.flow.scanning"));
  let autoScore = false;
  try {
    const doctor = await runDoctor();
    const runtime = runtimeFromDoctor(doctor);
    session.displayName = runtime?.display_name ?? session.runtimeId;
    session.installed = Boolean(runtime?.installed);
    dom.titleEl.textContent = t("diagnose.flow.title", { name: session.displayName });

    if (session.installed) {
      session.gatewayUrl = runtime?.profile.gateway_url ?? null;
      session.preview = await loadPreview();
      session.lastScore = computeDiagnoseScore(session.preview);
      session.canAutoFix = session.preview.can_apply_repair;
      const wiringNeeded = needsWiringFromPreview(session.preview);
      const providerOk =
        (await readProviderState(session)) ||
        (await runtimeHasUsableSubscription(session.runtimeId));
      session.configured = providerOk && !wiringNeeded;
      dom.teamStatusEl.textContent = "";
      session.testedOk =
        session.configured &&
        isPreviewHealthy(session.preview) &&
        scoreLooksGood(session.lastScore);
    } else {
      session.preview = null;
      session.lastScore = null;
      session.configured = false;
      session.testedOk = false;
      session.canAutoFix = false;
      session.gatewayUrl = null;
      session.wiringPlan = null;
      session.officialDrained = false;
    }

    session.activeStep =
      opts?.preferStep ??
      pickInitialStep({
        installed: session.installed,
        needsConfig: session.installed && !session.configured,
        healthy: session.testedOk,
      });

    // Land on config with in-window fill guidance when key / address is still missing.
    session.guideFillConfig = session.activeStep === "config" && !session.configured;

    autoScore = session.activeStep === "test";
    if (autoScore && session.preview && session.lastScore) {
      // Paint the full test shell in one frame so the window does not stretch open.
      session.testedOk = false;
      session.checkFilter = "all";
      dom.panelInstallEl.hidden = true;
      dom.panelConfigEl.hidden = true;
      dom.panelTestEl.hidden = true;
      dom.testHintEl.hidden = true;
      paint.ensureDetailsOpen();
      paint.paintHeroTone("busy");
      paint.paintSteps();
      dom.headlineEl.textContent = t("diagnose.flow.testHeadline");
      dom.detailEl.textContent = t("diagnose.flow.confirming");
      paint.setResult("busy", t("diagnose.flow.scoring"));
      paint.paintScore(session.lastScore, { animateFromZero: true });
      paint.paintChecks(session.preview, { mode: "pending" });
      paint.setScanMeter(0, session.preview.checks.length, t("diagnose.flow.confirming"));
      session.primaryAction = "run-score";
      dom.primaryEl.hidden = false;
      dom.primaryEl.textContent = t("diagnose.flow.testCta");
      dom.secondaryEl.hidden = false;
      dom.secondaryEl.textContent = t("diagnose.flow.openAskYourself");
      dom.secondaryEl.dataset.fallback = "open-ask";
    } else {
      paint.paintAll();
      paint.setResult("hide");
    }
  } catch (error) {
    paint.setResult("error", withErrorDetail(t("diagnose.flow.scanFailed"), error));
  } finally {
    paint.setBusy(false);
  }
  if (autoScore) {
    void actions.runScoreTest({ reusePreview: true });
  }
}

const actions = createDiagnoseActions({
  session,
  paint,
  refreshState,
  loadPreview,
});

function applyRuntime(next: string): void {
  const trimmed = next.trim();
  if (!trimmed) {
    return;
  }
  rememberDiagnoseRuntime(trimmed);
  if (trimmed === session.runtimeId) {
    return;
  }
  session.runtimeId = trimmed;
  session.repairTried = false;
  session.autoFixTried = false;
  session.repairNotice = null;
  session.accountBlock = null;
  void refreshState();
}

window.__AD_DIAGNOSE_APPLY_RUNTIME__ = applyRuntime;
window.__AD_DIAGNOSE_ENSURE_LOADED__ = ensureDiagnoseLoaded;

dom.checkTabsEl.addEventListener("click", (event) => {
  const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-check-filter]");
  if (!btn || btn.disabled || session.busy) {
    return;
  }
  const next = btn.dataset.checkFilter as CheckFilter | undefined;
  if (!next || (next !== "all" && next !== "pass" && next !== "warn" && next !== "fail")) {
    return;
  }
  session.checkFilter = next;
  paint.syncStatFilterUi(session.lastScore);
  paint.paintChecks(session.preview);
  paint.ensureDetailsOpen();
  dom.checkScrollEl.scrollTop = 0;
});

dom.configSaveEl.addEventListener("click", () => {
  if (session.busy) return;
  void actions.runVerifyAndSave({ advance: false });
});

dom.configNextEl.addEventListener("click", () => {
  if (session.busy) return;
  void actions.goConfigNext();
});

dom.configApplyBtnEl.addEventListener("click", () => {
  if (session.busy) return;
  void actions.applySavedProvider();
});

dom.configOfficialBtnEl.addEventListener("click", () => {
  if (session.busy) return;
  void actions.startOfficialPath();
});

void listen<{ status?: string; message?: string }>("teamups-login-finished", (event) => {
  if (session.officialPending !== "login") return;
  session.officialPending = null;
  const status = event.payload?.status || "";
  if (status === "approved") {
    void refreshState();
    return;
  }
  paint.setResult(
    "error",
    status === "expired" || status === "denied"
      ? t("resources.mallLoginExpired")
      : teamupsLoginFailure(event.payload?.message || ""),
  );
});

// Purchases land in the browser; re-check once the user comes back here.
window.addEventListener("focus", () => {
  if (session.officialPending !== "buy" || session.busy) return;
  void refreshState();
});

dom.primaryEl.addEventListener("click", () => {
  if (session.busy) {
    return;
  }
  switch (session.primaryAction) {
    case "install":
      void actions.runInstall();
      break;
    case "verify-save":
      void actions.runVerifyAndSave();
      break;
    case "open-team-wiring":
      void actions.openTeamWiring();
      break;
    case "run-score":
      void actions.runScoreTest();
      break;
    case "auto-fix":
      void actions.runAutoFix();
      break;
    case "deep-repair":
      void actions.runDeepRepair();
      break;
    case "ask-fix":
      actions.toggleDeep(true);
      void deepChat.usePreset("fix");
      break;
    case "ask-verify":
      void actions.openAskForVerify();
      break;
    case "open-ask":
      void actions.openAskYourself();
      break;
    case "open-provider":
      void actions.openTeamWiring();
      break;
    case "rescan":
      void refreshState({ preferStep: "test" });
      break;
    default:
      break;
  }
});

dom.secondaryEl.addEventListener("click", () => {
  if (session.busy) {
    return;
  }
  const fallback = dom.secondaryEl.dataset.fallback;
  if (fallback === "verify-save") {
    void actions.runVerifyAndSave();
  } else if (fallback === "open-team-wiring") {
    void actions.openTeamWiring();
  } else if (fallback === "rescan") {
    void refreshState({ preferStep: "test" });
  } else if (fallback === "open-ask") {
    void actions.openAskYourself();
  }
});

dom.deepToggleEl.addEventListener("click", () => {
  // Do not gate on session.busy — scoring must not block opening the AI chat.
  actions.toggleDeep();
});

dom.deepCloseEl.addEventListener("click", () => {
  actions.toggleDeep(false);
});

window.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) {
    return;
  }
  if (!session.deepOpen) {
    return;
  }
  event.preventDefault();
  actions.toggleDeep(false);
});

function handleDeepBodyClick(event: Event): void {
  const target = event.target as HTMLElement | null;
  if (!target) {
    return;
  }
  const preset = target.closest<HTMLButtonElement>("[data-deep-preset]");
  if (preset?.dataset.deepPreset) {
    event.preventDefault();
    void deepChat.usePreset(preset.dataset.deepPreset as DeepPresetId);
    return;
  }
  if (target.closest("#diagnose-deep-stop")) {
    event.preventDefault();
    void deepChat.stop();
    return;
  }
  if (target.closest("[data-deep-repair]")) {
    event.preventDefault();
    void deepChat.repair();
  }
}

// Listen on the drawer root so clicks still work after the body HTML is replaced.
dom.deepEl.addEventListener("click", handleDeepBodyClick);

dom.deepBodyEl.addEventListener("submit", (event) => {
  const form = (event.target as HTMLElement).closest("#diagnose-deep-form");
  if (!form) {
    return;
  }
  event.preventDefault();
  void deepChat.send();
});

function syncKeyFieldCopy(): void {
  dom.keyEl.placeholder = t("diagnose.flow.fieldKeyPlaceholder");
  const revealed = dom.keyEl.type === "text";
  dom.keyToggleEl.textContent = t(
    revealed ? "diagnose.flow.fieldKeyHide" : "diagnose.flow.fieldKeyShow",
  );
  dom.keyToggleEl.setAttribute("aria-pressed", revealed ? "true" : "false");
}

dom.keyToggleEl.addEventListener("click", () => {
  const reveal = dom.keyEl.type !== "text";
  dom.keyEl.type = reveal ? "text" : "password";
  syncKeyFieldCopy();
  dom.keyEl.focus({ preventScroll: true });
});

document.documentElement.classList.add("is-opaque-shell");
mountWindowChrome();
document.documentElement.lang = getLocale() === "zh" ? "zh-CN" : "en";
applyStaticI18n(document);
syncKeyFieldCopy();
bindLocaleSync(() => {
  document.documentElement.lang = getLocale() === "zh" ? "zh-CN" : "en";
  applyStaticI18n(document);
  syncKeyFieldCopy();
  renderPresetChips();
});
renderPresetChips();
paint.paintBootShell();
if (!diagnoseBootDeferred()) {
  void refreshState();
}

void listen<{ runtime?: string }>("diagnose-window-focus", (event) => {
  const next = event.payload?.runtime?.trim();
  if (next) {
    applyRuntime(next);
  } else {
    void refreshState();
  }
});

window.addEventListener("beforeunload", () => {
  deepChat.dispose();
});
