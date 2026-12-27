
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask } from "@tauri-apps/plugin-dialog";
import {
  autoFixNoticeKey,
  computeDiagnoseScore,
  failsNeedAddress,
  needsWiringFromPreview,
  scoreLooksGood,
  settingsApplyKind,
  type DiagnoseStepId,
} from "../diagnose-flow";
import { isExperimentalRuntime } from "../agent-catalog-groups";
import {
  explainLlmAccountBlock,
  missingProviderFieldsMessage,
  experimentalInstallFailure,
  installFailureSentenceFor,
  teamupsLoginFailure,
  withErrorDetail,
  formatProviderFailure,
  withProviderFailure,
  type ProviderField,
} from "../friendly-error";
import { opensOwnWindowOnly } from "../agents-ui";
import { isPersonalEdition } from "../edition";
import { t } from "../i18n";
import { ASK_VERIFY_DRAFT_KEY } from "../chat/types";
import { DEFAULT_TEAMUPS_BASE_URL } from "../teamups-site";
import type {
  InstallProgressEvent,
  ProviderProtocol,
  RepairPreviewResponse,
} from "../types";
import { officialFallback, officialLineDrained, planWiring } from "../wiring-plan";
import { runtimeHasUsableSubscription } from "../subscription-ready";
import * as dom from "./dom";
import type { DiagnosePaintApi } from "./paint";
import type { DiagnoseSession } from "./session";
import { friendlyDeepError } from "./deep-chat";
import { describeRepairSummary } from "./repair-summary";
import { deepRepair, installRuntime, runRepairExecute, verifyPersonalProvider, upsertPersonalProvider, activatePersonalProvider, getPersonalProviderStatus, listPersonalProviders, openSession, openAskWindow, focusMainTab, closeDiagnoseWindow, openBrowserUrl, startTeamupsLogin, teamupsAccountStatus } from "../ipc";

/**
 * Whether the saved provider can serve this agent: on file, and not an
 * official line with nothing left. Also refreshes what the config step offers.
 */
export async function readProviderState(session: DiagnoseSession): Promise<boolean> {
  const [status, doc, account] = await Promise.all([
    getPersonalProviderStatus(),
    listPersonalProviders().catch(() => null),
    teamupsAccountStatus().catch(() => null),
  ]);
  session.officialDrained = officialLineDrained(session.gatewayUrl, account);
  session.wiringPlan = planWiring(doc, account);
  if (!officialFallback(session.wiringPlan)) {
    session.officialPending = null;
  }
  return status.configured && !session.officialDrained;
}

export type DiagnoseActionsDeps = {
  session: DiagnoseSession;
  paint: DiagnosePaintApi;
  refreshState: (opts?: { preferStep?: DiagnoseStepId }) => Promise<void>;
  loadPreview: () => Promise<RepairPreviewResponse>;
};

export type DiagnoseActionsApi = ReturnType<typeof createDiagnoseActions>;

export function createDiagnoseActions(deps: DiagnoseActionsDeps) {
  const { session, paint } = deps;

  async function runInstall(): Promise<void> {
    paint.setBusy(true);
    dom.installProgressEl.hidden = false;
    dom.installStatusEl.textContent = t("diagnose.flow.installing");
    dom.installPercentEl.textContent = "0%";
    dom.installFillEl.style.width = "0%";
    dom.installLogEl.textContent = "";
    paint.setResult("busy", t("diagnose.flow.installing"));

    const unlisten = await listen<InstallProgressEvent>("install-progress", (event) => {
      if (event.payload.runtime_id !== session.runtimeId) {
        return;
      }
      const percent = Math.max(0, Math.min(100, Math.round(event.payload.percent)));
      dom.installStatusEl.textContent = event.payload.message || t("diagnose.flow.installing");
      dom.installPercentEl.textContent = `${percent}%`;
      dom.installFillEl.style.width = `${percent}%`;
      if (event.payload.message) {
        dom.installLogEl.textContent =
          `${dom.installLogEl.textContent}${event.payload.message}\n`.trimStart();
        dom.installLogEl.scrollTop = dom.installLogEl.scrollHeight;
      }
    });

    try {
      const report = await installRuntime({
        runtime: session.runtimeId,
        force: false,
      });
      if (report.install_succeeded || report.after_installed || !report.install_needed) {
        paint.setResult("ok", t("diagnose.flow.installOk"));
        await deps.refreshState({ preferStep: "config" });
      } else {
        const detail =
          report.skipped.map((item) => item.reason).find(Boolean) ||
          report.manual_fallback[0] ||
          "";
        paint.setResult("error", installFailureSentenceFor(session.runtimeId, detail));
      }
    } catch (error) {
      paint.setResult(
        "error",
        isExperimentalRuntime(session.runtimeId)
          ? experimentalInstallFailure(session.runtimeId)
          : withErrorDetail(t("diagnose.flow.installFailedDetail"), error),
      );
    } finally {
      unlisten();
      paint.setBusy(false);
    }
  }

  async function runAutoFix(): Promise<void> {
    paint.setBusy(true);
    paint.setResult("busy", t("diagnose.flow.autoFixing"));
    session.autoFixTried = true;
    try {
      session.preview = await runRepairExecute({
        runtime: session.runtimeId,
      });
      const kind = settingsApplyKind(session.preview);
      const browserSkipped = (session.preview.last_execute?.skipped ?? []).some((item) =>
        item.id.includes("browser"),
      );
      const note =
        kind === "nothing"
          ? browserSkipped
            ? t("diagnose.flow.autoFixBrowserSkipped")
            : t("diagnose.flow.autoFixNoChange")
          : kind === "still-fail"
            ? t("diagnose.flow.autoFixStillFail")
            : t("diagnose.flow.autoFixOk");
      session.repairNotice = note;
      paint.setResult(kind === "changed" ? "ok" : "warn", note);
      await deps.refreshState({ preferStep: "test" });
    } catch (error) {
      paint.setResult("error", withErrorDetail(t("diagnose.flow.autoFixFailed"), error));
    } finally {
      paint.setBusy(false);
    }
  }

  async function runDeepRepair(): Promise<void> {
    const ok = await ask(t("diagnose.flow.deepRepairConfirm"), {
      title: t("diagnose.flow.deepRepairCta"),
      kind: "info",
      okLabel: t("diagnose.flow.deepRepairOk"),
      cancelLabel: t("diagnose.flow.deepRepairCancel"),
    });
    if (!ok) {
      return;
    }
    paint.setBusy(true);
    paint.setResult("busy", t("diagnose.flow.deepRepairing"));
    let repaired = false;
    try {
      const summary = await deepRepair({ runtime: session.runtimeId });
      session.accountBlock = null;
      session.repairTried = summary.issue_score_after >= summary.issue_score_before;
      session.repairNotice = describeRepairSummary(summary);
      repaired = true;
    } catch (error) {
      const account = explainLlmAccountBlock(error);
      session.accountBlock = account;
      paint.setResult(account ? "warn" : "error", friendlyDeepError(error));
    } finally {
      paint.setBusy(false);
    }
    if (!repaired && session.accountBlock) {
      paint.paintAll();
    }
    if (repaired) {
      await deps.refreshState({ preferStep: "test" });
    }
  }

  async function runVerifyAndSave(opts?: { advance?: boolean }): Promise<boolean> {
    const advance = opts?.advance !== false;
    const url = dom.urlEl.value.trim();
    const key = dom.keyEl.value.trim();
    const model = dom.modelEl.value.trim();
    const name = dom.providerNameEl.value.trim() || "Provider";
    const protocol = (
      dom.protocolEl.value === "anthropic" ? "anthropic" : "openai"
    ) as ProviderProtocol;
    const missing: ProviderField[] = [];
    if (!url) missing.push("url");
    if (!key) missing.push("key");
    if (!model) missing.push("model");
    if (missing.length > 0) {
      paint.setResult("error", missingProviderFieldsMessage(missing));
      return false;
    }

    paint.setBusy(true);
    paint.setResult("busy", t("diagnose.flow.verifying"));
    try {
      const verify = await verifyPersonalProvider({
        url,
        key,
        protocol,
      });
      if (!verify.ok) {
        paint.setResult(
          "error",
          formatProviderFailure(verify.message, {
            statusCode: verify.status_code,
            regionsProbed: true,
          }),
        );
        return false;
      }

      paint.setResult("busy", t("diagnose.flow.saving"));
      const savedUrl = verify.resolved_url?.trim() || url;
      const doc = await upsertPersonalProvider({
        id: null,
        name,
        url: savedUrl,
        key,
        model,
        protocol,
        activate: false,
      });
      const targetId =
        doc.providers.find((item) => item.name === name && item.url === savedUrl)?.id ??
        doc.providers[doc.providers.length - 1]?.id;
      if (!targetId) {
        throw new Error("saved provider id missing");
      }
      const setup = await activatePersonalProvider({
        id: targetId,
      });
      dom.keyEl.value = "";
      session.keySaved = true;
      const probeOk = setup.verify?.ok !== false;
      if (!probeOk) {
        paint.setResult(
          "error",
          formatProviderFailure(setup.verify?.message ?? t("diagnose.flow.verifyFailedShort"), {
            statusCode: setup.verify?.status_code,
            regionsProbed: true,
          }),
        );
        session.configured = false;
        session.activeStep = "config";
        paint.paintAll();
        return false;
      }
      session.configured = true;
      session.guideFillConfig = false;
      if (!advance) {
        paint.setResult("ok", t("diagnose.flow.savedNext"));
        session.activeStep = "config";
        paint.paintAll();
        return true;
      }
      paint.setResult("ok", t("diagnose.flow.configOk", { name: setup.provider_name ?? name }));
      await deps.refreshState({ preferStep: "test" });
      return true;
    } catch (error) {
      paint.setResult("error", withProviderFailure("diagnose.flow.configFailed", error));
      return false;
    } finally {
      paint.setBusy(false);
    }
  }

  /** Leave the key form. A key still in the box is saved first. */
  async function goConfigNext(): Promise<void> {
    if (dom.keyEl.value.trim()) {
      await runVerifyAndSave({ advance: true });
      return;
    }
    if (session.configured || session.keySaved) {
      await deps.refreshState({ preferStep: "test" });
      return;
    }
    paint.setResult("error", missingProviderFieldsMessage(["key"]));
  }

  async function providerReady(): Promise<boolean> {
    const saved = isPersonalEdition()
      ? await readProviderState(session)
      : (await getPersonalProviderStatus()).configured;
    if (saved) {
      return true;
    }
    // A signed-in subscription is enough. Diagnosis asks whether this agent
    // can be used, not whether a key field is filled.
    return runtimeHasUsableSubscription(session.runtimeId);
  }

  /** A saved link already has quota: write it into this agent in one click. */
  async function applySavedProvider(): Promise<void> {
    const plan = session.wiringPlan;
    if (plan?.kind !== "apply") {
      return;
    }
    paint.setBusy(true);
    paint.setResult("busy", t("firstRun.wiringApplying"));
    try {
      const setup = await activatePersonalProvider({ id: plan.providerId });
      const here = setup.runtimes.find((item) => item.runtime_id === session.runtimeId);
      if (here && !here.applied) {
        paint.setResult("error", t("firstRun.wiringApplyFailed", { name: session.displayName }));
        return;
      }
      if (setup.verify?.ok === false) {
        paint.setResult(
          "error",
          formatProviderFailure(setup.verify.message ?? t("diagnose.flow.verifyFailedShort"), {
            statusCode: setup.verify.status_code,
            regionsProbed: true,
          }),
        );
        return;
      }
      paint.setResult(
        "ok",
        t("diagnose.flow.configOk", { name: setup.provider_name ?? plan.providerName }),
      );
      await deps.refreshState({ preferStep: "test" });
    } catch (error) {
      paint.setResult("error", withProviderFailure("diagnose.flow.configFailed", error));
    } finally {
      paint.setBusy(false);
    }
  }

  /** The official fallback: sign in, or buy official quota, in the browser. */
  async function startOfficialPath(): Promise<void> {
    const path = officialFallback(session.wiringPlan);
    if (!path) {
      return;
    }
    session.officialPending = path;
    try {
      if (path === "login") {
        paint.setResult("busy", t("resources.mallLoggingIn"));
        const started = await startTeamupsLogin();
        await openBrowserUrl(started.verification_url);
        return;
      }
      const account = await teamupsAccountStatus().catch(() => null);
      const base = account?.base_url?.replace(/\/+$/, "") || DEFAULT_TEAMUPS_BASE_URL;
      await openBrowserUrl(`${base}/membership`);
      paint.setResult("busy", t("diagnose.flow.officialBuyOpened"));
    } catch (error) {
      session.officialPending = null;
      paint.setResult(
        "error",
        path === "login" ? teamupsLoginFailure(error) : withErrorDetail(t("runtime.openFailed"), error),
      );
    }
  }

  async function runScoreTest(opts?: { reusePreview?: boolean }): Promise<void> {
    session.accountBlock = null;
    paint.setBusy(true);
    paint.ensureDetailsOpen();
    session.activeStep = "test";
    session.guideFillConfig = false;
    dom.panelTestEl.hidden = true;
    dom.testHintEl.hidden = true;
    paint.paintHeroTone("busy");
    dom.headlineEl.textContent = t("diagnose.flow.testHeadline");
    dom.detailEl.textContent = t("diagnose.flow.confirming");
    paint.setResult("busy", t("diagnose.flow.scoring"));

    try {
      let providerOk = true;
      if (opts?.reusePreview && session.preview && session.lastScore) {
        paint.paintScore(session.lastScore, { animateFromZero: true });
        paint.paintChecks(session.preview, { mode: "pending" });
        paint.setScanMeter(0, session.preview.checks.length, t("diagnose.flow.confirming"));
        providerOk = await providerReady();
      } else {
        paint.paintScore(
          { pass: 0, warn: 0, fail: 0, total: 0, percent: 0 },
          { animateFromZero: true },
        );
        paint.setScanMeter(0, session.preview?.checks.length ?? 0, t("diagnose.flow.confirming"));
        const [nextPreview, ok] = await Promise.all([deps.loadPreview(), providerReady()]);
        session.preview = nextPreview;
        session.lastScore = computeDiagnoseScore(session.preview);
        providerOk = ok;
        paint.paintScore(session.lastScore, { animateFromZero: true });
        paint.paintChecks(session.preview, { mode: "pending" });
        paint.setScanMeter(0, session.preview.checks.length, t("diagnose.flow.confirming"));
      }

      session.configured = providerOk && !needsWiringFromPreview(session.preview!);

      await paint.playSequentialConfirm(session.preview!);
      await paint.animateScoreCount(session.lastScore!);

      const canApplyRepair = Boolean(session.preview!.can_apply_repair);
      session.testedOk =
        providerOk &&
        scoreLooksGood(session.lastScore!) &&
        session.preview!.summary.fail === 0 &&
        !canApplyRepair;
      paint.hideScanMeter();
      dom.scoreRingEl.classList.remove("is-scanning");
      dom.testHintEl.hidden = false;
      // paintAll resets the ring to 0 while busy; scoring is done here.
      paint.setBusy(false);

      const notice = session.repairNotice;
      session.repairNotice = null;
      const withNotice = (text: string) => (notice ? `${notice} ${text}` : text);
      const scoreText = String(session.lastScore!.percent);

      if (session.testedOk) {
        session.guideFillConfig = false;
        session.repairTried = false;
        session.autoFixTried = false;
        paint.setResult(
          "ok",
          withNotice(
            t("diagnose.flow.scoreOk", {
              score: scoreText,
              pass: String(session.lastScore!.pass),
              total: String(session.lastScore!.total || session.lastScore!.pass),
            }),
          ),
        );
        session.activeStep = "test";
        paint.paintAll();
      } else {
        const needsFill = !providerOk || needsWiringFromPreview(session.preview!);
        const canFixHere = canApplyRepair && !session.autoFixTried;
        session.canAutoFix = canFixHere;
        // A saved key stays saved. Browser tools and other setting writes
        // belong on the result step, not back on the empty key form.
        if (needsFill) {
          session.guideFillConfig = true;
          session.configured = false;
          session.activeStep = "config";
          paint.setResult(
            "error",
            withNotice(t("diagnose.flow.scoreNeedsConfig", { score: scoreText })),
          );
          paint.paintAll();
        } else if (canFixHere) {
          session.guideFillConfig = false;
          session.activeStep = "test";
          const browserOnly = autoFixNoticeKey(session.preview!) === "diagnose.flow.scoreNeedsBrowser";
          paint.setResult(
            session.preview!.summary.fail > 0 ? "error" : "warn",
            withNotice(t(autoFixNoticeKey(session.preview!), { score: scoreText })),
          );
          paint.paintAll();
          dom.headlineEl.textContent = t("diagnose.flow.configDoneHeadline");
          dom.detailEl.textContent = browserOnly
            ? t("diagnose.flow.browserNext")
            : t("diagnose.flow.autoFixNext");
        } else {
          session.guideFillConfig = false;
          const fail = session.preview!.summary.fail;
          const address = failsNeedAddress(session.preview!);
          paint.setResult(
            "error",
            withNotice(
              fail === 0
                ? t("diagnose.flow.scoreNeedsFix", { score: scoreText })
                : address
                  ? session.repairTried
                    ? t("diagnose.flow.scoreNeedsAskFix", { score: scoreText, fail: String(fail) })
                    : t("diagnose.flow.scoreNeedsRepair", { score: scoreText, fail: String(fail) })
                  : t("diagnose.flow.scoreNeedsDetail", { score: scoreText, fail: String(fail) }),
            ),
          );
          paint.paintAll();
        }
      }
    } catch (error) {
      session.repairNotice = null;
      paint.hideScanMeter();
      paint.setResult("error", withErrorDetail(t("diagnose.flow.scoreFailed"), error));
    } finally {
      paint.setBusy(false);
    }
  }

  async function openDesktopApp(): Promise<void> {
    await openSession({
      runtime: session.runtimeId,
      cwd: null,
      prompt: null,
      terminal: null,
    });
    paint.setResult("ok", t("diagnose.flow.openedDesktop", { name: session.displayName }));
  }

  async function openAskYourself(): Promise<void> {
    try {
      if (opensOwnWindowOnly(session.runtimeId)) {
        await openDesktopApp();
        return;
      }
      await openAskWindow({ runtime: session.runtimeId });
    } catch (error) {
      paint.setResult("error", withErrorDetail(t("runtime.openFailed"), error));
    }
  }

  async function openAskForVerify(): Promise<void> {
    try {
      if (opensOwnWindowOnly(session.runtimeId)) {
        await openDesktopApp();
        return;
      }
      localStorage.setItem(
        ASK_VERIFY_DRAFT_KEY,
        JSON.stringify({ prompt: t("ask.verifyPrompt"), autoSend: true }),
      );
      await openAskWindow({ runtime: session.runtimeId });
      paint.setResult("ok", t("diagnose.flow.askVerifyHint"));
    } catch (error) {
      paint.setResult("error", withErrorDetail(t("runtime.openFailed"), error));
    }
  }

  async function openTeamWiring(): Promise<void> {
    try {
      await focusMainTab({ tab: "provider" });
      await closeDiagnoseWindow({ destroy: false });
    } catch (error) {
      paint.setResult("error", withErrorDetail(t("diagnose.flow.scanFailed"), error));
    }
  }

  async function closeWindow(): Promise<void> {
    try {
      await closeDiagnoseWindow({ destroy: false });
    } catch {
      try {
        await getCurrentWindow().hide();
      } catch {
        /* ignore */
      }
    }
  }

  function toggleDeep(force?: boolean): void {
    if (!session.preview || !session.installed) {
      return;
    }
    session.deepOpen = force ?? !session.deepOpen;
    if (!session.deepOpen) {
      session.repairConfirmPending = false;
    }
    paint.paintDeep();
    // After collapse, put focus back on the entry so the next step is obvious.
    // After open, land on 收起 so Esc / click-away feel connected.
    queueMicrotask(() => {
      if (session.deepOpen) {
        dom.deepCloseEl.focus();
        return;
      }
      if (!dom.deepToggleEl.hidden) {
        dom.deepToggleEl.focus();
      }
    });
  }

  return {
    runInstall,
    runAutoFix,
    runDeepRepair,
    runVerifyAndSave,
    goConfigNext,
    applySavedProvider,
    startOfficialPath,
    runScoreTest,
    openAskYourself,
    openAskForVerify,
    openTeamWiring,
    closeWindow,
    toggleDeep,
  };
}
