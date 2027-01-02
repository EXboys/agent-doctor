import { invoke } from "@tauri-apps/api/core";
import type { PromptSessionReport, TranscriptImportCandidate, TranscriptImportPayload } from "../chat/types";
import type { OpenSessionReport, TaskRunSnapshot, TaskSource } from "../types";
import type { ThinkLevel } from "../chat/think-pref";
import { readBrowserToolsEnabled, readComputerUseEnabled } from "../chat/hands-pref";

export type ImageTextReport = {
  readings: { name: string; text: string; ok: boolean }[];
};

export type StartPromptSessionArgs = {
  runtime: string;
  prompt: string;
  /** The user's original input, kept to describe and resume this task. */
  promptPreview?: string | null;
  cwd?: string | null;
  workspaceName?: string | null;
  timeoutSec?: number | null;
  dangerouslySkipPermissions?: boolean | null;
  fullAuto?: boolean | null;
  resumeThreadId?: string | null;
  selectedMcps?: string[] | null;
  imagePaths?: string[] | null;
  /** Chat session id, so several chats can run at the same time. */
  clientRunId?: string | null;
  /** Client turn id; routes prompt-session events for this send. */
  turnId?: string | null;
  /** Saved provider for this chat. Empty keeps the checked default. */
  providerId?: string | null;
  /** Model for this chat. Empty keeps that provider's saved model. */
  model?: string | null;
  /** Settings switch for opening web pages. Omitted uses the saved switch. */
  browserToolsEnabled?: boolean | null;
  /** Settings switch for controlling this computer. Omitted uses the saved switch. */
  computerUseEnabled?: boolean | null;
  /**
   * Recent questions and answers. Codex uses this only when the saved thread
   * cannot be resumed and the new turn has not started.
   */
  resumeFallback?: string | null;
  /** How hard the model should think. The backend fits it to this turn's route. */
  thinkLevel?: ThinkLevel | null;
  /** Optional origin surface for cross-window task attribution. */
  source?: TaskSource | null;
};

export function listInstalledAskAgents(): Promise<Array<{ id: string; label: string }>> {
  return invoke("list_installed_ask_agents_command");
}

/** After prompt-session listeners are mounted: replay host events and resume live streams. */
/** `ready`: this window listens for prompt events and can take the missed ones. */
export function reattachExecHostTurns(ready = false): Promise<void> {
  return invoke("reattach_exec_host_turns_command", { ready });
}

export function listTranscripts(
  source: string,
): Promise<Array<TranscriptImportCandidate>> {
  return invoke("list_import_sessions_command", { source });
}

export function importTranscript(
  source: string,
  path: string,
): Promise<TranscriptImportPayload> {
  return invoke("import_session_command", { source, path });
}

export type AgentMemorySnippet = {
  label: string;
  body: string;
};

export type AgentMemoryReport = {
  runtime: string;
  snippets: AgentMemorySnippet[];
  emptyHint?: string | null;
};

export function listAgentMemory(args: {
  runtime: string;
  workspaceName?: string | null;
}): Promise<AgentMemoryReport> {
  return invoke("list_agent_memory_command", args);
}

export function openPath(args: { path: string }): Promise<void> {
  return invoke("open_path_command", args);
}

export function savePastedImage(bytes: number[], mime: string): Promise<string> {
  return invoke("save_pasted_image_command", { bytes, mime });
}

export function savePastedText(text: string): Promise<string> {
  return invoke("save_pasted_text_command", { text });
}

export function readPastedText(path: string): Promise<string> {
  return invoke("read_pasted_text_command", { path });
}

export function clipboardFilePaths(): Promise<string[]> {
  return invoke("clipboard_file_paths_command");
}

export function existingLocalPaths(paths: string[]): Promise<string[]> {
  return invoke("existing_local_paths_command", { paths });
}

export function resolveChatImage(args: { project: string; path: string }): Promise<string | null> {
  return invoke("resolve_chat_image_command", args);
}

export function revealChatFile(args: { path: string }): Promise<void> {
  return invoke("reveal_chat_file_command", args);
}

export function openChatFile(args: { path: string }): Promise<void> {
  return invoke("open_chat_file_command", args);
}

export function copyChatFile(args: { path: string }): Promise<void> {
  return invoke("copy_chat_file_command", args);
}

export function notifyChatDone(args: { title: string; body: string }): Promise<void> {
  return invoke("notify_chat_done_command", args);
}

export function openSession(args: {
  runtime: string;
  cwd?: string | null;
  prompt?: string | null;
  terminal?: boolean | null;
  /** Open the official desktop window (Qoder / WorkBuddy / ZCode). */
  app?: boolean | null;
  /** Omit to keep the default fallback. False never opens another project. */
  fallbackToActiveWorkspace?: boolean | null;
}): Promise<OpenSessionReport> {
  return invoke("open_session_command", args);
}

/** Open this chat's assistant before the first sentence. Sending attaches to it. */
export function prewarmPromptSession(args: StartPromptSessionArgs): Promise<void> {
  return invoke("prewarm_prompt_session_command", {
    ...args,
    browserToolsEnabled: args.browserToolsEnabled ?? readBrowserToolsEnabled(),
    computerUseEnabled: args.computerUseEnabled ?? readComputerUseEnabled(),
  });
}

export function startPromptSession(args: StartPromptSessionArgs): Promise<PromptSessionReport> {
  return invoke("start_prompt_session_command", {
    ...args,
    browserToolsEnabled: args.browserToolsEnabled ?? readBrowserToolsEnabled(),
    computerUseEnabled: args.computerUseEnabled ?? readComputerUseEnabled(),
  });
}

export type LivePromptRun = {
  client_run_id: string;
  session_id: string | null;
};

/** Runs this window started that are still going (they outlive a page reload). */
export function listPromptRuns(): Promise<LivePromptRun[]> {
  return invoke("list_prompt_runs_command");
}

/** Global snapshot of active and recent task runs across all windows. */
export function listTaskRuns(): Promise<TaskRunSnapshot> {
  return invoke("list_task_runs_command");
}

/** Stop any active task run by client_run_id from any window (home, island, chat). */
export function cancelTaskRun(clientRunId: string): Promise<boolean> {
  return invoke("cancel_task_run_command", { clientRunId });
}

/** Show again the questions a reloaded page never saw. */
export function replayPromptAsks(clientRunId: string): Promise<number> {
  return invoke("replay_prompt_asks_command", { clientRunId });
}

export type PromptSessionFinished = {
  client_run_id: string;
  status: PromptSessionReport["status"];
  runtime_thread_id: string | null;
  turn_id?: string | null;
};

export function cancelPromptSession(clientRunId?: string | null): Promise<boolean> {
  return invoke("cancel_prompt_session_command", { clientRunId: clientRunId ?? null });
}

export type SteerStatus = "accepted" | "queued" | "unsupported";

export type SteerReceipt = {
  status: SteerStatus;
  turn_id?: string | null;
  reason?: string | null;
};

/** Hand more words to a running turn without stopping it, returning a structured receipt. */
export function steerPromptSession(
  clientRunId: string,
  text: string,
  turnId?: string | null,
): Promise<SteerReceipt> {
  return invoke("steer_prompt_session_command", {
    clientRunId,
    text,
    turnId: turnId ?? null,
  });
}

export function resolvePermissionSession(args: {
  sessionId: string;
  requestId: string;
  allow: boolean;
  text?: string | null;
  updatedPermissionsJson?: string | null;
}): Promise<boolean> {
  return invoke("resolve_permission_session_command", args);
}

/** The user asked to send the local prompt-session log for diagnosis. */
export function reportPromptLog(): Promise<void> {
  return invoke("report_prompt_log_command");
}

/** A rating click or a feedback-form submit; anonymous, click = consent. */
export function reportFeedback(args: {
  reason: string;
  note?: string;
  runtime?: string;
  turnStatus?: string;
}): Promise<void> {
  return invoke("report_feedback_command", {
    reason: args.reason,
    note: args.note ?? null,
    runtime: args.runtime ?? null,
    turnStatus: args.turnStatus ?? null,
  });
}

export function readImageTexts(args: { paths: string[] }): Promise<ImageTextReport> {
  return invoke("read_image_texts_command", args);
}

export function startRegionCapture(): Promise<void> {
  return invoke("start_region_capture_command");
}

export function completeRegionCapture(args: {
  x: number;
  y: number;
  width: number;
  height: number;
}): Promise<void> {
  return invoke("complete_region_capture_command", args);
}

export function cancelRegionCapture(): Promise<void> {
  return invoke("cancel_region_capture_command");
}

export function takePendingScreenshot(): Promise<string | null> {
  return invoke("take_pending_screenshot_command");
}

export function pinPicker(): Promise<void> {
  return invoke("pin_picker_command");
}

export type AskImageSupport = {
  runtime: string;
  sees_images: boolean;
  model: string | null;
  formats: string[];
};

export function askImageSupport(args: {
  runtime: string;
  providerId?: string | null;
  model?: string | null;
  workspaceName?: string | null;
}): Promise<AskImageSupport> {
  return invoke("ask_image_support_command", args);
}

/** Thinking levels this chat's route offers. Empty hides the choice. */
export function askThinkLevels(args: {
  runtime: string;
  providerId?: string | null;
  model?: string | null;
  workspaceName?: string | null;
}): Promise<ThinkLevel[]> {
  return invoke("ask_think_levels_command", args);
}

/** Saved chat projection. `null` until the first successful save on this computer. */
export function loadChatStore(): Promise<string | null> {
  return invoke("load_chat_store_command");
}

/** Session titles and times. Bodies stay on disk until one chat is opened. */
export function listChatStore(): Promise<string | null> {
  return invoke("list_chat_store_command");
}

export function loadChatSession(id: string): Promise<string | null> {
  return invoke("load_chat_session_command", { id });
}

export function searchChatStore(query: string): Promise<string> {
  return invoke("search_chat_store_command", { query });
}

export function saveChatStore(store: string): Promise<void> {
  return invoke("save_chat_store_command", { store });
}

/**
 * Open an `http(s)` page in the user's everyday browser session (bypassing
 * Agent Doctor's isolated `chrome-cdp` instance when running on macOS).
 */
export async function openBrowserUrl(url: string): Promise<void> {
  try {
    await invoke("open_browser_url_command", { url });
  } catch {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  }
}

export type InstantLiveTaskResult = {
  /** True only when the local zero-model fast path matched and ran the action. */
  handled: boolean;
  answer: string;
};

/** Local zero-model fast path for a voice job. Never throws into the caller. */
export function tryInstantLiveTask(args: { text: string; computerUseEnabled: boolean }): Promise<InstantLiveTaskResult> {
  return invoke("try_instant_live_task_command", {
    text: args.text,
    computerUseEnabled: args.computerUseEnabled,
  });
}
