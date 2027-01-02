import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { appState } from "../app-state";
import { phraseDesktopLoginFailure, type ChatFailureExplain } from "../friendly-error";
import { t } from "../i18n";
import type { PlanStep } from "../plan";
import { markModelRequest, markTurnStarted } from "./activity";
import { consumeAllowStop, consumeComputerEscStop, markComputerEscStop } from "./permission-allow";
import { preferPlainSummary, timedOutNotice } from "./format";
import {
  chatFailureBubbleAlreadyShown,
  explainCurrentChatTurnFailure,
  markChatFailureBubbleShown,
  resetChatTurnErrors,
  turnNoticeShown,
} from "./turn-errors";
import { rememberFailurePrompt } from "./failure-retry";
import { touchLiveRun } from "./live-runs";
import { findTurnToolStep, shouldRetryFileLinks } from "./file-links";
import { installRunWatchdog } from "./run-watchdog";
import { reattachExecHostTurns } from "../ipc/chat";
import { rememberRuntimeThread, RUNTIME_THREAD_PHASE } from "./runtime-thread";
import type { RoutedPromptSessionEvent, SessionStore, ToolStep } from "./types";

export type StreamDeps = {
  getStore: () => SessionStore;
  getRunningChatSessionId: () => string | null;
  setRunningBackendSessionId: (id: string | null) => void;
  getAssistantBubble: () => HTMLElement | null;
  setAssistantBubble: (el: HTMLElement | null) => void;
  getAssistantMessageId: () => string | null;
  setAssistantMessageId: (id: string | null) => void;
  getAssistantRaw: () => string;
  setAssistantRaw: (raw: string) => void;
  getPendingText: () => string;
  setPendingText: (text: string) => void;
  getTurnHadAssistantText: () => boolean;
  setTurnHadAssistantText: (v: boolean) => void;
  getUnseenCompletedSessionIds: () => Set<string>;
  isEventForCurrentRun: (sessionId: string | undefined) => boolean;
  resolveEventChatId: (payload: RoutedPromptSessionEvent) => string | null;
  isForegroundChat: (chatId: string) => boolean;
  applyBackgroundEvent: (chatId: string, payload: RoutedPromptSessionEvent) => void;
  setDisplayedCwd: (cwd: string) => void;
  pushActivity: (phase: string, message: string) => void;
  pushToolStep: (step: ToolStep) => void;
  retryFileLinks?: (chatId: string) => void;
  /** Turn finished: fold this turn's process container into one collapsed trail. */
  sealProcessStream: () => void;
  /** Rebuild the log from the session's messages (records render folded). */
  repaintLog: () => void;
  /** The completed repaint must not read as a still-running turn. */
  markTurnCompleting: (sessionId: string, completing: boolean) => void;
  flushSessionListRender: () => void;
  noteVerifyBrowserSignal: (text: string, source: "status" | "assistant" | "tool") => void;
  queueAssistantText: (text: string) => void;
  thinking: { append: (text: string) => void; seal: () => void; isLive: () => boolean };
  appendStderrLine: (line: string) => void;
  appendTurnError: (message: string, plain: boolean) => void;
  pushPermissionCard: (payload: {
    session_id: string;
    request_id: string;
    tool_name: string;
    detail: string;
    input_mode?: string;
    input_json?: string;
  }) => void;
  markPermissionResolved: (requestId: string, allowed: boolean) => void;
  isViewingRunningSession: () => boolean;
  flushPendingTextSync: () => void;
  appendAssistantChunk: (chunk: string) => void;
  clearEphemeralActivity: (dropStderr?: boolean) => void;
  sealAssistantBubble: () => void;
  expireLivePermissionCards: () => void;
  hideDecisionDock: () => void;
  appendBubble: (
    kind: "assistant" | "user" | "meta" | "permission",
    text: string,
    opts?: { id?: string; persist?: boolean },
  ) => HTMLElement;
  noteFailedRunLog: () => string | null;
  agentFailedLine: () => string;
  rememberMeta: (text: string) => void;
  appendChatFailure: (explain: ChatFailureExplain) => void;
  reportVerifyMcpIfNeeded: () => void;
  applyVerifyMcpFooter: () => void;
  flushStorePersist: () => void;
  setBusy: (next: boolean, chatSessionId?: string | null) => void;
  settleRunRouting: (chatSessionId?: string | null) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  showQuickReplies: (sourceText: string) => void;
  renderSessionList: () => void;
  showReplyChanges: () => void;
  onPlan: (items: PlanStep[]) => void;
  updateContextMeter: () => void;
  onProviderSwitched?: (chatId: string, providerId: string, model: string, notice: string) => void;
  /** Turn ended successfully: fold any open plan steps into done. */
  sealPlanOnTurnEnd: () => void;
  onTurnCompleted: (text: string, status: string, sessionId?: string) => void;
  /** Every event of every chat, after the page has taken it in. */
  onChatEvent?: (chatSessionId: string, event: RoutedPromptSessionEvent) => void;
  onPermissionNeeded: (payload: {
    session_id: string;
    request_id: string;
    tool_name: string;
    detail: string;
    input_mode?: string;
    input_json?: string;
  }) => void;
};

export type StreamApi = ReturnType<typeof createStreamController>;

type ListenerHolder = {
  __adPromptSessionUnlisten?: UnlistenFn;
  __adComputerEscStopUnlisten?: UnlistenFn;
  __adRunWatchdogCleanup?: () => void;
};

export function createStreamController(deps: StreamDeps) {
  let listening: Promise<void> | null = null;

  function ensureListener(): Promise<void> {
    listening ??= attachListener().catch((error) => {
      listening = null;
      throw error;
    });
    return listening;
  }

  async function attachListener(): Promise<void> {
    // One listener per window: a second one would paint every reply chunk twice.
    // A hot-reloaded copy of this module must drop the old copy's listener.
    const holder = window as unknown as ListenerHolder;
    holder.__adPromptSessionUnlisten?.();
    holder.__adPromptSessionUnlisten = undefined;
    holder.__adComputerEscStopUnlisten?.();
    holder.__adComputerEscStopUnlisten = undefined;
    holder.__adRunWatchdogCleanup?.();
    holder.__adRunWatchdogCleanup = undefined;
    const escUnlisten = await getCurrentWebviewWindow().listen<{
      client_run_id?: string;
      reason?: "esc" | "takeover";
    }>(
      "computer-esc-stopped",
      (event) => {
        const runId = event.payload?.client_run_id?.trim();
        const reason = event.payload?.reason === "takeover" ? "takeover" : "esc";
        if (runId) markComputerEscStop(runId, reason);
      },
    );
    holder.__adComputerEscStopUnlisten = escUnlisten;
    const unlisten = await getCurrentWebviewWindow().listen<RoutedPromptSessionEvent>(
      "prompt-session-event",
      (event) => {
      const payload = event.payload;
      const chatId = deps.resolveEventChatId(payload);
      if (!chatId) return;
      touchLiveRun(chatId);
      if (!deps.isForegroundChat(chatId)) {
        deps.applyBackgroundEvent(chatId, payload);
        deps.onChatEvent?.(chatId, payload);
        return;
      }
      const thinkingStatus = payload.type === "status" && payload.phase === "thinking";
      // Auto-approved bash still files a permission event, and update_plan a
      // plan event — sealing on those split one reasoning round into two
      // 思考过程 rows. Only real content (the reply, a stop, the turn's end)
      // closes the block.
      const keepsThinking =
        payload.type === "permission_request" ||
        payload.type === "permission_resolved" ||
        payload.type === "plan" ||
        payload.type === "usage" ||
        payload.type === "provider_switched";
      if (
        payload.type !== "thinking" &&
        payload.type !== "stderr_line" &&
        !thinkingStatus &&
        !keepsThinking
      ) {
        deps.thinking.seal();
      }
      switch (payload.type) {
        case "started":
          resetChatTurnErrors();
          markTurnStarted();
          deps.setRunningBackendSessionId(payload.session_id);
          deps.setDisplayedCwd(payload.cwd);
          deps.setAssistantBubble(null);
          deps.setAssistantMessageId(null);
          deps.setAssistantRaw("");
          deps.setPendingText("");
          deps.setTurnHadAssistantText(false);
          deps.pushActivity("think", t("chat.waitingModel"));
          deps.flushSessionListRender();
          break;
        case "status":
          if (payload.phase === RUNTIME_THREAD_PHASE) {
            const session = deps.getStore().sessions.find((item) => item.id === chatId);
            if (rememberRuntimeThread(session, payload.message)) deps.flushStorePersist();
            break;
          }
          if (payload.phase === "requesting") markModelRequest();
          if (!(thinkingStatus && deps.thinking.isLive())) {
            deps.pushActivity(payload.phase, payload.message);
          }
          deps.noteVerifyBrowserSignal(payload.message, "status");
          break;
        case "thinking":
          deps.thinking.append(payload.text);
          break;
        case "delta":
          deps.queueAssistantText(payload.text);
          deps.noteVerifyBrowserSignal(payload.text, "assistant");
          break;
        case "stdout_line":
          deps.queueAssistantText(`${payload.line}\n`);
          deps.noteVerifyBrowserSignal(payload.line, "assistant");
          break;
        case "stderr_line":
          deps.appendStderrLine(payload.line);
          break;
        case "turn_error":
          deps.appendTurnError(payload.message, payload.plain === true);
          break;
        case "permission_request":
          deps.pushPermissionCard(payload);
          deps.noteVerifyBrowserSignal(payload.tool_name, "tool");
          deps.onPermissionNeeded(payload);
          break;
        case "permission_resolved":
          deps.markPermissionResolved(payload.request_id, payload.allowed);
          break;
        case "tool": {
          // Completion events may omit the kind recorded when the tool started.
          const messages = payload.step.status === "done"
            ? deps.getStore().sessions.find((item) => item.id === chatId)?.messages
            : undefined;
          const previous = messages ? findTurnToolStep(messages, payload.step.id) : undefined;
          deps.pushToolStep(payload.step);
          if (shouldRetryFileLinks(previous, payload.step)) deps.retryFileLinks?.(chatId);
          break;
        }
        case "usage": {
          const session = deps.getStore().sessions.find((item) => item.id === chatId);
          if (session && (payload.scope ?? "turn_total") === "context") {
            const tokens =
              (payload.usage.input ?? 0) +
              (payload.usage.cache_read ?? 0) +
              (payload.usage.cache_write ?? 0);
            if (tokens > 0) {
              session.lastContextUsage = {
                tokens,
                measured: true,
                model: payload.model ?? session.model ?? null,
                limit: payload.context_window ?? null,
                at: Date.now(),
              };
            }
          }
          deps.updateContextMeter();
          break;
        }
        case "plan":
          deps.onPlan(payload.items);
          break;
        case "provider_switched":
          deps.onProviderSwitched?.(
            chatId,
            payload.provider_id,
            payload.model,
            payload.notice ?? "",
          );
          break;
        case "completed": {
          const completedSessionId = chatId;
          const viewing = deps.getStore().activeId === completedSessionId;
          deps.flushPendingTextSync();
          // Fold the turn's process container on completion, regardless of
          // whether this session is the one on screen: a fold skipped here
          // never happens later (the repaint path only has records).
          deps.sealProcessStream();
          // Render the fold from the persisted records: deterministic, never
          // dependent on which live rows happened to survive in the DOM.
          // busy only clears further down, so mark the turn as completing or
          // the repaint pins the finished trail and thinking block open.
          if (viewing) {
            deps.markTurnCompleting(completedSessionId, true);
            try {
              deps.repaintLog();
            } finally {
              deps.markTurnCompleting(completedSessionId, false);
            }
          }
          // TEMP(ad-debug): dump the transcript structure after the fold.
          // Off by default — the dump reads every row's full text and costs a
          // noticeable frame on weak machines right when a turn ends.
          if (localStorage.getItem("ad-debug") === "1") {
            window.setTimeout(async () => {
              try {
                const { adDebug } = await import("../ipc");
                const logEl = document.querySelector(".chat-log");
                if (!logEl) return void adDebug("postDOM: no .chat-log");
                const shapes = [...logEl.children].map((node) => {
                  const cls = node.className?.toString().slice(0, 70) ?? node.tagName;
                  const open = node instanceof HTMLDetailsElement ? ` open=${node.open}` : "";
                  const rows = node.querySelectorAll(".chat-tool-row, .chat-activity, .chat-thinking").length;
                  const head = (node.textContent ?? "").trim().slice(0, 24);
                  return `<${node.tagName.toLowerCase()} class="${cls}"${open} rows=${rows} head="${head}">`;
                });
                await adDebug(`postDOM children=${logEl.children.length}:\n${shapes.join("\n")}`);
              } catch (error) {
                await import("../ipc").then((ipc) => ipc.adDebug(`postDOM error: ${String(error)}`)).catch(() => {});
              }
            }, 1500);
          }
          const failed =
            payload.status !== "succeeded" &&
            payload.status !== "cancelled" &&
            payload.status !== "timed_out";
          const completedRuntime = deps.getStore().sessions.find((item) => item.id === completedSessionId)?.runtime;
          // The summary is process output, not a reply: the reply only comes from delta events.
          // A stopped turn did not fail, so its leftover process text stays out of the chat.
          if (
            payload.status !== "cancelled" &&
            !deps.getTurnHadAssistantText() &&
            !deps.getAssistantRaw().trim() &&
            payload.summary?.trim()
          ) {
            const leftover = preferPlainSummary(payload.summary);
            if (leftover) deps.appendStderrLine(leftover);
          }
          deps.noteVerifyBrowserSignal(deps.getAssistantRaw(), "assistant");
          const hadAssistantText = deps.getTurnHadAssistantText();
          const finalAssistantText = deps.getAssistantRaw();
          if (viewing) {
            deps.clearEphemeralActivity(payload.status === "succeeded");
          }
          deps.sealAssistantBubble();
          deps.expireLivePermissionCards();
          // A finished successful turn fulfils the plan it published; without
          // this, pending circles linger when the model never sends a closing
          // update_plan call.
          if (payload.status === "succeeded" && hadAssistantText) {
            deps.sealPlanOnTurnEnd();
          }
          let failureSaid = turnNoticeShown() || chatFailureBubbleAlreadyShown();
          if (viewing) {
            deps.hideDecisionDock();
            if (!hadAssistantText && payload.status === "succeeded") {
              // An empty reply from a healthy run is still reportable: mount
              // the failure-style card with just the report action.
              if (!failureSaid && !showChatTurnFailure(deps, null, { turnStatus: payload.status, runtime: completedRuntime })) {
                deps.appendChatFailure({
                  kind: "unknown",
                  message: t("chat.emptyReply"),
                  next: "",
                  actions: ["report"],
                  turnStatus: payload.status,
                });
              }
            } else if (failed && !failureSaid) {
              const logged = !hadAssistantText || explainCurrentChatTurnFailure() ? deps.noteFailedRunLog() : null;
              if (logged) {
                failureSaid = true;
                markChatFailureBubbleShown();
              } else {
                failureSaid = showChatTurnFailure(deps, null, { turnStatus: payload.status, runtime: completedRuntime });
                if (!failureSaid && !hadAssistantText) {
                  const sentence = deps.agentFailedLine();
                  deps.rememberMeta(sentence);
                  deps.appendBubble("meta", sentence, { persist: false });
                }
              }
            } else if (payload.status === "timed_out" && !failureSaid && explainCurrentChatTurnFailure()) {
              const logged = deps.noteFailedRunLog();
              if (logged) {
                failureSaid = true;
                markChatFailureBubbleShown();
              } else {
                failureSaid = showChatTurnFailure(deps, null, { turnStatus: payload.status, runtime: completedRuntime });
              }
            }
          }
          deps.reportVerifyMcpIfNeeded();
          deps.applyVerifyMcpFooter();
          deps.flushStorePersist();
          deps.setBusy(false, completedSessionId);
          deps.settleRunRouting(completedSessionId);
          if (!viewing && completedSessionId) {
            deps.getUnseenCompletedSessionIds().add(completedSessionId);
          }
          if (payload.status === "cancelled") {
            const computerStop = consumeComputerEscStop(completedSessionId);
            if (computerStop) {
              const notice =
                computerStop === "takeover"
                  ? t("chat.computerTakeoverStopped")
                  : t("chat.computerEscStopped");
              if (viewing) deps.appendBubble("meta", notice, { persist: true });
              deps.setStatus(notice, "warn");
            } else if (consumeAllowStop(completedSessionId)) {
              const notice = t("chat.permissionAllowStopped");
              if (viewing) deps.appendBubble("meta", notice, { persist: true });
              deps.setStatus(notice, "warn");
            } else {
              deps.setStatus(t("chat.forceStopped"), "warn");
            }
          } else if (payload.status === "timed_out") {
            if (!failureSaid && !chatFailureBubbleAlreadyShown()) {
              const notice = timedOutNotice(payload.timeout);
              deps.rememberMeta(notice);
              if (viewing) {
                deps.appendBubble("meta", notice, { persist: false });
              }
            }
          } else if (payload.status === "succeeded" && finalAssistantText.trim() && viewing) {
            deps.showQuickReplies(finalAssistantText);
          } else if (payload.status === "succeeded" && !viewing) {
            deps.setStatus(t("chat.doneElsewhere"), "ok");
          }
          deps.onTurnCompleted(finalAssistantText, payload.status, completedSessionId);
          if (deps.getStore().activeId === completedSessionId) deps.retryFileLinks?.(completedSessionId);
          deps.renderSessionList();
          if (viewing) deps.showReplyChanges();
          break;
        }
      }
      deps.onChatEvent?.(chatId, payload);
    });
    holder.__adPromptSessionUnlisten = unlisten;
    void reattachExecHostTurns().catch(() => {});

    holder.__adRunWatchdogCleanup = installRunWatchdog({
      isForegroundChat: deps.isForegroundChat,
      releaseForegroundChat: (chatId, notice) => {
        deps.flushPendingTextSync();
        deps.sealAssistantBubble();
        deps.clearEphemeralActivity(true);
        deps.expireLivePermissionCards();
        deps.hideDecisionDock();
        deps.appendBubble("meta", notice, { persist: true });
        deps.setStatus(notice, "warn");
        deps.setBusy(false, chatId);
        deps.settleRunRouting(chatId);
        deps.flushStorePersist();
        deps.renderSessionList();
      },
      releaseBackgroundChat: (chatId) => {
        deps.setBusy(false, chatId);
        deps.settleRunRouting(chatId);
        deps.renderSessionList();
      },
    });
  }

  return { ensureListener };
}

function showChatTurnFailure(
  deps: StreamDeps,
  explain?: ChatFailureExplain | null,
  context?: { runtime?: string; turnStatus?: string },
): boolean {
  const raw = explain ?? explainCurrentChatTurnFailure();
  if (!raw || !markChatFailureBubbleShown()) {
    return false;
  }
  const row = context?.runtime
    ? appState.nativeAccounts.find((item) => item.runtime_id === context.runtime)
    : undefined;
  const resolved = phraseDesktopLoginFailure(raw, row);
  resolved.runtime ??= context?.runtime;
  resolved.turnStatus ??= context?.turnStatus;
  // Remember the last user sentence so「再问一次」can resend without retyping.
  const sessionId = deps.getStore().activeId;
  if (sessionId) {
    const session = deps.getStore().sessions.find((item) => item.id === sessionId);
    const lastUser = [...(session?.messages ?? [])]
      .reverse()
      .find((m) => m.role === "user");
    if (lastUser?.content?.trim()) {
      rememberFailurePrompt(sessionId, lastUser.content);
    }
  }
  deps.appendChatFailure(resolved);
  return true;
}
