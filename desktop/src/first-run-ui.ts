
import { applyStaticI18n, t } from "./i18n";
import { withErrorDetail } from "./friendly-error";
import { isPersonalEdition } from "./edition";
import { supportsBrowserMcp } from "./agents-ui";
import {
  markFirstRunCompleted,
  markFirstRunDismissed,
  pickBiggestFirstRunTarget,
  pickDrainedOfficialRuntime,
  shouldShowPersonalFirstRun,
  type FirstRunPhase,
  type FirstRunTarget,
} from "./first-run";
import { OFFICIAL_PROVIDER_ID } from "./official-quota";
import { preferredRepairFilter } from "./repair-ui";
import type {
  DoctorReport,
  InstallRuntimeResponse,
  RepairPreviewResponse,
  RepairStatusFilter,
} from "./types";
import { planWiring, type WiringPlan } from "./wiring-plan";
import { listPersonalProviders, runRepairPreview, runDoctor, installRuntime, runRepairExecute, activatePersonalProvider, openPath, teamupsAccountStatus } from "./ipc";
import { runtimeHasUsableSubscription } from "./subscription-ready";

export interface FirstRunUiDeps {
  panelDiagnoseEl: HTMLElement;
  repairPreviewByRuntime: Map<string, RepairPreviewResponse>;
  repairFilterByRuntime: Map<string, RepairStatusFilter>;
  getLastReport: () => DoctorReport | null;
  renderReport: (report: DoctorReport) => Promise<void>;
  setLoading: (loading: boolean) => void;
  setStatusBanner: (kind: "ok" | "warn" | "error" | "neutral", message: string) => void;
  updateAgentsSecurityOverview: (report: DoctorReport) => void;
  setMainTab: (tab: "provider") => void;
  openAskWindowForVerify: (runtime: string) => Promise<void>;
  /** Open the provider page's add form for the user's own key. */
  openAddProviderForm: () => void;
  /** Start the official sign-in or purchase; the provider page shows its progress. */
  beginOfficialPath: (path: "login" | "buy") => Promise<void>;
}

export interface FirstRunUiApi {
  getPhase: () => FirstRunPhase;
  isBusy: () => boolean;
  renderFirstRunUi: () => void;
  evaluateFirstRunFromReport: (report: DoctorReport) => Promise<void>;
  initPersonalFirstRun: () => void;
  exitFirstRun: (opts?: { completed?: boolean }) => void;
  /** Called when user returns to the Agents tab (e.g. after wiring). */
  onDiagnoseTabVisible: () => void;
}

let deps!: FirstRunUiDeps;
let firstRunPhase: FirstRunPhase = "hidden";
let firstRunTarget: FirstRunTarget | null = null;
let firstRunBusy = false;
let firstRunAutoStarted = false;
let firstRunError: string | null = null;
/** Install log to open from the error card. Empty when this failure has no log. */
let firstRunLogPath: string | null = null;
/** Last action that failed — retry button re-runs this instead of a bare welcome scan. */
let firstRunRetryKind: "scan" | "install" | "repair" | "apply" = "scan";

const firstRunEl = document.querySelector<HTMLElement>("#first-run")!;
const firstRunTitleEl = document.querySelector<HTMLElement>("#first-run-title")!;
const firstRunDescEl = document.querySelector<HTMLElement>("#first-run-desc")!;
const firstRunTargetEl = document.querySelector<HTMLElement>("#first-run-target")!;
const firstRunTargetNameEl = document.querySelector<HTMLElement>("#first-run-target-name")!;
const firstRunTargetMetaEl = document.querySelector<HTMLElement>("#first-run-target-meta")!;
const firstRunPrimaryEl = document.querySelector<HTMLButtonElement>("#first-run-primary")!;
const firstRunPrimaryLabelEl = document.querySelector<HTMLElement>("#first-run-primary-label")!;
const firstRunSpinnerEl = document.querySelector<HTMLElement>("#first-run-spinner")!;
const firstRunSecondaryEl = document.querySelector<HTMLButtonElement>("#first-run-secondary")!;
const firstRunAltEl = document.querySelector<HTMLButtonElement>("#first-run-alt")!;
const firstRunLogEl = document.querySelector<HTMLButtonElement>("#first-run-log")!;
const firstRunFootnoteEl = document.querySelector<HTMLElement>("#first-run-footnote")!;

function firstRunCopy() {
  return {
    missingInstall: (name: string) => ({
      headline: t("firstRun.missingHeadline", { name }),
      detail: t("firstRun.missingDetail"),
    }),
    needsRepair: (name: string, fail: number, warn: number, top?: string) => ({
      headline: t("firstRun.repairHeadline", { name }),
      detail:
        top ||
        t("firstRun.repairDetail", {
          fail: String(fail),
          warn: String(warn),
          top: "",
        }),
    }),
    needsWiring: (name: string) => ({
      headline: t("firstRun.wiringHeadline", { name }),
      detail: t("firstRun.wiringDetail"),
    }),
    allGood: () => ({
      headline: t("firstRun.successHeadline"),
      detail: t("firstRun.successDetail"),
    }),
  };
}

function setFirstRunPhase(phase: FirstRunPhase): void {
  firstRunPhase = phase;
  const active =
    phase !== "hidden" && phase !== "awaitingWiring";
  firstRunEl.hidden = !active;
  firstRunEl.classList.toggle("is-error", phase === "error");
  deps.panelDiagnoseEl.classList.toggle("is-first-run", active);
  deps.panelDiagnoseEl.classList.toggle("is-first-run-done", !active);
  if (!active) {
    return;
  }
  applyStaticI18n(firstRunEl);
}

function showError(
  message: string,
  retry: "scan" | "install" | "repair" | "apply",
  logPath: string | null = null,
): void {
  firstRunError = message;
  firstRunLogPath = logPath;
  firstRunRetryKind = retry;
  firstRunBusy = false;
  firstRunPhase = "error";
  renderFirstRunUi();
  deps.setStatusBanner("error", message);
}

function clearError(): void {
  firstRunError = null;
  firstRunLogPath = null;
}

function renderFirstRunUi(): void {
  if (firstRunPhase === "hidden" || firstRunPhase === "awaitingWiring") {
    setFirstRunPhase(firstRunPhase);
    return;
  }

  setFirstRunPhase(firstRunPhase);
  const busy =
    firstRunBusy ||
    firstRunPhase === "scanning" ||
    firstRunPhase === "probing" ||
    firstRunPhase === "fixing" ||
    firstRunPhase === "installing";
  firstRunSpinnerEl.hidden = !busy;
  firstRunPrimaryEl.disabled = busy;
  const showInstallLog = firstRunPhase === "error" && Boolean(firstRunLogPath);
  firstRunLogEl.hidden = !showInstallLog;
  if (showInstallLog) {
    firstRunLogEl.textContent = t("runtime.openInstallLog");
    firstRunLogEl.disabled = busy;
  }
  firstRunAltEl.hidden = true;
  // Allow skip even while scanning so users are not trapped.
  firstRunSecondaryEl.disabled = false;

  if (firstRunPhase === "error") {
    firstRunTitleEl.textContent = t("firstRun.errorHeadline");
    firstRunDescEl.textContent = firstRunError ?? t("firstRun.scanFailed", { error: "unknown" });
    firstRunTargetEl.hidden = !firstRunTarget;
    if (firstRunTarget) {
      firstRunTargetNameEl.textContent = firstRunTarget.displayName;
      firstRunTargetMetaEl.textContent = t("firstRun.targetMetaError");
    }
    firstRunPrimaryLabelEl.textContent = t("firstRun.retry");
    firstRunSecondaryEl.textContent = t("firstRun.skip");
    firstRunFootnoteEl.textContent = t("firstRun.footnoteError");
    return;
  }

  if (firstRunPhase === "welcome") {
    firstRunTitleEl.textContent = t("firstRun.title");
    firstRunDescEl.textContent = t("firstRun.desc");
    firstRunTargetEl.hidden = true;
    firstRunPrimaryLabelEl.textContent = t("firstRun.scan");
    firstRunSecondaryEl.textContent = t("firstRun.skip");
    firstRunFootnoteEl.textContent = t("firstRun.footnote");
    return;
  }

  if (firstRunPhase === "scanning" || firstRunPhase === "probing") {
    firstRunTitleEl.textContent = t("firstRun.title");
    firstRunDescEl.textContent =
      firstRunPhase === "scanning" ? t("firstRun.scanning") : t("firstRun.probing");
    firstRunTargetEl.hidden = true;
    firstRunPrimaryLabelEl.textContent =
      firstRunPhase === "scanning" ? t("firstRun.scanning") : t("firstRun.probing");
    firstRunSecondaryEl.textContent = t("firstRun.skip");
    firstRunFootnoteEl.textContent = t("firstRun.footnote");
    return;
  }

  if (firstRunPhase === "awaitingVerify" && firstRunTarget) {
    const target = firstRunTarget;
    firstRunTitleEl.textContent = t("firstRun.verifyHeadline", { name: target.displayName });
    firstRunDescEl.textContent = t("firstRun.verifyDetail");
    firstRunTargetEl.hidden = false;
    firstRunTargetNameEl.textContent = target.displayName;
    firstRunTargetMetaEl.textContent = t("firstRun.targetMetaVerify");
    firstRunPrimaryLabelEl.textContent = t("firstRun.verify");
    firstRunSecondaryEl.textContent = t("firstRun.verifySkip");
    firstRunFootnoteEl.textContent = t("firstRun.footnoteVerify");
    return;
  }

  if (firstRunPhase === "success" || firstRunTarget?.kind === "none") {
    firstRunTitleEl.textContent = t("firstRun.successHeadline");
    firstRunDescEl.textContent = t("firstRun.successDetail");
    firstRunTargetEl.hidden = true;
    firstRunPrimaryLabelEl.textContent = t("firstRun.done");
    firstRunSecondaryEl.textContent = t("firstRun.skip");
    firstRunFootnoteEl.textContent = t("firstRun.footnote");
    firstRunPhase = "success";
    return;
  }

  const target = firstRunTarget!;
  firstRunTitleEl.textContent = target.headline;
  firstRunDescEl.textContent = target.detail;
  firstRunTargetEl.hidden = false;
  firstRunTargetNameEl.textContent = target.displayName;
  if (target.kind === "install") {
    firstRunTargetMetaEl.textContent = t("firstRun.targetMetaInstall");
    firstRunPrimaryLabelEl.textContent =
      firstRunPhase === "installing"
        ? t("firstRun.installing")
        : t("firstRun.install", { name: target.displayName });
    firstRunFootnoteEl.textContent = t("firstRun.footnote");
  } else if (target.kind === "wiring") {
    firstRunTargetMetaEl.textContent = target.applyProviderId
      ? t("firstRun.targetMetaWiringReady")
      : t("firstRun.targetMetaWiring");
    if (target.applyProviderId) {
      firstRunPrimaryLabelEl.textContent =
        firstRunPhase === "fixing"
          ? t("firstRun.wiringApplying")
          : t("firstRun.wiringApply", { name: target.displayName });
      firstRunFootnoteEl.textContent = target.officialPath
        ? t("firstRun.footnoteWiringReadyOfficial")
        : t("firstRun.footnoteWiringReady");
    } else if (target.officialPath) {
      firstRunPrimaryLabelEl.textContent = t("firstRun.ownKey");
      firstRunFootnoteEl.textContent = t("firstRun.footnoteWiringOfficial");
    } else {
      firstRunPrimaryLabelEl.textContent = t("firstRun.wiring");
      firstRunFootnoteEl.textContent = t("firstRun.footnoteWiring");
    }
    if (target.officialPath) {
      firstRunAltEl.hidden = false;
      firstRunAltEl.disabled = busy;
      firstRunAltEl.textContent =
        target.officialPath === "login" ? t("firstRun.officialLogin") : t("firstRun.officialBuy");
    }
  } else {
    firstRunTargetMetaEl.textContent = t("firstRun.targetMetaRepair", {
      fail: String(target.fail),
      warn: String(target.warn),
    });
    firstRunPrimaryLabelEl.textContent =
      firstRunPhase === "fixing" ? t("firstRun.fixing") : t("firstRun.fix");
    firstRunFootnoteEl.textContent = t("firstRun.footnote");
  }
  firstRunSecondaryEl.textContent = t("firstRun.skip");
}

function exitFirstRun(opts: { completed?: boolean } = {}): void {
  if (opts.completed) {
    markFirstRunCompleted();
  } else {
    markFirstRunDismissed();
  }
  firstRunTarget = null;
  firstRunBusy = false;
  clearError();
  setFirstRunPhase("hidden");
  deps.panelDiagnoseEl.classList.remove("is-first-run");
  deps.panelDiagnoseEl.classList.add("is-first-run-done");
  firstRunEl.hidden = true;
  const lastReport = deps.getLastReport();
  if (lastReport) {
    void deps.renderReport(lastReport);
  }
}

/** Leave for Wiring without dismissing — return to Agents to resume. */
function suspendForWiring(): void {
  clearError();
  firstRunBusy = false;
  firstRunPhase = "awaitingWiring";
  setFirstRunPhase("awaitingWiring");
  deps.setMainTab("provider");
}

/** Own-key path: park on the provider page with the add form open. */
function runFirstRunOwnKey(): void {
  suspendForWiring();
  deps.openAddProviderForm();
}

/** Park on the provider page, where sign-in and the new balance show up. */
async function runFirstRunOfficialPath(path: "login" | "buy"): Promise<void> {
  suspendForWiring();
  await deps.beginOfficialPath(path);
}

function readWiringInputs() {
  return Promise.all([
    listPersonalProviders().catch(() => null),
    teamupsAccountStatus().catch(() => null),
  ]);
}

/**
 * Any link with quota upgrades wiring to a one-click write; with neither, the
 * card leads with the user's own key and keeps the official account as a fallback.
 */
function withWiringPlan(target: FirstRunTarget, plan: WiringPlan): FirstRunTarget {
  if (plan.kind === "apply") {
    const providerName =
      plan.providerId === OFFICIAL_PROVIDER_ID
        ? t("personal.officialName")
        : plan.providerName.trim() || t("nav.wiring");
    return {
      ...target,
      applyProviderId: plan.providerId,
      applyProviderName: providerName,
      officialPath: plan.officialPath ?? undefined,
      headline: t("firstRun.wiringReadyHeadline", { name: target.displayName }),
      detail: t("firstRun.wiringReadyDetail", {
        name: target.displayName,
        provider: providerName,
      }),
    };
  }
  if (plan.kind === "getQuota") {
    return {
      ...target,
      officialPath: plan.officialPath,
      detail:
        plan.officialPath === "login"
          ? t("firstRun.wiringDetailOfficialLogin")
          : t("firstRun.wiringDetailOfficialBuy"),
    };
  }
  return target;
}

async function enrichWiringTarget(target: FirstRunTarget): Promise<FirstRunTarget> {
  if (target.kind !== "wiring") {
    return target;
  }
  const [doc, account] = await readWiringInputs();
  return withWiringPlan(target, planWiring(doc, account));
}

/** A clean scan still needs a link with quota when the agent rides an empty official line. */
async function drainedOfficialTarget(report: DoctorReport): Promise<FirstRunTarget | null> {
  const [doc, account] = await readWiringInputs();
  const runtime = pickDrainedOfficialRuntime(report, account);
  if (!runtime) {
    return null;
  }
  if (await runtimeHasUsableSubscription(runtime.id)) {
    return null;
  }
  return withWiringPlan(
    {
      runtimeId: runtime.id,
      displayName: runtime.display_name,
      kind: "wiring",
      headline: t("firstRun.officialEmptyHeadline", { name: runtime.display_name }),
      detail: "",
      fail: 0,
      warn: 0,
      canApply: false,
    },
    planWiring(doc, account),
  );
}

function invalidatePreview(runtimeId: string): void {
  deps.repairPreviewByRuntime.delete(runtimeId);
  deps.repairFilterByRuntime.delete(runtimeId);
}

async function probeInstalledForFirstRun(
  report: DoctorReport,
  opts?: { force?: boolean },
): Promise<void> {
  const installed = report.runtimes.filter((runtime) => runtime.installed);
  await Promise.all(
    installed.map(async (runtime) => {
      if (!opts?.force && deps.repairPreviewByRuntime.has(runtime.id)) {
        return;
      }
      if (opts?.force) {
        invalidatePreview(runtime.id);
      }
      try {
        const preview = await runRepairPreview({
          runtime: runtime.id,
        });
        deps.repairPreviewByRuntime.set(runtime.id, preview);
        deps.repairFilterByRuntime.set(runtime.id, preferredRepairFilter(preview));
      } catch {
        // Keep scanning other runtimes; missing preview just lowers ranking.
      }
    }),
  );
}

async function evaluateFirstRunFromReport(
  report: DoctorReport,
  opts?: { forceProbe?: boolean },
): Promise<void> {
  if (firstRunPhase === "hidden") {
    return;
  }
  // Resume from wiring park into the normal probe flow.
  if (firstRunPhase === "awaitingWiring") {
    firstRunPhase = "probing";
  }
  clearError();
  firstRunPhase = "probing";
  firstRunBusy = true;
  renderFirstRunUi();
  try {
    await probeInstalledForFirstRun(report, { force: opts?.forceProbe });
    firstRunTarget = await enrichWiringTarget(
      pickBiggestFirstRunTarget(report, deps.repairPreviewByRuntime, firstRunCopy()),
    );
    if (firstRunTarget.kind === "none") {
      firstRunTarget = (await drainedOfficialTarget(report)) ?? firstRunTarget;
    }
    firstRunPhase = firstRunTarget.kind === "none" ? "success" : "issue";
  } finally {
    firstRunBusy = false;
    renderFirstRunUi();
    deps.updateAgentsSecurityOverview(report);
  }
}

async function runFirstRunScan(opts?: { forceProbe?: boolean }): Promise<void> {
  if (firstRunBusy) {
    return;
  }
  clearError();
  firstRunBusy = true;
  firstRunPhase = "scanning";
  firstRunRetryKind = "scan";
  renderFirstRunUi();
  deps.setLoading(true);
  try {
    const report = await runDoctor();
    await deps.renderReport(report);
    firstRunBusy = false;
    await evaluateFirstRunFromReport(report, { forceProbe: opts?.forceProbe });
  } catch (error) {
    showError(withErrorDetail(t("firstRun.scanFailed"), error), "scan");
  } finally {
    deps.setLoading(false);
  }
}

function installSucceeded(report: InstallRuntimeResponse): boolean {
  if (!report.install_needed) {
    return true;
  }
  return report.install_succeeded || report.after_installed;
}

function installFailureDetail(report: InstallRuntimeResponse): {
  message: string;
  logPath: string | null;
} {
  if (report.install_log_path) {
    return {
      message: t("firstRun.installIncomplete"),
      logPath: report.install_log_path,
    };
  }
  return { message: t("firstRun.installFailed"), logPath: null };
}

async function runFirstRunInstall(target: FirstRunTarget): Promise<void> {
  firstRunBusy = true;
  firstRunPhase = "installing";
  firstRunRetryKind = "install";
  renderFirstRunUi();
  try {
    const report = await installRuntime({
      runtime: target.runtimeId,
      force: false,
    });
    if (!installSucceeded(report)) {
      const failure = installFailureDetail(report);
      showError(failure.message, "install", failure.logPath);
      return;
    }
    invalidatePreview(target.runtimeId);
    firstRunBusy = false;
    // Force re-probe so a freshly installed runtime is ranked correctly.
    await runFirstRunScan({ forceProbe: true });
  } catch (error) {
    showError(withErrorDetail(t("firstRun.installFailed"), error), "install");
  }
}

async function runFirstRunRepair(target: FirstRunTarget): Promise<void> {
  firstRunBusy = true;
  firstRunPhase = "fixing";
  firstRunRetryKind = "repair";
  renderFirstRunUi();
  try {
    let preview = deps.repairPreviewByRuntime.get(target.runtimeId);
    if (!preview) {
      preview = await runRepairPreview({
        runtime: target.runtimeId,
      });
      deps.repairPreviewByRuntime.set(target.runtimeId, preview);
    }
    if (!preview.can_apply_repair) {
      // Cannot auto-fix here — steer toward wiring in place.
      firstRunBusy = false;
      const lastReport = deps.getLastReport();
      if (lastReport) {
        firstRunTarget = await enrichWiringTarget(
          pickBiggestFirstRunTarget(
            lastReport,
            deps.repairPreviewByRuntime,
            firstRunCopy(),
          ),
        );
      }
      if (firstRunTarget?.kind === "wiring") {
        firstRunPhase = "issue";
        renderFirstRunUi();
        deps.setStatusBanner("warn", t("firstRun.repairNotAuto"));
        return;
      }
      showError(t("firstRun.repairStays"), "repair");
      return;
    }
    const report = await runRepairExecute({
      runtime: target.runtimeId,
    });
    deps.repairPreviewByRuntime.set(target.runtimeId, report);
    firstRunBusy = false;
    if (target.fail > 0 && report.summary.fail >= target.fail) {
      showError(t("firstRun.repairStays"), "repair");
      return;
    }
    if (supportsBrowserMcp(target.runtimeId)) {
      firstRunTarget = {
        ...target,
        fail: report.summary.fail,
        warn: report.summary.warn,
        canApply: report.can_apply_repair,
      };
      firstRunPhase = "awaitingVerify";
      renderFirstRunUi();
      deps.setStatusBanner("ok", t("repair.applyOkNextVerify"));
      return;
    }
    await runFirstRunScan({ forceProbe: true });
  } catch (error) {
    showError(withErrorDetail(t("firstRun.fixFailed"), error), "repair");
  }
}

async function runFirstRunApplyProvider(target: FirstRunTarget): Promise<void> {
  const providerId = target.applyProviderId;
  if (!providerId) {
    suspendForWiring();
    return;
  }
  firstRunBusy = true;
  firstRunPhase = "fixing";
  firstRunRetryKind = "apply";
  renderFirstRunUi();
  // Let the spinner paint before the heavy mode-switch work.
  await new Promise<void>((resolve) => {
    requestAnimationFrame(() => resolve());
  });
  try {
    const report = await activatePersonalProvider({ id: providerId });
    const hermes = report.runtimes.find((runtime) => runtime.runtime_id === target.runtimeId);
    if (hermes && !hermes.applied) {
      showError(
        t("firstRun.wiringApplyFailed", { name: target.displayName }),
        "apply",
      );
      return;
    }
    // Provider write touches every runtime — drop stale repair previews.
    deps.repairPreviewByRuntime.clear();
    deps.repairFilterByRuntime.clear();
    deps.setStatusBanner(
      "ok",
      t("personal.applyOk", {
        name: report.provider_name ?? target.applyProviderName ?? providerId,
      }),
    );
    firstRunBusy = false;
    await runFirstRunScan({ forceProbe: true });
  } catch (error) {
    showError(
      withErrorDetail(
        t("firstRun.wiringApplyFailed", { name: target.displayName }),
        error,
      ),
      "apply",
    );
  }
}

async function runFirstRunVerify(target: FirstRunTarget): Promise<void> {
  firstRunBusy = true;
  renderFirstRunUi();
  try {
    await deps.openAskWindowForVerify(target.runtimeId);
    exitFirstRun({ completed: true });
  } catch (error) {
    showError(withErrorDetail(t("runtime.openFailed"), error), "repair");
  } finally {
    firstRunBusy = false;
  }
}

async function runFirstRunPrimaryAction(): Promise<void> {
  if (firstRunBusy) {
    return;
  }
  if (firstRunPhase === "error") {
    if (firstRunRetryKind === "install" && firstRunTarget?.kind === "install") {
      await runFirstRunInstall(firstRunTarget);
      return;
    }
    if (firstRunRetryKind === "repair" && firstRunTarget?.kind === "repair") {
      await runFirstRunRepair(firstRunTarget);
      return;
    }
    if (firstRunRetryKind === "apply" && firstRunTarget?.kind === "wiring") {
      await runFirstRunApplyProvider(firstRunTarget);
      return;
    }
    await runFirstRunScan({ forceProbe: true });
    return;
  }
  if (firstRunPhase === "welcome" || firstRunPhase === "scanning") {
    await runFirstRunScan();
    return;
  }
  if (firstRunPhase === "awaitingVerify" && firstRunTarget) {
    await runFirstRunVerify(firstRunTarget);
    return;
  }
  if (firstRunPhase === "success") {
    exitFirstRun({ completed: true });
    return;
  }
  const target = firstRunTarget;
  if (!target) {
    await runFirstRunScan({ forceProbe: true });
    return;
  }
  if (target.kind === "wiring") {
    if (target.applyProviderId) {
      await runFirstRunApplyProvider(target);
      return;
    }
    if (target.officialPath) {
      runFirstRunOwnKey();
      return;
    }
    suspendForWiring();
    return;
  }
  if (target.kind === "install") {
    await runFirstRunInstall(target);
    return;
  }
  if (target.kind === "repair") {
    await runFirstRunRepair(target);
  }
}

function onDiagnoseTabVisible(): void {
  if (firstRunPhase !== "awaitingWiring" || firstRunBusy) {
    return;
  }
  void runFirstRunScan({ forceProbe: true });
}

function initPersonalFirstRun(): void {
  if (!shouldShowPersonalFirstRun(isPersonalEdition())) {
    setFirstRunPhase("hidden");
    firstRunEl.hidden = true;
    deps.panelDiagnoseEl.classList.remove("is-first-run");
    return;
  }
  firstRunPhase = "welcome";
  clearError();
  renderFirstRunUi();
  if (!firstRunAutoStarted) {
    firstRunAutoStarted = true;
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        void runFirstRunScan();
      });
    });
  }
}

export function initFirstRunUi(d: FirstRunUiDeps): FirstRunUiApi {
  deps = d;
  firstRunPrimaryEl.addEventListener("click", () => {
    void runFirstRunPrimaryAction();
  });
  firstRunAltEl.addEventListener("click", () => {
    const path = firstRunTarget?.officialPath;
    if (firstRunBusy || !path) return;
    void runFirstRunOfficialPath(path);
  });
  firstRunLogEl.addEventListener("click", () => {
    const path = firstRunLogPath;
    if (!path) return;
    void openPath({ path }).catch((error) => {
      deps.setStatusBanner("error", withErrorDetail(t("runtime.openFailed"), error));
    });
  });
  firstRunSecondaryEl.addEventListener("click", () => {
    if (firstRunBusy && firstRunPhase !== "error") {
      // Soft cancel: dismiss even mid-scan so users are never trapped.
    }
    if (firstRunPhase === "awaitingVerify") {
      exitFirstRun({ completed: true });
      return;
    }
    exitFirstRun({ completed: firstRunPhase === "success" });
  });
  return {
    getPhase: () => firstRunPhase,
    isBusy: () => firstRunBusy,
    renderFirstRunUi,
    evaluateFirstRunFromReport,
    initPersonalFirstRun,
    exitFirstRun,
    onDiagnoseTabVisible,
  };
}
