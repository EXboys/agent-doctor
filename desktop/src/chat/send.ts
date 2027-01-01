import { resolveScopedModelForTurn } from "./model-scope";

import {
  AskMentionMenuController,
  AskResourcesController,
  buildMentionConstraint,
  ensureBrowserMention,
  mergeMentionsForSend,
  stripMentionTokens,
  type AskRuntime,
} from "../ask-resources";
import { getLocale, t } from "../i18n";
import { consumeVoicePttPendingReply, markVoicePttPendingReply } from "./voice/route";
import { buildDoctorPrompt, buildResumeFallback } from "./context";
import { appendKnowledgeToPrompt } from "./knowledge-page";
import { backUpBeforeTask, noteTaskFinished } from "./task-backup";
import { appState } from "../app-state";
import {
  explainChatFailure,
  formatChatFailureLine,
  phraseDesktopLoginFailure,
  type ChatFailureExplain,
  withErrorDetail,
} from "../friendly-error";
import { pushChatTurnError } from "./turn-errors";
import type {
  ChatAttachment,
  ChatMessage,
  ChatSession,
  PromptSessionReport,
  SessionStore,
} from "./types";
import { clearSessionDraft } from "./session-drafts";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  askImageSupport,
  cancelPromptSession,
  listPromptRuns,
  listTaskRuns,
  readImageTexts,
  readPastedText,
  replayPromptAsks,
  startPromptSession,
  steerPromptSession,
  teamupsDispatchPool,
  adDebug,
  type PromptSessionFinished,
} from "../ipc";
import { markTurnStarted, noteTurnUserAt } from "./activity";
import { isPastedTextPath, pastedTextPromptBlock } from "./long-paste";
import { beginChannelJob, endChannelJob } from "./channel-ask";
import { effectiveTurnAutoApprove } from "./proactive/runner";
import { publishPhoneChats } from "./phone-chats";
import { handsBlockForText } from "./hands-intent";
import { hideHandsNotice, showHandsNotice } from "./hands-notice";
import { readBrowserToolsEnabled, readComputerUseEnabled } from "./hands-pref";
import { thinkLevelForTurn } from "./think-pref";
import { notifyChannelSessionIdle } from "./channel-lane";
import { detectChatUiCustomIntent } from "./ui-custom-chat";
import { rememberFailurePrompt } from "./failure-retry";
import {
  applyUiCustomFromChat,
  resetUiCustomFromChat,
  undoUiCustomFromChat,
} from "./ui-custom";
import { sealBackgroundReply } from "./background-run";
import { askPoolComputerId, askPoolNodes, askPoolOn } from "./node-pool";
import {
  applyTaskRunSnapshot,
  bindBackendSession,
  liveRun,
  MAX_PARALLEL_RUNS,
  setLiveRunTurnId,
} from "./live-runs";
import { isTaskRunActive } from "../task-runs-client";
import { planPictures, type PictureInput, type PictureTurn } from "./picture-route";
import {
  consumeDrainIntent,
  enqueueFollowUp,
  followUpsFor,
  holdFollowUps,
  insertFollowUpsNow,
  mergedFollowUp,
  takeFollowUps,
  type FollowDraft,
} from "./follow-queue";

function buildPoolHistoryPrompt(messages: ChatMessage[], currentUserText: string): string | undefined {
  const recent = messages
    .filter((m) => (m.role === "user" || m.role === "assistant") && m.content.trim().length > 0)
    .slice(-10);
  if (recent.length === 0) return undefined;

  const zh = getLocale() === "zh";
  const maxHistoryChars = 2200;
  const lines: string[] = [];
  let used = 0;
  for (let i = recent.length - 1; i >= 0; i -= 1) {
    const item = recent[i];
    const roleLabel =
      item.role === "user" ? (zh ? "用户" : "User") : zh ? "助手" : "Assistant";
    const clipped = item.content.trim().slice(0, 600);
    const line = `${roleLabel}：${clipped}`;
    if (used + line.length > maxHistoryChars && lines.length > 0) break;
    lines.unshift(line);
    used += line.length + 1;
  }
  if (lines.length === 0) return undefined;

  return zh
    ? `以下是同一对话此前的上下文，请衔接这些内容直接回答最后的新消息：\n${lines.join("\n")}\n\n最新消息：\n${currentUserText}`
    : `Prior context from this conversation (continue seamlessly and answer the latest message):\n${lines.join("\n")}\n\nLatest message:\n${currentUserText}`;
}

export type SendDeps = {
  promptEl: HTMLTextAreaElement;
  elevatedEl: HTMLInputElement;
  askResources: AskResourcesController;
  mentionMenu: AskMentionMenuController;
  getStore: () => SessionStore;
  getBusy: () => boolean;
  getBusyGen: () => number;
  /** This chat's own turn generation. Falls back to the global counter. */
  runBusyGen?: (id: string) => number;
  /** When set, a chat can run while other chats are still working. */
  isChatRunning?: (id: string) => boolean;
  runningCount?: () => number;
  getRunningChatSessionId: () => string | null;
  getPendingAttachments: () => ChatAttachment[];
  setPendingAttachments: (items: ChatAttachment[]) => void;
  resolveSendWorkspace: (session: ChatSession) => {
    cwd: string | null;
    workspaceName: string | null;
  };
  getVerifyMcpTurn: () => boolean;
  setVerifyMcpTurn: (v: boolean) => void;
  getVerifySawBrowserNavigate: () => boolean;
  setVerifySawBrowserNavigate: (v: boolean) => void;
  getVerifyMcpReported: () => boolean;
  setVerifyMcpReported: (v: boolean) => void;
  getVerifyTurnText: () => string;
  setVerifyTurnText: (v: string) => void;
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
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  selectedRuntime: () => AskRuntime;
  activeSession: () => ChatSession;
  /**
   * Unpinned built-in-agent chat with the gift drained: route this turn to the
   * paid official model line so the chip's「官方额度」promise is what bills.
   */
  doctorOfficialFallback?: () => { providerId: string; model: string } | null;
  ensureListener: () => Promise<void>;
  clearQuickReplies: () => void;
  allowQuickRepliesAgain: () => void;
  setBusy: (next: boolean, chatSessionId?: string | null) => void;
  pushActivity: (phase: string, message: string) => void;
  persistMessage: (
    role: "user" | "assistant" | "meta" | "permission",
    content: string,
    opts?: { id?: string; attachments?: ChatAttachment[]; permission?: import("./types").PermissionMeta },
  ) => ChatMessage;
  appendBubble: (
    kind: "assistant" | "user" | "meta" | "permission",
    text: string,
    opts?: { id?: string; persist?: boolean; attachments?: ChatAttachment[] },
  ) => HTMLElement;
  appendChatFailure?: (explain: ChatFailureExplain) => void;
  autoResizePrompt: () => void;
  renderPendingAttachments: () => void;
  buildPromptWithHistory: (
    text: string,
    attachments: ChatAttachment[],
    chatSessionId: string,
    pictures?: PictureTurn,
  ) => string;
  setDisplayedCwd: (cwd: string) => void;
  sessionById: (id: string | null | undefined) => ChatSession | undefined;
  ensureSessionBody?: (id: string) => Promise<void>;
  runTargetSession: () => ChatSession;
  touchSession: (session: ChatSession) => void;
  saveStore: () => void;
  applyVerifyMcpFooter: () => void;
  applyVerifyEvidenceFromAssistant: () => void;
  reportVerifyMcpIfNeeded: () => void;
  expireLivePermissionCards: () => void;
  settleRunRouting: (chatSessionId?: string | null) => void;
  /** Close the reply and the step list being written, so a new bubble goes below them. */
  sealLiveReply?: () => void;
  renderSessionList: () => void;
  readImageTextEnabled: () => boolean;
  refreshComposer: () => void;
  /**
   * Stop unanswered Allow cards so a new sentence is not stuck behind them.
   * Returns false when a card still needs something typed.
   */
  releaseUnansweredSteps?: () => Promise<boolean>;
  /** Which provider answers now; empty when the app does not choose one. */
  providerTag?: (target?: ChatSession | null) => string;
};

export type SendApi = ReturnType<typeof createSendController>;

export type SendAskResult = "started" | "queued" | "empty" | "capped" | "blocked" | "no_backup";

/** `added`: the running turn took it. `restarted`: it stopped and began again with it. */
export type SteerResult = "added" | "restarted" | "idle";
export type StopResult = "stopped" | "idle";

function appendUserOnSession(
  session: ChatSession,
  text: string,
  attachments: ChatAttachment[],
): ChatMessage | null {
  if (!session.messages) return null;
  const message: ChatMessage = {
    id: crypto.randomUUID(),
    role: "user",
    content: text,
    at: Date.now(),
    attachments: attachments.length ? attachments : undefined,
  };
  session.messages.push(message);
  noteTurnUserAt(message.at);
  if (!session.title?.trim()) {
    const seed = text.trim() || attachments[0]?.name || "";
    session.title = seed.split(/\n/)[0].slice(0, 48);
  }
  return message;
}

const PICTURE_REJECTED =
  /(not|n't|no)\s+(support|accept|allow)\w*\s+(image|picture|vision)|image\w*\s+(is|are)?\s*not\s+(supported|allowed)|unsupported\s+(image|content type)|multimodal|不支持(图片|图像|多模态)/i;

function rejectedPictures(report: PromptSessionReport): boolean {
  if (report.status !== "failed") return false;
  return PICTURE_REJECTED.test(`${report.summary ?? ""}\n${report.log_excerpt ?? ""}`);
}

const CLAUDE_SESSION_ID =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * Claude's `--resume` only accepts a UUID. ZCode's id is `sess_…`.
 * A mismatch starts a new thread, and the prompt keeps the earlier turns.
 */
export function resumeThreadForRuntime(
  runtime: string,
  threadId: string | null | undefined,
): string | null {
  const value = threadId?.trim() ?? "";
  if (!value) return null;
  if (runtime === "claude-code") return CLAUDE_SESSION_ID.test(value) ? value : null;
  if (runtime === "zcode") return value.startsWith("sess_") ? value : null;
  return value;
}

export function createSendController(deps: SendDeps) {
  /** Ask whether the model sees pictures, and read their words when that is on. */
  async function readPictures(
    items: ChatAttachment[],
    runtime: string,
    sessionCtx?: {
      providerId?: string | null;
      model?: string | null;
      workspaceName?: string | null;
    },
  ): Promise<{ length: number; inputs: PictureInput[]; support: { seesImages: boolean; formats: string[] } }> {
    let support = { seesImages: false, formats: [] as string[] };
    if (items.length === 0) return { length: 0, inputs: [], support };
    try {
      const found = await askImageSupport({
        runtime,
        providerId: sessionCtx?.providerId ?? null,
        model: sessionCtx?.model ?? null,
        workspaceName: sessionCtx?.workspaceName ?? null,
      });
      if (found) support = { seesImages: Boolean(found.sees_images), formats: found.formats ?? [] };
    } catch {
      /* treat as text-only */
    }
    const texts = items.map(() => "");
    const formats = new Set(support.formats.map((item) => item.toLowerCase()));
    const needsWords = items.some((item) => {
      const name = item.path.split(/[\\/]/).pop() ?? "";
      const dot = name.lastIndexOf(".");
      const ext = dot >= 0 ? name.slice(dot + 1).toLowerCase() : "";
      return !(support.seesImages && formats.has(ext));
    });
    // A model that can see the picture gets the original. Words are read only
    // when this model cannot see that format, and only if the person left that on.
    if (needsWords && deps.readImageTextEnabled()) {
      deps.setStatus(t("chat.readingImages"), "muted");
      deps.pushActivity("think", t("chat.readingImages"));
      try {
        const report = await readImageTexts({ paths: items.map((item) => item.path) });
        (report.readings ?? []).forEach((item, i) => {
          if (i < texts.length && item.ok) texts[i] = item.text ?? "";
        });
      } catch {
        /* send without words */
      }
    }
    return {
      length: items.length,
      inputs: items.map((item, i) => ({ path: item.path, name: item.name, text: texts[i] })),
      support,
    };
  }

  function notePictures(turn: PictureTurn): void {
    if (turn.unseenNames.length > 0) {
      deps.setStatus(t("chat.picturesUnseen"), "warn");
      deps.pushActivity("info", t("chat.picturesUnseen"));
      return;
    }
    if (turn.sendPaths.length > 0) {
      deps.pushActivity("info", t("chat.picturesSent", { n: String(turn.sendPaths.length) }));
    } else if (turn.readings.length > 0) {
      deps.pushActivity("info", t("chat.picturesAsText"));
    }
    deps.setStatus("", "muted");
  }

  async function cancelAsk(): Promise<void> {
    holdFollowUps();
    const gen = deps.getBusyGen();
    deps.clearQuickReplies();
    try {
      const stopped = await cancelPromptSession(deps.getStore().activeId);
      deps.setStatus(t("chat.cancelling"), "warn");
      deps.pushActivity("think", t("chat.cancelling"));
      if (!stopped && deps.getBusy() && deps.getBusyGen() === gen) {
        deps.setBusy(false);
        deps.expireLivePermissionCards();
        deps.settleRunRouting();
        deps.setStatus(t("chat.forceStopped"), "warn");
        return;
      }
      window.setTimeout(() => {
        if (deps.getBusy() && deps.getBusyGen() === gen) {
          deps.setBusy(false);
          deps.expireLivePermissionCards();
          deps.settleRunRouting();
          deps.setStatus(t("chat.forceStopped"), "warn");
        }
      }, 2500);
    } catch (error) {
      deps.setBusy(false);
      deps.expireLivePermissionCards();
      deps.settleRunRouting();
      deps.setStatus(withErrorDetail(t("chat.cancelFailed"), error), "error");
    }
  }

  /** The running turn took these words. Show them where they were said. */
  function showAddedWords(chatSessionId: string, text: string): void {
    const session = deps.sessionById(chatSessionId);
    if (!session) return;
    if (deps.getStore().activeId === chatSessionId) {
      deps.sealLiveReply?.();
      const message = deps.persistMessage("user", text);
      message.added = true;
      deps.appendBubble("user", text, { id: message.id, persist: false });
      return;
    }
    sealBackgroundReply(session);
    const message = appendUserOnSession(session, text, []);
    if (message) message.added = true;
    deps.touchSession(session);
    deps.saveStore();
    deps.renderSessionList();
  }

  async function handToRunningTurn(chatSessionId: string, text: string): Promise<boolean> {
    try {
      return (await steerPromptSession(chatSessionId, text)) === true;
    } catch {
      return false;
    }
  }

  /**
   * Change what a chat is doing right now. The built-in assistant reads the new
   * words and carries on. Another agent is stopped and asked again in the same chat.
   */
  async function steerAsk(chatSessionId: string, text: string, opts?: { fromVoice?: boolean }): Promise<SteerResult> {
    if (!targetIsRunning(chatSessionId)) return "idle";
    if (await handToRunningTurn(chatSessionId, text)) {
      showAddedWords(chatSessionId, text);
      return "added";
    }
    if (!targetIsRunning(chatSessionId)) return "idle";
    enqueueFollowUp(chatSessionId, {
      sessionId: chatSessionId,
      text,
      attachments: [],
      mentions: [],
      fromVoice: opts?.fromVoice,
    });
    insertFollowUpsNow(chatSessionId);
    deps.refreshComposer();
    // The queue goes out when the stopped turn has ended.
    await cancelPromptSession(chatSessionId).catch(() => false);
    return "restarted";
  }

  /** "Insert now" on the queue. Plain words join the running turn without stopping it. */
  async function insertQueuedNow(): Promise<void> {
    const chatSessionId = deps.getStore().activeId;
    const items = followUpsFor(chatSessionId);
    const plain = items.every(
      (item) =>
        item.text &&
        item.attachments.length === 0 &&
        item.mentions.length === 0 &&
        !item.verifyMcp &&
        !item.channelJobId &&
        !item.proactivePermission &&
        !item.backupFirst,
    );
    if (items.length > 0 && plain) {
      const text = items.map((item) => item.text).join("\n");
      const count = items.length;
      if (await handToRunningTurn(chatSessionId, text)) {
        // More may have been typed while waiting; that stays in the queue.
        for (const item of takeFollowUps(chatSessionId).slice(count)) enqueueFollowUp(chatSessionId, item);
        consumeDrainIntent();
        showAddedWords(chatSessionId, text);
        deps.refreshComposer();
        return;
      }
    }
    insertFollowUpsNow();
    await cancelAsk();
  }

  /** Stop one chat, on screen or not. Its queue stays put, as with the Stop button. */
  async function stopChat(chatSessionId: string): Promise<StopResult> {
    if (!targetIsRunning(chatSessionId)) return "idle";
    if (deps.getStore().activeId === chatSessionId) {
      await cancelAsk();
      return "stopped";
    }
    holdFollowUps(chatSessionId);
    await cancelPromptSession(chatSessionId).catch(() => false);
    return "stopped";
  }

  function draftFromComposer(opts?: { verifyMcp?: boolean; fromVoice?: boolean }): FollowDraft {
    return {
      id: crypto.randomUUID(),
      sessionId: deps.getStore().activeId,
      text: deps.promptEl.value.trim(),
      attachments: [...deps.getPendingAttachments()],
      mentions: [...deps.askResources.selectedMentions],
      fromVoice: opts?.fromVoice,
      verifyMcp: opts?.verifyMcp,
    };
  }

  function clearComposer(): void {
    deps.promptEl.value = "";
    deps.mentionMenu.hideMentionMenu();
    deps.askResources.clearMentions();
    deps.autoResizePrompt();
    deps.setPendingAttachments([]);
    deps.renderPendingAttachments();
  }

  function targetIsRunning(targetId: string): boolean {
    if (deps.isChatRunning) return deps.isChatRunning(targetId);
    if (!deps.getBusy()) return false;
    const runningId = deps.getRunningChatSessionId();
    return !runningId || runningId === targetId;
  }

  async function sendAsk(opts?: {
    verifyMcp?: boolean;
    fromVoice?: boolean;
    draft?: FollowDraft;
    /** Feishu keeps its own queue and may run beside other chats. */
    lane?: "channel";
    /** The agent is about to run. The returned promise waits for the whole turn. */
    onStarted?: () => void;
  }): Promise<SendAskResult> {
    const targetId = opts?.draft?.sessionId || deps.getStore().activeId;
    const channel = opts?.lane === "channel";
    if (targetIsRunning(targetId)) {
      if (channel) return "queued";
      const released = (await deps.releaseUnansweredSteps?.()) === true;
      if (!released) {
        if (!opts?.draft) {
          const queued = draftFromComposer(opts);
          if (!queued.text && queued.attachments.length === 0 && queued.mentions.length === 0) {
            deps.setStatus(t("chat.emptyPrompt"), "warn");
            return "empty";
          }
          enqueueFollowUp(targetId, queued);
          clearComposer();
          clearSessionDraft(targetId);
          deps.setStatus(t("chat.queuedStatus"), "muted");
          deps.refreshComposer();
          return "queued";
        }
        enqueueFollowUp(opts.draft.sessionId, opts.draft);
        return "queued";
      }
      try {
        await cancelPromptSession(targetId);
      } catch {
        /* The new sentence still starts. */
      }
      deps.setBusy(false, targetId);
      deps.expireLivePermissionCards();
      deps.settleRunRouting(targetId);
    }
    if (!channel && (deps.runningCount?.() ?? 0) >= MAX_PARALLEL_RUNS) {
      deps.setStatus(t("chat.tooManyRunning", { n: String(MAX_PARALLEL_RUNS) }), "warn");
      return "capped";
    }

    const draft = opts?.draft ?? draftFromComposer(opts);
    const text = draft.text;
    const attachments = draft.attachments;
    if (!text && attachments.length === 0 && draft.mentions.length === 0) {
      deps.setStatus(t("chat.emptyPrompt"), "warn");
      return "empty";
    }

    const chatSessionId = draft.sessionId || deps.getStore().activeId;
    const foreground = chatSessionId === deps.getStore().activeId;
    const here = () => deps.getStore().activeId === chatSessionId;
    if (deps.ensureSessionBody) await deps.ensureSessionBody(chatSessionId);
    const sendSessionEarly = deps.sessionById(chatSessionId) ?? deps.activeSession();
    const elevated = effectiveTurnAutoApprove({
      isProactiveRun: draft.proactivePermission !== undefined,
      sessionAutoApprove: sendSessionEarly.autoApprove === true,
      taskPermission: draft.proactivePermission,
    });
    const runtimeForTurn = foreground ? deps.selectedRuntime() : sendSessionEarly.runtime;
    const providerTag = deps.providerTag?.(sendSessionEarly) ?? "";
    if (
      providerTag &&
      sendSessionEarly.runtimeThreadId?.trim() &&
      Boolean(sendSessionEarly.providerTag) && sendSessionEarly.providerTag !== providerTag
    ) {
      // The saved thread holds the old provider's replies. Resuming it on another
      // provider can be refused outright, so carry the words over as text instead.
      sendSessionEarly.runtimeThreadId = null;
    }
    if (sendSessionEarly.runtime !== runtimeForTurn) {
      // The saved thread belongs to the other agent.
      sendSessionEarly.runtimeThreadId = null;
    }
    const resumeThreadId = resumeThreadForRuntime(
      runtimeForTurn,
      sendSessionEarly.runtimeThreadId,
    );
    if ((sendSessionEarly.runtimeThreadId?.trim() || null) !== resumeThreadId) {
      sendSessionEarly.runtimeThreadId = resumeThreadId;
    }

    let markedVoiceReply = false;
    if (foreground) {
      deps.setVerifyMcpTurn(Boolean(draft.verifyMcp));
      deps.setVerifySawBrowserNavigate(false);
      deps.setVerifyMcpReported(false);
      deps.setVerifyTurnText("");
    }

    const intentText = draft.intentText ?? text;
    const earlyMentions = mergeMentionsForSend(
      intentText,
      draft.mentions,
      deps.askResources.mountedSkills,
      deps.askResources.enabledMcps,
    );
    const blocked = handsBlockForText(
      intentText,
      readBrowserToolsEnabled(),
      readComputerUseEnabled(),
      earlyMentions,
    );
    if (blocked) {
      if (foreground) showHandsNotice(blocked);
      return "blocked";
    }
    if (foreground) hideHandsNotice();

    const mentions = ensureBrowserMention(
      mergeMentionsForSend(
        text,
        draft.mentions,
        deps.askResources.mountedSkills,
        deps.askResources.enabledMcps,
      ),
      text,
      deps.askResources.enabledMcps,
    );
    const cleaned = stripMentionTokens(text);
    const userText = cleaned || text || t("chat.attachOnlyPrompt");
    if (!channel && askPoolOn()) {
      if (!cleaned && attachments.length > 0) {
        deps.setStatus(t("chat.poolNeedText"), "warn");
        return "empty";
      }
      const priorMessages = sendSessionEarly.messages.slice();
      const onlineNodes = askPoolNodes();
      const manualTarget = askPoolComputerId().trim();
      const stickyTarget = (sendSessionEarly.poolNodeId ?? "").trim();
      const stickyOnline = Boolean(stickyTarget && onlineNodes.some((n) => n.id === stickyTarget));
      const preferredNodeId = manualTarget || (stickyOnline ? stickyTarget : "");
      const fallbackText = buildPoolHistoryPrompt(priorMessages, userText);

      await deps.ensureListener();
      if (foreground) {
        deps.allowQuickRepliesAgain();
        markTurnStarted();
      }
      deps.setBusy(true, chatSessionId);
      if (foreground) {
        deps.clearQuickReplies();
        deps.setAssistantBubble(null);
        deps.setAssistantMessageId(null);
        deps.setAssistantRaw("");
        deps.setPendingText("");
        deps.setTurnHadAssistantText(false);
        const userMessage = deps.persistMessage("user", userText, { attachments });
        deps.appendBubble("user", userText, { id: userMessage.id, persist: false, attachments });
        if (!opts?.draft) {
          clearComposer();
          clearSessionDraft(chatSessionId);
        }
      } else {
        appendUserOnSession(sendSessionEarly, userText, attachments);
        deps.touchSession(sendSessionEarly);
        deps.saveStore();
      }
      try {
        const result = await teamupsDispatchPool(
          userText,
          chatSessionId,
          preferredNodeId || undefined,
          fallbackText,
        );
        const nextNodeId =
          result.computerId?.trim() ||
          (onlineNodes.length === 1 ? onlineNodes[0].id : null);
        if (sendSessionEarly.poolNodeId !== nextNodeId) {
          sendSessionEarly.poolNodeId = nextNodeId;
          deps.saveStore();
        }
        if (here()) deps.setStatus("");
        return "started";
      } catch (error) {
        const message = error instanceof Error ? error.message : t("chat.poolFailed");
        if (here()) deps.setStatus(message, "error");
        return "blocked";
      } finally {
        if (deps.isChatRunning ? deps.isChatRunning(chatSessionId) : deps.getBusy()) {
          deps.setBusy(false, chatSessionId);
          deps.settleRunRouting(chatSessionId);
        }
        deps.refreshComposer();
      }
    }
    const constraint = buildMentionConstraint(mentions);
    const voiceNote = draft.fromVoice
      ? getLocale() === "zh"
        ? "这是对方用语音说的、再转成文字发过来的，不是键盘打的。请直接动手并用一两句简短口语回复结果，不要长篇解释。不要说你听不到声音，也不要提醒对方只能打字。转写可能少几个字，按能看懂的意思回。\n\n"
        : "This message was spoken and turned into text. It was not typed. Act directly and reply in one or two short spoken sentences without long explanations. Do not say you cannot hear them, and do not tell them to type. A few words may be missing; reply to the meaning you can follow.\n\n"
      : "";
    const promptBody = `${voiceNote}${userText}`;
    const promptUserText = constraint ? `${constraint}\n\n${promptBody}` : promptBody;
    const selectedMcps = mentions.filter((m) => m.kind === "mcp").map((m) => m.id);

    if (foreground) deps.allowQuickRepliesAgain();
    // Claim this chat before the first await, so a second send sees it and queues.
    // The running clock starts with this message, not the previous one.
    if (foreground) markTurnStarted();
    deps.setBusy(true, chatSessionId);
    const turnId = crypto.randomUUID();
    setLiveRunTurnId(chatSessionId, turnId);
    const turnGen = deps.runBusyGen?.(chatSessionId) ?? deps.getBusyGen();
    let backedUp = false;
    try {
    if (draft.backupFirst || draft.proactivePermission === "write_with_backup") {
      if (here()) deps.setStatus(t("chat.backupWorking"), "muted");
      backedUp = await backUpBeforeTask(
        chatSessionId,
        deps.resolveSendWorkspace(sendSessionEarly).cwd,
      );
      if (here()) deps.setStatus("", "muted");
      if (!backedUp) return "no_backup";
    }
    if (channel && draft.channelJobId) {
      beginChannelJob(draft.channelJobId, chatSessionId, draft.channelChat ?? "");
      publishPhoneChats();
    }
    if (foreground) {
      deps.clearQuickReplies();
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setPendingText("");
      deps.setTurnHadAssistantText(false);
    }
    const userMessage = foreground
      ? deps.persistMessage("user", userText, { attachments })
      : appendUserOnSession(sendSessionEarly, userText, attachments);
    if (foreground && userMessage) {
      deps.appendBubble("user", userText, { id: userMessage.id, persist: false, attachments });
    } else if (userMessage) {
      deps.touchSession(sendSessionEarly);
      deps.saveStore();
    }
    if (!opts?.draft && foreground) {
      clearComposer();
      clearSessionDraft(chatSessionId);
    }

    // Direct in-chat UI customization: apply immediately without leaving the chat
    // and attach a one-click "Undo" button right below the assistant's reply.
    const uiCustomIntent =
      foreground && !channel && draft.proactivePermission === undefined
        ? detectChatUiCustomIntent(intentText, {
            hasAttachments: attachments.length > 0,
            hasMentions: mentions.length > 0,
          })
        : null;
    if (uiCustomIntent) {
      deps.setStatus(t("chat.customPromptWorking"), "muted");
      try {
        let replyText = "";
        let attachUndo = false;
        if (uiCustomIntent.kind === "undo") {
          await undoUiCustomFromChat();
          replyText = t("chat.customUndoDone");
        } else if (uiCustomIntent.kind === "reset") {
          await resetUiCustomFromChat();
          replyText = t("chat.customResetDone");
          attachUndo = true;
        } else {
          const res = await applyUiCustomFromChat(uiCustomIntent.prompt);
          replyText = t("chat.customChatApplied", { summary: res.summary });
          attachUndo = true;
        }
        const assistantMessage = deps.persistMessage("assistant", replyText);
        const bubble = deps.appendBubble("assistant", replyText, {
          id: assistantMessage?.id,
          persist: false,
        });
        if (attachUndo && bubble?.parentElement) {
          const bar = document.createElement("div");
          bar.className = "chat-custom-reply-bar";
          const undoBtn = document.createElement("button");
          undoBtn.type = "button";
          undoBtn.className = "chat-custom-btn is-subtle";
          undoBtn.textContent = t("chat.customChatUndo");
          const note = document.createElement("span");
          note.className = "chat-custom-reply-note";
          undoBtn.addEventListener("click", () => {
            undoBtn.disabled = true;
            void undoUiCustomFromChat()
              .then(() => {
                undoBtn.textContent = t("chat.customChatUndone");
                note.textContent = t("chat.customUndoDone");
              })
              .catch((error) => {
                undoBtn.disabled = false;
                note.textContent = String(error instanceof Error ? error.message : error);
              });
          });
          bar.append(undoBtn, note);
          bubble.parentElement.appendChild(bar);
        }
        deps.setStatus("", "muted");
      } catch (error) {
        const msg = String(error instanceof Error ? error.message : error);
        const assistantMessage = deps.persistMessage("assistant", msg);
        deps.appendBubble("assistant", msg, {
          id: assistantMessage?.id,
          persist: false,
        });
        deps.setStatus("", "muted");
      } finally {
        deps.setBusy(false, chatSessionId);
        deps.refreshComposer();
      }
      return "started";
    }

    if (here()) deps.setStatus("", "muted");
    if (foreground) deps.pushActivity("think", t("chat.waitingModel"));

    await deps.ensureListener();
    if (foreground && deps.getVerifyMcpTurn()) {
      deps.pushActivity("info", t("chat.verifyMcpWatching"));
    }

    const sendSession = deps.sessionById(chatSessionId) ?? deps.activeSession();
    const { cwd: sessionCwd, workspaceName: sessionWorkspace } =
      deps.resolveSendWorkspace(sendSession);
    // 内置 Agent 无 pin 时按余量选线：赠送有剩走赠送，用完自动落到
    // 官方模型行（购买额度）——模型按钮显示的就是这一轮真正扣的池。
    const doctorFallback =
      runtimeForTurn === "doctor" ? deps.doctorOfficialFallback?.() ?? null : null;
    const { providerId: effectiveProviderId, model: effectiveModel } =
      resolveScopedModelForTurn(sendSession, runtimeForTurn, doctorFallback);

    const pictureInputs = await readPictures(
      attachments.filter((item) => item.kind === "image"),
      runtimeForTurn,
      {
        providerId: effectiveProviderId,
        model: effectiveModel,
        workspaceName: sessionWorkspace?.trim() || null,
      },
    );
    let pictures = pictureInputs.length
      ? planPictures(pictureInputs.inputs, pictureInputs.support)
      : undefined;
    if (pictures && foreground) notePictures(pictures);

    let promptForTurn = promptUserText;
    for (const item of attachments) {
      if (!isPastedTextPath(item.path)) continue;
      try {
        const pasted = await readPastedText(item.path);
        promptForTurn = `${promptForTurn}\n\n${pastedTextPromptBlock(item.name, pasted)}`;
      } catch {
        /* the file path still rides with the turn */
      }
    }
    const promptWithKnowledge = await appendKnowledgeToPrompt(promptForTurn, sessionWorkspace?.trim() || null);
    const startRound = (turn: PictureTurn | undefined) =>
      startPromptSession({
        runtime: runtimeForTurn,
        promptPreview: userText,
        prompt:
          runtimeForTurn === "doctor"
            ? buildDoctorPrompt(promptWithKnowledge, attachments, sendSession, turn)
            : deps.buildPromptWithHistory(promptWithKnowledge, attachments, chatSessionId, turn),
        cwd: sessionCwd?.trim() || null,
        workspaceName: sessionWorkspace?.trim() || null,
        timeoutSec: 86_400,
        dangerouslySkipPermissions:
          (runtimeForTurn === "claude-code" ||
            runtimeForTurn === "hermes" ||
            runtimeForTurn === "deepseek-harness" ||
            runtimeForTurn === "zcode" ||
            runtimeForTurn === "qoder" ||
            runtimeForTurn === "cursor" ||
            runtimeForTurn === "workbuddy" ||
            runtimeForTurn === "antigravity") &&
          elevated,
        // Codex full-auto makes Codex reject what needs approval instead of
        // asking. This chat answers Allow itself, so Codex never gets it.
        fullAuto: runtimeForTurn === "openclaw" && elevated,
        resumeThreadId,
        resumeFallback: resumeThreadId ? buildResumeFallback(sendSession) : null,
        thinkLevel: thinkLevelForTurn(runtimeForTurn, Boolean(draft.fromVoice || opts?.fromVoice)),
        source: draft.fromVoice || opts?.fromVoice ? "voice" : channel ? "phone" : "chat",
        selectedMcps,
        imagePaths: turn?.sendPaths ?? [],
        clientRunId: chatSessionId,
        turnId,
        providerId: effectiveProviderId,
        model: effectiveModel,
      });

    const stillGoing = () => (deps.isChatRunning ? deps.isChatRunning(chatSessionId) : deps.getBusy());

      // Stop during picture reading clears this chat's run before it exists.
      // Starting anyway would ignore that click.
      if (!stillGoing()) return "started";
      if (draft.fromVoice || opts?.fromVoice) {
        markVoicePttPendingReply(chatSessionId);
        markedVoiceReply = true;
      }
      opts?.onStarted?.();
      let report = await startRound(pictures);
      if (pictures?.sendPaths.length && rejectedPictures(report)) {
        // The provider said no to pictures. Read the words now, then send once.
        if (deps.readImageTextEnabled() && pictureInputs.inputs.every((item) => !item.text.trim())) {
          try {
            const readings = await readImageTexts({
              paths: pictureInputs.inputs.map((item) => item.path),
            });
            (readings.readings ?? []).forEach((item, i) => {
              if (i < pictureInputs.inputs.length && item.ok) {
                pictureInputs.inputs[i]!.text = item.text ?? "";
              }
            });
          } catch {
            /* retry without words */
          }
        }
        pictures = planPictures(pictureInputs.inputs, { seesImages: false, formats: [] });
        deps.setStatus(t("chat.picturesRetryText"), "warn");
        deps.pushActivity("info", t("chat.picturesRetryText"));
        deps.setAssistantBubble(null);
        deps.setAssistantMessageId(null);
        deps.setAssistantRaw("");
        deps.setPendingText("");
        deps.setTurnHadAssistantText(false);
        if (stillGoing()) report = await startRound(pictures);
      }
      if (here()) deps.setDisplayedCwd(report.cwd);
      const session = deps.sessionById(chatSessionId) ?? deps.runTargetSession();
      session.interrupted =
        report.status === "succeeded" ? null : { status: report.status, at: Date.now() };
      deps.touchSession(session);
      deps.saveStore();
      if (report.runtime_thread_id?.trim()) {
        session.runtimeThreadId = report.runtime_thread_id.trim();
        const latestTag = deps.providerTag?.(session) ?? providerTag;
        session.providerTag = latestTag || null;
        deps.touchSession(session);
        deps.saveStore();
      } else if (resumeThreadId && report.status === "failed" && session.runtimeThreadId === resumeThreadId) {
        // The saved session could not be restored. Drop it so the next send
        // starts clean instead of sitting on “正在恢复 Codex 会话…”.
        session.runtimeThreadId = null;
        deps.touchSession(session);
        deps.saveStore();
      }
      if (foreground && deps.getVerifyMcpTurn() && here()) {
        deps.applyVerifyMcpFooter();
      } else if (report.status === "succeeded" && here()) {
        deps.setStatus("");
      }
    } catch (error) {
      const message = String(error);
      if (/busy in another window/i.test(message)) {
        // Diagnose owns the running turn — never cancel it from here.
        deps.setStatus(t("chat.otherWindowRunning"), "warn");
        if (deps.getStore().activeId === chatSessionId) {
          deps.appendBubble("meta", t("chat.otherWindowRunning"), { persist: false });
        }
        if (!deps.promptEl.value.trim()) {
          deps.promptEl.value = text;
          deps.autoResizePrompt();
        }
      } else if (/already running/i.test(message)) {
        // This page lost track of a turn that is still going. Pick it back up;
        // stopping it here is what cut long turns off halfway.
        const adoptedHere = (await adoptLiveRuns({ only: chatSessionId, force: true })) > 0;
        if (adoptedHere) {
          deps.setStatus(t("chat.resumedRunBusy"), "warn");
          if (!deps.promptEl.value.trim()) {
            deps.promptEl.value = text;
            deps.autoResizePrompt();
          }
        } else {
          try {
            await cancelPromptSession(chatSessionId);
          } catch {
            /* ignore */
          }
          deps.setStatus(t("chat.forceStopped"), "warn");
          if (deps.getStore().activeId === chatSessionId) {
            deps.appendBubble("meta", t("chat.forceStopped"), { persist: false });
          }
        }
      } else {
        pushChatTurnError(message);
        const row = appState.nativeAccounts.find((item) => item.runtime_id === runtimeForTurn);
        const explainedRaw = explainChatFailure(message);
        const explained = explainedRaw ? phraseDesktopLoginFailure(explainedRaw, row) : null;
        if (explained && deps.appendChatFailure && deps.getStore().activeId === chatSessionId) {
          rememberFailurePrompt(chatSessionId, userText);
          deps.appendChatFailure(explained);
        } else {
          const failed =
            /session cwd does not exist/i.test(message)
              ? t("chat.failedCwd")
              : explained
                ? formatChatFailureLine(explained)
                : withErrorDetail(t("chat.failed"), error);
          deps.setStatus(failed, "error");
          if (deps.getStore().activeId === chatSessionId) {
            deps.appendBubble("meta", failed, { persist: false });
          }
        }
      }
    } finally {
      const liveGen = deps.runBusyGen?.(chatSessionId) ?? deps.getBusyGen();
      // liveGen 0 means this chat has no live run: a `completed` event beat
      // this invoke home and already tore the run down. Only a newer run
      // (nonzero, different gen) truly owns the chat — then the turn runs on
      // detached, and the job→session mapping must survive a phone stop.
      if (turnGen !== 0 && liveGen !== turnGen && liveGen !== 0) {
        return "started";
      }
      if (foreground && here()) {
        deps.applyVerifyEvidenceFromAssistant();
        if (deps.getVerifySawBrowserNavigate()) {
          deps.reportVerifyMcpIfNeeded();
          deps.applyVerifyMcpFooter();
        }
      }
      // Yield so any trailing `completed` / delta events from this invoke are
      // handled before we tear down this chat's run (avoids dropping the rest of the turn).
      await Promise.resolve();
      if (backedUp) await noteTaskFinished(chatSessionId);
      if (markedVoiceReply) consumeVoicePttPendingReply(chatSessionId);
      if (channel && draft.channelJobId) endChannelJob(chatSessionId, draft.channelJobId);
      deps.setBusy(false, chatSessionId);
      // 本地会话的回合到这才算完：刷新手机快照并触发会话内容增量上传。
      publishPhoneChats();
      if (here()) deps.expireLivePermissionCards();
      deps.settleRunRouting(chatSessionId);
      deps.renderSessionList();
      if (foreground) {
        const wasVerify = deps.getVerifyMcpTurn();
        if (wasVerify && !deps.getVerifyMcpReported()) {
          window.setTimeout(() => {
            deps.applyVerifyEvidenceFromAssistant();
            deps.reportVerifyMcpIfNeeded();
            deps.applyVerifyMcpFooter();
            deps.setVerifyMcpTurn(false);
          }, 80);
        } else {
          deps.setVerifyMcpTurn(false);
        }
      }
      await sendFollowUps(chatSessionId);
    }
    return "started";
  }

  async function sendFollowUps(chatSessionId: string): Promise<void> {
    const intent = consumeDrainIntent(chatSessionId);
    const queuedCount = followUpsFor(chatSessionId).length;
    void import("../ipc")
      .then((ipc) => void ipc.adDebug(`drain: intent=${intent} queued=${queuedCount}`))
      .catch(() => {});
    let continued = false;
    if (intent !== "hold") {
      const merged = mergedFollowUp(takeFollowUps(chatSessionId));
      if (merged) {
        const nested = await sendAsk({
          draft: merged,
          fromVoice: merged.fromVoice,
          verifyMcp: merged.verifyMcp,
        });
        continued = nested === "started" || nested === "queued";
      }
    }
    void adDebug(`drain done: continued=${continued}`);
    if (!continued) notifyChannelSessionIdle(chatSessionId);
    deps.refreshComposer();
  }

  /** Turns this page picked back up after a reload. Their `startPromptSession` reply went to the old page. */
  const adopted = new Set<string>();
  let finishListener: Promise<void> | null = null;

  function listenForFinished(): Promise<void> {
    finishListener ??= Promise.resolve()
      .then(() =>
        getCurrentWebviewWindow().listen<PromptSessionFinished>("prompt-session-finished", (event) => {
          void settleAdopted(event.payload);
        }),
      )
      .then(() => undefined)
      .catch(() => {
        finishListener = null;
      });
    return finishListener;
  }

  async function settleAdopted(done: PromptSessionFinished): Promise<void> {
    const chatSessionId = done.client_run_id;
    const eventTurnId = done.turn_id?.trim() || null;
    const currentTurnId = liveRun(chatSessionId)?.turnId?.trim() || null;
    if (eventTurnId && currentTurnId && eventTurnId !== currentTurnId) return;
    if (!adopted.delete(chatSessionId)) return;
    await noteTaskFinished(chatSessionId);
    const session = deps.sessionById(chatSessionId);
    if (session) {
      session.interrupted =
        done.status === "succeeded" ? null : { status: done.status, at: Date.now() };
      const threadId = done.runtime_thread_id?.trim();
      if (threadId) {
        session.runtimeThreadId = threadId;
        session.providerTag = deps.providerTag?.() || null;
      }
      deps.touchSession(session);
      deps.saveStore();
    }
    // `completed` normally ended the run already; a failed start sends none.
    if (deps.isChatRunning?.(chatSessionId)) deps.setBusy(false, chatSessionId);
    if (deps.getStore().activeId === chatSessionId) deps.expireLivePermissionCards();
    deps.settleRunRouting(chatSessionId);
    deps.renderSessionList();
    await sendFollowUps(chatSessionId);
  }

  /**
   * Pick up turns the backend is still running for this window, e.g. after the
   * page reloaded. Returns how many were taken over.
   */
  async function adoptLiveRuns(opts?: { only?: string; force?: boolean }): Promise<number> {
    await Promise.all([deps.ensureListener(), listenForFinished()]);
    let runs: Array<{ client_run_id: string; session_id: string | null; turn_id?: string | null }> =
      [];
    try {
      const snap = await listTaskRuns();
      if (snap && Array.isArray(snap.runs)) {
        applyTaskRunSnapshot(snap);
        runs = snap.runs
          .filter((run) => run.kind === "chat" && isTaskRunActive(run))
          .map((run) => ({
            client_run_id: run.id,
            session_id: run.backend_session_id,
            turn_id: run.turn_id,
          }));
      }
    } catch {
      /* fall back to legacy window-scoped listing below */
    }
    if (runs.length === 0) {
      try {
        runs = (await listPromptRuns()) ?? [];
      } catch {
        return 0;
      }
    }
    let count = 0;
    for (const run of runs) {
      const id = run.client_run_id;
      if (opts?.only && id !== opts.only) continue;
      if (!deps.sessionById(id)) continue;
      if (!opts?.force && (adopted.has(id) || deps.isChatRunning?.(id))) continue;
      adopted.add(id);
      deps.setBusy(true, id);
      if (run.turn_id?.trim()) setLiveRunTurnId(id, run.turn_id.trim());
      if (run.session_id) bindBackendSession(id, run.session_id);
      if (deps.getStore().activeId === id) {
        deps.setStatus(t("chat.resumedRun"), "muted");
        deps.pushActivity("think", t("chat.resumedRun"));
      }
      void replayPromptAsks(id).catch(() => {});
      count += 1;
    }
    if (count > 0) {
      deps.renderSessionList();
      deps.refreshComposer();
    }
    return count;
  }

  return { adoptLiveRuns, cancelAsk, insertQueuedNow, sendAsk, steerAsk, stopChat };
}
