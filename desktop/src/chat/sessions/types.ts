import type { AskRuntime, WorkspaceDoc } from "../../ask-resources";
import type { SessionDraftMention } from "../session-drafts";
import type {
  ChatAttachment,
  ChatSession,
  PendingPermission,
  SessionStore,
} from "../types";

export type SessionsDeps = {
  sessionListEl: HTMLElement;
  /** Sidebar footer entry: the Claude Code transcript importer. */
  renderImportEntry?: (listEl: HTMLElement) => void;
  titleEl: HTMLElement;
  promptEl: HTMLTextAreaElement;
  logEl: HTMLElement;
  getStore: () => SessionStore;
  setStore: (store: SessionStore) => void;
  getBusy: () => boolean;
  getRunningChatSessionId: () => string | null;
  getPendingPermissionBatch: () => PendingPermission[];
  getUnseenCompletedSessionIds: () => Set<string>;
  getCurrentRuntime: () => AskRuntime;
  selectedRuntime: () => AskRuntime;
  sessionTitle: (session: ChatSession) => string;
  activeSession: () => ChatSession;
  saveStore: () => void;
  setCurrentRuntime: (runtime: AskRuntime, opts?: { syncSession?: boolean }) => void;
  /** The chat on screen changed. Start its assistant if the folder is known. */
  noteChatShown?: (session: ChatSession) => void;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  syncComposerUi: () => void;
  updateContextMeter: () => void;
  closeContextPopover: () => void;
  hideDecisionDock: () => void;
  flushPendingTextSync: () => void;
  scheduleStorePersist: (delayMs?: number) => void;
  updateAssistantMessage: (id: string, content: string, opts?: { persist?: boolean }) => void;
  setAssistantMarkdown: (bubble: HTMLElement, markdown: string) => void;
  syncAssistantCopyButton: (bubble: HTMLElement) => void;
  appendBubble: (
    kind: "assistant" | "user" | "meta" | "permission",
    text: string,
    opts?: { id?: string; persist?: boolean },
  ) => HTMLElement;
  pushActivity: (phase: string, message: string) => void;
  schedulePaintLivePermissionBatch: () => void;
  renderActiveMessages: () => void;
  ensureSessionBody?: (id: string) => Promise<void>;
  renderPendingAttachments: () => void;
  isViewingRunningSession: () => boolean;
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
  getActivityEl: () => HTMLElement | null;
  setActivityEl: (el: HTMLElement | null) => void;
  getLifecycleActivityEl: () => HTMLElement | null;
  setLifecycleActivityEl: (el: HTMLElement | null) => void;
  getToolGroupEl: () => HTMLDetailsElement | null;
  setToolGroupEl: (el: HTMLDetailsElement | null) => void;
  getPendingAttachments: () => ChatAttachment[];
  setPendingAttachments: (items: ChatAttachment[]) => void;
  autoResizePrompt?: () => void;
  getMentions?: () => SessionDraftMention[];
  setMentions?: (items: SessionDraftMention[]) => void;
  touchSession: (session: ChatSession) => void;
  isComposerLocked: () => boolean;
  getWorkspaceDoc: () => WorkspaceDoc | null;
  syncSessionWorkspaceUi: () => void;
  captureRunningView: () => void;
  restoreRunningView: () => void;
  addProject: () => void;
  removeProject: (name: string) => void;
  renameProject: (name: string, title: string) => void;
  syncAskChrome: (hasProjects: boolean) => void;
};

export type InstalledAgent = { id: AskRuntime; label: string };
export type MenuAnchor = HTMLElement | { x: number; y: number };

export type SessionsSharedState = {
  collapsedProjects: Set<string>;
  persistCollapsed: () => void;
  expandedSessionLists: Map<string, number>;
  surfacedAt: Map<string, number>;
  getRenamingSessionId: () => string | null;
  setRenamingSessionId: (id: string | null) => void;
  getShownHighlight: () => string | null;
  setShownHighlight: (id: string | null) => void;
};
