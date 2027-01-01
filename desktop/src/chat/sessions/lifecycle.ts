import { applyScopedModelToNewSession } from "../model-scope";
import type { AskRuntime } from "../../ask-resources";
import { t } from "../../i18n";
import { createEmptySession, noteSessionDropped } from "../store";
import { readAutoApproveDefault } from "../confirm-pref";
import {
  clearSessionDraft,
  readSessionDraft,
  writeSessionDraft,
} from "../session-drafts";
import {
  defaultWorkspaceName,
  sessionWorkspaceName,
} from "../session-workspace";
import { askDeleteChat } from "../confirm-dialog";
import { forgetReadingAnchor, saveReadingAnchor } from "../reading-position";
import { anchorToPersist } from "../reading-state";
import { isSchedulePageOpen, leaveChatOverlayPages } from "../overlay-pages";
import { closeChatSettings } from "../settings-page";
import { syncSubagentNames } from "../resources-page";
import { isChatRunning, runningCount } from "../live-runs";
import { COMPACT_KEEP_TURNS, type ChatSession } from "../types";
import type { SessionsDeps, SessionsSharedState } from "./types";

export type SessionLifecycleCallbacks = {
  highlightedId: () => string | null;
  syncTaskLink: () => void;
  markSessionOpen: (id: string) => boolean;
  renderSessionList: () => void;
  bringSessionToFront: (id: string) => void;
  listedSessions: () => ChatSession[];
  syncArchiveRestore: () => void;
  paintArchivedSettings: () => void;
};

export function createSessionLifecycle(
  deps: SessionsDeps,
  state: SessionsSharedState,
  callbacks: SessionLifecycleCallbacks,
) {
  function detachLiveDom(): void {
    deps.flushPendingTextSync();
    if (deps.getAssistantMessageId() && deps.getAssistantRaw()) {
      deps.updateAssistantMessage(deps.getAssistantMessageId()!, deps.getAssistantRaw(), { persist: false });
      deps.scheduleStorePersist();
    }
    deps.setAssistantBubble(null);
    deps.setActivityEl(null);
    deps.setLifecycleActivityEl(null);
    deps.setToolGroupEl(null);
    deps.hideDecisionDock();
  }

  function reattachLiveUi(): void {
    if (!deps.isViewingRunningSession()) return;
    if (deps.getAssistantMessageId()) {
      const messageId = deps.getAssistantMessageId()!;
      const bubble = deps.logEl.querySelector<HTMLElement>(
        `.chat-bubble.assistant[data-message-id="${CSS.escape(messageId)}"]`,
      );
      if (bubble) {
        deps.setAssistantBubble(bubble);
        bubble.classList.add("is-streaming");
        if (deps.getAssistantRaw().trim()) {
          deps.setAssistantMarkdown(bubble, deps.getAssistantRaw());
        }
        deps.syncAssistantCopyButton(bubble);
      } else if (deps.getAssistantRaw().trim() || deps.getTurnHadAssistantText()) {
        const bubble = deps.appendBubble("assistant", deps.getAssistantRaw(), {
          id: deps.getAssistantMessageId() ?? undefined,
          persist: false,
        });
        deps.setAssistantBubble(bubble);
        bubble.classList.add("is-streaming");
      }
    }
    for (const item of deps.getPendingPermissionBatch()) {
      deps.logEl
        .querySelectorAll<HTMLElement>(
          `.chat-permission[data-request-id="${CSS.escape(item.requestId)}"]`,
        )
        .forEach((el) => el.remove());
    }
    if (deps.getPendingPermissionBatch().length > 0) {
      deps.setStatus(t("chat.needYourChoice"), "warn");
      deps.schedulePaintLivePermissionBatch();
    } else {
      deps.setStatus("", "muted");
      deps.pushActivity("think", t("chat.typing"));
    }
    deps.logEl.dataset.pin = "1";
    deps.logEl.scrollTop = deps.logEl.scrollHeight;
  }

  /** The chat opened from the island belongs at the top, still showing its last activity time. */
  function openSessionFromIsland(id: string): void {
    if (!deps.getStore().sessions.some((session) => session.id === id)) return;
    callbacks.bringSessionToFront(id);
    switchSession(id);
    deps.sessionListEl
      .querySelector<HTMLElement>(`.chat-session[data-session-id="${CSS.escape(id)}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }


  function snapshotComposer() {
    return {
      text: deps.promptEl.value,
      attachments: deps.getPendingAttachments().map((item) => ({ ...item })),
      mentions: (deps.getMentions?.() ?? []).map((item) => ({ ...item })),
    };
  }

  function saveComposerDraft(sessionId = deps.getStore().activeId): void {
    if (!sessionId) return;
    writeSessionDraft(sessionId, snapshotComposer());
  }

  function restoreComposerDraft(sessionId = deps.getStore().activeId): void {
    const draft = sessionId ? readSessionDraft(sessionId) : { text: "", attachments: [], mentions: [] };
    deps.promptEl.value = draft.text;
    deps.setPendingAttachments(draft.attachments.map((item) => ({ ...item })));
    deps.setMentions?.(draft.mentions.map((item) => ({ ...item })));
    deps.renderPendingAttachments();
    deps.autoResizePrompt?.();
  }

  function switchSession(id: string, focus = true): void {
    const hadOverlay = leaveChatOverlayPages();
    closeChatSettings();
    if (id === deps.getStore().activeId) {
      if (hadOverlay) {
        deps.renderActiveMessages();
        deps.syncComposerUi();
        deps.syncSessionWorkspaceUi();
        callbacks.renderSessionList();
        if (focus) deps.promptEl.focus();
      }
      return;
    }
    const session = deps.getStore().sessions.find((s) => s.id === id);
    if (!session) return;
    saveComposerDraft(deps.getStore().activeId);
    const leavingAnchor = anchorToPersist(deps.logEl, deps.getStore().activeId);
    if (leavingAnchor) saveReadingAnchor(deps.getStore().activeId, leavingAnchor);

    const leavingRunning = isChatRunning(deps.getStore().activeId);
    const enteringRunning = isChatRunning(id);

    if (leavingRunning) {
      deps.captureRunningView();
      detachLiveDom();
    } else {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setPendingText("");
      deps.setTurnHadAssistantText(false);
      deps.setActivityEl(null);
      deps.setLifecycleActivityEl(null);
      deps.setToolGroupEl(null);
    }

    deps.getStore().activeId = id;
    deps.setCurrentRuntime(session.runtime);
    if (deps.getUnseenCompletedSessionIds().delete(id)) {
      // Opened after finishing elsewhere — clear 【完成】 badge.
    }
    if (!callbacks.markSessionOpen(id)) callbacks.renderSessionList();
    state.setShownHighlight(callbacks.highlightedId());
    callbacks.syncTaskLink();
    deps.renderActiveMessages();
    if (session.bodyLoaded === false && deps.ensureSessionBody) {
      void deps.ensureSessionBody(id).then(() => {
        if (deps.getStore().activeId !== id) return;
        deps.renderActiveMessages();
        deps.titleEl.textContent = deps.sessionTitle(session);
        deps.updateContextMeter();
      });
    }
    // A click must not pay for a whole-store serialization: the durable side
    // already coalesces the switch into an activeId patch, and the mirror is
    // flushed by `beforeunload` if the window closes before the timer lands.
    deps.scheduleStorePersist();
    void syncSubagentNames(sessionWorkspaceName(session, deps.getWorkspaceDoc()) ?? "");
    if (enteringRunning) {
      deps.restoreRunningView();
      reattachLiveUi();
    } else if (runningCount() > 0) {
      deps.setStatus(t("chat.otherSessionRunningHint"), "muted");
    } else {
      deps.setStatus("");
    }
    restoreComposerDraft(id);
    deps.syncComposerUi();
    deps.syncSessionWorkspaceUi();
    deps.titleEl.textContent = deps.sessionTitle(session);
    deps.updateContextMeter();
    callbacks.syncArchiveRestore();
    if (focus) deps.promptEl.focus();
    deps.noteChatShown?.(session);
  }

  async function deleteSession(id: string): Promise<void> {
    if (isChatRunning(id)) {
      deps.setStatus(t("chat.cannotDeleteRunning"), "warn");
      return;
    }
    const target = deps.getStore().sessions.find((session) => session.id === id);
    const name = target ? deps.sessionTitle(target) : t("chat.searchChats");
    if (!(await askDeleteChat(name))) return;
    const deletingActive = deps.getStore().activeId === id;
    if (!deletingActive) saveComposerDraft(deps.getStore().activeId);
    noteSessionDropped(id);
    forgetReadingAnchor(id);
    clearSessionDraft(id);
    deps.getUnseenCompletedSessionIds().delete(id);
    const remaining = deps.getStore().sessions.filter((s) => s.id !== id);
    const visible = remaining.filter((session) => !session.archivedAt);
    if (visible.length === 0) {
      const session = createEmptySession(deps.getCurrentRuntime());
      deps.setStore({ activeId: session.id, sessions: [session, ...remaining] });
    } else {
      deps.getStore().sessions = remaining;
      if (deps.getStore().activeId === id) {
        deps.getStore().activeId = visible[0].id;
      }
    }
    deps.saveStore();
    const active = deps.activeSession();
    deps.setCurrentRuntime(active.runtime);
    if (!deps.getBusy()) {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setPendingText("");
      deps.setTurnHadAssistantText(false);
    } else {
      deps.setAssistantBubble(null);
    }
    if (deletingActive) restoreComposerDraft(deps.getStore().activeId);
    deps.setActivityEl(null);
    deps.setLifecycleActivityEl(null);
    deps.setToolGroupEl(null);
    deps.renderActiveMessages();
    if (deps.isViewingRunningSession()) {
      reattachLiveUi();
    }
    deps.syncComposerUi();
    deps.syncSessionWorkspaceUi();
    callbacks.renderSessionList();
    deps.titleEl.textContent = deps.sessionTitle(active);
    deps.setStatus("");
    deps.promptEl.focus();
    deps.noteChatShown?.(active);
    callbacks.syncArchiveRestore();
    callbacks.paintArchivedSettings();
  }


  function ensureRuntimeSession(runtime: AskRuntime): void {
    deps.setCurrentRuntime(runtime);
    const active = deps.activeSession();
    if (active.runtime === runtime) {
      callbacks.bringSessionToFront(active.id);
      callbacks.renderSessionList();
      deps.sessionListEl
        .querySelector<HTMLElement>(`.chat-session[data-session-id="${CSS.escape(active.id)}"]`)
        ?.scrollIntoView({ block: "nearest" });
      return;
    }
    // Prefer the most recently updated session for this agent.
    const existing = callbacks.listedSessions()
      .filter((s) => s.runtime === runtime)
      .sort((a, b) => b.updatedAt - a.updatedAt)[0];
    if (existing) {
      callbacks.bringSessionToFront(existing.id);
      switchSession(existing.id);
      deps.sessionListEl
        .querySelector<HTMLElement>(`.chat-session[data-session-id="${CSS.escape(existing.id)}"]`)
        ?.scrollIntoView({ block: "nearest" });
      return;
    }
    startNewSession();
  }


  function startNewSession(workspaceName?: string | null, runtime?: AskRuntime): void {
    createAndActivateSession(workspaceName, runtime);
  }

  /** A separate voice job starts clean, with the settings of the chat it came from. */
  function startNewVoiceSession(fromId: string): string {
    const previous = deps.getStore().sessions.find((session) => session.id === fromId);
    if (!previous) throw new Error("Chat session not found");
    return createAndActivateSession(previous.workspaceName, previous.runtime, previous);
  }

  function createAndActivateSession(
    workspaceName?: string | null,
    runtime?: AskRuntime,
    voiceFrom?: ChatSession,
  ): string {
    // The live voice studio is part of the task page. Stay there while voice starts a job.
    const keepVoicePage = voiceFrom !== undefined && isSchedulePageOpen();
    if (!keepVoicePage) {
      leaveChatOverlayPages();
      closeChatSettings();
    }
    const chosen = runtime ?? deps.selectedRuntime();
    if (chosen !== deps.getCurrentRuntime()) {
      deps.setCurrentRuntime(chosen);
    }
    if (isChatRunning(deps.getStore().activeId)) {
      deps.captureRunningView();
      detachLiveDom();
    } else {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setPendingText("");
      deps.setTurnHadAssistantText(false);
    }
    const pinned =
      workspaceName?.trim() ||
      defaultWorkspaceName(deps.getWorkspaceDoc()) ||
      undefined;
    saveComposerDraft(deps.getStore().activeId);
    const session = createEmptySession(chosen, pinned);
    if (voiceFrom) {
      session.workspaceName = voiceFrom.workspaceName ?? null;
      if (voiceFrom.providerId !== undefined) session.providerId = voiceFrom.providerId;
      if (voiceFrom.providerTag !== undefined) session.providerTag = voiceFrom.providerTag;
      if (voiceFrom.model !== undefined) session.model = voiceFrom.model;
      // New chats follow the personal default. Keep auto-approve on if the source chat already has it.
      session.autoApprove = voiceFrom.autoApprove === true || readAutoApproveDefault();
    } else {
      applyScopedModelToNewSession(session);
    }
    deps.getStore().sessions.unshift(session);
    deps.getStore().activeId = session.id;
    deps.saveStore();
    restoreComposerDraft(session.id);
    deps.setActivityEl(null);
    deps.setLifecycleActivityEl(null);
    deps.setToolGroupEl(null);
    deps.renderActiveMessages();
    deps.syncComposerUi();
    deps.syncSessionWorkspaceUi();
    callbacks.renderSessionList();
    deps.titleEl.textContent = deps.sessionTitle(session);
    if (runningCount() > 0) {
      deps.setStatus(t("chat.otherSessionRunningHint"), "muted");
    } else {
      deps.setStatus(t("chat.newSessionReady"), "ok");
    }
    deps.updateContextMeter();
    if (!keepVoicePage) deps.promptEl.focus();
    deps.noteChatShown?.(session);
    return session.id;
  }

  function clearActiveSession(): void {
    if (deps.isViewingRunningSession()) {
      deps.setStatus(t("chat.cannotClearRunning"), "warn");
      return;
    }
    if (deps.getBusy() && deps.getStore().activeId === deps.getRunningChatSessionId()) return;
    const session = deps.activeSession();
    session.messages = [];
    session.title = "";
    session.runtimeThreadId = null;
    session.interrupted = null;
    session.updatedAt = Date.now();
    deps.saveStore();
    if (!deps.getBusy()) {
      deps.setAssistantBubble(null);
      deps.setAssistantMessageId(null);
      deps.setAssistantRaw("");
      deps.setTurnHadAssistantText(false);
    } else {
      deps.setAssistantBubble(null);
    }
    deps.setActivityEl(null);
    clearSessionDraft(session.id);
    restoreComposerDraft(session.id);
    deps.renderActiveMessages();
    callbacks.renderSessionList();
    deps.titleEl.textContent = deps.sessionTitle(session);
    deps.setStatus("");
  }

  function compactActiveSession(): void {
    if (deps.isComposerLocked()) return;
    const session = deps.activeSession();
    if (session.bodyLoaded === false && deps.ensureSessionBody) {
      void deps.ensureSessionBody(session.id).then(() => {
        if (session.bodyLoaded === false) return;
        compactActiveSession();
      });
      return;
    }
    const turns = session.messages.filter((m) => m.role === "user" || m.role === "assistant");
    if (turns.length <= COMPACT_KEEP_TURNS) {
      deps.setStatus(t("chat.contextCompactNeedMore"), "muted");
      return;
    }
    const keep = turns.slice(-COMPACT_KEEP_TURNS);
    const pendingPermissions = session.messages.filter(
      (m) => m.role === "permission" && m.permission?.allowed == null,
    );
    session.messages = [...pendingPermissions, ...keep];
    session.runtimeThreadId = null;
    session.interrupted = null;
    session.lastContextUsage = null;
    deps.touchSession(session);
    deps.saveStore();
    deps.closeContextPopover();
    deps.renderActiveMessages();
    callbacks.renderSessionList();
    deps.updateContextMeter();
    deps.setStatus(t("chat.contextCompactDone"), "ok");
  }



  return {
    detachLiveDom,
    reattachLiveUi,
    openSessionFromIsland,
    snapshotComposer,
    saveComposerDraft,
    restoreComposerDraft,
    switchSession,
    deleteSession,
    ensureRuntimeSession,
    startNewSession,
    startNewVoiceSession,
    createAndActivateSession,
    clearActiveSession,
    compactActiveSession,
  };
}
