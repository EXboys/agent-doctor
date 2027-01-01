import { listen } from "@tauri-apps/api/event";
import { ASK_RUNTIME_QUERY_EVENT, ASK_SELECT_RUNTIME_EVENT, isAskRuntime } from "../chat/runtime";
import { activeSession, applyI18n, applyVerifyDraftIfAny, ensureRuntimeSession, flushStorePersist, loadAskResources, publishActiveRuntime, refreshWiredProvider, releasePinnedProviderModels, renderSessionList, scheduleSessionListRender, setStatus, setupFileDrop, syncComposerUi, syncSessionWorkspaceUi } from "../chat";
import { showQuitPromptIfNeeded } from "../chat/quit-guard";
import { chatState } from "../chat-state";
import { logEl, promptEl } from "../chat-dom";
import { saveReadingAnchor } from "../chat/reading-position";
import { anchorToPersist } from "../chat/reading-state";
import { installChatFileActions } from "../chat/file-actions";
import { fileLinkRoot } from "../chat/file-links";
import { syncKnowledgeFolder } from "../chat/knowledge-sync";
import { sessionWorkspaceName } from "../chat/session-workspace";
import { syncSubagentNames } from "../chat/resources-page";
import { applyTaskRunSnapshot, isChatRunning, runningCount } from "../chat/live-runs";
import { subscribeTaskRuns } from "../task-runs-client";
import { getLocale, t } from "../i18n";
import { bindLocaleSync } from "../locale-sync";
import { refreshConfirmCopy } from "../chat/settings-page";
import { syncQuestionRail } from "../chat/question-rail";
import { bindDockPrefill } from "../chat/dock-prefill";

export function bindWindowEvents(): void {
  // Bind this before the rest of the tail. A missing node later in boot used
  // to abort the function, and the chat then never heard a tile click.
  void listen(ASK_RUNTIME_QUERY_EVENT, () => {
    publishActiveRuntime();
  });
  void subscribeTaskRuns((snapshot) => {
    const activeId = chatState.store?.activeId;
    const wasRunning = isChatRunning(activeId);
    if (applyTaskRunSnapshot(snapshot)) {
      scheduleSessionListRender();
      const nowRunning = isChatRunning(activeId);
      if (nowRunning !== wasRunning || nowRunning !== chatState.busy) {
        syncComposerUi();
      }
    }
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
    window.setTimeout(() => {
      void (async () => {
        await refreshWiredProvider();
        await loadAskResources();
        applyVerifyDraftIfAny();
      })();
    }, 260);
    promptEl.focus();
  });

  window.addEventListener("beforeunload", () => {
    const anchor = anchorToPersist(logEl, chatState.store.activeId);
    if (anchor) saveReadingAnchor(chatState.store.activeId, anchor);
    flushStorePersist();
  });
  installChatFileActions(
    (text, tone) => setStatus(text, tone),
    () => fileLinkRoot(),
  );
  void setupFileDrop();
  bindDockPrefill({
    promptEl,
    isZh: () => getLocale().toLowerCase().startsWith("zh"),
    isAskRuntime,
    ensureRuntimeSession,
    addAttachmentPaths: (paths) => chatState.attachments?.addAttachmentPaths(paths),
    setStatus: (text, tone) => setStatus(text, tone),
  });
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
}

export function bindProviderAndLocaleEvents(onLocaleChannelPaint: () => void): void {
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
    onLocaleChannelPaint();
    if (chatState.store?.sessions) syncQuestionRail(activeSession().messages, logEl);
  });
}
