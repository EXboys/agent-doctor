import { appState } from "../app-state";
import { explainChatFailure, formatChatFailureLine, phraseDesktopLoginFailure } from "../friendly-error";
import { t } from "../i18n";
import { cancelPromptSession, resolvePermissionSession } from "../ipc";
import {
  consumeAllowStop,
  consumeComputerEscStop,
  requestAllowStop,
  resolveChoiceAllow,
  shareAllow,
} from "./permission-allow";
import { noteChannelAsk } from "./channel-ask";
import {
  activityKind,
  agentFailedLine,
  isQuietPhase,
  isRuntimeLog,
  isTransportDump,
  turnErrorIsSentence,
  markTurnLogFailed,
  preferPlainSummary,
  timedOutNotice,
  stripLogAnsi,
  splitToolActivity,
  toolSignature,
} from "./format";
import { liveRun, type LiveRun } from "./live-runs";
import { rememberRuntimeThread, RUNTIME_THREAD_PHASE } from "./runtime-thread";
import { appendRunLogMessage, hasTurnToolStep, storeToolStep } from "./tool-records";
import { uid } from "./store";
import type { ChatMessage, ChatSession, PendingPermission, PromptSessionEvent } from "./types";

const MAX_THINKING_CHARS = 12_000;

export type BackgroundRunCtx = {
  sessionById: (id: string) => ChatSession | undefined;
  touchSession: (session: ChatSession) => void;
  scheduleStorePersist: () => void;
  flushStorePersist?: () => void;
  scheduleSessionListRender: () => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  getActiveId: () => string;
  endRun: (id: string) => void;
  noteUnseen: (id: string) => void;
  onPlan: (chatId: string, items: PromptSessionEvent & { type: "plan" }) => void;
  onProviderSwitched?: (chatId: string, providerId: string, model: string) => void;
};

export function applyBackgroundEvent(ctx: BackgroundRunCtx, chatId: string, payload: PromptSessionEvent): void {
  const session = ctx.sessionById(chatId);
  const run = liveRun(chatId);
  if (!session || !run) return;

  switch (payload.type) {
    case "started":
      run.turnNoticeSaved = false;
      run.turnErrors = [];
      run.turnReports = [];
      ctx.scheduleSessionListRender();
      return;
    case "status":
      if (payload.phase === RUNTIME_THREAD_PHASE) {
        if (rememberRuntimeThread(session, payload.message)) {
          ctx.touchSession(session);
          (ctx.flushStorePersist ?? ctx.scheduleStorePersist)();
        }
        return;
      }
      if (isQuietPhase(payload.phase) || payload.phase === "writing" || payload.phase === "permission") return;
      if (activityKind(payload.phase) === "tool") {
        rememberTool(session, run, payload.message);
        ctx.touchSession(session);
        ctx.scheduleStorePersist();
        return;
      }
      if (isRuntimeLog(payload.message) || isTransportDump(payload.message)) {
        const text = stripLogAnsi(payload.message).trim();
        if (!text) return;
        run.turnErrors.push(text);
        appendRunLogMessage(session.messages, text, uid);
        ctx.touchSession(session);
        ctx.scheduleStorePersist();
      }
      return;
    case "usage": {
      if ((payload.scope ?? "turn_total") === "context") {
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
          ctx.touchSession(session);
          ctx.scheduleStorePersist();
        }
      }
      return;
    }
    case "delta":
      run.thinkingMessageId = null;
      run.thinkingText = "";
      upsertAssistant(session, run, payload.text);
      ctx.touchSession(session);
      ctx.scheduleStorePersist();
      return;
    case "stdout_line":
      run.thinkingMessageId = null;
      run.thinkingText = "";
      upsertAssistant(session, run, `${payload.line}\n`);
      ctx.touchSession(session);
      ctx.scheduleStorePersist();
      return;
    case "thinking":
      sealBackgroundAssistant(session, run);
      upsertThinking(session, run, payload.text);
      ctx.touchSession(session);
      ctx.scheduleStorePersist();
      return;
    case "stderr_line": {
      const text = stripLogAnsi(payload.line).trim();
      if (!text) return;
      run.turnErrors.push(text);
      appendRunLogMessage(session.messages, text, uid);
      ctx.touchSession(session);
      ctx.scheduleStorePersist();
      return;
    }
    case "turn_error": {
      const text = stripLogAnsi(payload.message).trim();
      if (!text) return;
      run.turnReports.push(text);
      if (turnErrorIsSentence(payload.plain === true, text)) {
        run.turnNoticeSaved = true;
        session.messages.push({ id: uid(), role: "meta", content: text, at: Date.now() });
      } else {
        run.turnErrors.push(text);
        appendRunLogMessage(session.messages, text, uid);
      }
      ctx.touchSession(session);
      ctx.scheduleStorePersist();
      return;
    }
    case "permission_request":
      notePermission(ctx, session, run, payload);
      return;
    case "permission_resolved":
      resolveStoredPermission(session, run, payload.request_id, payload.allowed);
      ctx.touchSession(session);
      ctx.scheduleStorePersist();
      ctx.scheduleSessionListRender();
      return;
    case "tool": {
      const isNewStep = Boolean(payload.step.kind) && !hasTurnToolStep(session.messages, payload.step.id);
      if (isNewStep) {
        run.thinkingMessageId = null;
        run.thinkingText = "";
        sealBackgroundAssistant(session, run);
      }
      if (storeToolStep(session.messages, payload.step, run.assistantMessageId, uid)) {
        ctx.touchSession(session);
        ctx.scheduleStorePersist();
      }
      return;
    }
    case "plan":
      ctx.onPlan(chatId, payload);
      return;
    case "provider_switched": {
      ctx.onProviderSwitched?.(chatId, payload.provider_id, payload.model);
      const text = stripLogAnsi(payload.notice ?? "").trim();
      if (text) {
        session.messages.push({ id: uid(), role: "meta", content: text, at: Date.now() });
        ctx.touchSession(session);
        ctx.scheduleStorePersist();
      }
      return;
    }
    case "completed": {
      const noReply = !run.turnHadAssistantText && !run.assistantRaw.trim();
      if (payload.status !== "cancelled" && noReply && payload.summary?.trim()) {
        const leftover = preferPlainSummary(payload.summary);
        if (leftover) {
          run.turnErrors.push(leftover);
          appendRunLogMessage(session.messages, leftover, uid);
        }
      }
      const failed =
        payload.status !== "succeeded" && payload.status !== "cancelled" && payload.status !== "timed_out";
      const explained =
        explainChatFailure(run.turnReports.join("\n")) ?? explainChatFailure(run.turnErrors.join("\n"));
      if ((failed || payload.status === "timed_out") && !run.turnNoticeSaved) {
        const explainedOnLog = (noReply || Boolean(explained)) && markTurnLogFailed(session.messages);
        if (explainedOnLog) {
          // The log row carries the sentence; the original stays inside it.
        } else if (failed) {
          const row = appState.nativeAccounts.find((item) => item.runtime_id === session.runtime);
          const phrased = explained ? phraseDesktopLoginFailure(explained, row) : null;
          if (phrased) {
            session.messages.push({ id: uid(), role: "meta", content: formatChatFailureLine(phrased), at: Date.now() });
          } else if (noReply) {
            session.messages.push({ id: uid(), role: "meta", content: agentFailedLine(session.runtime), at: Date.now() });
          }
        } else if (!explainedOnLog && explained) {
          const row = appState.nativeAccounts.find((item) => item.runtime_id === session.runtime);
          session.messages.push({
            id: uid(),
            role: "meta",
            content: formatChatFailureLine(phraseDesktopLoginFailure(explained, row)),
            at: Date.now(),
          });
        }
      }
      if (payload.status === "timed_out" && !explained && !run.turnNoticeSaved) {
        session.messages.push({
          id: uid(),
          role: "meta",
          content: timedOutNotice(payload.timeout),
          at: Date.now(),
        });
      }
      const computerStop = payload.status === "cancelled" ? consumeComputerEscStop(chatId) : null;
      const allowStopped = !computerStop && payload.status === "cancelled" && consumeAllowStop(chatId);
      const stopNotice = computerStop
        ? computerStop === "takeover"
          ? t("chat.computerTakeoverStopped")
          : t("chat.computerEscStopped")
        : allowStopped
          ? t("chat.permissionAllowStopped")
          : null;
      if (stopNotice) {
        session.messages.push({
          id: uid(),
          role: "meta",
          content: stopNotice,
          at: Date.now(),
        });
      }
      ctx.touchSession(session);
      ctx.scheduleStorePersist();
      if (ctx.getActiveId() !== chatId) ctx.noteUnseen(chatId);
      ctx.endRun(chatId);
      ctx.setStatus(
        stopNotice ?? t("chat.doneElsewhere"),
        payload.status === "succeeded" || !stopNotice ? "ok" : "warn",
      );
      ctx.scheduleSessionListRender();
      return;
    }
    default:
      return;
  }
}

/** End the reply written so far, so the next words land below what comes now. */
export function sealBackgroundReply(session: ChatSession): void {
  const run = liveRun(session.id);
  if (!run) return;
  run.thinkingMessageId = null;
  run.thinkingText = "";
  sealBackgroundAssistant(session, run);
}

function sealBackgroundAssistant(session: ChatSession, run: LiveRun): void {
  if (!run.assistantMessageId) {
    run.assistantRaw = "";
    return;
  }
  if (!run.assistantRaw.trim()) {
    session.messages = session.messages.filter((m) => m.id !== run.assistantMessageId);
  }
  run.assistantMessageId = null;
  run.assistantRaw = "";
}

function rememberTool(session: ChatSession, run: LiveRun, text: string): void {
  run.thinkingMessageId = null;
  run.thinkingText = "";
  sealBackgroundAssistant(session, run);
  const parts = splitToolActivity(text);
  const signature = toolSignature(text);
  const messages = session.messages;
  const tail = messages[messages.length - 1];
  const anchor = tail?.role === "assistant" ? messages[messages.length - 2] : tail;
  if (anchor?.role === "tool") {
    const previous = splitToolActivity(anchor.content);
    if (toolSignature(anchor.content) === signature) return;
    if (previous.summary === parts.summary && !previous.detail && parts.detail) {
      anchor.content = text;
      return;
    }
  }
  const toolMessage: ChatMessage = { id: uid(), role: "tool", content: text, at: Date.now() };
  if (tail?.role === "assistant" && tail.id === run.assistantMessageId) {
    messages.splice(messages.length - 1, 0, toolMessage);
  } else {
    messages.push(toolMessage);
  }
}

function upsertAssistant(session: ChatSession, run: LiveRun, extra: string): void {
  if (!extra) return;
  run.assistantRaw += extra;
  if (extra.trim()) run.turnHadAssistantText = true;
  if (!run.assistantMessageId) {
    const message: ChatMessage = {
      id: uid(),
      role: "assistant",
      content: run.assistantRaw,
      at: Date.now(),
    };
    run.assistantMessageId = message.id;
    session.messages.push(message);
    return;
  }
  const message = session.messages.find((item) => item.id === run.assistantMessageId);
  if (message) message.content = run.assistantRaw;
}

function upsertThinking(session: ChatSession, run: LiveRun, chunk: string): void {
  if (!chunk) return;
  run.thinkingText = (run.thinkingText + chunk).slice(0, MAX_THINKING_CHARS);
  if (!run.thinkingMessageId) {
    const message: ChatMessage = {
      id: uid(),
      role: "thinking",
      content: run.thinkingText,
      at: Date.now(),
    };
    run.thinkingMessageId = message.id;
    session.messages.push(message);
    return;
  }
  const message = session.messages.find((item) => item.id === run.thinkingMessageId);
  if (message) message.content = run.thinkingText;
}

function notePermission(
  ctx: BackgroundRunCtx,
  session: ChatSession,
  run: LiveRun,
  payload: Extract<PromptSessionEvent, { type: "permission_request" }>,
): void {
  if (run.pendingPermissions.some((item) => item.requestId === payload.request_id)) return;
  const inputMode =
    payload.input_mode === "secret" || payload.input_mode === "line" || payload.input_mode === "options"
      ? payload.input_mode
      : "choice";
  if (inputMode === "choice" && session.autoApprove === true) {
    void resolveChoiceAllow(() =>
      shareAllow(payload.request_id, true, () =>
        resolvePermissionSession({
          sessionId: payload.session_id,
          requestId: payload.request_id,
          allow: true,
        }),
      ),
    ).catch((error) => {
      if (/no active ask session|already answered/i.test(String(error))) return;
      requestAllowStop(session.id);
      void cancelPromptSession(session.id).catch(() => {});
    });
    return;
  }
  const message: ChatMessage = {
    id: uid(),
    role: "permission",
    content: payload.detail.trim() || payload.tool_name,
    at: Date.now(),
    permission: {
      requestId: payload.request_id,
      toolName: payload.tool_name,
      detail: payload.detail.trim() || payload.tool_name,
      backendSessionId: payload.session_id,
      allowed: null,
      inputMode,
      inputJson: payload.input_json,
      suggestionsJson: payload.suggestions_json ?? undefined,
    },
  };
  session.messages.push(message);
  const pending: PendingPermission = {
    sessionId: payload.session_id,
    requestId: payload.request_id,
    toolName: payload.tool_name,
    detail: payload.detail.trim() || payload.tool_name,
    messageId: message.id,
  };
  run.pendingPermissions.push(pending);
  ctx.touchSession(session);
  ctx.scheduleStorePersist();
  ctx.setStatus(t("chat.waitingPermissionElsewhere"), "warn");
  noteChannelAsk({
    chatSessionId: session.id,
    requestId: payload.request_id,
    backendSessionId: payload.session_id,
    toolName: payload.tool_name,
    detail: payload.detail,
    inputMode,
    inputJson: payload.input_json,
  });
  ctx.scheduleSessionListRender();
}

function resolveStoredPermission(session: ChatSession, run: LiveRun, requestId: string, allowed: boolean): void {
  const message = session.messages.find(
    (item) => item.role === "permission" && item.permission?.requestId === requestId,
  );
  if (message?.permission) {
    message.permission.allowed = allowed;
  }
  run.pendingPermissions = run.pendingPermissions.filter((item) => item.requestId !== requestId);
}
