import type { SendAskResult } from "./chat/send";
import { takeBackupFailure } from "./chat/task-backup";
import { isChatRunning } from "./chat/live-runs";
import { setFollowQueueInsertHandler } from "./chat/follow-queue";
import { chatState } from "./chat-state";
import { reattachExecHostTurns } from "./ipc/chat";
import { wireChatControllers } from "./chat-wire";
import { bindAppTheme } from "./theme";
import { bootUiCustomization } from "./chat/ui-custom";
import { bindUserCss } from "./chat/user-css";
import { activeSession, applyI18n, askResources, mentionMenu, autoResizePrompt, ensureListener, ensureRuntimeSession, hydrateDurableChatStore, loadAskResources, offerBackupRestoreIfNeeded, prewarmOpenChat, readInitialRuntime, refreshWiredProvider, renderActiveMessages, renderSessionList, saveStore, selectedRuntime, setCurrentRuntime, setStatus } from "./chat";
import { startPerformanceProbe } from "./chat/perf-probe";
import { logEl, mentionMenuEl, promptEl, readImageEl } from "./chat-dom";
import { bindChatSettings } from "./chat/settings-page";
import { bindAskPool } from "./chat/node-pool";
import { applyReadComfort } from "./chat/read-comfort";
import { bindPhraseMenu } from "./chat/phrases";
import { bindCustomCommands } from "./chat/custom-commands-ui";
import { bindL1HotReload } from "./l1-reload";
import { bindNarrowChat } from "./chat/narrow-chat";
import { bindWindowPresence, toggleResourcesWindow } from "./chat/window-presence";
import { composerPlaceholder } from "./chat/send-keys";
import { bindSidebarCollapse } from "./chat/session-sidebar";
import { bindChatPanelSlide } from "./chat/panel-slide";
import { bindLayoutResize } from "./chat/layout-resize";
import { bindAccountBar } from "./chat/account-bar";
import { bindFeedbackLaunchers } from "./chat/feedback";
import { bindMoreMenu } from "./chat/more-menu";
import { bindKnowledge } from "./chat/knowledge-page";
import { orderedProjectNames } from "./chat/project-order";
import { defaultWorkspaceName, projectDisplayLabel, sessionWorkspaceName } from "./chat/session-workspace";
import { bindScheduleLazy } from "./chat/schedule-lazy";
import { bindChatTabMotion } from "./chat/tab-motion";
import { isAskRuntime } from "./chat/runtime";
import { createEmptySession } from "./chat/store";
import { t } from "./i18n";
import { bindResourcesPage } from "./chat/resources-page";
import { readImageTextEnabled } from "./chat/image-text";
import { listInstalledAskAgents } from "./ipc";
import { bindWindowEvents, bindProviderAndLocaleEvents } from "./boot/window-events";
import { bindComposerControls } from "./boot/composer-bindings";
import { bindPhoneChannel, pushChannelSince, transcriptOf } from "./boot/phone-channel";
import { bindIslandLink } from "./boot/island-link";
import { installBootDebugHooks } from "./boot/debug-hooks";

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
  bindAppTheme();
  void bootUiCustomization(() => applyI18n());
  bindUserCss();
  bindL1HotReload();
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
  bindCustomCommands({
    promptEl,
    menuEl: mentionMenuEl,
    mentionMenu,
    mentionCandidates: () => askResources.mentionCandidates(),
    upsertMention: (mention) => askResources.upsertMention(mention),
  });
  bindNarrowChat();
  bindWindowPresence();
  document.addEventListener("chat-composer-pref", () => {
    promptEl.placeholder = composerPlaceholder(false);
    applyI18n();
  });
  bindSidebarCollapse();
  bindLayoutResize();
  bindChatPanelSlide();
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
    awaitingConfirm: (sessionId) =>
      sessionId === chatState.store?.activeId &&
      isChatRunning(sessionId) &&
      (chatState.permissions?.pendingPermissionBatch.length ?? 0) > 0,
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
    dispatchOneShotTask: async ({ prompt, projectName, runtime, permission, backupFirst, channelKey, title }) => {
      const store = chatState.store;
      if (!store) return null;
      const doc = chatState.workspaceDoc;
      const pinned =
        projectName && doc?.workspaces[projectName]
          ? projectName
          : defaultWorkspaceName(doc);
      const named = isAskRuntime(runtime) ? runtime : selectedRuntime();
      // A task that already has a chat keeps it, even when the first resend failed.
      const existing = channelKey
        ? store.sessions.find((item) => item.channelKey === channelKey)
        : undefined;
      const session = existing ?? createEmptySession(named, pinned);
      if (!existing) {
        session.title = title?.trim() || prompt.replace(/\s+/g, " ").trim().slice(0, 28) || t("chat.scheduleModeOnce");
        session.channelKey = channelKey || `phone:task-${session.id.slice(0, 8)}`;
        store.sessions = [session, ...store.sessions];
        saveStore();
        renderSessionList();
      }
      // Callers follow the task in its list; they only wait until it is running.
      const send = chatState.send;
      const result = await new Promise<SendAskResult>((resolve, reject) => {
        send
          .sendAsk({
            lane: "channel",
            onStarted: () => resolve("started"),
            draft: {
              id: crypto.randomUUID(),
              sessionId: session.id,
              text: prompt,
              attachments: [],
              mentions: [],
              ...(permission ? { proactivePermission: permission } : {}),
              ...(backupFirst ? { backupFirst } : {}),
            },
          })
          .then(resolve, reject);
      });
      if (result === "no_backup") {
        if (!existing) {
          store.sessions = store.sessions.filter((item) => item.id !== session.id);
          saveStore();
          renderSessionList();
        }
        throw takeBackupFailure(session.id);
      }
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
  bindChatTabMotion();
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
  let onLocaleChannelPaint = () => {};
  bindWindowEvents();
  bindComposerControls();
  bindProviderAndLocaleEvents(() => onLocaleChannelPaint());

  void ensureListener();
  // A reload (or a recovered window) must not drop a turn that is still running.
  void chatState.send.adoptLiveRuns().finally(() => reattachExecHostTurns(true).catch(() => {}));
  void refreshWiredProvider();
  autoResizePrompt();
  promptEl.focus();

  const { paintChannel } = bindPhoneChannel();
  onLocaleChannelPaint = paintChannel;
  bindIslandLink();
}

installBootDebugHooks();
