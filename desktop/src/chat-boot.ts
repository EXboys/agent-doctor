import { closeSearch } from "./chat/sidebar-search";
import { showQuitPromptIfNeeded } from "./chat/quit-guard";
import { bindPhraseMenu, closePhraseMenu } from "./chat/phrases";
import { applyReadComfort } from "./chat/read-comfort";
import { composerPlaceholder, shouldSendOnEnter } from "./chat/send-keys";
import { bindNarrowChat } from "./chat/narrow-chat";
import { bindWindowPresence, toggleMainWindow, toggleResourcesWindow } from "./chat/window-presence";
import { installChatFileActions } from "./chat/file-actions";
import { captureReadingAnchor, saveReadingAnchor } from "./chat/reading-position";
import { fileLinkRoot } from "./chat/file-links";
import { setFollowQueueInsertHandler } from "./chat/follow-queue";
import {
  backgroundChoiceCount,
  isChatRunning,
  liveRun,
  liveRuns,
  MAX_PARALLEL_RUNS,
  runningCount,
} from "./chat/live-runs";
import {
  OFFICIAL_GIFT_MODEL,
  OFFICIAL_PROVIDER_ID,
  officialLineUsable,
  officialQuotaState,
} from "./official-quota";
import { chatState } from "./chat-state";
import type { LiveTaskRequest } from "./chat/live-tasks";
import { liveTaskReply } from "./ipc";
import { syncQuestionRail } from "./chat/question-rail";

import {
  elevatedEl,
  readImageEl,
  modelBtnEl,
  modelMenuEl,
  promptEl,
  actionEl,
  attachEl,
  contextMeterEl,
  contextPopoverEl,
  contextCompactEl,
  mentionMenuEl,
  newWorkspaceEl,
  workspaceSelectEl,
  workspaceAddEl,
  workspaceActivateEl,
  workspaceHintEl,
  resourcesTabsEl,
  resourcesSearchEl,
  resourcesRefreshEl,
  openResourcesEl,
  logEl,
  screenshotEl,
  statusEl,
} from "./chat-dom";

import {
  renderSessionList,
  scheduleSessionListRender,
  saveStore,
  ensureRuntimeSession,
  addProjectFromAsk,
  compactActiveSession,
  isViewingRunningSession,
  autoResizePrompt,
  setStatus,
  setActiveSessionAutoApprove,
  closeModelMenu,
  positionModelMenu,
  openModelMenu,
  refreshWiredProvider,
  releasePinnedProviderModels,
  flushStorePersist,
  applyI18n,
  publishActiveRuntime,
  selectedRuntime,
  setCurrentRuntime,
  activeSession,
  pickAttachments,
  captureScreen,
  setupFileDrop,
  renderActiveMessages,
  hydrateDurableChatStore,
  loadAskResources,
  syncWorkspaceActivateButton,
  activateSelectedWorkspace,
  assignActiveSessionWorkspace,
  syncSessionWorkspaceUi,
  closeContextPopover,
  positionContextPopover,
  toggleContextPopover,
  updateContextMeter,
  ensureListener,
  readInitialRuntime,
  applyVerifyDraftIfAny,
  cancelAsk,
  sendAsk,
  flushPendingTextSync,
  offerBackupRestoreIfNeeded,
  resolveSendWorkspace,
  askResources,
  mentionMenu,
  prewarmOpenChat,
} from "./chat";

import { emit, listen } from "@tauri-apps/api/event";
import { fileNameFromPath, isImagePath } from "./chat/copy-ui";
import { bindLocaleSync } from "./locale-sync";
import { startIslandPublisher } from "./island/publish";
import {
  ASK_RUNTIME_QUERY_EVENT,
  ASK_SELECT_RUNTIME_EVENT,
  isAskRuntime,
} from "./chat/runtime";
import { getLocale, t } from "./i18n";
import { applyThemePreference, readThemePreference, watchSystemTheme } from "./chat/theme";
import { bootUiCustomization } from "./chat/ui-custom";
import { bindChatSettings, refreshConfirmCopy } from "./chat/settings-page";
import { bindSidebarCollapse } from "./chat/session-sidebar";
import { bindAccountBar } from "./chat/account-bar";
import { bindFeedbackLaunchers } from "./chat/feedback";
import {
  finalizeProactiveTurn,
  inferTaskSpecFromScheduleJob,
  isScheduleChannel,
  prepareProactiveTurn,
  tryInterceptFeishuPlanReply,
} from "./chat/proactive/orchestrator";
import { getScheduleBindingForChat } from "./chat/proactive/schedule-bindings";
import {
  cancelPromptSession,
  type ChannelReplyImage,
  listInstalledAskAgents,
  listPersonalProviders,
  nativeAccountStatus,
  refreshSubscriptionModels,
  teamupsAccountStatus,
  teamupsChannelChats,
  teamupsChannelConnected,
  teamupsChannelImage,
  teamupsChannelInventory,
  teamupsChannelNote,
  teamupsChannelPref,
  teamupsChannelReply,
  teamupsChannelSetEnabled,
  teamupsChannelSetNodeEnabled,
  teamupsChannelSetNodeRelax,
  teamupsChannelSetTranscriptEnabled,
  teamupsChannelSince,
} from "./ipc";
import {
  deskChatKey,
  setDeskTranscriptConnected,
  setDeskTranscriptEnabled,
  syncDeskTranscripts,
} from "./chat/desk-transcripts";
import { collectChannelReplyImages } from "./chat/channel-images";
import {
  agentRows,
  applyPick,
  modelRows,
  phoneInventoryProviders,
  pickOf,
} from "./chat/phone-agents";
import { accountSupportsModelList, nativeAccountLabel } from "./chat/model-picker";
import { modelOptionLabel, modelsForProviderUrl, providerChipForUrl } from "./provider-models";
import {
  applyChannelAnswer,
  channelSessionForJob,
  channelSessionWaiting,
  choiceVerdict,
  pendingChoiceCount,
  takePendingChoices,
} from "./chat/channel-ask";
import {
  applyChannelSync,
  bindChannelSync,
  channelSyncSince,
} from "./chat/channel-sync";
import { bindPhoneChats, publishPhoneChats } from "./chat/phone-chats";
import {
  advanceChannelCursor,
  assistantForChannelTurn,
  channelDelta,
  channelProgressCue,
  channelTurnSteps,
  channelTurnTrace,
  settleChannelAnswer,
  channelConfirmAction,
  channelQueueLength,
  dropChannelJob,
  enqueueChannelJob,
  setChannelSessionIdle,
  takeNextChannelJob,
  unshiftChannelJob,
  type ChannelQueued,
} from "./chat/channel-lane";
import { channelSessionTitle, placeChannelSession } from "./chat/channel-route";
import { contextLimitForModel, estimateTokens, sessionContextText } from "./chat/context";
import { createChannelLedger } from "./chat/channel-ledger";
import { decidePhoneStop } from "./chat/channel-stop";
import { createEmptySession } from "./chat/store";
import { readAutoApproveDefault } from "./chat/confirm-pref";
import {
  defaultWorkspaceName,
  islandProjectLabel,
  projectDisplayLabel,
  sessionWorkspacePath,
} from "./chat/session-workspace";
import type { ChatSession } from "./chat/types";
import type { SendAskResult } from "./chat/send";
import { bindLayoutResize } from "./chat/layout-resize";
import { bindMoreMenu, closeMoreMenu } from "./chat/more-menu";
import { bindKnowledge } from "./chat/knowledge-page";
import { bindResourcesPage, syncSubagentNames } from "./chat/resources-page";
import { bindScheduleLazy, refreshProactiveSurfacesLazy } from "./chat/schedule-lazy";
import { bindAskPool } from "./chat/node-pool";
import { orderedProjectNames } from "./chat/project-order";
import { syncKnowledgeFolder } from "./chat/knowledge-sync";
import { sessionWorkspaceName } from "./chat/session-workspace";
import { readImageTextEnabled } from "./chat/image-text";
import { perfMark, startPerformanceProbe } from "./chat/perf-probe";
import { wireChatControllers } from "./chat-wire";

function transcriptOf(session: ReturnType<typeof activeSession>): { title: string; text: string } | null {
  const lines = session.messages
    .filter((message) => (message.role === "user" || message.role === "assistant") && message.content.trim())
    .map((message) => `## ${message.role === "user" ? "User" : "Assistant"}\n\n${message.content.trim()}`);
  if (!lines.length) return null;
  const title = session.title.trim() || "聊天";
  return { title, text: `# ${title}\n\n${lines.join("\n\n")}\n` };
}

/** Hand the site this computer's per-conversation archive cursors. */
function pushChannelSince(): void {
  perfMark("channel-since");
  void teamupsChannelSince(channelSyncSince(chatState.store?.sessions ?? [])).catch(() => {});
}

export function bootChat(): void {
  const win = window as Window & {
    __AD_ASK_APPLY_RUNTIME__?: (runtime: string) => void;
    __AD_ASK_BOOTED__?: boolean;
    __AD_DUMP?: () => Promise<string>;
  };
  if (win.__AD_ASK_BOOTED__) return;
  setFollowQueueInsertHandler(() => {
    void chatState.send.insertQueuedNow();
  });
  wireChatControllers();
  applyThemePreference(readThemePreference(), false);
  watchSystemTheme();
  void bootUiCustomization(() => applyI18n());
  // Count >50ms main-thread gaps instead of trusting feel; a bad minute is
  // echoed into the runtime debug log, and window.__AD_PERF.report() reads
  // the full ring in the console.
  void import("@tauri-apps/api/app")
    .then((app) => app.getVersion())
    .then((version) => {
      startPerformanceProbe({
        version,
        getRows: () => logEl.childElementCount,
        onReport: (line) => {
          void import("./ipc")
            .then((ipc) => ipc.adDebug(`perf: ${line}`))
            .catch(() => {});
        },
      });
    })
    .catch(() => {
      // 版本拿不到也照常启动探针，只是行里不带版本号。
      startPerformanceProbe({
        version: "?",
        getRows: () => logEl.childElementCount,
        onReport: (line) => {
          void import("./ipc")
            .then((ipc) => ipc.adDebug(`perf: ${line}`))
            .catch(() => {});
        },
      });
    });
  bindChatSettings(() => applyI18n(), () => prewarmOpenChat());
  bindAskPool();
  applyReadComfort();
  bindPhraseMenu();
  bindNarrowChat();
  bindWindowPresence();
  document.addEventListener("chat-composer-pref", () => {
    promptEl.placeholder = composerPlaceholder(false);
    applyI18n();
  });
  bindSidebarCollapse();
  bindLayoutResize();
  bindAccountBar();
  bindFeedbackLaunchers();
  bindMoreMenu();
  bindKnowledge({
    projects: () => (chatState.workspaceDoc ? orderedProjectNames(chatState.workspaceDoc) : []),
    projectLabel: (name) => projectDisplayLabel(name, chatState.workspaceDoc),
    currentProject: () => sessionWorkspaceName(activeSession(), chatState.workspaceDoc),
    currentAgent: () => selectedRuntime(),
    projectPath: (name) => chatState.workspaceDoc?.workspaces[name]?.path?.trim() || null,
    chatTranscript: () => transcriptOf(activeSession()),
    chats: () =>
      (chatState.store?.sessions ?? []).flatMap((session) => {
        const text = transcriptOf(session);
        return text ? [{ ...text, projectName: session.workspaceName?.trim() || null }] : [];
      }),
  });
  bindScheduleLazy({
    activeSession,
    sessions: () => chatState.store?.sessions ?? [],
    workspaceDoc: () => chatState.workspaceDoc,
    switchSession: (id) => chatState.sessions.switchSession(id),
    fillPrompt: (text) => {
      promptEl.value = text;
      autoResizePrompt();
      promptEl.focus();
      const end = promptEl.value.length;
      promptEl.setSelectionRange(end, end);
    },
    setStatus,
    liveTasks: () => chatState.liveTasks?.list() ?? [],
    onLiveTasksChange: (fn) => chatState.liveTasks?.subscribe(fn) ?? (() => {}),
    stopLiveTask: async (sessionId) => {
      await chatState.liveTasks?.stopTask(sessionId);
    },
    prewarmChat: (opts) => prewarmOpenChat(undefined, opts),
    defaultModelPick: () => {
      const runtime = selectedRuntime();
      const session = activeSession();
      const fallback =
        runtime === "doctor" ? chatState.modelPicker?.doctorOfficialFallback() ?? null : null;
      return {
        runtime,
        providerId: session.providerId?.trim() || fallback?.providerId || null,
        model: session.model?.trim() || fallback?.model || null,
      };
    },
    sendFollowUp: async (sessionId, text) => {
      const clean = text.trim();
      if (!clean) return false;
      const result = await chatState.send.sendAsk({
        lane: "channel",
        draft: {
          id: crypto.randomUUID(),
          sessionId,
          text: clean,
          attachments: [],
          mentions: [],
        },
      });
      return result === "started" || result === "queued";
    },
    dispatchOneShotTask: async ({ prompt, projectName, runtime, permission }) => {
      const store = chatState.store;
      if (!store) return null;
      const doc = chatState.workspaceDoc;
      const pinned =
        projectName && doc?.workspaces[projectName]
          ? projectName
          : defaultWorkspaceName(doc);
      const named = isAskRuntime(runtime) ? runtime : selectedRuntime();
      const session = createEmptySession(named, pinned);
      session.title = prompt.replace(/\s+/g, " ").trim().slice(0, 28) || t("chat.scheduleModeOnce");
      session.channelKey = `phone:task-${session.id.slice(0, 8)}`;
      store.sessions = [session, ...store.sessions];
      saveStore();
      renderSessionList();
      const result = await chatState.send.sendAsk({
        lane: "channel",
        draft: {
          id: crypto.randomUUID(),
          sessionId: session.id,
          text: prompt,
          attachments: [],
          mentions: [],
          ...(permission ? { proactivePermission: permission } : {}),
        },
      });
      return result === "started" || result === "queued" ? session.id : null;
    },
  });
  bindResourcesPage({
    projects: () => (chatState.workspaceDoc ? orderedProjectNames(chatState.workspaceDoc) : []),
    projectLabel: (name) => projectDisplayLabel(name, chatState.workspaceDoc),
    currentProject: () => sessionWorkspaceName(activeSession(), chatState.workspaceDoc),
    currentAgent: () => selectedRuntime(),
    askResources,
    reload: () => loadAskResources(),
    openManage: () => {
      void toggleResourcesWindow();
    },
    closeSidePanel: () => askResources.setResourcesOpen(false),
  });
  win.__AD_ASK_APPLY_RUNTIME__ = (runtime) => {
    if (isAskRuntime(runtime)) {
      ensureRuntimeSession(runtime);
    }
  };
  // Paint sessions + transcript first so a hung secondary init never looks like “no history”.
  try {
    renderSessionList();
    renderActiveMessages();
    chatState.sessions.restoreComposerDraft();
  } catch (error) {
    console.error("Ask: early paint failed", error);
  }
  // The cursors on disk have to reach the hello, whatever the merge brings.
  pushChannelSince();
  void hydrateDurableChatStore()
    .then(() => pushChannelSince())
    .catch(() => {});
  try {
    applyI18n();
  } catch (error) {
    console.error("Ask: applyI18n failed", error);
  }
  readImageEl.checked = readImageTextEnabled();
  try {
    readInitialRuntime();
  } catch (error) {
    console.error("Ask: runtime session setup failed", error);
  }
  try {
    applyI18n();
  } catch (error) {
    console.error("Ask: applyI18n failed", error);
  }
  renderActiveMessages();
  offerBackupRestoreIfNeeded();
  // Beginners with no external CLI installed should land directly on the built-in
  // doctor assistant instead of hitting a "missing runtime" error on their first message.
  void listInstalledAskAgents()
    .then((listed) => {
      const session = activeSession();
      if (session.messages.length > 0 || session.runtime === "doctor") return;
      const installed = new Set(listed.map((item) => item.id));
      if (!installed.has(session.runtime)) {
        setCurrentRuntime("doctor", { syncSession: true });
        renderActiveMessages();
      }
    })
    .catch(() => {});
  win.__AD_ASK_BOOTED__ = true;
  try {
    sessionStorage.removeItem("ad-ask-reload");
  } catch {
    /* ignore */
  }
  try {
    bootChatTail();
  } catch (error) {
    // A late failure must not take the transcript or the phone lane down.
    console.error("Ask: late boot failed", error);
  }
}

/**
 * Everything after the first paint: the phone lane, the island link and the
 * rest of the wiring. It runs inside a try so a late failure can never take
 * the transcript down with it, and never leaves the phone lane half wired.
 */
function bootChatTail(): void {
  // Bind this before the rest of the tail. A missing node later in boot used
  // to abort the function, and the chat then never heard a tile click.
  void listen(ASK_RUNTIME_QUERY_EVENT, () => {
    publishActiveRuntime();
  });
  void listen("ad-quit-while-running", () => {
    void showQuitPromptIfNeeded();
  });
  void showQuitPromptIfNeeded();
  if (typeof Notification !== "undefined" && Notification.permission === "default") {
    void Notification.requestPermission();
  }
  document.addEventListener("chat-settings-sync", () => {
    chatState.sessions?.paintArchivedSettings();
  });
  void listen<{ runtime?: string }>(ASK_SELECT_RUNTIME_EVENT, (event) => {
    const runtime = event.payload?.runtime;
    if (isAskRuntime(runtime)) {
      ensureRuntimeSession(runtime);
    }
  });
  void listen<{ runtime?: string }>("ask-window-focus", (event) => {
    const runtime = event.payload?.runtime;
    if (isAskRuntime(runtime)) {
      ensureRuntimeSession(runtime);
    }
    void (async () => {
      await refreshWiredProvider();
      await loadAskResources();
      applyVerifyDraftIfAny();
    })();
    promptEl.focus();
  });

  window.addEventListener("beforeunload", () => {
    const anchor = captureReadingAnchor(logEl);
    if (anchor) saveReadingAnchor(chatState.store.activeId, anchor);
    flushStorePersist();
  });
  installChatFileActions(
    (text, tone) => setStatus(text, tone),
    () => fileLinkRoot(),
  );
  void setupFileDrop();
  // Defer non-critical background resource & knowledge scans until after first paint
  // so the composer and session list become interactive immediately.
  window.setTimeout(() => {
    void (async () => {
      await loadAskResources();
      syncKnowledgeFolder(null);
      const projectName = sessionWorkspaceName(activeSession(), chatState.workspaceDoc);
      void syncSubagentNames(projectName ?? "");
      const projectPath = projectName ? chatState.workspaceDoc?.workspaces[projectName]?.path?.trim() : "";
      if (projectPath) syncKnowledgeFolder(projectPath);
      syncSessionWorkspaceUi();
      renderSessionList();
      applyVerifyDraftIfAny();
    })();
  }, 0);

  // Focus precedes every click, so a synchronous rebuild here delays the
  // switch the user asked for. The debounced render repaints the same rows
  // right after the interaction; background updates already repaint on
  // their own 400ms cadence while runs are live.
  window.addEventListener("focus", () => {
    scheduleSessionListRender(150);
    syncSessionWorkspaceUi();
  });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      scheduleSessionListRender(150);
      syncSessionWorkspaceUi();
    }
  });

  actionEl.addEventListener("click", () => {
    if (isViewingRunningSession()) void cancelAsk();
    else void sendAsk();
  });
  attachEl.addEventListener("click", () => void pickAttachments());
  screenshotEl.addEventListener("click", () => void captureScreen());
  newWorkspaceEl.addEventListener("click", () => addProjectFromAsk());
  window.addEventListener("keydown", (event) => {
    if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
    if (event.key.toLowerCase() !== "o" || event.repeat) return;
    if (newWorkspaceEl.hidden || newWorkspaceEl.disabled) return;
    if (document.querySelector("#chat-shell")?.classList.contains("is-settings")) return;
    event.preventDefault();
    closeSearch();
    addProjectFromAsk();
  });
  resourcesRefreshEl.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    void loadAskResources();
  });
  resourcesTabsEl?.addEventListener("click", (event) => {
    const target = event.target as HTMLElement | null;
    const tab = target?.closest<HTMLButtonElement>("[data-res-tab]");
    if (!tab?.dataset.resTab) return;
    const next = tab.dataset.resTab;
    if (next === "all" || next === "skills" || next === "mcp") {
      askResources.setResourcesTab(next);
    }
  });
  resourcesSearchEl?.addEventListener("input", () => {
    askResources.setResourcesQuery(resourcesSearchEl?.value ?? "");
  });
  openResourcesEl.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    void toggleResourcesWindow();
  });
  workspaceAddEl.addEventListener("click", () => addProjectFromAsk());
  workspaceActivateEl.addEventListener("click", () => void activateSelectedWorkspace());
  workspaceSelectEl.addEventListener("change", () => {
    const name = workspaceSelectEl.value.trim();
    if (!name) {
      syncWorkspaceActivateButton();
      return;
    }
    assignActiveSessionWorkspace(name);
    syncWorkspaceActivateButton();
  });
  workspaceHintEl.addEventListener("dblclick", () => void toggleMainWindow());
  elevatedEl.addEventListener("change", () => {
    setActiveSessionAutoApprove(elevatedEl.checked);
  });
  document.querySelector("#chat-pick-skill")?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    closeMoreMenu();
    closePhraseMenu();
    closeContextPopover();
    if (mentionMenu.isSlashMenuOpen()) {
      mentionMenu.closeSkillPicker();
      return;
    }
    mentionMenu.openSkillPicker();
  });
  promptEl.addEventListener("paste", (event) => {
    void chatState.attachments?.pasteClipboardImages(event);
  });
  promptEl.addEventListener("input", () => {
    autoResizePrompt();
    // Menu and meter rewrite the DOM. Doing that while the input method is
    // still painting marked text makes those characters jump or disappear.
    if (promptEl.dataset.composing === "1") return;
    mentionMenu.renderMentionMenu();
    updateContextMeter();
    chatState.sessions.saveComposerDraft();
    if (statusEl?.classList.contains("is-error")) setStatus("");
  });
  statusEl?.querySelector(".chat-status-dismiss")?.addEventListener("click", () => {
    setStatus("");
  });
  contextMeterEl?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    closeMoreMenu();
    closePhraseMenu();
    toggleContextPopover();
  });
  contextCompactEl?.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    compactActiveSession();
  });
  promptEl.addEventListener("keydown", (event) => {
    if (!mentionMenuEl.hidden) {
      const options = mentionMenu.filteredMentionOptions();
      const slashOpen = mentionMenu.isSlashMenuOpen();

      if (slashOpen && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        event.preventDefault();
        mentionMenu.cycleSlashTab(event.key === "ArrowRight" ? 1 : -1);
        return;
      }
      if (slashOpen && event.key === "Tab") {
        event.preventDefault();
        mentionMenu.cycleSlashTab(event.shiftKey ? -1 : 1);
        return;
      }
      if (event.key === "ArrowDown" && options.length > 0) {
        event.preventDefault();
        mentionMenu.mentionMenuIndex = (mentionMenu.mentionMenuIndex + 1) % options.length;
        mentionMenu.renderMentionMenu();
        return;
      }
      if (event.key === "ArrowUp" && options.length > 0) {
        event.preventDefault();
        mentionMenu.mentionMenuIndex =
          (mentionMenu.mentionMenuIndex - 1 + options.length) % options.length;
        mentionMenu.renderMentionMenu();
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        mentionMenu.hideMentionMenu();
        return;
      }
      if (event.key === "Enter" && !event.shiftKey && options[mentionMenu.mentionMenuIndex]) {
        event.preventDefault();
        mentionMenu.applyMentionOption(options[mentionMenu.mentionMenuIndex]);
        return;
      }
      if (!slashOpen && event.key === "Tab" && options[mentionMenu.mentionMenuIndex]) {
        event.preventDefault();
        mentionMenu.applyMentionOption(options[mentionMenu.mentionMenuIndex]);
        return;
      }
    }
    if (event.key !== "Enter") return;
    // IME candidate confirm (Chinese etc.): Enter commits the composition, not send.
    if (
      !shouldSendOnEnter({
        key: event.key,
        shiftKey: event.shiftKey,
        metaKey: event.metaKey,
        ctrlKey: event.ctrlKey,
        altKey: event.altKey,
        isComposing: event.isComposing,
        keyCode: event.keyCode,
        composing: promptEl.dataset.composing === "1",
      })
    ) {
      return;
    }
    event.preventDefault();
    void sendAsk();
  });
  promptEl.addEventListener("focus", () => {
    closeContextPopover();
  });
  promptEl.addEventListener("compositionstart", () => {
    promptEl.dataset.composing = "1";
  });
  promptEl.addEventListener("compositionend", () => {
    // Defer clear so the Enter that ends composition doesn't also send.
    window.setTimeout(() => {
      promptEl.dataset.composing = "0";
      autoResizePrompt();
      mentionMenu.renderMentionMenu();
      updateContextMeter();
    }, 0);
  });
  document.addEventListener("click", (event) => {
    if (!(event.target instanceof Node)) return;
    if (promptEl.contains(event.target)) {
      closeContextPopover();
      return;
    }
    if (mentionMenuEl.contains(event.target)) return;
    mentionMenu.hideMentionMenu();
    if (!modelBtnEl.contains(event.target) && !modelMenuEl.contains(event.target)) {
      closeModelMenu();
    }
    const wrap = contextMeterEl?.closest(".chat-context-wrap");
    const inMeter = Boolean(wrap?.contains(event.target));
    const inPopover = Boolean(contextPopoverEl?.contains(event.target));
    if (!inMeter && !inPopover) {
      closeContextPopover();
    }
  });

  modelBtnEl.addEventListener("click", (event) => {
    event.stopPropagation();
    closeContextPopover();
    if (chatState.modelMenuOpen) {
      closeModelMenu();
      return;
    }
    openModelMenu();
  });

  window.addEventListener("resize", () => {
    if (chatState.modelMenuOpen) positionModelMenu();
    if (contextPopoverEl && !contextPopoverEl.hidden) positionContextPopover();
  });

  void listen<{ failover?: boolean }>("personal-provider-changed", (event) => {
    // Refresh first: releasing pins needs the newly active provider's id.
    void refreshWiredProvider().then(() => releasePinnedProviderModels());
    // A failover already moved this turn. The mid-turn warning is for a click
    // on another provider while a reply is still on the old one.
    if (runningCount() > 0 && !event.payload?.failover) {
      setStatus(t("chat.providerChangedMidTurn"), "warn");
    }
  });

  void listen("workspace-changed", () => {
    void loadAskResources();
  });

  bindLocaleSync(() => {
    applyI18n();
    document.querySelectorAll<HTMLButtonElement>("[data-settings-locale]").forEach((button) => {
      const on = button.dataset.settingsLocale === getLocale();
      button.classList.toggle("is-on", on);
      button.setAttribute("aria-selected", on ? "true" : "false");
    });
    refreshConfirmCopy();
    paintChannel();
    if (chatState.store?.sessions) syncQuestionRail(activeSession().messages, logEl);
  });

  void ensureListener();
  // A reload (or a recovered window) must not drop a turn that is still running.
  void chatState.send.adoptLiveRuns();
  void refreshWiredProvider();
  autoResizePrompt();
  promptEl.focus();
  void listen<string>("island-open-session", (event) => {
    const id = event.payload;
    if (!id || !chatState.sessions?.openSessionFromIsland) return;
    chatState.sessions.openSessionFromIsland(id);
  });
  let channelOn = false;
  let channelEnabled = true;
  let channelSignedIn = false;
  let transcriptEnabled = false;
  let nodeEnabled = false;
  let nodeRelax = false;
  const channelSwitch = () => document.querySelector<HTMLInputElement>("#chat-settings-channel-switch");
  const nodeSwitch = () => document.querySelector<HTMLInputElement>("#chat-settings-node-switch");
  const nodeRelaxSwitch = () =>
    document.querySelector<HTMLInputElement>("#chat-settings-node-relax-switch");
  const transcriptSwitch = () =>
    document.querySelector<HTMLInputElement>("#chat-settings-transcript-switch");
  const paintTranscript = () => {
    const input = transcriptSwitch();
    if (input) {
      input.checked = transcriptEnabled;
      input.disabled = !channelEnabled || !channelSignedIn;
      input.setAttribute("aria-checked", transcriptEnabled ? "true" : "false");
      input.setAttribute("aria-label", t("chat.settingsTranscriptSwitch"));
    }
    const el = document.querySelector<HTMLElement>("#chat-settings-transcript");
    if (!el) return;
    const live = channelSignedIn && channelEnabled && transcriptEnabled;
    el.classList.toggle("is-on", live);
    if (!channelSignedIn) el.textContent = t("chat.settingsChannelSignedOut");
    else if (!channelEnabled) el.textContent = t("chat.settingsChannelClosed");
    else el.textContent = transcriptEnabled
      ? t("chat.settingsTranscriptOn")
      : t("chat.settingsTranscriptOff");
  };
  const paintNode = () => {
    const canMount = channelEnabled && channelSignedIn;
    const input = nodeSwitch();
    if (input) {
      input.checked = nodeEnabled && canMount;
      input.disabled = !canMount;
      input.setAttribute("aria-checked", nodeEnabled && canMount ? "true" : "false");
      input.setAttribute("aria-label", t("chat.settingsNodeSwitch"));
    }
    const el = document.querySelector<HTMLElement>("#chat-settings-node");
    if (el) {
      if (!channelSignedIn) el.textContent = t("chat.settingsChannelSignedOut");
      else if (!channelEnabled) el.textContent = t("chat.settingsNodeNeedChannel");
      else el.textContent = nodeEnabled ? t("chat.settingsNodeOn") : t("chat.settingsNodeOff");
    }
    const relax = nodeRelaxSwitch();
    if (relax) {
      relax.checked = nodeRelax;
      relax.disabled = !nodeEnabled || !canMount;
      relax.setAttribute("aria-checked", nodeRelax ? "true" : "false");
      relax.setAttribute("aria-label", t("chat.settingsNodeRelaxSwitch"));
    }
    const relaxEl = document.querySelector<HTMLElement>("#chat-settings-node-relax");
    if (relaxEl) {
      relaxEl.textContent = nodeRelax ? t("chat.settingsNodeRelaxOn") : t("chat.settingsNodeRelaxOff");
    }
  };
  const paintChannel = () => {
    const el = document.querySelector<HTMLElement>("#chat-settings-channel");
    const input = channelSwitch();
    if (input) {
      input.checked = channelEnabled;
      input.setAttribute("aria-checked", channelEnabled ? "true" : "false");
      input.setAttribute("aria-label", t("chat.settingsChannelSwitch"));
    }
    if (!el) return;
    const live = channelEnabled && channelSignedIn && channelOn;
    el.classList.toggle("is-on", live);
    document.querySelector("#chat-phone-open")?.classList.toggle("is-live", live);
    if (!channelEnabled) el.textContent = t("chat.settingsChannelClosed");
    else if (!channelSignedIn) el.textContent = t("chat.settingsChannelSignedOut");
    else el.textContent = channelOn ? t("chat.settingsChannelOn") : t("chat.settingsChannelOff");
    paintTranscript();
    paintNode();
  };
  let channelClientId = "";
  const loadChannelPref = () => {
    void teamupsChannelPref()
      .then((pref) => {
        channelEnabled = pref.enabled;
        channelSignedIn = pref.signed_in;
        channelClientId = pref.client_id?.trim() ?? "";
        transcriptEnabled = pref.transcript_enabled === true;
        nodeEnabled = pref.node_enabled === true;
        nodeRelax = pref.node_relax === true;
        setDeskTranscriptEnabled(transcriptEnabled);
        paintChannel();
      })
      .catch(() => paintChannel());
  };
  channelSwitch()?.addEventListener("change", () => {
    const input = channelSwitch();
    if (!input) return;
    const on = input.checked;
    channelEnabled = on;
    paintChannel();
    void teamupsChannelSetEnabled(on).catch(() => {
      channelEnabled = !on;
      paintChannel();
    });
    if (!on) nodeEnabled = false;
    paintNode();
  });
  nodeSwitch()?.addEventListener("change", () => {
    const input = nodeSwitch();
    if (!input) return;
    const on = input.checked;
    nodeEnabled = on;
    paintNode();
    void teamupsChannelSetNodeEnabled(on)
      .then(() => loadChannelPref())
      .catch(() => {
        nodeEnabled = !on;
        paintNode();
      });
  });
  nodeRelaxSwitch()?.addEventListener("change", () => {
    const input = nodeRelaxSwitch();
    if (!input) return;
    const on = input.checked;
    nodeRelax = on;
    paintNode();
    void teamupsChannelSetNodeRelax(on).catch(() => {
      nodeRelax = !on;
      paintNode();
    });
  });
  transcriptSwitch()?.addEventListener("change", () => {
    const input = transcriptSwitch();
    if (!input) return;
    const on = input.checked;
    transcriptEnabled = on;
    setDeskTranscriptEnabled(on);
    paintTranscript();
    // 开与关都重发快照：开关状态随 chats 帧上报，手机上的提示要即时跟上。
    publishPhoneChats();
    void teamupsChannelSetTranscriptEnabled(on).catch(() => {
      transcriptEnabled = !on;
      setDeskTranscriptEnabled(transcriptEnabled);
      paintTranscript();
    });
  });
  const phoneFolder = (session: (typeof chatState.store.sessions)[number]): string => {
    const doc = chatState.workspaceDoc;
    const path = sessionWorkspacePath(session, doc);
    if (path) {
      const parts = path.split(/[/\\]/).filter(Boolean);
      return parts.slice(-2).join("/").slice(0, 80);
    }
    const name = sessionWorkspaceName(session, doc);
    return name ? projectDisplayLabel(name, doc).slice(0, 40) : "";
  };
  bindPhoneChats(() => {
    const sessions = chatState.store?.sessions ?? [];
    const chats: {
      chat: string;
      title: string;
      state: "running" | "waiting" | "done" | "failed";
      updatedAt: number;
      folder?: string;
    }[] = [];
    for (const session of sessions) {
      const key = session.channelKey?.trim() ?? "";
      // 手机发起的会话用它的 phone: key；纯本地的会话冠以 desk: 上报，
      // 手机列表才看得到这台电脑上都聊了什么（内容是否上传由同步开关另管）。
      const chat = key.startsWith("phone:")
        ? key
        : key
          ? ""
          : deskChatKey(session.id);
      if (!chat) continue;
      const state = channelSessionWaiting(session.id)
        ? "waiting"
        : isChatRunning(session.id)
          ? "running"
          : session.interrupted
            ? "failed"
            : "done";
      const folder = phoneFolder(session);
      chats.push({
        chat,
        title: (session.title || "新会话").slice(0, 40),
        state,
        updatedAt: session.updatedAt || 0,
        ...(folder ? { folder } : {}),
      });
    }
    const doc = chatState.workspaceDoc;
    const projects = doc
      ? orderedProjectNames(doc)
          .slice(0, 40)
          .map((name) => ({
            name: name.slice(0, 80),
            label: projectDisplayLabel(name, doc).slice(0, 40),
          }))
      : [];
    pushChannelSince();
    syncDeskTranscripts(sessions);
    void teamupsChannelChats(chats.slice(0, 30), projects).catch(() => {});
  });
  void listen<boolean>("teamups-channel-status", (event) => {
    channelOn = event.payload === true;
    setDeskTranscriptConnected(channelOn);
    paintChannel();
    if (channelOn) publishPhoneChats();
  });
  void listen("teamups-account-changed", () => {
    loadChannelPref();
  });
  void teamupsChannelConnected()
    .then((on) => {
      channelOn = on;
      setDeskTranscriptConnected(on);
      paintChannel();
      if (on) publishPhoneChats();
    })
    .catch(() => paintChannel());
  loadChannelPref();
  const channelLedger = createChannelLedger(
    (() => {
      try {
        return window.localStorage;
      } catch {
        return null;
      }
    })(),
  );

  let channelAppliedTimer: ReturnType<typeof setTimeout> | null = null;
  const channelAppliedIds = new Set<string>();
  function coalesceChannelApplied(session: ChatSession): void {
    channelAppliedIds.add(session.id);
    if (channelAppliedTimer) return;
    channelAppliedTimer = setTimeout(() => {
      channelAppliedTimer = null;
      const activeChanged = Boolean(chatState.store?.activeId && channelAppliedIds.has(chatState.store.activeId));
      channelAppliedIds.clear();
      saveStore();
      renderSessionList();
      publishPhoneChats();
      if (activeChanged) renderActiveMessages();
    }, 400);
  }

  function phoneChatKey(sessionId: string): string {
    return chatState.store?.sessions.find((item) => item.id === sessionId)?.channelKey?.trim() || "";
  }
  function finishChannel(
    id: string,
    text: string,
    ok: boolean,
    chat = "",
    trace?: Parameters<typeof teamupsChannelReply>[4],
    images?: ChannelReplyImage[],
  ): void {
    channelLedger.finish(id, text, ok);
    void teamupsChannelReply(id, text, ok, true, trace, chat, images).catch(() => {});
    publishPhoneChats();
  }
  const phoneStops = new Set<string>();
  async function stopAsked(id: string): Promise<void> {
    const jobId = id.trim();
    // The phone repeats stop while the screen stays quiet. One request is enough.
    if (!jobId) return;
    let sessionId = channelSessionForJob(jobId);
    if (!sessionId) {
      const running = [...liveRuns()].map((run) => run.chatSessionId);
      if (running.length === 1) sessionId = running[0];
    }
    const activeId = chatState.store?.activeId ?? "";
    const decision = decidePhoneStop({
      asked: phoneStops.has(jobId),
      seen: channelLedger.seen(jobId),
      running: sessionId ? isChatRunning(sessionId) : false,
      active: sessionId !== null && sessionId === activeId,
    });
    if (decision.action === "ignore") return;
    phoneStops.add(jobId);
    dropChannelJob(jobId);
    if (decision.action === "cancel") {
      if (!sessionId) return;
      teamupsChannelNote(jobId, `stop in ${sessionId}`);
      try {
        if (activeId === sessionId) await cancelAsk();
        else await cancelPromptSession(sessionId);
      } catch {
        finishChannel(jobId, t("chat.cancelFailed"), false, phoneChatKey(sessionId));
      }
      return;
    }
    // Nothing runs for this sentence here. The site may still hold the job
    // open because its finishing reply was lost — answer from the ledger if it
    // has one. Claiming a stop would bury the real result of a turn that turns
    // out to be alive after all.
    const chat = sessionId ? phoneChatKey(sessionId) : "";
    if (decision.action === "replay") {
      teamupsChannelNote(jobId, "stop asked, answer from ledger");
      void teamupsChannelReply(
        jobId,
        decision.reply || t("chat.channelDone"),
        decision.ok,
        true,
        undefined,
        chat,
      ).catch(() => {});
      return;
    }
    teamupsChannelNote(jobId, "stop asked, nothing running here");
    void teamupsChannelReply(
      jobId,
      t("chat.channelStopMissed"),
      false,
      false,
      undefined,
      chat,
    ).catch(() => {});
  }
  void listen<{ id?: string }>("teamups-channel-stop", (event) => {
    const id = event.payload?.id?.trim() ?? "";
    if (id) void stopAsked(id);
  });
  // The phone changed how one chat confirms tool calls. A chat that already
  // exists follows at once; a chat created by a later job picks it up from
  // the job frame (runChannelJob). `on` missing means "follow the computer's
  // setting": the per-chat override goes back to the personal default.
  void listen<{ chat?: string; on?: boolean | null }>("teamups-channel-auto-allow", (event) => {
    const chat = event.payload?.chat?.trim() ?? "";
    const on = event.payload?.on;
    const store = chatState.store;
    if (!chat || !store) return;
    const session = store.sessions.find((item) => item.channelKey === chat);
    if (!session) return;
    const next = on === true || on === false ? on : readAutoApproveDefault();
    if (session.autoApprove === next) return;
    session.autoApprove = next;
    saveStore();
    renderSessionList();
    if (activeSession()?.id === session.id) setActiveSessionAutoApprove(next);
  });
  // The phone opened its agent / model sheet: name what this computer can run.
  let inventoryBusy = false;
  async function publishPhoneInventory(): Promise<void> {
    if (inventoryBusy) return;
    inventoryBusy = true;
    const publish = async (): Promise<void> => {
      const [installed, doc, initialAccounts, officialAccount] = await Promise.all([
        listInstalledAskAgents().catch(() => []),
        listPersonalProviders().catch(() => null),
        nativeAccountStatus(false).catch(() => null),
        teamupsAccountStatus().catch(() => null),
      ]);
      let nativeRows = initialAccounts?.rows ?? [];
      const missingAccountModels = nativeRows.filter(
        (row) =>
          row.logged_in &&
          accountSupportsModelList(row.runtime_id) &&
          (row.models ?? []).length === 0,
      );
      if (missingAccountModels.length > 0) {
        await Promise.all(
          missingAccountModels.map((row) =>
            refreshSubscriptionModels(row.runtime_id).catch(() => []),
          ),
        );
        const refreshed = await nativeAccountStatus(false).catch(() => null);
        if (refreshed) nativeRows = refreshed.rows;
      }

      const agents = agentRows(installed);
      const installedIds = new Set(agents.map((item) => item.id));
      const quota = officialQuotaState(officialAccount);
      const officialRow = (doc?.providers ?? []).find((p) => p.id === OFFICIAL_PROVIDER_ID);
      const hasOfficialRow = Boolean(officialRow);
      const providers = phoneInventoryProviders({
        installedIds,
        personalProviders: doc?.providers ?? [],
        nativeRows,
        official: {
          signedIn: officialAccount ? quota.signedIn : hasOfficialRow,
          giftLeft: quota.free?.left ?? 0,
          paidOrTrialReady: officialAccount?.official
            ? officialLineUsable(officialAccount)
            : officialAccount
              ? quota.signedIn && hasOfficialRow
              : hasOfficialRow,
          model: officialRow?.model,
          officialLabel: t("chat.modelOfficialGroup"),
        },
        officialProviderId: OFFICIAL_PROVIDER_ID,
        officialGiftModel: OFFICIAL_GIFT_MODEL,
        modelsForUrl: (url, currentModel) => modelsForProviderUrl(url, currentModel),
        chipForUrl: (url, fallbackName) => providerChipForUrl(url, fallbackName),
        accountLabel: (runtimeId) => nativeAccountLabel(runtimeId),
      });
      const current = pickOf(activeSession());
      await teamupsChannelInventory({
        agents,
        models: modelRows(
          providers,
          (id) => (id === OFFICIAL_GIFT_MODEL ? t("chat.officialGiftOption") : modelOptionLabel(id)),
          "",
          60,
        ),
        current,
      });
    };
    try {
      // 一次检测挂起不能永远锁死清单发布：超时放行，迟到的清单照常送达。
      await Promise.race([
        publish(),
        new Promise((_, reject) =>
          window.setTimeout(() => reject(new Error("inventory publish timeout")), 20000),
        ),
      ]);
    } catch (error) {
      console.warn("channel: agent list not sent", error);
    } finally {
      inventoryBusy = false;
    }
  }
  void listen("teamups-channel-choices", () => {
    void publishPhoneInventory();
  });
  void listen("personal-provider-changed", () => {
    if (channelOn) void publishPhoneInventory();
  });
  void listen("teamups-account-changed", () => {
    if (channelOn) void publishPhoneInventory();
  });
  setChannelSessionIdle((sessionId) => {
    const next = takeNextChannelJob(sessionId);
    if (!next) return;
    void runChannelTurn(next);
  });
  bindChannelSync({
    store: () => chatState.store,
    createSession: () => createEmptySession(selectedRuntime()),
    ownClientId: () => channelClientId,
    // A live phone run fires replays continuously; without coalescing, each
    // one paid a full save + session-list render + chat re-render per event
    // and buried the main thread (the freeze on the 16G M1). One pass per
    // 400ms keeps the UI current at a fraction of the cost.
    applied: coalesceChannelApplied,
  });
  void listen<unknown>("teamups-channel-sync", (event) => {
    applyChannelSync(event.payload);
  });
  void listen<{
    id?: string;
    text?: string;
    chat?: string;
    project?: string;
    runtime?: string;
    model?: string;
    provider?: string;
    autoAllow?: boolean | null;
    files?: { name?: string; path?: string; kind?: string }[];
  }>("teamups-channel-job", (event) => {
    const id = event.payload?.id?.trim() ?? "";
    const files = (event.payload?.files ?? []).flatMap((file) => {
      const path = file.path?.trim() ?? "";
      const name = file.name?.trim() || path.split(/[/\\]/).pop() || "";
      if (!path || !name) return [];
      return [{ name, path, kind: file.kind === "image" ? ("image" as const) : ("file" as const) }];
    });
    const text = event.payload?.text?.trim() || (files.length ? "看看这个。" : "");
    const chat = event.payload?.chat?.trim() ?? "";
    const project = event.payload?.project?.trim() ?? "";
    const runtime = event.payload?.runtime?.trim() ?? "";
    const model = event.payload?.model?.trim() ?? "";
    const provider = event.payload?.provider?.trim() ?? "";
    const autoAllow = event.payload?.autoAllow;
    void runChannelJob(
      id,
      text,
      chat,
      files,
      project,
      runtime,
      model,
      provider,
      autoAllow === true || autoAllow === false ? autoAllow : undefined,
    );
  });
  function pinChannelWorkspace(sessionId: string, project: string): void {
    const name = project.trim();
    const doc = chatState.workspaceDoc;
    if (!name || !doc?.workspaces[name]) return;
    const session = chatState.store?.sessions.find((item) => item.id === sessionId);
    if (!session || session.workspaceName === name || isChatRunning(sessionId)) return;
    session.workspaceName = name;
    session.runtimeThreadId = null;
    session.updatedAt = Date.now();
    saveStore();
    renderSessionList();
    publishPhoneChats();
  }
  function sessionForChannel(chat: string, text: string, project = "", runtime = ""): string {
    const store = chatState.store;
    const doc = chatState.workspaceDoc;
    const binding = isScheduleChannel(chat) ? getScheduleBindingForChat(chat) : null;
    const effectiveProject = project.trim() || binding?.projectName || "";
    const effectiveRuntime = runtime.trim() || binding?.runtime || "";
    const pinned =
      effectiveProject && doc?.workspaces[effectiveProject]
        ? effectiveProject
        : defaultWorkspaceName(doc);
    const named = isAskRuntime(effectiveRuntime) ? effectiveRuntime : "";
    const placed = placeChannelSession(store.sessions, chat, () => {
      const session = createEmptySession(named || selectedRuntime(), pinned);
      session.title = channelSessionTitle(text);
      return session;
    });
    if (!placed.created && !isChatRunning(placed.session.id)) {
      let changed = false;
      if (named && placed.session.runtime !== named) {
        placed.session.runtime = named;
        placed.session.runtimeThreadId = null;
        changed = true;
      }
      if (effectiveProject && doc?.workspaces[effectiveProject] && placed.session.workspaceName !== effectiveProject) {
        placed.session.workspaceName = effectiveProject;
        placed.session.runtimeThreadId = null;
        changed = true;
      }
      if (changed) {
        placed.session.updatedAt = Date.now();
        saveStore();
      }
    }
    if (placed.created) {
      store.sessions = placed.sessions;
      saveStore();
      renderSessionList();
    }
    return placed.session.id;
  }
  function tellChannelQueued(job: ChannelQueued): void {
    if (job.noticed) return;
    job.noticed = true;
    teamupsChannelNote(job.id, `queued in ${job.sessionId}`);
    if (chatState.store.activeId === job.sessionId) {
      setStatus(t("chat.channelQueued"), "muted");
    }
    void teamupsChannelReply(job.id, t("chat.channelQueued"), true, false, undefined, job.chat).catch(() => {});
  }
  async function runChannelTurn(job: ChannelQueued): Promise<void> {
    const binding = isScheduleChannel(job.chat) ? getScheduleBindingForChat(job.chat) : null;
    const pinnedProject = job.project || binding?.projectName || "";
    if (pinnedProject) pinChannelWorkspace(job.sessionId, pinnedProject);
    if (phoneStops.has(job.id)) {
      finishChannel(job.id, t("chat.channelStopped"), true, job.chat);
      return;
    }
    const targetSession = chatState.store.sessions.find((item) => item.id === job.sessionId);
    const targetWorkspace = targetSession ? resolveSendWorkspace(targetSession) : null;
    const projectPath = targetWorkspace?.cwd?.trim() || null;
    const projectName = targetSession?.workspaceName?.trim() || job.project?.trim() || null;
    const proactiveSpec = isScheduleChannel(job.chat)
      ? inferTaskSpecFromScheduleJob({
          chat: job.chat,
          prompt: job.text,
          projectName,
          runtime: targetSession?.runtime ?? (job.runtime || null),
        })
      : null;

    let turnPrompt = job.text;
    let proactiveRecentHeadlines: string[] = [];
    if (proactiveSpec) {
      const prepared = await prepareProactiveTurn({
        spec: proactiveSpec,
        projectPath,
      });
      if (prepared.skip) {
        teamupsChannelNote(job.id, `proactive gate skipped (${prepared.reason})`);
        finishChannel(job.id, "", true, job.chat);
        return;
      }
      turnPrompt = prepared.prompt;
      proactiveRecentHeadlines = prepared.recentHeadlines;
    }

    teamupsChannelNote(job.id, `start in ${job.sessionId}`);
    void teamupsChannelReply(job.id, t("chat.channelStarted"), true, false, undefined, job.chat).catch(() => {});
    const started = Date.now();
    const replyText = () => {
      const session = chatState.store.sessions.find((item) => item.id === job.sessionId);
      return assistantForChannelTurn(session?.messages ?? [], started, turnPrompt);
    };
    let cursor = {
      text: "",
      thinking: "",
      tools: [] as ReturnType<typeof channelTurnTrace>["tools"],
      files: [] as ReturnType<typeof channelTurnTrace>["files"],
      steps: [] as ReturnType<typeof channelTurnSteps>,
    };
    let spoken = "";
    const pump = window.setInterval(() => {
      const session = chatState.store.sessions.find((item) => item.id === job.sessionId);
      const messages = session?.messages ?? [];
      const text = assistantForChannelTurn(messages, started, turnPrompt);
      const trace = channelTurnTrace(messages, started, turnPrompt);
      const steps = channelTurnSteps(messages, started, turnPrompt);
      const delta = channelDelta(cursor, {
        text,
        thinking: trace.thinking,
        tools: trace.tools,
        files: trace.files,
        steps,
      });
      if (!delta) return;
      cursor = advanceChannelCursor(cursor, delta);
      const cue = channelProgressCue(delta);
      const line = !cue
        ? ""
        : cue.kind === "tool"
          ? t("chat.channelWorking", { name: cue.name })
          : cue.kind === "reply"
            ? t("chat.channelWriting")
            : t("chat.channelThinking");
      const say = line && line !== spoken ? line : "";
      if (say) spoken = line;
      void teamupsChannelReply(job.id, say, true, false, delta, job.chat).catch(() => {});
    }, 400);
    let result: SendAskResult = "empty";
    channelLedger.start(job.id);
    try {
      result = await chatState.send.sendAsk({
        lane: "channel",
        draft: {
          id: crypto.randomUUID(),
          sessionId: job.sessionId,
          text: turnPrompt,
          attachments: (job.files ?? []).map((file) => ({
            id: crypto.randomUUID(),
            path: file.path,
            name: file.name,
            kind: file.kind,
          })),
          mentions: [],
          channelJobId: job.id,
          channelChat: job.chat,
          intentText: job.text,
          ...(proactiveSpec ? { proactivePermission: proactiveSpec.permission } : {}),
        },
      });
    } catch (error) {
      window.clearInterval(pump);
      teamupsChannelNote(job.id, `failed ${String(error)}`);
      finishChannel(job.id, t("chat.channelFailed"), false, job.chat);
      return;
    }
    window.clearInterval(pump);
    if (result === "blocked") {
      finishChannel(job.id, t("chat.handsBlockedChannel"), false, job.chat);
      return;
    }
    if (result === "queued") {
      channelLedger.unstart(job.id);
      tellChannelQueued(job);
      unshiftChannelJob(job);
      return;
    }
    if (result !== "started") {
      teamupsChannelNote(job.id, `not started ${result}`);
      finishChannel(job.id, t("chat.channelFailed"), false, job.chat);
      return;
    }
    const answer = await settleChannelAnswer(replyText, { flush: flushPendingTextSync });
    const session = chatState.store.sessions.find((item) => item.id === job.sessionId);
    const halted =
      phoneStops.has(job.id) &&
      Boolean(session?.interrupted && session.interrupted.at >= started);
    const stopped = halted || Boolean(session?.interrupted && session.interrupted.at >= started);
    teamupsChannelNote(job.id, stopped ? "stopped" : `done chars=${answer.length}`);
    let final = halted
      ? answer
        ? `${t("chat.channelStopped")}\n\n${answer}`
        : t("chat.channelStopped")
      : answer || (stopped ? t("chat.channelFailed") : t("chat.channelDone"));
    if (proactiveSpec && !stopped && answer) {
      const finalized = await finalizeProactiveTurn({
        spec: proactiveSpec,
        jobId: job.id,
        channelKey: job.chat,
        computerName: "",
        projectPath,
        rawReply: answer,
        recentHeadlines: proactiveRecentHeadlines,
      });
      if (finalized.decision.action === "suppress") {
        teamupsChannelNote(job.id, `proactive delivery suppressed (${finalized.decision.reason})`);
        finishChannel(job.id, "", true, job.chat);
        return;
      }
      if (finalized.decision.action === "queue_quiet") {
        teamupsChannelNote(job.id, "proactive delivery queued for morning");
        finishChannel(job.id, "", true, job.chat);
        refreshProactiveSurfacesLazy();
        return;
      }
      if (finalized.channelText) {
        final = finalized.channelText;
      }
      refreshProactiveSurfacesLazy();
    }
    const trace = channelTurnTrace(session?.messages ?? [], started, turnPrompt);
    const shown = trace.files.filter((file) => file.addedLines.length + file.deletedLines.length > 0);
    teamupsChannelNote(
      job.id,
      shown.length
        ? `files ${shown.map((file) => `${file.name} +${file.addedLines.length}/-${file.deletedLines.length}`).join(", ")}`
        : "files 0",
    );
    // 上下文占用随终稿走：手机端用量条的数据源，与桌面端用量表的同一套估算。
    const usage = session
      ? {
          used: estimateTokens(sessionContextText(session)),
          limit: contextLimitForModel(session.model),
        }
      : undefined;
    const steps = channelTurnSteps(session?.messages ?? [], started, turnPrompt);
    const sessionCwd = session ? resolveSendWorkspace(session).cwd : "";
    const images = halted
      ? []
      : await collectChannelReplyImages({
          text: final,
          steps,
          files: trace.files,
          cwd: sessionCwd,
          readImage: teamupsChannelImage,
        });
    if (images.length > 0) {
      teamupsChannelNote(job.id, `images ${images.map((img) => img.name).join(", ")}`);
    }
    finishChannel(
      job.id,
      final,
      halted ? true : Boolean(answer) || !stopped,
      job.chat,
      {
        thinking: trace.thinking,
        tools: trace.tools,
        files: trace.files,
        steps,
        ...(usage ? { usage } : {}),
      },
      images,
    );
  }
  async function runChannelJob(
    id: string,
    text: string,
    chat: string,
    files: { name: string; path: string; kind: "image" | "file" }[] = [],
    project = "",
    runtime = "",
    model = "",
    provider = "",
    autoAllow?: boolean,
  ): Promise<void> {
    teamupsChannelNote(id, "reached chat window");
    if (!id || (!text && files.length === 0) || !chatState.send || !chatState.store) {
      teamupsChannelNote(id, "chat window not ready");
      void teamupsChannelReply(id, t("chat.channelNotReady"), false, true, undefined, chat).catch(() => {});
      return;
    }
    const seen = channelLedger.seen(id);
    if (seen.kind === "here") {
      teamupsChannelNote(id, "sent again, already here");
      return;
    }
    if (seen.kind === "done") {
      teamupsChannelNote(id, "sent again, reply again");
      void teamupsChannelReply(id, seen.reply || t("chat.channelDone"), seen.ok, true, undefined, chat).catch(() => {});
      return;
    }
    if (seen.kind === "cut") {
      teamupsChannelNote(id, "sent again, was cut off");
      finishChannel(id, t("chat.channelCut"), false, chat);
      return;
    }
    if (runtime && !isAskRuntime(runtime)) {
      finishChannel(id, t("chat.channelCliOnly"), false, chat);
      return;
    }
    channelLedger.take(id);
    if (phoneStops.has(id)) {
      finishChannel(id, t("chat.channelStopped"), true, chat);
      return;
    }
    try {
      const sessionId = sessionForChannel(chat, text, project, runtime);
      pinChannelWorkspace(sessionId, project);
      // The phone may also have named a model. Apply it before the turn so the
      // answer comes from what the owner picked, not the last desktop choice.
      if (model) {
        const pickedSession = chatState.store?.sessions.find((item) => item.id === sessionId);
        if (
          pickedSession &&
          applyPick(pickedSession, { agent: pickedSession.runtime, model, provider }, {
            running: isChatRunning(sessionId),
          })
        ) {
          saveStore();
          renderSessionList();
          publishActiveRuntime();
          updateContextMeter();
        }
      }
      // The phone may also have said how this chat confirms. Applied before
      // the turn, so the first ask already follows the phone's choice.
      if (autoAllow !== undefined) {
        const allowedSession = chatState.store?.sessions.find((item) => item.id === sessionId);
        if (allowedSession && allowedSession.autoApprove !== autoAllow) {
          allowedSession.autoApprove = autoAllow;
          saveStore();
          renderSessionList();
          if (activeSession()?.id === sessionId) setActiveSessionAutoApprove(autoAllow);
        }
      }
      const job: ChannelQueued = {
        id,
        sessionId,
        text,
        noticed: false,
        chat,
        files,
        ...(project ? { project } : {}),
        ...(runtime ? { runtime } : {}),
      };
      const busy = isChatRunning(sessionId) || channelQueueLength(sessionId) > 0;
      const action = channelConfirmAction({
        confirmToken: choiceVerdict(text) !== null,
        pendingChoices: pendingChoiceCount(sessionId),
        busy,
      });
      if (action === "confirm") {
        const taken = await takePendingChoices(sessionId, text);
        if (taken === 0) {
          finishChannel(id, t("chat.channelAlreadyConfirmed"), true, chat);
          return;
        }
        const allow = choiceVerdict(text) === true;
        const reply =
          taken > 1
            ? t(allow ? "chat.channelAllowedAll" : "chat.channelDeniedAll")
            : t(allow ? "chat.channelAllowed" : "chat.channelDenied");
        finishChannel(id, reply, true, chat);
        return;
      }
      if (action === "repeat") {
        finishChannel(id, t("chat.channelAlreadyConfirmed"), true, chat);
        return;
      }
      if (!busy && text.trim()) {
        const planSession = chatState.store?.sessions.find((item) => item.id === sessionId);
        const planProjectPath = planSession ? resolveSendWorkspace(planSession).cwd?.trim() || null : null;
        const intercepted = await tryInterceptFeishuPlanReply({
          channelKey: chat,
          text,
          projectPath: planProjectPath,
        });
        if (intercepted) {
          if (intercepted.approvedTasks.length === 0) {
            finishChannel(id, intercepted.ackText, true, chat);
            return;
          }
          // Promote approved proposals into one clear execution turn for this job.
          const combined = intercepted.approvedTasks
            .map((task, idx) => `${idx + 1}. ${task.title}：${task.prompt}`)
            .join("\n");
          job.text = `用户已确认执行今日计划里的以下任务，请按顺序完成并给出简要结果：\n${combined}`;
          void teamupsChannelReply(id, intercepted.ackText, true, false, undefined, chat).catch(() => {});
        }
      }
      if (action === "queue") {
        tellChannelQueued(job);
        enqueueChannelJob(job);
        return;
      }
      await runChannelTurn(job);
    } catch (error) {
      teamupsChannelNote(id, `failed ${String(error)}`);
      finishChannel(id, t("chat.channelFailed"), false, chat);
    }
  }
  void listen<{ requestId?: string; text?: string }>("teamups-channel-answer", (event) => {
    const requestId = event.payload?.requestId?.trim() ?? "";
    const text = event.payload?.text?.trim() ?? "";
    if (!requestId || !text) return;
    void applyChannelAnswer(requestId, text).catch(() => {});
  });
  void listen<LiveTaskRequest>("live-task-request", (event) => {
    const { id } = event.payload;
    void chatState.liveTasks
      ?.handle(event.payload)
      .catch(() => ({ output: { status: "failed" }, isError: true }))
      .then((reply) => liveTaskReply(id, reply.output, reply.isError === true))
      .catch(() => {});
  });
  void listen<{ sessionId?: string; text?: string; paths?: string[]; fromVoice?: boolean }>("island-send-text", (event) => {
    const text = event.payload?.text?.trim() ?? "";
    const sessionId = event.payload?.sessionId || chatState.store?.activeId || "";
    const fromVoice = Boolean(event.payload?.fromVoice);
    const report = (status: "sent" | "queued" | "busy" | "failed") => {
      void emit("island-send-result", { sessionId, status }).catch(() => {});
    };
    if (!text || !chatState.send || !sessionId) {
      report("failed");
      return;
    }
    const attachments = (event.payload?.paths ?? [])
      .map((path) => path.trim())
      .filter(Boolean)
      .map((path) => ({
        id: crypto.randomUUID(),
        path,
        name: fileNameFromPath(path),
        kind: isImagePath(path) ? ("image" as const) : ("file" as const),
      }));
    const draft = { id: crypto.randomUUID(), sessionId, text, attachments, mentions: [], fromVoice };
    if (isChatRunning(sessionId)) {
      void chatState.send.sendAsk({ draft, fromVoice });
      report("queued");
      return;
    }
    if (runningCount() >= MAX_PARALLEL_RUNS) {
      report("busy");
      return;
    }
    // Start this chat without leaving the one on screen. Both can run together.
    void chatState.send.sendAsk({ draft, fromVoice });
    report("sent");
  });

  startIslandPublisher(promptEl, () => ({
    activeId: chatState.store?.activeId ?? "",
    attentionId: chatState.runningChatSessionId || chatState.store?.activeId || "",
    sessions: (chatState.store?.sessions ?? []).map((session) => {
      const wsName = sessionWorkspaceName(session, chatState.workspaceDoc);
      const project = wsName ? islandProjectLabel(wsName, chatState.workspaceDoc) : undefined;
      const run = liveRun(session.id);
      const waiting = backgroundChoiceCount(session.id) > 0;
      const running = isChatRunning(session.id) && !waiting;
      return {
        id: session.id,
        runtime: session.runtime,
        title: session.title,
        updatedAt: session.updatedAt,
        messages: session.messages ?? [],
        plan: session.plan?.items,
        project,
        working: running,
        needsYou: waiting,
        liveSpoken: run?.assistantRaw || undefined,
      };
    }),
  }));
}


// TEMP(ad-debug): the boot self-test below auto-sends doctor turns, so it only
// runs when armed. The ask window cannot take a query string (blank-window
// bug), so arming is a localStorage flag plus an event from the main window,
// which reads ?ad-debug=1 on its own URL.
let adDebugArmed =
  new URLSearchParams(window.location.search).get("ad-debug") === "1" ||
  localStorage.getItem("ad.debug.auto") === "1";
window.addEventListener("storage", (event) => {
  if (event.key === "ad.debug.auto" && event.newValue === "1") adDebugArmed = true;
});
void listen("ad-debug-arm", () => {
  adDebugArmed = true;
});

// TEMP(ad-debug): auto-run one doctor turn on boot; dumps the post-turn DOM.
if (import.meta.env.DEV) {
  window.setTimeout(async () => {
    if (!adDebugArmed) return;
    try {
      const { emit } = await import("@tauri-apps/api/event");
      const { adDebug } = await import("./ipc");
      await adDebug("boot: auto-send doctor turn");
      await emit("island-send-text", { text: "随机操作2下电脑，不要太多次数" });
    } catch (error) {
      console.error("[ad-debug] auto-send failed", error);
    }
  }, 6000);
}

// Field diagnostics for installed betas: with the devtools feature enabled,
// the inspector opens on release builds too. __AD_DUMP writes the current
// session store plus transcript DOM to /tmp/ad-session-dump.json; the perf
// probe exposes __AD_PERF.report() for the long-frame ring.
(window as Window & { __AD_DUMP?: () => Promise<string> }).__AD_DUMP = async (): Promise<string> => {
  const { adDebugDump } = await import("./ipc");
  await adDebugDump(document.querySelector(".chat-log")?.outerHTML ?? "");
  return "/tmp/ad-session-dump.json";
};

// TEMP(ad-debug): dump the transcript structure on boot.
if (import.meta.env.DEV) {
  window.setTimeout(async () => {
    if (!adDebugArmed) return;
    try {
      const { adDebug } = await import("./ipc");
      const logEl = document.querySelector(".chat-log");
      if (!logEl) return void adDebug("boot: no .chat-log");
      const shapes = [...logEl.children].map((node) => {
        const cls = node.className?.toString().slice(0, 60) ?? node.tagName;
        const open = node instanceof HTMLDetailsElement ? ` open=${node.open}` : "";
        const rows = node.querySelectorAll(".chat-tool-row, .chat-activity, .chat-thinking").length;
        return `<${node.tagName.toLowerCase()} class="${cls}"${open} rows=${rows}>`;
      });
      await adDebug(`bootDOM children=${logEl.children.length}:\n${shapes.join("\n")}`);
    } catch (error) {
      console.error("[ad-debug] boot dump failed", error);
    }
  }, 8000);
}
