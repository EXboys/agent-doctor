import { rememberRuntimeModelSelection } from "./chat/model-scope";
import { focusMainTab, liveTaskReport, resolvePermissionSession, tryInstantLiveTask, voiceSpeak } from "./ipc";
import { readComputerUseEnabled } from "./chat/hands-pref";
import { readAutoApproveDefault } from "./chat/confirm-pref";
import { enqueueFollowUp, followUpsFor } from "./chat/follow-queue";
import { createLiveTasks } from "./chat/live-tasks";
import { getLocale } from "./i18n";
import {
  activeVoiceRoute,
  consumeVoicePttPendingReply,
  readVoicePttAutoSpeak,
  summarizeForSpeech,
} from "./chat/voice/route";
import { refreshIslandFeed } from "./island/publish";
import { transcriptImportEntry } from "./chat/transcript-import";
import { applyBackgroundEvent } from "./chat/background-run";
import { mountReplyChangeCard } from "./chat/reply-changes";
import { uid } from "./chat/store";
import { retryTurnFileLinks } from "./chat/file-links";
import { omitBareToolStarts } from "./chat/tool-records";
import { busyGenFor, isChatRunning, MAX_PARALLEL_RUNS, runningCount } from "./chat/live-runs";
import { chatState } from "./chat-state";
import { normalizePlanItems, paintChatPlan, planStepsFromMessages } from "./plan";

import {
  elevatedEl,
  modelBtnEl,
  modelLabelEl,
  modelMenuEl,
  modelWrapEl,
  promptEl,
  voiceEl,
  mainEl,
  dialogModeEl,
  voiceModeEl,
  islandEl,
  islandTitleEl,
  islandDetailEl,
  attachmentsEl,
  composerBoxEl, composerEl, contextMeterEl,
  contextRingFillEl,
  contextLabelEl,
  contextPopoverEl,
  contextPopoverTitleEl,
  contextPopoverBodyEl,
  contextCompactEl,
  sessionListEl,
  logEl,
  decisionDockEl,
  decisionKickerEl,
  decisionTitleEl,
  decisionDetailEl,
  decisionActionsEl,
  cwdEl,
  workspaceSelectEl,
  workspaceAddEl,
  workspaceActivateEl,
  workspaceHintEl,
  titleEl,
  shellEl,
} from "./chat-dom";

import {
  ensureChatSessionBody,
  saveStore,
  sessionTitle,
  buildPromptWithHistory,
  contextUsagePercent,
  contextUsageSnapshot,
  expireLivePermissionCards,
  pushPermissionCard,
  schedulePaintLivePermissionBatch,
  renderPermissionCard,
  renderPermissionGroup,
  collapseResolvedPermissionsBeforeAssistant,
  markPermissionResolved,
  renderSessionList,
  isViewingRunningSession,
  isComposerLocked,
  sessionById,
  runTargetSession,
  isEventForCurrentRun,
  resolveEventChatId,
  captureRunningView,
  restoreRunningView,
  addProjectFromAsk,
  removeProjectFromAsk,
  renameProjectFromAsk,
  syncAskChrome,
  settleRunRouting,
  autoResizePrompt,
  selectedRuntime,
  closeModelMenu,
  setCurrentRuntime,
  flushStorePersist,
  scheduleStorePersist,
  flushSessionListRender,
  scheduleSessionListRender,
  activeSession,
  touchSession,
  syncRestoreBackupButton,
  setStatus,
  syncComposerUi,
  setBusy,
  markTurnCompleting,
  isTurnCompleting,
  dismissLifecycleActivity,
  finishToolGroup,
  clearEphemeralActivity,
  appendStderrLine,
  pushActivity,
  holdRunningForAllow,
  releaseRunningHold,
  stopAfterMissedAllow,
  pushToolStep,
  settleActivity,
  flushPendingTextSync,
  hideDecisionDock,
  allowQuickRepliesAgain,
  clearQuickReplies,
  showQuickReplies,
  sealAssistantBubble,
  appendAssistantChunk,
  renderPendingAttachments,
  persistMessage,
  updateAssistantMessage,
  syncAssistantCopyButton,
  setAssistantMarkdown,
  appendBubble,
  renderActiveMessages,
  queueAssistantText,
  setDisplayedCwd,
  resolveSendWorkspace,
  syncSessionWorkspaceUi,
  closeContextPopover,
  updateContextMeter,
  ensureListener,
  noteVerifyBrowserSignal,
  applyVerifyEvidenceFromAssistant,
  reportVerifyMcpIfNeeded,
  applyVerifyMcpFooter,
  sendAsk,
  askResources,
  mentionMenu,
  prewarmOpenChat,
} from "./chat";

import { agentFailedLine } from "./chat/format";
import { createPermissionsController } from "./chat/permissions";
import { createSessionsController } from "./chat/sessions";
import { explicitSessionWorkspacePath } from "./chat/session-workspace";
import { createBubblesController } from "./chat/bubbles";
import { createStreamController } from "./chat/stream";
import { createSendController } from "./chat/send";
import { createActivityController } from "./chat/activity";
import { createThinkingController } from "./chat/thinking";
import { createRunningIndicator } from "./chat/running";
import { t } from "./i18n";
import {
  createModelPickerController,
  isNativeProviderId,
  pinSessionAfterFailover,
  providerHostTag,
} from "./chat/model-picker";
import { createDecisionController } from "./chat/decision";
import { createAttachmentsController } from "./chat/attachments";
import { appendSessionDraftAttachments } from "./chat/session-drafts";
import { createScreenshotController } from "./chat/screenshot";
import { createContextMeterController } from "./chat/context-meter";
import { createShellUiController } from "./chat/shell-ui";
import { createBackupUiController } from "./chat/backup-ui";
import { createVoiceInputController } from "./chat/voice";
import { createHostedController } from "./chat/hosted";
import { readImageTextEnabled } from "./chat/image-text";
import {
  mountChatFailureActions,
  mountChatFailureBubble,
  type FailureRetryResult,
} from "./chat/chat-failure-ui";
import {
  explainChatFailure,
  type ChatFailureExplain,
} from "./friendly-error";
import { markChatFailureBubbleShown } from "./chat/turn-errors";
import {
  clearFailurePrompt,
  resolveFailureRetryPrompt,
} from "./chat/failure-retry";

export function wireChatControllers(): void {
  const chatFailureHandlers = {
    setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => setStatus(text, tone),
    selectedRuntime: () => selectedRuntime(),
    currentCwd: () => explicitSessionWorkspacePath(activeSession(), chatState.workspaceDoc),
    focusPrompt: () => promptEl.focus(),
    retryLastAsk: async (): Promise<FailureRetryResult> => {
      const session = activeSession();
      const lastUser = [...(session.messages ?? [])]
        .reverse()
        .find((m) => m.role === "user");
      const text = resolveFailureRetryPrompt(session.id, lastUser?.content ?? null);
      if (!text) return "missing";
      const send = chatState.send;
      if (!send) return "missing";
      const result = await send.sendAsk({
        draft: {
          id: crypto.randomUUID(),
          sessionId: session.id,
          text,
          attachments: [],
          mentions: [],
        },
      });
      if (result === "started") {
        clearFailurePrompt(session.id);
        return "sent";
      }
      if (result === "queued") return "queued";
      if (result === "blocked") return "blocked";
      if (result === "empty") return "empty";
      return "busy";
    },
  };
  const showChatFailureBubble = (explain: ChatFailureExplain) => {
    if (!markChatFailureBubbleShown()) return;
    explain.runtime ??= selectedRuntime();
    mountChatFailureBubble(logEl, explain, chatFailureHandlers);
  };
  chatState.backupUi = createBackupUiController({
    logEl,
    titleEl,
    getStore: () => chatState.store,
    setStore: (next) => {
      chatState.store = next;
    },
    activeSession: () => activeSession(),
    sessionTitle: (session) => sessionTitle(session),
    flushStorePersist: () => flushStorePersist(),
    renderActiveMessages: () => renderActiveMessages(),
    renderSessionList: () => renderSessionList(),
    setStatus: (text, tone) => setStatus(text, tone),
    syncRestoreBackupButton: () => syncRestoreBackupButton(),
    appendBubble: (kind, text, opts) => appendBubble(kind, text, opts),
  });

  chatState.activity = createActivityController({
    logEl,
    isViewingRunningSession: () => isViewingRunningSession(),
    flushPendingTextSync: () => flushPendingTextSync(),
    sealAssistantBubble: () => sealAssistantBubble(),
    collapseResolvedPermissionsBeforeAssistant: (anchor) =>
      collapseResolvedPermissionsBeforeAssistant(anchor),
    getActivityEl: () => chatState.activityEl,
    setActivityEl: (el) => {
      chatState.activityEl = el;
    },
    getLifecycleActivityEl: () => chatState.lifecycleActivityEl,
    setLifecycleActivityEl: (el) => {
      chatState.lifecycleActivityEl = el;
    },
    getToolGroupEl: () => chatState.toolGroupEl,
    setToolGroupEl: (el) => {
      chatState.toolGroupEl = el;
    },
    rememberTool: (text) => chatState.bubbles.rememberTool(text),
    rememberToolStep: (step) => chatState.bubbles.rememberToolStep(step),
    syncReplyChangeCard: () => {
      const onScreen = activeSession();
      const source = chatState.busy && isViewingRunningSession() ? runTargetSession() : onScreen;
      if (source.id !== onScreen.id) return;
      const running = Boolean(chatState.busy && isViewingRunningSession());
      mountReplyChangeCard(logEl, source.messages, { running });
    },
    rememberRuntimeLog: (text) => chatState.bubbles.rememberRuntimeLog(text),
    rememberTurnNotice: (text) => chatState.bubbles.rememberTurnNotice(text),
    toolRecordsForTurn: () => {
      const session = chatState.busy ? runTargetSession() : activeSession();
      const messages = session.messages;
      let start = 0;
      for (let i = messages.length - 1; i >= 0; i -= 1) {
        if (messages[i]?.role === "user") {
          start = i + 1;
          break;
        }
      }
      return omitBareToolStarts(
        messages
          .slice(start)
          .filter((message) => message.role === "tool")
          .map((message) =>
            message.step || message.skippedTools
              ? { text: message.content, step: message.step, skipped: message.skippedTools }
              : message.content,
          ),
      );
    },
    onChatConnectionFailure: (explain) => showChatFailureBubble(explain),
  });

  chatState.modelPicker = createModelPickerController({
    modelBtnEl,
    modelLabelEl,
    modelMenuEl,
    modelWrapEl,
    composerBoxEl,
    composerEl,
    isComposerLocked: () => isComposerLocked(),
    selectedRuntime: () => selectedRuntime(),
    getWiredProvider: () => chatState.wiredProvider,
    setWiredProvider: (provider) => {
      chatState.wiredProvider = provider;
    },
    getProviders: () => chatState.personalProviders,
    setProviders: (providers) => {
      chatState.personalProviders = providers;
    },
    activeSession: () => (chatState.store?.sessions ? activeSession() : null),
    pinSessionModel: (provider, model) => {
      const session = activeSession();
      const nextTag = providerHostTag(provider);
      if (session.providerTag && session.providerTag !== nextTag && session.runtimeThreadId) {
        session.runtimeThreadId = null;
      }
      session.providerId = provider.id; session.model = model; session.providerTag = nextTag;
      rememberRuntimeModelSelection(selectedRuntime(), { providerId: provider.id, providerTag: nextTag, model });
      touchSession(session); saveStore(); prewarmOpenChat(session);
    },
    pinSubscriptionModel: (model) => {
      const session = activeSession();
      const changed = session.model !== model || Boolean(session.providerId);
      if (changed && session.runtimeThreadId) session.runtimeThreadId = null;
      session.providerId = null;
      session.providerTag = null;
      session.model = model;
      rememberRuntimeModelSelection(selectedRuntime(), { providerId: null, providerTag: null, model });
      if (changed) {
        touchSession(session);
        saveStore();
        prewarmOpenChat(session);
      }
    },
    getModelMenuOpen: () => chatState.modelMenuOpen,
    setModelMenuOpen: (open) => {
      chatState.modelMenuOpen = open;
    },
    setStatus: (text, tone) => setStatus(text, tone),
    updateContextMeter: () => updateContextMeter(),
    workspaceName: (session) => resolveSendWorkspace(session).workspaceName ?? null,
    onThinkLevelChange: () => prewarmOpenChat(),
  });

  chatState.decision = createDecisionController({
    decisionDockEl,
    decisionKickerEl,
    decisionTitleEl,
    decisionDetailEl,
    decisionActionsEl,
    logEl,
    promptEl,
    getBusy: () => chatState.busy,
    setStatus: (text, tone) => setStatus(text, tone),
    autoResizePrompt: () => autoResizePrompt(),
    sendAsk: () => sendAsk(),
  });

  chatState.screenshot = createScreenshotController({
    getAttachments: () => chatState.attachments,
    getActiveSessionId: () => chatState.store.activeId,
    promptEl,
    autoResizePrompt: () => autoResizePrompt(),
    isComposerLocked: () => isComposerLocked(),
    setStatus: (text, tone) => setStatus(text, tone),
  });

  chatState.attachments = createAttachmentsController({
    attachmentsEl,
    composerBoxEl,
    isComposerLocked: () => isComposerLocked(),
    getPendingAttachments: () => chatState.pendingAttachments,
    setPendingAttachments: (items) => {
      chatState.pendingAttachments = items;
    },
    getActiveSessionId: () => chatState.store.activeId,
    promptEl: () => promptEl,
    setStatus: (text, tone) => setStatus(text, tone),
    onChanged: () => {
      chatState.screenshot.renderChips();
      chatState.sessions?.saveComposerDraft();
    },
    onDeferredAttachments: (sessionId, items) => {
      appendSessionDraftAttachments(sessionId, items);
    },
    onLongPasteUndo: (text) => {
      promptEl.value = text;
      autoResizePrompt();
      promptEl.focus();
    },
  });

  chatState.voiceInput = createVoiceInputController({
    voiceBtnEl: voiceEl,
    promptEl,
    isComposerLocked: () => isComposerLocked(),
    isHostedActive: () => chatState.hosted?.isActive() ?? false,
    setStatus: (text, tone) => setStatus(text, tone),
    autoResizePrompt: () => autoResizePrompt(),
  });

  chatState.contextMeter = createContextMeterController({
    contextMeterEl,
    contextRingFillEl,
    contextLabelEl,
    contextPopoverEl,
    contextPopoverTitleEl,
    contextPopoverBodyEl,
    contextCompactEl,
    composerBoxEl,
    composerEl,
    promptEl,
    activeSession: () => activeSession(),
    contextUsagePercent: (session, draft) => contextUsagePercent(session, draft),
    contextUsageSnapshot: (session, draft) => contextUsageSnapshot(session, draft),
    isComposerLocked: () => isComposerLocked(),
    closeModelMenu: () => closeModelMenu(),
  });

  chatState.shellUi = createShellUiController({
    shellEl,
    cwdEl,
    workspaceSelectEl,
    workspaceAddEl,
    workspaceActivateEl,
    workspaceHintEl,
    askResources,
    setStatus: (text, tone) => setStatus(text, tone),
    autoResizePrompt: () => autoResizePrompt(),
    setWorkspaceCwd: (cwd) => {
      chatState.workspaceCwd = cwd;
    },
    getWorkspaceDoc: () => chatState.workspaceDoc,
    setWorkspaceDoc: (doc) => {
      chatState.workspaceDoc = doc;
      refreshIslandFeed();
    },
    setDisplayedCwd: (cwd) => setDisplayedCwd(cwd),
  });

  chatState.bubbles = createBubblesController({
    logEl,
    titleEl,
    getBusy: () => chatState.busy,
    getStore: () => chatState.store,
    isViewingRunningSession: () => isViewingRunningSession(),
    isTurnCompleting: () => isTurnCompleting(chatState.store.activeId),
    runTargetSession: () => runTargetSession(),
    activeSession: () => activeSession(),
    selectedRuntime: () => selectedRuntime(),
    sessionTitle: (session) => sessionTitle(session),
    touchSession: (session) => touchSession(session),
    saveStore: () => saveStore(),
    flushStorePersist: () => flushStorePersist(),
    scheduleStorePersist: (delayMs) => scheduleStorePersist(delayMs),
    scheduleSessionListRender: (delayMs) => scheduleSessionListRender(delayMs),
    renderSessionList: () => renderSessionList(),
    updateContextMeter: () => updateContextMeter(),
    pushActivity: (phase, message) => pushActivity(phase, message),
    settleActivity: () => settleActivity(),
    finishToolGroup: (collapse) => finishToolGroup(collapse),
    dismissLifecycleActivity: () => dismissLifecycleActivity(),
    collapseResolvedPermissionsBeforeAssistant: (anchor) =>
      collapseResolvedPermissionsBeforeAssistant(anchor),
    renderPermissionCard: (message, interactive) => renderPermissionCard(message, interactive),
    renderPermissionGroup: (messages, interactive) => renderPermissionGroup(messages, interactive),
    getPendingPermissionBatch: () => chatState.permissions.pendingPermissionBatch,
    getAssistantBubble: () => chatState.assistantBubble,
    setAssistantBubble: (el) => {
      chatState.assistantBubble = el;
    },
    getAssistantMessageId: () => chatState.assistantMessageId,
    setAssistantMessageId: (id) => {
      chatState.assistantMessageId = id;
    },
    getAssistantRaw: () => chatState.assistantRaw,
    setAssistantRaw: (raw) => {
      chatState.assistantRaw = raw;
    },
    getPendingText: () => chatState.pendingText,
    setPendingText: (value) => {
      chatState.pendingText = value;
    },
    getTurnHadAssistantText: () => chatState.turnHadAssistantText,
    setTurnHadAssistantText: (value) => {
      chatState.turnHadAssistantText = value;
    },
    getActivityEl: () => chatState.activityEl,
    setActivityEl: (el) => {
      chatState.activityEl = el;
    },
    getToolGroupEl: () => chatState.toolGroupEl,
    setToolGroupEl: (el) => {
      chatState.toolGroupEl = el;
    },
    getLifecycleActivityEl: () => chatState.lifecycleActivityEl,
    setLifecycleActivityEl: (el) => {
      chatState.lifecycleActivityEl = el;
    },
    addProject: () => addProjectFromAsk(),
    openProvider: () => {
      void focusMainTab({ tab: "provider" }).catch((error) => {
        setStatus(String(error), "error");
      });
    },
    draftPrompt: (text) => {
      promptEl.value = text;
      autoResizePrompt();
      promptEl.focus();
    },
    openDoctorChat: () => chatState.sessions.ensureRuntimeSession("doctor"),
    attachRunLogFailure: (row, content) => {
      const explain = explainChatFailure(content);
      if (!explain) return;
      mountChatFailureActions(row, explain, chatFailureHandlers);
    },
  });

  chatState.running = createRunningIndicator(composerBoxEl);

  chatState.thinking = createThinkingController({
    logEl,
    placeBlock: (el) => {
      chatState.activity.placeInProcessStream(el);
    },
    isViewingRunningSession: () => isViewingRunningSession(),
    persistMessage: (content) => chatState.bubbles.persistMessage("thinking", content),
    updateMessage: (id, content, durationMs) => {
      updateAssistantMessage(id, content, { persist: false, durationMs });
      scheduleStorePersist();
    },
    endReply: () => {
      flushPendingTextSync();
      sealAssistantBubble();
    },
    beforeBlock: () => {
      dismissLifecycleActivity();
      settleActivity();
      // Detach the live group: the next round's tools must start a fresh
      // group below this thinking block. Keeping the group alive made every
      // round's rows pile into the first, stale, folded group far above —
      // the transcript showed a wall of thinking with no tool rows at all.
      finishToolGroup(false);
    },
  });

  chatState.permissions = createPermissionsController({
    logEl,
    isViewingRunningSession: () => isViewingRunningSession(),
    runTargetSession: () => runTargetSession(),
    touchSession: (session) => touchSession(session),
    saveStore: () => saveStore(),
    flushSessionListRender: () => flushSessionListRender(),
    setStatus: (text, tone) => setStatus(text, tone),
    hideDecisionDock: () => hideDecisionDock(),
    persistMessage: (role, content, opts) => persistMessage(role, content, opts),
    flushPendingTextSync: () => flushPendingTextSync(),
    sealAssistantBubble: () => sealAssistantBubble(),
    settleActivity: () => settleActivity(),
    dismissLifecycleActivity: () => dismissLifecycleActivity(),
    finishToolGroup: (collapse) => finishToolGroup(collapse),
    getActivityEl: () => chatState.activityEl,
    setActivityEl: (el) => {
      chatState.activityEl = el;
    },
    getToolGroupEl: () => chatState.toolGroupEl,
    setToolGroupEl: (el) => {
      chatState.toolGroupEl = el;
    },
    getAssistantBubble: () => chatState.assistantBubble,
    setAssistantBubble: (el) => {
      chatState.assistantBubble = el;
    },
    getAssistantMessageId: () => chatState.assistantMessageId,
    setAssistantMessageId: (id) => {
      chatState.assistantMessageId = id;
    },
    getAssistantRaw: () => chatState.assistantRaw,
    setAssistantRaw: (raw) => {
      chatState.assistantRaw = raw;
    },
    holdForAllow: (kind) => holdRunningForAllow(kind),
    releaseAllowHold: (text) => releaseRunningHold(text),
    stopAfterMissedAllow: () => stopAfterMissedAllow(),
    resendBefore: (messageId) => {
      const session = chatState.store?.sessions.find((item) =>
        item.messages.some((message) => message.id === messageId),
      );
      if (!session) return null;
      const index = session.messages.findIndex((message) => message.id === messageId);
      const asked = session.messages
        .slice(0, index)
        .reverse()
        .find((message) => message.role === "user" && message.content.trim());
      if (!asked) return null;
      return () => {
        void chatState.send?.sendAsk({
          draft: {
            id: crypto.randomUUID(),
            sessionId: session.id,
            text: asked.content,
            attachments: asked.attachments ?? [],
            mentions: [],
          },
        });
      };
    },
  });

  chatState.sessions = createSessionsController({
    noteChatShown: (session) => prewarmOpenChat(session),
    sessionListEl,
    renderImportEntry: () =>
      transcriptImportEntry({
          onImported: (session) => {
            chatState.store.sessions.unshift(session);
            chatState.store.activeId = session.id;
            saveStore();
            renderSessionList();
            chatState.sessions.switchSession(session.id);
          },
          status: (text, tone) => setStatus(text, tone),
        }),
    titleEl,
    promptEl,
    logEl,
    getStore: () => chatState.store,
    setStore: (next) => {
      chatState.store = next;
    },
    getBusy: () => chatState.busy,
    getRunningChatSessionId: () => chatState.runningChatSessionId,
    getPendingPermissionBatch: () => chatState.permissions.pendingPermissionBatch,
    getUnseenCompletedSessionIds: () => chatState.unseenCompletedSessionIds,
    getCurrentRuntime: () => chatState.currentRuntime,
    selectedRuntime: () => selectedRuntime(),
    sessionTitle: (session) => sessionTitle(session),
    activeSession: () => activeSession(),
    saveStore: () => saveStore(),
    ensureSessionBody: (id) => ensureChatSessionBody(id),
    setCurrentRuntime: (runtime, opts) => setCurrentRuntime(runtime, opts),
    setStatus: (text, tone) => setStatus(text, tone),
    syncComposerUi: () => syncComposerUi(),
    updateContextMeter: () => updateContextMeter(),
    closeContextPopover: () => closeContextPopover(),
    hideDecisionDock: () => hideDecisionDock(),
    flushPendingTextSync: () => flushPendingTextSync(),
    scheduleStorePersist: (delayMs) => scheduleStorePersist(delayMs),
    updateAssistantMessage: (id, content, opts) => updateAssistantMessage(id, content, opts),
    setAssistantMarkdown: (bubble, markdown) => setAssistantMarkdown(bubble, markdown),
    syncAssistantCopyButton: (bubble) => syncAssistantCopyButton(bubble),
    appendBubble: (kind, text, opts) => appendBubble(kind, text, opts),
    pushActivity: (phase, message) => pushActivity(phase, message),
    schedulePaintLivePermissionBatch: () => schedulePaintLivePermissionBatch(),
    renderActiveMessages: () => renderActiveMessages(),
    renderPendingAttachments: () => renderPendingAttachments(),
    isViewingRunningSession: () => isViewingRunningSession(),
    getAssistantBubble: () => chatState.assistantBubble,
    setAssistantBubble: (el) => {
      chatState.assistantBubble = el;
    },
    getAssistantMessageId: () => chatState.assistantMessageId,
    setAssistantMessageId: (id) => {
      chatState.assistantMessageId = id;
    },
    getAssistantRaw: () => chatState.assistantRaw,
    setAssistantRaw: (raw) => {
      chatState.assistantRaw = raw;
    },
    getPendingText: () => chatState.pendingText,
    setPendingText: (value) => {
      chatState.pendingText = value;
    },
    getTurnHadAssistantText: () => chatState.turnHadAssistantText,
    setTurnHadAssistantText: (value) => {
      chatState.turnHadAssistantText = value;
    },
    getActivityEl: () => chatState.activityEl,
    setActivityEl: (el) => {
      chatState.activityEl = el;
    },
    getLifecycleActivityEl: () => chatState.lifecycleActivityEl,
    setLifecycleActivityEl: (el) => {
      chatState.lifecycleActivityEl = el;
    },
    getToolGroupEl: () => chatState.toolGroupEl,
    setToolGroupEl: (el) => {
      chatState.toolGroupEl = el;
    },
    getPendingAttachments: () => chatState.pendingAttachments,
    setPendingAttachments: (items) => {
      chatState.pendingAttachments = items;
    },
    autoResizePrompt: () => autoResizePrompt(),
    getMentions: () => askResources.selectedMentions,
    setMentions: (items) => {
      askResources.replaceMentions(items as typeof askResources.selectedMentions);
    },
    touchSession: (session) => touchSession(session),
    isComposerLocked: () => isComposerLocked(),
    getWorkspaceDoc: () => chatState.workspaceDoc,
    syncSessionWorkspaceUi: () => syncSessionWorkspaceUi(),
    captureRunningView: () => captureRunningView(),
    restoreRunningView: () => restoreRunningView(),
    addProject: () => addProjectFromAsk(),
    removeProject: (name) => {
      void removeProjectFromAsk(name);
    },
    renameProject: (name, title) => {
      void renameProjectFromAsk(name, title);
    },
    syncAskChrome: (showNewWorkspace) => syncAskChrome(showNewWorkspace),
  });
  askResources.mentionsChanged = () => {
    chatState.sessions?.saveComposerDraft();
  };

  chatState.stream = createStreamController({
    getStore: () => chatState.store,
    getRunningChatSessionId: () => chatState.runningChatSessionId,
    setRunningBackendSessionId: (id) => {
      chatState.runningBackendSessionId = id;
    },
    getAssistantBubble: () => chatState.assistantBubble,
    setAssistantBubble: (el) => {
      chatState.assistantBubble = el;
    },
    getAssistantMessageId: () => chatState.assistantMessageId,
    setAssistantMessageId: (id) => {
      chatState.assistantMessageId = id;
    },
    getAssistantRaw: () => chatState.assistantRaw,
    setAssistantRaw: (raw) => {
      chatState.assistantRaw = raw;
    },
    getPendingText: () => chatState.pendingText,
    setPendingText: (value) => {
      chatState.pendingText = value;
    },
    getTurnHadAssistantText: () => chatState.turnHadAssistantText,
    setTurnHadAssistantText: (value) => {
      chatState.turnHadAssistantText = value;
    },
    getUnseenCompletedSessionIds: () => chatState.unseenCompletedSessionIds,
    isEventForCurrentRun: (sessionId) => isEventForCurrentRun(sessionId),
    resolveEventChatId: (payload) => resolveEventChatId(payload),
    isForegroundChat: (chatId) => chatState.store.activeId === chatId,
    applyBackgroundEvent: (chatId, payload) => {
      applyBackgroundEvent(
        {
          sessionById: (id) => sessionById(id),
          touchSession: (session) => touchSession(session),
          scheduleStorePersist: () => scheduleStorePersist(),
          flushStorePersist: () => flushStorePersist(),
          scheduleSessionListRender: () => scheduleSessionListRender(),
          setStatus: (text, tone) => setStatus(text, tone),
          getActiveId: () => chatState.store.activeId,
          endRun: (id) => setBusy(false, id),
          noteUnseen: (id) => {
            chatState.unseenCompletedSessionIds.add(id);
          },
          onPlan: (id, planEvent) => {
            const steps = normalizePlanItems(planEvent.items);
            const session = chatState.store.sessions.find((item) => item.id === id);
            if (!session) return;
            session.plan = steps.length ? { items: steps, at: Date.now() } : undefined;
            touchSession(session);
            flushStorePersist();
            if (chatState.store.activeId === id) paintChatPlan(logEl, session.plan);
          },
          onProviderSwitched: (id, providerId, model) => {
            const session = sessionById(id);
            if (!session) return;
            pinSessionAfterFailover(session, chatState.personalProviders, providerId, model);
            touchSession(session);
            flushStorePersist();
            if (chatState.store.activeId === id) chatState.modelPicker?.renderModelPickerLabel();
          },
        },
        chatId,
        payload,
      );
    },
    setDisplayedCwd: (cwd) => setDisplayedCwd(cwd),
    pushActivity: (phase, message) => pushActivity(phase, message),
    pushToolStep: (step) => pushToolStep(step),
    retryFileLinks: (chatId) => retryTurnFileLinks(logEl, chatState.store.sessions.find((s) => s.id === chatId)?.messages),
    sealProcessStream: () => chatState.activity.sealProcessStream(),
    repaintLog: () => renderActiveMessages({ keepPlace: true }),
    markTurnCompleting: (sessionId, completing) => markTurnCompleting(sessionId, completing),
    flushSessionListRender: () => flushSessionListRender(),
    noteVerifyBrowserSignal: (text, source) => noteVerifyBrowserSignal(text, source),
    queueAssistantText: (text) => queueAssistantText(text),
    thinking: {
      append: (text) => {
        chatState.thinking.append(text);
        if (chatState.thinking.isLive()) chatState.running?.setText(t("chat.thinkingLive"));
      },
      seal: () => chatState.thinking.seal(),
      isLive: () => chatState.thinking.isLive(),
    },
    appendStderrLine: (line) => appendStderrLine(line),
    appendTurnError: (message, plain) => chatState.activity.appendTurnError(message, plain),
    pushPermissionCard: (payload) => pushPermissionCard(payload),
    markPermissionResolved: (requestId, allowed) => markPermissionResolved(requestId, allowed),
    isViewingRunningSession: () => isViewingRunningSession(),
    flushPendingTextSync: () => flushPendingTextSync(),
    appendAssistantChunk: (chunk) => appendAssistantChunk(chunk),
    clearEphemeralActivity: (dropStderr) => clearEphemeralActivity(dropStderr),
    sealAssistantBubble: () => sealAssistantBubble(),
    expireLivePermissionCards: () => expireLivePermissionCards(),
    hideDecisionDock: () => hideDecisionDock(),
    appendBubble: (kind, text, opts) => appendBubble(kind, text, opts),
    noteFailedRunLog: () => chatState.bubbles.noteFailedRunLog(),
    agentFailedLine: () => {
      const session = chatState.runningChatSessionId
        ? chatState.store.sessions.find((item) => item.id === chatState.runningChatSessionId)
        : undefined;
      const runtime = session?.runtime ?? selectedRuntime();
      return agentFailedLine(runtime);
    },
    rememberMeta: (text) => chatState.bubbles.rememberTurnNotice(text),
    appendChatFailure: (explain) => showChatFailureBubble(explain),
    reportVerifyMcpIfNeeded: () => reportVerifyMcpIfNeeded(),
    applyVerifyMcpFooter: () => applyVerifyMcpFooter(),
    flushStorePersist: () => flushStorePersist(),
    setBusy: (next, chatSessionId) => setBusy(next, chatSessionId),
    settleRunRouting: (chatSessionId) => settleRunRouting(chatSessionId),
    setStatus: (text, tone) => setStatus(text, tone),
    showQuickReplies: (sourceText) => {
      if (chatState.hosted?.isActive()) {
        hideDecisionDock();
        return;
      }
      showQuickReplies(sourceText);
    },
    renderSessionList: () => renderSessionList(),
    showReplyChanges: () => {
      if (chatState.busy) return;
      const session = activeSession();
      mountReplyChangeCard(logEl, session.messages);
      const items = session.plan?.items.length
        ? session.plan.items
        : planStepsFromMessages(session.messages, true);
      paintChatPlan(logEl, items.length ? { items, at: session.plan?.at ?? Date.now() } : null);
    },
    updateContextMeter: () => updateContextMeter(),
    onPlan: (items) => {
      const steps = normalizePlanItems(items);
      const id = chatState.runningChatSessionId;
      if (!id) return;
      const session = chatState.store.sessions.find((item) => item.id === id);
      if (!session) return;
      session.plan = steps.length ? { items: steps, at: Date.now() } : undefined;
      touchSession(session);
      flushStorePersist();
      if (chatState.store.activeId === id) paintChatPlan(logEl, session.plan);
    },
    onProviderSwitched: (chatId, providerId, model, notice) => {
      const session = sessionById(chatId);
      const text = notice.trim();
      if (session) {
        pinSessionAfterFailover(session, chatState.personalProviders, providerId, model);
        if (text) {
          session.messages.push({ id: uid(), role: "meta", content: text, at: Date.now() });
        }
        touchSession(session);
        flushStorePersist();
      }
      if (chatState.store.activeId === chatId) {
        chatState.modelPicker?.renderModelPickerLabel();
        if (text) {
          appendBubble("meta", text, { persist: false });
        }
      }
    },
    sealPlanOnTurnEnd: () => {
      const id = chatState.runningChatSessionId;
      const session = chatState.store.sessions.find((item) => item.id === id);
      if (!session?.plan?.items.length) return;
      if (session.plan.items.every((item) => item.state === "done")) return;
      session.plan = {
        items: session.plan.items.map((item) => ({ ...item, state: "done" })),
        at: session.plan.at,
      };
      touchSession(session);
      flushStorePersist();
      if (chatState.store.activeId === session.id) paintChatPlan(logEl, session.plan);
    },
    onTurnCompleted: (text, status, sessionId) => {
      chatState.hosted?.noteTurnCompleted(text, status);
      const wasVoiceTurn = consumeVoicePttPendingReply(sessionId);
      if (
        !chatState.hosted?.isActive() &&
        wasVoiceTurn &&
        !chatState.liveTasks?.speaksFor(sessionId) &&
        readVoicePttAutoSpeak() &&
        status === "succeeded"
      ) {
        const spoken = summarizeForSpeech(text);
        if (spoken) {
          const language = getLocale() === "zh" ? "zh-CN" : "en-US";
          void activeVoiceRoute()
            .then((route) => voiceSpeak({ text: spoken, language, route }))
            .catch(() => {});
        }
      }
    },
    onPermissionNeeded: (payload) => chatState.hosted?.notePermission(payload),
    onChatEvent: (chatId, event) => chatState.liveTasks?.onChatEvent(chatId, event),
  });

  chatState.send = createSendController({
    promptEl,
    elevatedEl,
    askResources,
    mentionMenu,
    getStore: () => chatState.store,
    ensureSessionBody: (id) => ensureChatSessionBody(id),
    getBusy: () => chatState.busy,
    getBusyGen: () => chatState.busyGen,
    runBusyGen: (id) => busyGenFor(id),
    isChatRunning: (id) => isChatRunning(id),
    runningCount: () => runningCount(),
    getRunningChatSessionId: () => chatState.runningChatSessionId,
    getPendingAttachments: () => chatState.pendingAttachments,
    setPendingAttachments: (items) => {
      chatState.pendingAttachments = items;
    },
    resolveSendWorkspace: (session) => resolveSendWorkspace(session),
    getVerifyMcpTurn: () => chatState.verifyMcpTurn,
    setVerifyMcpTurn: (v) => {
      chatState.verifyMcpTurn = v;
    },
    getVerifySawBrowserNavigate: () => chatState.verifySawBrowserNavigate,
    setVerifySawBrowserNavigate: (v) => {
      chatState.verifySawBrowserNavigate = v;
    },
    getVerifyMcpReported: () => chatState.verifyMcpReported,
    setVerifyMcpReported: (v) => {
      chatState.verifyMcpReported = v;
    },
    getVerifyTurnText: () => chatState.verifyTurnText,
    setVerifyTurnText: (v) => {
      chatState.verifyTurnText = v;
    },
    getAssistantBubble: () => chatState.assistantBubble,
    setAssistantBubble: (el) => {
      chatState.assistantBubble = el;
    },
    getAssistantMessageId: () => chatState.assistantMessageId,
    setAssistantMessageId: (id) => {
      chatState.assistantMessageId = id;
    },
    getAssistantRaw: () => chatState.assistantRaw,
    setAssistantRaw: (raw) => {
      chatState.assistantRaw = raw;
    },
    getPendingText: () => chatState.pendingText,
    setPendingText: (value) => {
      chatState.pendingText = value;
    },
    getTurnHadAssistantText: () => chatState.turnHadAssistantText,
    setTurnHadAssistantText: (value) => {
      chatState.turnHadAssistantText = value;
    },
    setStatus: (text, tone) => setStatus(text, tone),
    selectedRuntime: () => selectedRuntime(),
    activeSession: () => activeSession(),
    doctorOfficialFallback: () => chatState.modelPicker?.doctorOfficialFallback() ?? null,
    ensureListener: () => ensureListener(),
    clearQuickReplies: () => clearQuickReplies(),
    allowQuickRepliesAgain: () => allowQuickRepliesAgain(),
    setBusy: (next, chatSessionId) => setBusy(next, chatSessionId),
    pushActivity: (phase, message) => pushActivity(phase, message),
    persistMessage: (role, content, opts) => persistMessage(role, content, opts),
    appendBubble: (kind, text, opts) => appendBubble(kind, text, opts),
    appendChatFailure: (explain) => showChatFailureBubble(explain),
    autoResizePrompt: () => autoResizePrompt(),
    renderPendingAttachments: () => renderPendingAttachments(),
    buildPromptWithHistory: (text, picked, chatSessionId, pictures) =>
      buildPromptWithHistory(text, picked, chatSessionId, pictures),
    setDisplayedCwd: (cwd) => setDisplayedCwd(cwd),
    sessionById: (id) => sessionById(id),
    runTargetSession: () => runTargetSession(),
    touchSession: (session) => touchSession(session),
    saveStore: () => saveStore(),
    applyVerifyMcpFooter: () => applyVerifyMcpFooter(),
    applyVerifyEvidenceFromAssistant: () => applyVerifyEvidenceFromAssistant(),
    reportVerifyMcpIfNeeded: () => reportVerifyMcpIfNeeded(),
    expireLivePermissionCards: () => expireLivePermissionCards(),
    settleRunRouting: (chatSessionId) => settleRunRouting(chatSessionId),
    sealLiveReply: () => {
      flushPendingTextSync();
      chatState.thinking.seal();
      sealAssistantBubble();
      chatState.activity.sealProcessStream();
    },
    renderSessionList: () => renderSessionList(),
    readImageTextEnabled: () => readImageTextEnabled(),
    refreshComposer: () => syncComposerUi(),
    releaseUnansweredSteps: () => chatState.permissions.denyPendingChoices(),
    providerTag: (target) => {
      const session = target ?? (chatState.store?.sessions ? activeSession() : null);
      if (session?.providerId && isNativeProviderId(session.providerId)) {
        return providerHostTag({ id: session.providerId, url: session.providerId });
      }
      const pinned = session?.providerId
        ? chatState.personalProviders.find((item) => item.id === session.providerId)
        : undefined;
      const wired = pinned || chatState.wiredProvider;
      if (!wired) return "";
      return providerHostTag(wired);
    },
  });

  chatState.liveTasks = createLiveTasks({
    activeId: () => chatState.store?.activeId ?? "",
    createSession: (fromId) => {
      const id = chatState.sessions.startNewVoiceSession(fromId);
      chatState.modelPicker?.renderModelPickerLabel();
      return id;
    },
    atCapacity: () => runningCount() >= MAX_PARALLEL_RUNS,
    sessionById: (id) => sessionById(id),
    isRunning: (id) => isChatRunning(id),
    send: (draft) => {
      const session = sessionById(draft.sessionId);
      // An unused chat is the new conversation for this call, so it follows the personal default.
      if (
        session &&
        session.autoApprove !== true &&
        readAutoApproveDefault() &&
        (session.messages?.length ?? 0) === 0 &&
        !session.runtimeThreadId?.trim()
      ) {
        session.autoApprove = true;
        saveStore();
      }
      return chatState.send.sendAsk({ draft, fromVoice: true });
    },
    queue: (draft) => {
      enqueueFollowUp(draft.sessionId, draft);
      syncComposerUi();
    },
    queuedCount: (id) => followUpsFor(id).length,
    steer: (id, text) => chatState.send.steerAsk(id, text, { fromVoice: true }),
    stop: (id) => chatState.send.stopChat(id),
    report: (state, text, speech) => void liveTaskReport(state, text, speech).catch(() => {}),
    tryInstant: (request) =>
      tryInstantLiveTask({ text: request, computerUseEnabled: readComputerUseEnabled() }),
    recordInstant: (sessionId, request, answer) => {
      const session = sessionById(sessionId);
      if (!session) return;
      const at = Date.now();
      session.messages.push({ id: crypto.randomUUID(), role: "user", content: request, at });
      session.messages.push({ id: crypto.randomUUID(), role: "assistant", content: answer, at: at + 1 });
      session.updatedAt = at;
      saveStore();
      if (chatState.store?.activeId === sessionId) renderActiveMessages();
      chatState.sessions?.renderSessionList();
    },
    resolvePermission: async (sessionId, requestId, allow, text) => {
      const session = sessionById(sessionId);
      const message = session?.messages.find(
        (entry) => entry.role === "permission" && entry.permission?.requestId === requestId,
      );
      const backend = message?.permission?.backendSessionId?.trim();
      if (!backend) return false;
      await resolvePermissionSession({
        sessionId: backend,
        requestId,
        allow,
        text: text ?? null,
      });
      if (message?.permission) {
        message.permission.allowed = allow;
        if (text) message.permission.answer = text;
        saveStore();
      }
      if (chatState.store?.activeId === sessionId) markPermissionResolved(requestId, allow);
      chatState.sessions?.renderSessionList();
      return true;
    },
  });

  chatState.hosted = createHostedController({
    mainEl,
    dialogModeEl,
    voiceModeEl,
    islandEl,
    islandTitleEl,
    islandDetailEl,
    promptEl,
    setStatus: (text, tone) => setStatus(text, tone),
  latestActivity: () => chatState.latestActivityText,
  sendAsk: (opts) => sendAsk(opts),
    stopDictation: () => chatState.voiceInput.stopListening(),
    syncDictation: () => chatState.voiceInput.syncEnabled(),
    hideChoice: () => hideDecisionDock(),
  });
}
