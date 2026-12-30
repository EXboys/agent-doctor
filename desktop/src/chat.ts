import "./platform";
import { mountWindowChrome } from "./window-chrome";
import { fitTextarea } from "./fit-textarea";
import { installImageLightbox } from "./chat/image-lightbox";
import { renderFollowQueue } from "./chat/follow-queue";
import { clearTurnClock } from "./chat/activity";
import { HAND_MISSING_PHASE, plainRunningActivityText, plainRunningToolText } from "./chat/format";
import { permissionHoldKind, requestAllowStop } from "./chat/permission-allow";
import { releaseStalePins } from "./chat/model-picker";
import { syncSidebarCollapseLabels } from "./chat/session-sidebar";
import { syncAccountBarLabels } from "./chat/account-bar";
import { syncMoreLabels } from "./chat/more-menu";
import { openKnowledgePage, syncKnowledgeLabels } from "./chat/knowledge-page";
import { KNOWLEDGE_RUN_PREFIX } from "./chat/knowledge-wiki";
import { openSkillsManagePage, syncResourcesPageLabels, syncSubagentNames } from "./chat/resources-page";
import { syncScheduleLabelsLazy as syncScheduleLabels } from "./chat/schedule-lazy";
import type { PromptSessionEvent, ToolStep } from "./chat/types";
import {
  beginLiveRun,
  bindBackendSession,
  chatIdForBackend,
  endLiveRun,
  isChatRunning,
  liveRun,
  liveRuns,
  runningCount,
} from "./chat/live-runs";
import { chatState, initChatStore } from "./chat-state";
import {
  elevatedEl,
  elevatedLabelEl,
  elevatedWrapEl,
  modelBtnEl,
  promptEl,
  followQueueEl,
  actionEl,
  attachEl,
  screenshotEl,
  composerBoxEl,
  composerEl,
  contextMeterEl,
  contextCompactEl,
  mentionsEl,
  mentionMenuEl,
  restoreBackupEl,
  newWorkspaceEl,
  sessionListEl,
  statusEl,
  cwdEl,
  titleEl,
  themeEl,
  shellEl,
  resourcesPanelEl,
  resourcesToggleEl,
  resourcesCountEl,
  resourcesTabsEl,
  resourcesSearchEl,
  skillsListEl,
  skillsEmptyEl,
  mcpListEl,
  mcpEmptyEl,
  mainEl,
  filesToggleEl,
  filesPanelEl,
  filesListEl,
  filesViewEl,
  filesCloseEl,
  filesLayoutEl,
  filesTreeEl,
  filesBreadcrumbEl,
  filesNameEl,
  filesPlaceholderEl,
  filesPreviewEl,
  filesEditorEl,
  filesCodeEl,
  filesImageEl,
  filesSheetEl,
  filesNoticeEl,
  filesEmptyEl,
} from "./chat-dom";
import { createFilesPanel } from "./chat/files-panel";
import { setFileLinkRoot } from "./chat/file-links";
import { bootChat } from "./chat-boot";
import { bindSidebarSearch } from "./chat/sidebar-search";
import {
  AskMentionMenuController,
  AskResourcesController,
  loadKnowledgeMentions,
  type AskRuntime,
  type WorkspaceDoc,
} from "./ask-resources";
import { getLocale, t, type MessageKey } from "./i18n";
import { composerPlaceholder } from "./chat/send-keys";
import { paintPhraseMenu } from "./chat/phrases";
import { refreshWindowPresence } from "./chat/window-presence";
import { installsDesktopAndCli } from "./agent-catalog-groups";
import { withErrorDetail } from "./friendly-error";

import { registerProjectFromAsk } from "./chat/register-project";
import {
  defaultWorkspaceName,
  projectDisplayLabel,
  sessionWorkspaceName,
  sessionWorkspacePath,
} from "./chat/session-workspace";
import {
  ASK_VERIFY_DRAFT_KEY,
  type ChatAttachment,
  type ChatMessage,
  type ChatRole,
  type ChatSession,
  type ChatTheme,
  type SessionStore,
  type PermissionMeta,
} from "./chat/types";
import {
  applyChatTheme as applyChatThemeBase,
  currentChatTheme,
} from "./chat/theme";
import { perfMark } from "./chat/perf-probe";
import { emit } from "@tauri-apps/api/event";
import {
  ASK_ACTIVE_RUNTIME_EVENT,
  isAskRuntime,
  runtimeFromLocation,
} from "./chat/runtime";
import {
  chatStoreForDisk,
  createEmptySession,
  isChatStoreDurableReady,
  markChatStoreDurableReady,
  mergeChatStores,
  normalizeSessionMessages,
  parseStoreRaw,
  partialCopySessionIds,
  persistStore,
  rememberOpenChatId,
  stripContextCompactSummaries,
  sessionTitle as sessionTitleBase,
} from "./chat/store";
import { chatBodyStamp, diffChatWrite, memoryFromStore, type ChatWriteMemory } from "./chat/store-patch";
import { sessionHasChatContent } from "./chat/empty-start";
import {
  buildPromptWithHistory as buildPromptWithHistoryBase,
  contextUsagePercent as contextUsagePercentBase,
  contextUsageSnapshot as contextUsageSnapshotBase,
} from "./chat/context";
import type { PictureTurn } from "./chat/picture-route";
import {
  looksLikeBrowserMcpVerifyEvidence,
  looksLikeBrowserToolCall,
  withTimeoutChat,
} from "./chat/verify";
import { refreshIslandFeed } from "./island/publish";
import { cancelPromptSession, listChatStore, loadChatSession, openSession, prewarmPromptSession, removeWorkspace, saveChatStore, setWorkspaceTitle } from "./ipc";
import { resumeThreadForRuntime } from "./chat/send";

export function applyChatTheme(theme: ChatTheme, persist = true): void {
  applyChatThemeBase(theme, themeEl, persist);
}

mountWindowChrome();

let durableSaveWarned = false;
let durablePending: SessionStore | null = null;
let durableDrain: Promise<void> | null = null;
let chatWriteMemory: ChatWriteMemory | null = null;
/** Body stamp of the last successful database write. An open-chat change skips the transcript diff. */
let durableBodyStamp = "";

export function saveStore(): void {
  perfMark("store-save");
  refreshIslandFeed();
  if (isChatStoreDurableReady()) {
    // The database is the real copy: drain straight to it. The localStorage
    // mirror (a full stringify plus backup parse/write - seconds on a full
    // store, and a swap-thrash trigger on tight machines) is only for hosts
    // without the database.
    void persistDurableChatStore(chatState.store);
    return;
  }
  try {
    chatState.store = persistStore(chatState.store);
  } catch (error) {
    console.warn("Ask: local chat mirror failed", error);
  }
}

function persistDurableChatStore(store: SessionStore): Promise<void> {
  durablePending = store;
  if (!durableDrain) {
    durableDrain = drainDurableWrites().finally(() => {
      durableDrain = null;
      if (durablePending) void persistDurableChatStore(durablePending);
    });
  }
  return durableDrain;
}

async function drainDurableWrites(): Promise<void> {
  while (durablePending) {
    const snapshot = durablePending;
    durablePending = null;
    perfMark("durable-drain");
    const stamp = chatBodyStamp(snapshot);
    if (chatWriteMemory && stamp === durableBodyStamp) {
      if (chatWriteMemory.activeId === snapshot.activeId) continue;
      const order = snapshot.sessions.map((session) => session.id);
      const orderPatch = JSON.stringify({
        v: 2,
        activeId: snapshot.activeId,
        order,
        deletedIds: [],
        sessions: [],
      });
      perfMark("idle");
      try {
        await saveChatStore(orderPatch);
        chatWriteMemory = { ...chatWriteMemory, activeId: snapshot.activeId, order };
        durableSaveWarned = false;
      } catch (error) {
        console.warn("Ask: chat db save failed", error);
        if (!durableSaveWarned) {
          durableSaveWarned = true;
          setStatus(t("chat.historySaveFailed"), "warn");
        }
        if (!durablePending) break;
      }
      continue;
    }
    const projected = chatStoreForDisk(snapshot);
    const diff = diffChatWrite(projected, chatWriteMemory);
    if (!diff.patch) {
      chatWriteMemory = diff.next;
      durableBodyStamp = stamp;
      continue;
    }
    const payload = JSON.stringify(diff.patch);
    perfMark("idle");
    try {
      await saveChatStore(payload);
      chatWriteMemory = diff.next;
      durableBodyStamp = stamp;
      durableSaveWarned = false;
    } catch (error) {
      console.warn("Ask: chat db save failed", error);
      if (!durableSaveWarned) {
        durableSaveWarned = true;
        setStatus(t("chat.historySaveFailed"), "warn");
      }
      if (!durablePending) break;
    }
  }
}

const sessionBodyLoads = new Map<string, Promise<void>>();

/** Read one chat's messages the first time it is opened or searched. */
export function ensureChatSessionBody(id: string): Promise<void> {
  const session = chatState.store.sessions.find((item) => item.id === id);
  if (!session || session.bodyLoaded !== false) return Promise.resolve();
  const pending = sessionBodyLoads.get(id);
  if (pending) return pending;
  const load = (async () => {
    try {
      const raw = await loadChatSession(id);
      const current = chatState.store.sessions.find((item) => item.id === id);
      if (!current) return;
      if (!raw) {
        current.bodyLoaded = true;
        return;
      }
      const parsed = JSON.parse(raw) as ChatSession;
      current.messages = normalizeSessionMessages(parsed.messages ?? []);
      current.messageCount = current.messages.length;
      current.bodyLoaded = true;
      if (parsed.lastContextUsage) current.lastContextUsage = parsed.lastContextUsage;
    } catch (error) {
      console.warn("Ask: chat body unavailable", error);
    } finally {
      sessionBodyLoads.delete(id);
    }
  })();
  sessionBodyLoads.set(id, load);
  return load;
}

/** How many times the disk read was retried before giving up for this window. */
let durableHydrateAttempts = 0;

/** Pull the on-disk log, keep anything the browser copy still has, then write the union back. */
export async function hydrateDurableChatStore(): Promise<void> {
  perfMark("durable-hydrate");
  let disk: SessionStore | null = null;
  try {
    const raw = await listChatStore();
    disk = raw ? parseStoreRaw(raw) : null;
  } catch (error) {
    // The disk could not be read. Writing to it now would look like every
    // other chat was deleted: the store in hand never met the disk, so the
    // next write would send a delete for each chat it does not know. Keep the
    // durable writes closed and read the log again in a moment.
    console.warn("Ask: chat db unavailable", error);
    durableHydrateAttempts += 1;
    if (durableHydrateAttempts < 5) {
      window.setTimeout(() => {
        void hydrateDurableChatStore();
      }, 2000);
    } else {
      reportMissingTranscript(
        "本地聊天数据库暂时读不出来，下面显示的只是浏览器里的缓存。稍后点「重新加载」再试一次，数据库里的记录没有丢。",
      );
    }
    return;
  }
  durableHydrateAttempts = 0;
  const merged = mergeChatStores(disk, chatState.store, undefined, partialCopySessionIds());
  // Remember the rows still on disk, including a compact summary, before dropping it.
  // The save below then rewrites from that row, so the summary does not stay in front.
  chatWriteMemory = disk ? memoryFromStore(chatStoreForDisk(disk)) : null;
  markChatStoreDurableReady();
  if (merged) chatState.store = merged;
  stripContextCompactSummaries(chatState.store);
  // The database is the copy that matters. Rewriting the localStorage mirror
  // here stringifies every session on the main thread (field: 11s on a 16GB M1).
  rememberOpenChatId(chatState.store.activeId);
  try {
    renderSessionList();
    await ensureChatSessionBody(chatState.store.activeId);
    renderActiveMessages();
    titleEl.textContent = sessionTitle(activeSession());
    chatState.sessions?.restoreComposerDraft();
  } catch (error) {
    console.warn("Ask: redraw after chat db load failed", error);
  }
  // The island published once from the browser copy, before this merge.
  // That copy stops updating once the database is the record.
  refreshIslandFeed();
  prewarmOpenChat();
  reportMissingTranscript(
    "对话记录没有显示出来。记录还在本地数据库里，点「重新加载」再试一次。",
  );
  await persistDurableChatStore(chatState.store);
}

/**
 * The store still holds the conversation but the screen does not show it. A
 * blank panel reads like lost records, so say what happened and offer a way
 * out instead of leaving the user to guess.
 */
function reportMissingTranscript(message: string): void {
  const log = document.querySelector<HTMLElement>("#chat-log");
  if (!log) return;
  if (log.querySelector(".chat-bubble.user, .chat-bubble.assistant")) return;
  if (!sessionHasChatContent(activeSession())) return;
  if (document.getElementById("chat-transcript-missing")) return;
  const box = document.createElement("div");
  box.id = "chat-transcript-missing";
  box.className = "chat-bubble meta";
  box.style.margin = "12px";
  box.textContent = message;
  const reload = document.createElement("button");
  reload.type = "button";
  reload.className = "btn-primary";
  reload.style.marginTop = "10px";
  reload.textContent = "重新加载";
  reload.addEventListener("click", () => {
    window.location.reload();
  });
  log.prepend(box, reload);
}

export function sessionTitle(session: ChatSession): string {
  return sessionTitleBase(session, t("chat.untitled"));
}

export function buildPromptWithHistory(
  userText: string,
  picked: ChatAttachment[],
  sessionId?: string,
  pictures?: PictureTurn,
): string {
  const session = sessionById(sessionId) ?? (chatState.busy ? runTargetSession() : activeSession());
  return buildPromptWithHistoryBase(userText, picked, session, pictures);
}

function resolvedContextModel(session: ChatSession): string | undefined {
  return (
    session.model ||
    session.lastContextUsage?.model ||
    chatState.wiredProvider?.model ||
    undefined
  );
}

export function contextUsagePercent(session: ChatSession, draft = ""): number {
  return contextUsagePercentBase(session, draft, resolvedContextModel(session));
}

export function contextUsageSnapshot(session: ChatSession, draft = "") {
  return contextUsageSnapshotBase(session, draft, resolvedContextModel(session));
}

export function expireLivePermissionCards(): void {
  chatState.permissions.expireLivePermissionCards();
}
export function pushPermissionCard(payload: {
  session_id: string;
  request_id: string;
  tool_name: string;
  detail: string;
  input_mode?: string;
  input_json?: string;
}): void {
  chatState.permissions.pushPermissionCard(payload);
}
export function schedulePaintLivePermissionBatch(): void {
  chatState.permissions.schedulePaintLivePermissionBatch();
}
export function renderPermissionCard(message: ChatMessage, interactive: boolean): HTMLElement {
  return chatState.permissions.renderPermissionCard(message, interactive);
}
export function renderPermissionGroup(messages: ChatMessage[], interactive: boolean): HTMLDetailsElement {
  return chatState.permissions.renderPermissionGroup(messages, interactive);
}
export function collapseResolvedPermissionsBeforeAssistant(anchor: HTMLElement): void {
  chatState.permissions.collapseResolvedPermissionsBeforeAssistant(anchor);
}
export function markPermissionResolved(requestId: string, allowed: boolean): void {
  chatState.permissions.markPermissionResolved(requestId, allowed);
}
export function renderSessionList(): void {
  chatState.sessions.renderSessionList();
}
export function ensureRuntimeSession(runtime: AskRuntime): void {
  chatState.sessions.ensureRuntimeSession(runtime);
}
export function startNewSession(workspaceName?: string | null): void {
  chatState.sessions.startNewSession(workspaceName);
}

export function resolveSendWorkspace(session: ChatSession): {
  cwd: string | null;
  workspaceName: string | null;
} {
  const doc = chatState.workspaceDoc;
  return {
    workspaceName: sessionWorkspaceName(session, doc),
    cwd: sessionWorkspacePath(session, doc),
  };
}

export function syncSessionWorkspaceUi(session?: ChatSession): void {
  chatState.shellUi?.syncWorkspaceForSession(session ?? activeSession());
}

/** Pin the open chat to a registered project (clears resume thread when the project changes). */
export function assignActiveSessionWorkspace(name: string): boolean {
  const doc = chatState.workspaceDoc;
  if (!doc?.workspaces[name]) return false;
  if (chatState.busy && isViewingRunningSession()) {
    setStatus(t("chat.cannotChangeWorkspaceRunning"), "warn");
    syncSessionWorkspaceUi();
    return false;
  }
  const session = activeSession();
  if (session.workspaceName === name) {
    syncSessionWorkspaceUi(session);
    return true;
  }
  session.workspaceName = name;
  void syncSubagentNames(name);
  session.runtimeThreadId = null;
  session.interrupted = null;
  touchSession(session);
  saveStore();
  const path = doc.workspaces[name]?.path?.trim();
  if (path) setDisplayedCwd(path);
  syncSessionWorkspaceUi(session);
  renderSessionList();
  setStatus(t("chat.sessionWorkspaceChanged", { name }), "ok");
  if (path) {
    void import("./chat/knowledge-sync").then(({ syncKnowledgeFolder }) => syncKnowledgeFolder(path));
  }
  prewarmOpenChat(session);
  return true;
}

const PREPARED_RUNTIMES = new Set(["claude-code", "codex", "deepseek-harness", "workbuddy"]);

/** Start this chat's assistant while the folder is already known, before Send. */
export function prewarmOpenChat(session?: ChatSession, opts?: { fastTurn?: boolean }): void {
  const current = session ?? activeSession();
  if (!PREPARED_RUNTIMES.has(current.runtime)) return;
  if (isChatRunning(current.id)) return;
  const place = resolveSendWorkspace(current);
  if (!place.cwd?.trim()) return;
  if (place.workspaceName?.includes("::")) return;
  const elevated = current.autoApprove === true;
  const runtime = current.runtime;
  void prewarmPromptSession({
    runtime,
    prompt: "",
    cwd: place.cwd,
    workspaceName: place.workspaceName,
    dangerouslySkipPermissions:
      (runtime === "claude-code" || runtime === "deepseek-harness" || runtime === "workbuddy") &&
      elevated,
    fullAuto: false,
    resumeThreadId: resumeThreadForRuntime(runtime, current.runtimeThreadId),
    clientRunId: current.id,
    providerId: current.providerId?.trim() || null,
    model: current.model?.trim() || null,
    fastTurn: opts?.fastTurn ?? false,
  }).catch(() => {});
}
export function clearActiveSession(): void {
  chatState.sessions.clearActiveSession();
}
export function compactActiveSession(): void {
  chatState.sessions.compactActiveSession();
}
/** True when the open chat has a run in flight. Other chats may be running too. */
export function isViewingRunningSession(): boolean {
  return isChatRunning(chatState.store?.activeId);
}

/** Bind a backend prompt-session id to the chat that started it. */
export function resolveEventChatId(payload: PromptSessionEvent): string | null {
  if (payload.type === "started") {
    const clientId = payload.client_run_id?.trim();
    if (clientId?.startsWith(KNOWLEDGE_RUN_PREFIX)) return null;
    if (clientId && isChatRunning(clientId)) {
      bindBackendSession(clientId, payload.session_id);
      return clientId;
    }
    const waiting = [...liveRuns()].filter((run) => !run.backendSessionId);
    if (waiting.length === 1) {
      bindBackendSession(waiting[0].chatSessionId, payload.session_id);
      return waiting[0].chatSessionId;
    }
  }
  const mapped = chatIdForBackend(payload.session_id);
  return mapped && isChatRunning(mapped) ? mapped : null;
}

/** Composer/send locks only while a run is busy and that chat is open. */
export function isComposerLocked(): boolean {
  return Boolean(chatState.busy && isViewingRunningSession());
}

export function sessionById(id: string | null | undefined): ChatSession | undefined {
  if (!id) return undefined;
  return chatState.store.sessions.find((s) => s.id === id);
}

/** Session that owns the in-flight run (falls back to the open chat). */
export function runTargetSession(): ChatSession {
  const running = sessionById(chatState.runningChatSessionId);
  if (running) return running;
  return activeSession();
}

/** Ignore stale events from a previous backend session. */
export function isEventForCurrentRun(sessionId: string | undefined): boolean {
  if (sessionId && chatIdForBackend(sessionId)) return true;
  return isChatRunning(chatState.runningChatSessionId) && !sessionId;
}

export function settleRunRouting(chatSessionId?: string | null): void {
  const id = chatSessionId ?? chatState.runningChatSessionId;
  if (!id || id === chatState.store.activeId) {
    chatState.runningChatSessionId = null;
    chatState.runningBackendSessionId = null;
  }
}

/** Copy the on-screen run into its slot before leaving that chat. */
export function captureRunningView(): void {
  const id = chatState.store.activeId;
  const run = liveRun(id);
  if (!run) return;
  run.assistantMessageId = chatState.assistantMessageId;
  run.assistantRaw = chatState.assistantRaw;
  run.pendingText = chatState.pendingText;
  run.turnHadAssistantText = chatState.turnHadAssistantText;
  if (chatState.runningBackendSessionId) run.backendSessionId = chatState.runningBackendSessionId;
  run.pendingPermissions = [...(chatState.permissions?.pendingPermissionBatch ?? [])];
  const thinking = chatState.thinking?.exportState?.();
  if (thinking) {
    run.thinkingMessageId = thinking.messageId;
    run.thinkingText = thinking.text;
  }
}

/** Put a background run back on screen. */
export function restoreRunningView(): void {
  const id = chatState.store.activeId;
  const run = liveRun(id);
  if (!run) return;
  chatState.assistantMessageId = run.assistantMessageId;
  chatState.assistantRaw = run.assistantRaw;
  chatState.pendingText = run.pendingText;
  chatState.turnHadAssistantText = run.turnHadAssistantText;
  chatState.runningBackendSessionId = run.backendSessionId;
  chatState.runningChatSessionId = id;
  chatState.busy = true;
  if (chatState.permissions) {
    chatState.permissions.pendingPermissionBatch = [...run.pendingPermissions];
  }
  chatState.thinking?.importState?.({
    messageId: run.thinkingMessageId,
    text: run.thinkingText,
  });
}

/** Expire leftover Allow/Deny cards when the ask ends (in place — do not reshuffle the log). */

export function autoResizePrompt(): void {
  fitTextarea(promptEl);
}

export function selectedRuntime(): AskRuntime {
  return chatState.currentRuntime;
}

export function updateRuntimeLabel(): void {
  chatState.modelPicker.updateRuntimeLabel();
}

export function closeModelMenu(): void {
  chatState.modelPicker.closeModelMenu();
}
export function positionModelMenu(): void {
  chatState.modelPicker.positionModelMenu();
}
export function renderModelPickerLabel(): void {
  chatState.modelPicker.renderModelPickerLabel();
}
export function openModelMenu(): void {
  chatState.modelPicker.openModelMenu();
}
export async function refreshWiredProvider(): Promise<void> {
  await chatState.modelPicker.refreshWiredProvider();
}

/**
 * The main window activated another provider: chats pinned to a different
 * saved service are released so they follow it (see `releaseStalePins`).
 */
export function releasePinnedProviderModels(): void {
  if (!releaseStalePins(chatState.store?.sessions ?? [], chatState.wiredProvider?.id)) return;
  saveStore();
  renderModelPickerLabel();
  renderSessionList();
}
export function setCurrentRuntime(runtime: AskRuntime, opts?: { syncSession?: boolean }): void {
  const changed = chatState.currentRuntime !== runtime;
  chatState.currentRuntime = runtime;
  updateElevatedLabel();
  updateRuntimeLabel();
  if (opts?.syncSession) {
    const session = activeSession();
    if (session.messages.length === 0) {
      session.runtime = runtime;
      saveStore();
      prewarmOpenChat(session);
    }
  }
  if (changed) {
    publishActiveRuntime();
    void loadAskResources();
  }
}

export function publishActiveRuntime(): void {
  void emit(ASK_ACTIVE_RUNTIME_EVENT, { runtime: chatState.currentRuntime }).catch(() => {});
}

// Repair historical “one token = one message” fragmentation from early Codex streaming.

export function flushStorePersist(): void {
  if (chatState.storePersistTimer) {
    window.clearTimeout(chatState.storePersistTimer);
    chatState.storePersistTimer = 0;
  }
  saveStore();
}

/** Avoid syncing the full transcript to disk on every streaming token or tool step.
 *
 * The write is a synchronous stringify of the whole store plus large
 * localStorage writes, so it runs at most every 1.5s while streaming (turn
 * end flushes immediately), and even then the write itself waits for an
 * idle slice — a mid-stream frame must never carry it. The cost of waiting
 * is a harder kill losing up to ~1.5s of tail in the local mirror. */
export function scheduleStorePersist(delayMs = 1500): void {
  if (chatState.storePersistTimer) window.clearTimeout(chatState.storePersistTimer);
  chatState.storePersistTimer = window.setTimeout(() => {
    chatState.storePersistTimer = 0;
    if (typeof window.requestIdleCallback === "function") {
      window.requestIdleCallback(() => saveStore(), { timeout: 1200 });
    } else {
      saveStore();
    }
  }, delayMs);
}

export function flushSessionListRender(): void {
  if (chatState.sessionListRenderTimer) {
    window.clearTimeout(chatState.sessionListRenderTimer);
    chatState.sessionListRenderTimer = 0;
  }
  renderSessionList();
}

export function scheduleSessionListRender(delayMs = 400): void {
  if (chatState.sessionListRenderTimer) window.clearTimeout(chatState.sessionListRenderTimer);
  chatState.sessionListRenderTimer = window.setTimeout(() => {
    chatState.sessionListRenderTimer = 0;
    renderSessionList();
  }, delayMs);
}

export function activeSession(): ChatSession {
  let session = chatState.store.sessions.find((s) => s.id === chatState.store.activeId);
  if (!session) {
    session = createEmptySession(selectedRuntime());
    chatState.store.sessions.unshift(session);
    chatState.store.activeId = session.id;
    saveStore();
  }
  return session;
}

export function touchSession(session: ChatSession): void {
  session.updatedAt = Date.now();
  chatState.store.sessions = [
    session,
    ...chatState.store.sessions.filter((s) => s.id !== session.id),
  ];
}

export function applyI18n(): void {
  document.querySelectorAll<HTMLElement>("[data-i18n]").forEach((el) => {
    if (el === actionEl || el === themeEl) return;
    const key = el.dataset.i18n as MessageKey | undefined;
    if (key) el.textContent = t(key);
  });
  promptEl.placeholder = composerPlaceholder(isComposerLocked());
  attachEl.title = t("chat.attach");
  attachEl.setAttribute("aria-label", t("chat.attach"));
  screenshotEl.title = t("chat.screenshot");
  screenshotEl.setAttribute("aria-label", t("chat.screenshot"));
  const pickSkillEl = document.querySelector<HTMLButtonElement>("#chat-pick-skill");
  if (pickSkillEl) {
    const pickLabel = t("chat.pickSkillHint");
    pickSkillEl.title = pickLabel;
    pickSkillEl.setAttribute("aria-label", pickLabel);
  }
  const addProjectLabel = t("chat.newWorkspace");
  const addProjectShortcut = document.documentElement.dataset.os === "macos" ? "⌘O" : "Ctrl O";
  newWorkspaceEl.title = `${addProjectLabel}  ${addProjectShortcut}`;
  newWorkspaceEl.setAttribute("aria-label", addProjectLabel);
  chatState.voiceInput?.applyI18n();
  chatState.hosted?.applyI18n();
  if (resourcesSearchEl) {
    resourcesSearchEl.placeholder = t("chat.resourcesSearch");
  }
  document.documentElement.lang = getLocale() === "zh" ? "zh-CN" : "en";
  applyChatTheme(currentChatTheme(), false);
  updateElevatedLabel();
  updateRuntimeLabel();
  syncActionButton();
  askFilesPanel.applyI18n();
  syncSidebarCollapseLabels();
  syncAccountBarLabels();
  syncMoreLabels();
  syncKnowledgeLabels();
  syncResourcesPageLabels();
  syncScheduleLabels();
  paintPhraseMenu();
  void refreshWindowPresence();
  if (contextCompactEl) {
    contextCompactEl.textContent = t("chat.contextCompact");
    contextCompactEl.title = t("chat.contextCompactHint");
  }
  if (contextMeterEl) {
    contextMeterEl.title = t("chat.contextMeterTitle");
  }
  // Paint history list before optional resource chips — chips must not block sessions.
  renderSessionList();
  chatState.sessions?.paintArchivedSettings();
  chatState.sessions?.syncArchiveRestore();
  titleEl.textContent = sessionTitle(activeSession());
  try {
    updateResourcesSummary();
    askResources.renderResourceChips();
  } catch (error) {
    console.warn("Ask: resources UI update failed", error);
  }
  syncRestoreBackupButton();
  updateContextMeter();
  // Transcript labels are painted in the language of that moment. Relabel them
  // when the app language arrives or changes; static chrome alone is not enough.
  try {
    renderActiveMessages();
  } catch (error) {
    console.warn("Ask: relabel transcript failed", error);
  }
}

export function syncRestoreBackupButton(): void {
  if (!restoreBackupEl) return;
  // Always show the control; empty backup just no-ops with a status message.
  restoreBackupEl.hidden = false;
}

export function updateElevatedLabel(): void {
  const session = chatState.store ? activeSession() : null;
  elevatedEl.checked = session?.autoApprove === true;
  elevatedEl.disabled = false;
  elevatedLabelEl.textContent = t("chat.elevatedClaude");
  if (elevatedWrapEl) {
    elevatedWrapEl.hidden = false;
    elevatedWrapEl.title = t("chat.permissionHint");
  }
}

export function setActiveSessionAutoApprove(on: boolean): void {
  const session = activeSession();
  session.autoApprove = on;
  elevatedEl.checked = on;
  saveStore();
  if (on && session.id === runTargetSession().id) {
    void chatState.permissions?.approvePendingChoices();
  }
}

const STATUS_AUTO_HIDE_MS = 5000;
let statusHideTimer: number | null = null;

function clearStatusHideTimer(): void {
  if (statusHideTimer == null) return;
  window.clearTimeout(statusHideTimer);
  statusHideTimer = null;
}

export function setStatus(text: string, tone: "ok" | "warn" | "error" | "muted" = "muted"): void {
  if (!statusEl) return;
  clearStatusHideTimer();
  const textEl = statusEl.querySelector<HTMLElement>(".chat-status-text");
  if (textEl) textEl.textContent = text;
  else statusEl.textContent = text;
  statusEl.hidden = !text.trim();
  statusEl.classList.remove("is-ok", "is-warn", "is-error");
  if (tone === "ok") statusEl.classList.add("is-ok");
  if (tone === "warn") statusEl.classList.add("is-warn");
  if (tone === "error") statusEl.classList.add("is-error");
  // A finished note leaves on its own. Warnings, errors, and in-progress notes stay.
  if (!statusEl.hidden && tone === "ok") {
    statusHideTimer = window.setTimeout(() => {
      statusHideTimer = null;
      setStatus("");
    }, STATUS_AUTO_HIDE_MS);
  }
}

export function syncActionButton(): void {
  if (isViewingRunningSession()) {
    actionEl.textContent = t("chat.stop");
    actionEl.classList.remove("btn-primary");
    actionEl.classList.add("btn-danger");
    actionEl.dataset.mode = "stop";
    actionEl.setAttribute("aria-label", t("chat.stop"));
  } else {
    actionEl.textContent = t("chat.send");
    actionEl.classList.remove("btn-danger");
    actionEl.classList.add("btn-primary");
    actionEl.dataset.mode = "send";
    actionEl.setAttribute("aria-label", t("chat.send"));
  }
}

export function syncComposerUi(): void {
  const viewingRun = isChatRunning(chatState.store?.activeId);
  chatState.busy = viewingRun;
  if (viewingRun) {
    chatState.runningChatSessionId = chatState.store.activeId;
  } else {
    chatState.runningChatSessionId = null;
    chatState.runningBackendSessionId = null;
  }
  const locked = isComposerLocked();
  promptEl.disabled = false;
  promptEl.readOnly = false;
  promptEl.placeholder = composerPlaceholder(locked);
  elevatedEl.disabled = false;
  modelBtnEl.disabled = locked || !chatState.modelPicker?.hasChoices();
  chatState.modelPicker?.renderModelPickerLabel();
  if (locked) {
    closeModelMenu();
    closeContextPopover();
  }
  newWorkspaceEl.disabled = false;
  attachEl.disabled = false;
  renderFollowQueue(followQueueEl, chatState.store.activeId, locked);
  if (locked && chatState.voiceInput?.isListening()) {
    void chatState.voiceInput.stopListening();
  }
  chatState.voiceInput?.syncEnabled();
  sessionListEl.classList.remove("is-busy");
  chatState.running?.setRunning(locked);
  syncActionButton();
  updateElevatedLabel();
  renderModelPickerLabel();
  updateContextMeter();
}

// Turns whose completed repaint is running while `busy` has not cleared yet.
// Without this, the repaint reads a finished turn's trailing trail and thinking
// block as still-live and pins them open.
const completingTurns = new Set<string>();

export function markTurnCompleting(sessionId: string, completing: boolean): void {
  if (completing) {
    completingTurns.add(sessionId);
  } else {
    completingTurns.delete(sessionId);
  }
}

export function isTurnCompleting(chatSessionId: string | null | undefined): boolean {
  return chatSessionId != null && completingTurns.has(chatSessionId);
}

export function setBusy(next: boolean, chatSessionId?: string | null): void {
  const id = chatSessionId || chatState.store.activeId;
  if (next) {
    const run = beginLiveRun(id);
    chatState.busyGen += 1;
    run.busyGen = chatState.busyGen;
    run.assistantMessageId = null;
    run.assistantRaw = "";
    run.pendingText = "";
    run.turnHadAssistantText = false;
    run.pendingPermissions = [];
    run.thinkingMessageId = null;
    run.thinkingText = "";
    if (id === chatState.store.activeId) {
      chatState.busy = true;
      chatState.runningChatSessionId = id;
      syncComposerUi();
    }
    flushSessionListRender();
    return;
  }
  const viewing = id === chatState.store.activeId && isChatRunning(id);
  endLiveRun(id);
  if (runningCount() === 0) clearTurnClock();
  if (viewing) {
    chatState.busy = false;
    chatState.runningChatSessionId = null;
    settleActivity();
    finishToolGroup(false);
    // The built-in agent just spent one of its official quota calls.
    if (chatState.currentRuntime === "doctor") {
      chatState.modelPicker?.refreshOfficialQuota();
    }
    if (chatState.assistantBubble?.isConnected) {
      chatState.assistantBubble.classList.remove("is-streaming");
    }
    // This round hid copy and rating while it was still running. Put them back on the finished answer.
    chatState.bubbles.syncTurnActions();
    chatState.assistantBubble = null;
    chatState.assistantMessageId = null;
    chatState.assistantRaw = "";
    chatState.pendingText = "";
    chatState.turnHadAssistantText = false;
    chatState.activityEl = null;
    chatState.lifecycleActivityEl = null;
    chatState.toolGroupEl = null;
    syncComposerUi();
  }
  flushStorePersist();
  flushSessionListRender();
}

export function dismissLifecycleActivity(): void {
  chatState.activity.dismissLifecycleActivity();
}
export function finishToolGroup(collapse = true): void {
  chatState.activity.finishToolGroup(collapse);
}
export function clearEphemeralActivity(dropStderr = false): void {
  chatState.activity.clearEphemeralActivity(dropStderr);
}
export function appendStderrLine(line: string): void {
  chatState.activity.appendStderrLine(line);
}
export function holdRunningForAllow(kind: "allow" | "answer" | "missed" | "sending"): string {
  const text =
    kind === "answer"
      ? t("chat.permissionWaitAnswer")
      : kind === "missed"
        ? t("chat.permissionAllowMissed")
        : kind === "sending"
          ? t("chat.permissionAllowSending")
          : t("chat.permissionWaitAllow");
  chatState.latestActivityText = text;
  chatState.running?.setPaused(true);
  chatState.running?.setText(text);
  return text;
}

/** Automatic allow did not go through. Stop this turn instead of leaving it waiting. */
export function stopAfterMissedAllow(): void {
  const id = chatState.runningChatSessionId || chatState.store.activeId;
  requestAllowStop(id);
  const text = t("chat.permissionAllowStopped");
  chatState.latestActivityText = text;
  chatState.running?.setPaused(true);
  chatState.running?.setText(text);
  void cancelPromptSession(id).catch(() => {});
}

export function releaseRunningHold(text: string): void {
  chatState.running?.setPaused(false);
  if (!text.trim()) return;
  chatState.latestActivityText = text.trim();
  chatState.running?.setText(text);
}

export function pushActivity(phase: string, message: string): void {
  if (phase === "permission") {
    holdRunningForAllow(permissionHoldKind(message));
  } else if (phase !== HAND_MISSING_PHASE) {
    chatState.running?.setPaused(false);
    const friendly = plainRunningActivityText(phase, message);
    chatState.latestActivityText = friendly;
    chatState.running?.setText(friendly);
  }
  chatState.activity.pushActivity(phase, message);
}
export function pushToolStep(step: ToolStep): void {
  if (step.kind && step.status === "running") {
    chatState.running?.setPaused(false);
    const friendly = plainRunningToolText(step);
    if (friendly) {
      chatState.latestActivityText = friendly;
      chatState.running?.setText(friendly);
    }
  }
  chatState.activity.pushToolStep(step);
}
export function sealProcessStream(): void {
  chatState.activity.sealProcessStream();
}
export function settleActivity(): void {
  chatState.activity.settleActivity();
}

/** Apply queued assistant text immediately (before inserting later events). */
export function flushPendingTextSync(): void {
  chatState.bubbles.flushPendingTextSync();
}

export function hideDecisionDock(): void {
  chatState.decision.hideDecisionDock();
}
export function clearQuickReplies(): void {
  chatState.decision.clearQuickReplies();
}
export function allowQuickRepliesAgain(): void {
  chatState.decision.allowQuickRepliesAgain();
}
export function showQuickReplies(sourceText: string): void {
  chatState.decision.showQuickReplies(sourceText);
}

export function sealAssistantBubble(): void {
  chatState.bubbles.sealAssistantBubble();
}

export function appendAssistantChunk(chunk: string): void {
  chatState.bubbles.appendAssistantChunk(chunk);
}

export function renderPendingAttachments(): void {
  chatState.attachments.renderPendingAttachments();
}
export async function pickAttachments(): Promise<void> {
  await chatState.attachments.pickAttachments();
}
export async function captureScreen(): Promise<void> {
  await chatState.screenshot.captureScreen();
}
export async function setupFileDrop(): Promise<void> {
  await chatState.attachments.setupFileDrop();
}

export function persistMessage(
  role: ChatRole,
  content: string,
  opts?: { id?: string; attachments?: ChatAttachment[]; permission?: PermissionMeta },
): ChatMessage {
  return chatState.bubbles.persistMessage(role, content, opts);
}

export function updateAssistantMessage(
  id: string,
  content: string,
  opts?: { persist?: boolean; durationMs?: number },
): void {
  chatState.bubbles.updateAssistantMessage(id, content, opts);
}

export function syncAssistantCopyButton(bubble: HTMLElement): void {
  chatState.bubbles.syncAssistantCopyButton(bubble);
}

export function setAssistantMarkdown(bubble: HTMLElement, markdown: string): void {
  chatState.bubbles.setAssistantMarkdown(bubble, markdown);
}

export function appendBubble(
  kind: ChatRole,
  text: string,
  opts?: { id?: string; persist?: boolean; attachments?: ChatAttachment[] },
): HTMLElement {
  return chatState.bubbles.appendBubble(kind, text, opts);
}

export function renderActiveMessages(opts?: { keepPlace?: boolean }): void {
  chatState.bubbles.renderActiveMessages(opts);
}

export function queueAssistantText(text: string): void {
  chatState.bubbles.queueAssistantText(text);
}

export function displayCwd(): string {
  const live = cwdEl.dataset.cwd?.trim() || cwdEl.textContent?.trim();
  if (live && live !== "—") return live;
  return chatState.workspaceCwd?.trim() || "—";
}

const askFilesPanel = createFilesPanel({
  mainEl,
  toggleEl: filesToggleEl,
  panelEl: filesPanelEl,
  listEl: filesListEl,
  viewEl: filesViewEl,
  closeEl: filesCloseEl,
  layoutEl: filesLayoutEl,
  treeEl: filesTreeEl,
  breadcrumbEl: filesBreadcrumbEl,
  fileNameEl: filesNameEl,
  placeholderEl: filesPlaceholderEl,
  previewEl: filesPreviewEl,
  editorEl: filesEditorEl,
  codeEl: filesCodeEl,
  imageEl: filesImageEl,
  sheetEl: filesSheetEl,
  noticeEl: filesNoticeEl,
  emptyEl: filesEmptyEl,
  getRoot: () => {
    const fromSession = sessionWorkspacePath(activeSession(), chatState.workspaceDoc);
    if (fromSession?.trim()) return fromSession.trim();
    const cwd = displayCwd();
    if (cwd !== "—") return cwd;
    return "—";
  },
  getHostId: () => {
    const name = sessionWorkspaceName(activeSession(), chatState.workspaceDoc);
    if (!name) return null;
    return chatState.workspaceDoc?.workspaces[name]?.hostId?.trim() || null;
  },
  setStatus,
});
setFileLinkRoot(() => {
  const fromSession = sessionWorkspacePath(activeSession(), chatState.workspaceDoc);
  if (fromSession?.trim()) return fromSession.trim();
  const cwd = displayCwd();
  if (cwd !== "—") return cwd;
  return "—";
});

export function setDisplayedCwd(cwd: string): void {
  const value = cwd.trim() || "—";
  cwdEl.dataset.cwd = value;
  cwdEl.textContent = value;
  cwdEl.title = value;
  askResources.updateResourcesSummary();
}

export const askResources = new AskResourcesController(
  {
    shellEl,
    resourcesPanelEl,
    resourcesToggleEl,
    resourcesCountEl,
    resourcesTabsEl,
    resourcesSearchEl,
    skillsListEl,
    mcpListEl,
    skillsEmptyEl,
    mcpEmptyEl,
    mentionsEl,
  },
  selectedRuntime,
);

export const mentionMenu = new AskMentionMenuController(
  { promptEl, mentionMenuEl },
  () => askResources.mentionCandidates(),
  (mention) => askResources.upsertMention(mention),
  autoResizePrompt,
  (open) => {
    composerBoxEl.classList.toggle("is-mention-open", open);
    composerEl.classList.toggle("is-mention-open", open);
  },
  () => loadKnowledgeMentions(sessionWorkspacePath(activeSession(), chatState.workspaceDoc)),
  (kind) => {
    if (kind === "knowledge") openKnowledgePage();
    else openSkillsManagePage();
  },
);

export function updateResourcesSummary(): void {
  chatState.shellUi.updateResourcesSummary();
}
export function toggleResourcesPanel(): void {
  chatState.shellUi.toggleResourcesPanel();
}
export async function loadAskResources(): Promise<void> {
  await chatState.shellUi.loadAskResources();
  renderSessionList();
  syncSessionWorkspaceUi();
}

/** New-workspace button stays once a project exists. Skills and tools stay available. */
export function syncAskChrome(showNewWorkspace: boolean): void {
  newWorkspaceEl.hidden = !showNewWorkspace;
  resourcesToggleEl.hidden = false;
}

export async function removeProjectFromAsk(name: string): Promise<void> {
  try {
    const shown = projectDisplayLabel(name, chatState.workspaceDoc);
    await removeWorkspace({ name });
    const store = chatState.store;
    if (store) {
      for (const session of store.sessions) {
        if (session.workspaceName === name) session.workspaceName = undefined;
      }
      saveStore();
    }
    chatState.sessions.forgetCollapsedProject(name);
    await loadAskResources();
    const active = activeSession();
    const stillListed = !active.workspaceName || Boolean(chatState.workspaceDoc?.workspaces[active.workspaceName]);
    if (!stillListed) {
      startNewSession(defaultWorkspaceName(chatState.workspaceDoc));
    } else {
      renderSessionList();
      syncSessionWorkspaceUi();
    }
    setStatus(t("chat.removeProjectDone", { name: shown }), "ok");
  } catch (error) {
    setStatus(withErrorDetail(t("chat.removeProjectFailed"), error), "error");
  }
}

export async function renameProjectFromAsk(name: string, title: string): Promise<void> {
  try {
    await setWorkspaceTitle({ name, title });
    await loadAskResources();
    const shown = title.trim() || name;
    setStatus(t("chat.projectRenameDone", { name: shown }), "ok");
  } catch (error) {
    setStatus(withErrorDetail(t("chat.projectRenameFailed"), error), "error");
    renderSessionList();
  }
}

export function addProjectFromAsk(): void {
  void registerProjectFromAsk({
    getWorkspaceDoc: () => chatState.workspaceDoc,
    setStatus: (text, tone) => setStatus(text, tone),
    loadAskResources: () => loadAskResources(),
    renderSessionList: () => renderSessionList(),
    syncSessionWorkspaceUi: () => syncSessionWorkspaceUi(),
    startNewSession: (name) => startNewSession(name),
  });
}
export function syncWorkspaceActivateButton(doc: WorkspaceDoc | null = chatState.workspaceDoc): void {
  chatState.shellUi.syncWorkspaceActivateButton(doc);
}
export async function activateSelectedWorkspace(): Promise<void> {
  await chatState.shellUi.activateSelectedWorkspace();
  renderSessionList();
}
export async function openMainWorkspace(): Promise<void> {
  await chatState.shellUi.openMainWorkspace();
}
export async function openMainResources(): Promise<void> {
  await chatState.shellUi.openMainResources();
}

/** Rough token estimate — CJK denser than ASCII. */

export function closeContextPopover(): void {
  chatState.contextMeter.closeContextPopover();
}
export function positionContextPopover(): void {
  chatState.contextMeter.positionContextPopover();
}
export function toggleContextPopover(): void {
  chatState.contextMeter.toggleContextPopover();
}
export function updateContextMeter(): void {
  chatState.contextMeter.updateContextMeter();
}

export async function ensureListener(): Promise<void> {
  await chatState.stream.ensureListener();
}

export function readInitialRuntime(): void {
  const runtime = runtimeFromLocation();
  if (isAskRuntime(runtime)) {
    ensureRuntimeSession(runtime);
  } else {
    setCurrentRuntime(activeSession().runtime);
  }
  publishActiveRuntime();
}

/** OpenClaw often replies with the page title and never streams the tool name. */

export function noteVerifyBrowserSignal(text: string, source: "status" | "assistant" | "tool"): void {
  if (!chatState.verifyMcpTurn || chatState.verifySawBrowserNavigate || !text) return;
  if (source === "assistant") {
    chatState.verifyTurnText += `${text}\n`;
  }
  if (source === "status") {
    // Wiring notes like "browser MCP ready" are not tool calls.
    if (looksLikeBrowserToolCall(text)) chatState.verifySawBrowserNavigate = true;
    return;
  }
  if (looksLikeBrowserToolCall(text) || looksLikeBrowserMcpVerifyEvidence(text)) {
    chatState.verifySawBrowserNavigate = true;
  }
}

export function applyVerifyEvidenceFromAssistant(): void {
  if (!chatState.verifyMcpTurn || chatState.verifySawBrowserNavigate) return;
  const corpus = [chatState.verifyTurnText, chatState.assistantRaw, chatState.pendingText]
    .filter(Boolean)
    .join("\n");
  if (looksLikeBrowserToolCall(corpus) || looksLikeBrowserMcpVerifyEvidence(corpus)) {
    chatState.verifySawBrowserNavigate = true;
  }
}

export function reportVerifyMcpIfNeeded(): void {
  if (!chatState.verifyMcpTurn || chatState.verifyMcpReported) return;
  applyVerifyEvidenceFromAssistant();
  chatState.verifyMcpReported = true;
  appendBubble(
    "meta",
    chatState.verifySawBrowserNavigate ? t("chat.verifyMcpOk") : t("chat.verifyMcpFail"),
    { persist: false },
  );
}

export function applyVerifyMcpFooter(): void {
  if (!chatState.verifyMcpTurn) return;
  applyVerifyEvidenceFromAssistant();
  setStatus(
    chatState.verifySawBrowserNavigate ? t("chat.verifyMcpOk") : t("chat.verifyMcpFail"),
    chatState.verifySawBrowserNavigate ? "ok" : "error",
  );
}

export function applyVerifyDraftIfAny(): void {
  const raw = localStorage.getItem(ASK_VERIFY_DRAFT_KEY);
  if (!raw?.trim()) {
    return;
  }
  localStorage.removeItem(ASK_VERIFY_DRAFT_KEY);

  let prompt = raw.trim();
  let autoSend = false;
  try {
    const parsed = JSON.parse(raw) as { prompt?: string; autoSend?: boolean };
    if (typeof parsed.prompt === "string" && parsed.prompt.trim()) {
      prompt = parsed.prompt.trim();
      autoSend = Boolean(parsed.autoSend);
    }
  } catch {
    // Legacy plain-string draft.
  }

  promptEl.value = prompt;
  autoResizePrompt();
  setStatus(t("chat.verifyDraftReady"), "ok");
  if (autoSend) {
    window.setTimeout(() => {
      if (!chatState.busy && promptEl.value.trim()) {
        void sendAsk({ verifyMcp: true });
      }
    }, 450);
  }
}

export async function openTerminal(): Promise<void> {
  try {
    const runtime = selectedRuntime();
    const dual = installsDesktopAndCli(runtime);
    const cwd = sessionWorkspacePath(activeSession(), chatState.workspaceDoc);
    const report = await withTimeoutChat(
      openSession({
        runtime,
        cwd,
        prompt: null,
        terminal: dual ? null : true,
        app: dual ? true : null,
      }),
      20_000,
      new Error(t("chat.terminalFailed", { error: t("runtime.openTimeout") })),
    );
    if (report.method === "app" && !report.cwd.trim()) {
      setStatus(t("chat.terminalOpenedPickProject"), "ok");
    } else {
      setStatus(t("chat.terminalOpened"), "ok");
    }
  } catch (error) {
    setStatus(withErrorDetail(t("chat.terminalFailed"), error), "error");
  }
}

export async function cancelAsk(): Promise<void> {
  await chatState.send.cancelAsk();
}

export async function sendAsk(opts?: { verifyMcp?: boolean; fromVoice?: boolean }): Promise<void> {
  await chatState.send.sendAsk(opts);
}

export function restoreChatFromBackup(): boolean {
  return chatState.backupUi!.restoreChatFromBackup();
}
export function offerBackupRestoreIfNeeded(): void {
  chatState.backupUi!.offerBackupRestoreIfNeeded();
}
export function showBootFailure(error: unknown): void {
  // backupUi is wired first in wireChatControllers; if boot dies earlier, still surface UI.
  if (chatState.backupUi) {
    chatState.backupUi.showBootFailure(error);
    return;
  }
  console.error("Ask: boot failed before backup UI wired", error);
  const log = document.querySelector<HTMLElement>("#chat-log");
  if (log) {
    log.textContent =
      "对话页加载失败。请完全退出 Agent Doctor 后重试；若仍白屏，可清除本机对话缓存。";
  }
}

installImageLightbox();
initChatStore();

try {
  bootChat();
  bindSidebarSearch();
} catch (error) {
  showBootFailure(error);
}
