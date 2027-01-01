import { installsDesktopAndCli } from "../agent-catalog-groups";
import { settingsApplyKind } from "../diagnose-flow";
import {
  focusMainTab,
  openSession,
  reportFeedback,
  resignNativeSubscription,
  runRepairExecute,
} from "../ipc";
import { openUrl } from "@tauri-apps/plugin-opener";
import { teamupsAccountPageUrl } from "../teamups-site";
import {
  formatChatFailureLine,
  type ChatFailureAction,
  type ChatFailureExplain,
} from "../friendly-error";
import { t } from "../i18n";
import { nativeSessionOpenedMessage } from "./session-workspace";

const MAC_FILES_PRIVACY =
  "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders";

export type FailureRetryResult = "sent" | "queued" | "busy" | "missing" | "blocked" | "empty";

export type ChatFailureHandlers = {
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  selectedRuntime: () => string;
  currentCwd?: () => string | null;
  focusPrompt?: () => void;
  /** Resend the prompt that failed this turn (mid-conversation self-heal). */
  retryLastAsk?: () => Promise<FailureRetryResult>;
};

export function mountChatFailureBubble(
  logEl: HTMLElement,
  explain: ChatFailureExplain,
  handlers: ChatFailureHandlers,
): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "chat-failure-wrap";

  const bubble = document.createElement("div");
  bubble.className = "chat-bubble meta is-failure";
  bubble.textContent = formatChatFailureLine(explain);
  wrap.appendChild(bubble);
  mountChatFailureActions(wrap, explain, handlers);
  logEl.appendChild(wrap);
  logEl.scrollTop = logEl.scrollHeight;
  return bubble;
}

/** Buttons for a failure that already has its sentence. Skips a second copy. */
export function mountChatFailureActions(
  parent: HTMLElement,
  explain: ChatFailureExplain,
  handlers: ChatFailureHandlers,
): HTMLElement | null {
  if (explain.actions.length === 0 || parent.querySelector(".chat-failure-actions")) return null;
  const actions = document.createElement("div");
  actions.className = "chat-failure-actions";
  actions.setAttribute("role", "group");

  for (const action of explain.actions) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-failure-btn";
    btn.dataset.failureAction = action;
    btn.textContent = actionLabel(action, explain);
    btn.addEventListener("click", () => {
      void runChatFailureAction(action, explain, handlers, actions);
    });
    actions.appendChild(btn);
  }
  // Every failure offers the report escape hatch, even when the explanation
  // matched no playbook: the anonymous diagnosis log is the payload.
  if (!explain.actions.includes("report")) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "chat-failure-btn";
    btn.dataset.failureAction = "report";
    btn.textContent = actionLabel("report", explain);
    btn.addEventListener("click", () => {
      void runChatFailureAction("report", explain, handlers, actions);
    });
    actions.appendChild(btn);
  }

  const details = parent.querySelector(".chat-permission-more");
  if (details) parent.insertBefore(actions, details);
  else parent.appendChild(actions);
  return actions;
}

function actionLabel(action: ChatFailureAction, explain: ChatFailureExplain): string {
  switch (action) {
    case "provider":
      return explain.kind === "provider_url" || explain.kind === "unknown"
        ? t("repair.gatewayUnreachableNext")
        : t("chat.fail.actionProvider");
    case "repair":
      return t("diagnose.flow.autoFixCta");
    case "native":
      return t("chat.fail.actionNative");
    case "privacy":
      return t("chat.fail.actionPrivacy");
    case "askAgain":
      return t("chat.fail.actionAskAgain");
    case "relogin":
      return t("chat.fail.actionRelogin");
    case "officialLogin":
      return t("chat.fail.actionOfficialLogin");
    case "officialBuy":
      return t("chat.fail.actionOfficialBuy");
    case "modelMenu":
      return t("chat.fail.actionModelMenu");
    case "report":
      return t("chat.fail.actionReport");
  }
}

function writeActionResult(
  actions: HTMLElement,
  text: string,
  tone: "ok" | "warn" | "muted",
): void {
  let note = actions.querySelector<HTMLElement>(".chat-failure-result");
  if (!note) {
    note = document.createElement("p");
    note.className = "chat-failure-result";
    actions.appendChild(note);
  }
  note.hidden = false;
  note.dataset.tone = tone;
  note.textContent = text;
}

function setActionsBusy(actions: HTMLElement, busy: boolean): void {
  actions.querySelectorAll<HTMLButtonElement>("button").forEach((btn) => {
    btn.disabled = busy;
  });
}

async function runAskAgain(
  handlers: ChatFailureHandlers,
  actions: HTMLElement,
): Promise<void> {
  if (!handlers.retryLastAsk) {
    handlers.focusPrompt?.();
    writeActionResult(actions, t("chat.fail.askAgainReady"), "muted");
    return;
  }
  setActionsBusy(actions, true);
  writeActionResult(actions, t("chat.fail.askAgainSending"), "muted");
  try {
    const result = await handlers.retryLastAsk();
    if (result === "sent" || result === "queued") {
      writeActionResult(
        actions,
        result === "queued" ? t("chat.fail.askAgainQueued") : t("chat.fail.askAgainSent"),
        "ok",
      );
      return;
    }
    if (result === "busy") {
      writeActionResult(actions, t("chat.fail.askAgainBusy"), "warn");
      return;
    }
    if (result === "blocked") {
      writeActionResult(actions, t("chat.fail.askAgainBlocked"), "warn");
      return;
    }
    handlers.focusPrompt?.();
    writeActionResult(actions, t("chat.fail.askAgainMissing"), "warn");
  } catch {
    handlers.focusPrompt?.();
    writeActionResult(actions, t("chat.fail.askAgainFailed"), "warn");
  } finally {
    setActionsBusy(actions, false);
  }
}

/** After a successful repair, make sure「再问一次」is on the card. */
function ensureAskAgainButton(
  actions: HTMLElement,
  explain: ChatFailureExplain,
  handlers: ChatFailureHandlers,
): void {
  const existing = [...actions.querySelectorAll<HTMLButtonElement>("button")].some(
    (btn) => btn.dataset.failureAction === "askAgain",
  );
  if (existing) return;
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "chat-failure-btn";
  btn.dataset.failureAction = "askAgain";
  btn.textContent = actionLabel("askAgain", explain);
  btn.addEventListener("click", () => {
    void runAskAgain(handlers, actions);
  });
  const reportBtn = [...actions.querySelectorAll<HTMLButtonElement>("button")].find(
    (b) => b.dataset.failureAction === "report",
  );
  if (reportBtn) actions.insertBefore(btn, reportBtn);
  else actions.appendChild(btn);
}

async function runChatFailureAction(
  action: ChatFailureAction,
  explain: ChatFailureExplain,
  handlers: ChatFailureHandlers,
  actions: HTMLElement,
): Promise<void> {
  if (action === "provider") {
    setActionsBusy(actions, true);
    try {
      await focusMainTab({ tab: "provider" });
      writeActionResult(
        actions,
        explain.kind === "provider_url" || explain.kind === "unknown"
          ? t("chat.fail.openedAddress")
          : t("chat.fail.openedProvider"),
        "muted",
      );
    } catch {
      writeActionResult(actions, t("chat.fail.repairFailed"), "warn");
    } finally {
      setActionsBusy(actions, false);
    }
    return;
  }
  if (action === "repair") {
    setActionsBusy(actions, true);
    writeActionResult(actions, t("chat.fail.repairRunning"), "muted");
    try {
      const runtime = explain.kind === "glm_codex_url" ? "codex" : handlers.selectedRuntime();
      const report = await runRepairExecute({ runtime });
      const kind = settingsApplyKind(report);
      if (kind === "changed") {
        writeActionResult(actions, t("chat.fail.repairChanged"), "ok");
        // Offer the same one-click resend as「再问一次」so the user need not retype.
        ensureAskAgainButton(actions, explain, handlers);
      } else {
        writeActionResult(
          actions,
          kind === "nothing" ? t("chat.fail.repairNothing") : t("chat.fail.repairStillFail"),
          "warn",
        );
      }
    } catch {
      writeActionResult(actions, t("chat.fail.repairFailed"), "warn");
    } finally {
      setActionsBusy(actions, false);
    }
    return;
  }
  if (action === "relogin") {
    setActionsBusy(actions, true);
    try {
      const result = await resignNativeSubscription(handlers.selectedRuntime());
      const text =
        result.outcome === "using"
          ? t("chat.fail.reloginDone")
          : result.outcome === "unreachable"
            ? t("native.unreachable")
            : result.outcome === "missing_tool"
              ? handlers.selectedRuntime() === "codex"
                ? t("native.missingCodex")
                : t("native.missingClaude")
              : t("native.incomplete");
      writeActionResult(actions, text, result.outcome === "using" ? "ok" : "warn");
    } catch {
      writeActionResult(actions, t("chat.fail.reloginFailed"), "warn");
    } finally {
      setActionsBusy(actions, false);
    }
    return;
  }
  if (action === "askAgain") {
    await runAskAgain(handlers, actions);
    return;
  }
  if (action === "officialBuy") {
    try {
      await openUrl(teamupsAccountPageUrl());
      writeActionResult(actions, t("chat.fail.openedOfficialBuy"), "muted");
    } catch {
      writeActionResult(actions, t("chat.fail.repairFailed"), "warn");
    }
    return;
  }
  if (action === "officialLogin") {
    // The account bar owns the device-code flow; clicking it starts the same
    // login and repaints the built-in agent's quota chip when approved.
    const account = document.querySelector<HTMLButtonElement>("#chat-account");
    if (account) {
      account.click();
      writeActionResult(actions, t("chat.fail.openedOfficialLogin"), "muted");
    } else {
      try {
        await focusMainTab({ tab: "provider" });
        writeActionResult(actions, t("chat.fail.openedProvider"), "muted");
      } catch {
        writeActionResult(actions, t("chat.fail.repairFailed"), "warn");
      }
    }
    return;
  }
  if (action === "modelMenu") {
    // The composer's model button owns model switching; opening it puts every
    // choice one click away, including the image-capable ones.
    const modelBtn = document.querySelector<HTMLButtonElement>("#chat-model-btn");
    if (modelBtn) {
      modelBtn.click();
      writeActionResult(actions, t("chat.fail.openedModelMenu"), "muted");
    } else {
      try {
        await focusMainTab({ tab: "provider" });
        writeActionResult(actions, t("chat.fail.openedProvider"), "muted");
      } catch {
        writeActionResult(actions, t("chat.fail.repairFailed"), "warn");
      }
    }
    return;
  }
  if (action === "privacy") {
    setActionsBusy(actions, true);
    try {
      await openUrl(MAC_FILES_PRIVACY);
      writeActionResult(actions, t("chat.fail.privacyOpened"), "ok");
    } catch {
      writeActionResult(actions, t("chat.fail.privacyFailed"), "warn");
    } finally {
      setActionsBusy(actions, false);
    }
    return;
  }
  if (action === "report") {
    setActionsBusy(actions, true);
    try {
      await reportFeedback({
        reason: "turn-failure",
        runtime: explain.runtime ?? handlers.selectedRuntime(),
        turnStatus: explain.turnStatus,
      });
      writeActionResult(actions, t("chat.fail.reportSent"), "ok");
    } catch {
      writeActionResult(actions, t("chat.fail.reportFailed"), "warn");
    } finally {
      setActionsBusy(actions, false);
    }
    return;
  }
  try {
    const runtime = handlers.selectedRuntime();
    const dual = installsDesktopAndCli(runtime);
    const report = await openSession({
      runtime,
      cwd: handlers.currentCwd?.() ?? null,
      fallbackToActiveWorkspace: false,
      prompt: null,
      terminal: dual ? null : true,
      app: dual ? true : null,
    });
    writeActionResult(
      actions,
      t(nativeSessionOpenedMessage(report)),
      "ok",
    );
  } catch {
    writeActionResult(actions, t("chat.terminalFailed"), "warn");
  }
}
