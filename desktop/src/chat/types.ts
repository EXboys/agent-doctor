import type { AskRuntime } from "../ask-resources";
import type { AgentPlan, PlanStep } from "../plan";
import type { TokenUsage } from "../types";

export type PromptSessionStatus = "succeeded" | "failed" | "cancelled" | "timed_out";
export type ChatRole = "user" | "assistant" | "meta" | "permission" | "tool" | "thinking";
export type AttachKind = "file" | "image";
export type ChatTheme = "light" | "dark";
export type CopyIdleKind = "text" | "code";

export interface PromptSessionReport {
  session_id: string;
  runtime: string;
  cwd: string;
  status: PromptSessionStatus;
  exit_code: number | null;
  summary: string;
  log_excerpt?: string;
  duration_ms: number;
  runtime_thread_id?: string | null;
}

export type TurnEnvelope = {
  client_run_id?: string;
  turn_id?: string;
};

export type PromptSessionEvent =
  | {
      type: "started";
      session_id: string;
      runtime: string;
      cwd: string;
      command: string;
      client_run_id?: string;
      turn_id?: string;
    }
  | { type: "status"; session_id: string; phase: string; message: string }
  | { type: "delta"; session_id: string; text: string }
  | { type: "thinking"; session_id: string; text: string }
  | { type: "stdout_line"; session_id: string; line: string }
  | { type: "stderr_line"; session_id: string; line: string }
  /** Why the turn failed. `plain`: already written for a person; otherwise the runtime's words. */
  | { type: "turn_error"; session_id: string; message: string; plain?: boolean }
  | {
      type: "permission_request";
      session_id: string;
      request_id: string;
      tool_name: string;
      detail: string;
      input_json: string;
      input_mode?: string;
      /** Claude Code allow variants (PermissionUpdate[] JSON); absent elsewhere. */
      suggestions_json?: string | null;
    }
  | {
      type: "permission_resolved";
      session_id: string;
      request_id: string;
      allowed: boolean;
    }
  | { type: "plan"; session_id: string; items: PlanStep[] }
  | { type: "tool"; session_id: string; step: ToolStep }
  | {
      type: "usage";
      session_id: string;
      usage: TokenUsage;
      model?: string | null;
      scope?: "context" | "turn_total";
      context_window?: number | null;
    }
  | {
      type: "completed";
      session_id: string;
      status: PromptSessionStatus;
      exit_code: number | null;
      summary: string;
      /** Set when this app stopped the turn. Absent when the runtime stopped it. */
      timeout?: {
        kind: "idle" | "tool" | "absolute" | string;
        quiet_sec: number;
        elapsed_sec: number;
        last_tool: string;
      } | null;
    }
  | {
      type: "provider_switched";
      session_id: string;
      provider_id: string;
      model: string;
      notice?: string;
    };

export type RoutedPromptSessionEvent = PromptSessionEvent & TurnEnvelope;

/** One tool call as fixed fields. A later event with the same id adds the result. */
export interface ToolStep {
  id: string;
  kind?: "read" | "write" | "edit" | "terminal" | "search" | "other" | string;
  name?: string;
  status: "running" | "done" | "failed" | string;
  title?: string;
  path?: string;
  command?: string;
  query?: string;
  line_start?: number;
  line_end?: number;
  additions?: number;
  deletions?: number;
  added_lines?: string[];
  deleted_lines?: string[];
  output?: string;
  exit_code?: number;
}

export interface ChatAttachment {
  id: string;
  path: string;
  name: string;
  kind: AttachKind;
}

export interface PermissionMeta {
  requestId: string;
  toolName: string;
  detail: string;
  /** Backend prompt-session id used for resolve_permission_session_command */
  backendSessionId?: string;
  /** null = pending/expired without decision */
  allowed: boolean | null;
  /** choice = allow/deny, options = structured question, line = one reply, secret = hidden reply */
  inputMode?: "choice" | "options" | "line" | "secret";
  /** Original tool input, used to render structured questions. */
  inputJson?: string;
  /** Claude Code allow variants (PermissionUpdate[] JSON), when offered. */
  suggestionsJson?: string;
  /** What the user actually answered, echoed on the resolved card. */
  answer?: string;
}

export interface ChatMessage {
  id: string;
  role: ChatRole;
  content: string;
  at: number;
  attachments?: ChatAttachment[];
  permission?: PermissionMeta;
  /** Structured tool call for `role: "tool"`. Older messages only have `content`. */
  step?: ToolStep;
  /** Earlier steps of this turn that were dropped so the page stays small. */
  skippedTools?: number;
  /** Elapsed ms for `role: "thinking"` so `思考了 Xs` survives repaints. */
  durationMs?: number;
  /** `role: "meta"` holding raw process output. Shown collapsed, never as a reply. */
  log?: boolean;
  /** Collapsed log row uses a failure sentence instead of the generic label. */
  summary?: "commandFailed";
  /** `role: "user"` said while the turn was running. The turn goes on around it. */
  added?: boolean;
  /** The user's rating on this assistant turn's reply. */
  feedback?: "up" | "down";
}

export interface ChatSession {
  id: string;
  title: string;
  runtime: AskRuntime;
  createdAt: number;
  updatedAt: number;
  messages: ChatMessage[];
  /** Codex thread id / Claude session id for native resume */
  runtimeThreadId?: string | null;
  /** Provider the native thread was made with. Another provider cannot resume it. */
  providerTag?: string | null;
  /** Last node-pool computer that handled this chat, for sticky session reuse. */
  poolNodeId?: string | null;
  /** Saved provider for this chat. Empty follows the checked provider. */
  providerId?: string | null;
  /** Model for this chat. Empty follows that provider's saved model. */
  model?: string | null;
  /** Latest checklist from the agent. Replaced as items move. */
  plan?: AgentPlan;
  /** Set when the last turn stopped before it finished. The next turn hears what it already did. */
  interrupted?: { status: Exclude<PromptSessionStatus, "succeeded">; at: number } | null;
  /** Registered project from the main app (`workspaces.yaml`). Empty = use default when sending. */
  workspaceName?: string | null;
  /** This chat already allowed a file change, so later ones are not asked again. */
  rememberApprovals?: boolean;
  /** This chat's auto-approve switch. Missing means off. */
  autoApprove?: boolean;
  /** Feishu conversation this chat belongs to. One conversation, one chat. */
  channelKey?: string | null;
  /**
   * Server archive cursor for a phone conversation: the archive `updatedAt`
   * this chat last merged. The hello sends it so the site replays only what
   * moved; absent means the chat never synced and asks for everything.
   */
  channelSyncedAt?: number | null;
  /** Set when the user pins this chat from the sidebar menu. Pinned rows sort first. */
  pinnedAt?: number | null;
  /** Set when the user archives this chat. Archived chats stay out of the left list. */
  archivedAt?: number | null;
  /** Last request's real prompt occupancy, when the runtime reported it. */
  lastContextUsage?: {
    tokens: number;
    measured: boolean;
    model?: string | null;
    limit?: number | null;
    at: number;
  } | null;
  /** False until this chat's messages have been read from disk. Not saved. */
  bodyLoaded?: boolean;
  /** How many messages are on disk. Lets the list show a chat before its body loads. */
  messageCount?: number;
}

export interface SessionStore {
  activeId: string;
  sessions: ChatSession[];
}

export type PendingPermission = {
  sessionId: string;
  requestId: string;
  toolName: string;
  detail: string;
  messageId: string;
};

/** Where an importable conversation can come from. One id per agent runtime. */
export type TranscriptImportSourceId = "claude-code" | "codex";

/** One importable transcript found in an agent CLI's local store. */
export type TranscriptImportCandidate = {
  path: string;
  session_id: string;
  title: string;
  preview: string;
  updated_at: number;
  size_bytes: number;
};

/** What importing one of those transcripts yields. */
export type TranscriptImportPayload = {
  session_id: string;
  title: string;
  truncated: boolean;
  messages: ChatMessage[];
};

export const STORAGE_KEY = "agent-doctor.chat.sessions.v2";
/** Which chat is open. Kept separate so switching does not rewrite the transcript. */
export const OPEN_CHAT_KEY = `${STORAGE_KEY}.open`;
export const STORAGE_BACKUP_KEY = "agent-doctor.chat.sessions.v2.backup";
/** Which chats the browser copy holds only in part, and how many rows it kept. */
export const STORAGE_PARTIAL_KEY = "agent-doctor.chat.sessions.v2.partial";
/** Session ids the user deleted. An old browser copy must not bring them back. */
export const STORAGE_DELETED_KEY = "agent-doctor.chat.sessions.v2.deleted";
/** Unsent composer text and attachments, keyed by session id. */
export const STORAGE_DRAFTS_KEY = "agent-doctor.chat.drafts.v1";
export const LEGACY_STORAGE_KEY = "agent-doctor.chat.sessions.v1";
/**
 * The webview keeps a localStorage value as UTF-16, so a string of N
 * characters costs about 2N bytes of storage. The browser caps one origin at
 * 5 MiB and the copy and its backup share that budget, so the numbers below
 * are storage bytes — a budget counted in characters would double the real
 * cost and fill the quota again.
 */
export function storageBytes(value: string): number {
  return value.length * 2;
}
export const CHAT_STORE_MAX_BYTES = 2_500_000;
/**
 * The backup is a safety net for a broken main key, not a second copy. It has
 * its own budget: the browser caps one origin at 5 MiB, and a full copy of the
 * main key next to the main key fills that budget — the mirror then fails to
 * write and the transcript freezes at whatever it held.
 */
export const CHAT_BACKUP_MAX_BYTES = 700_000;
export const CHAT_THEME_KEY = "ad.ask.theme";
export const ASK_VERIFY_DRAFT_KEY = "agent-doctor.ask.verifyDraft";

export const MAX_MESSAGES_PER_SESSION = 120;
/** Browser-copy budget only. The live chat list and the database keep every session. */
export const MAX_SESSIONS = 40;
export const MAX_CONTEXT_MESSAGES = 12;
/** Keep this many user/assistant turns after one-click compact. */
export const COMPACT_KEEP_TURNS = 4;
export const MAX_ATTACHMENTS = 8;
export const IMAGE_EXTS = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "heic", "avif"];
export const SHORT_MSG_COPY_CHARS = 140;
export const SHORT_MSG_COPY_LINES = 2;
export const CONTEXT_RING_LENGTH = 2 * Math.PI * 12;
