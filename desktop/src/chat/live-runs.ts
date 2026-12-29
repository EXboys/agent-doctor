import type { PendingPermission } from "./types";

/** How many chats may be working at the same time (matches node pool cap 5). */
export const MAX_PARALLEL_RUNS = 5;

/** Idle window with zero stream events before a non-waiting run is considered wedged. */
export const STALE_RUN_IDLE_MS = 12 * 60_000;

export type LiveRun = {
  chatSessionId: string;
  backendSessionId: string | null;
  busyGen: number;
  startedAtMs: number;
  lastEventAtMs: number;
  assistantMessageId: string | null;
  assistantRaw: string;
  pendingText: string;
  turnHadAssistantText: boolean;
  pendingPermissions: PendingPermission[];
  thinkingMessageId: string | null;
  thinkingText: string;
  /** Raw output and the runtime's own failure reports, for the closing sentence. */
  turnErrors: string[];
  turnReports: string[];
  /** A sentence for the person already says why this turn failed. */
  turnNoticeSaved: boolean;
};

const runs = new Map<string, LiveRun>();
const backendToChat = new Map<string, string>();

export function isChatRunning(id: string | null | undefined): boolean {
  return Boolean(id && runs.has(id));
}

export function runningCount(): number {
  return runs.size;
}

export function liveRun(id: string | null | undefined): LiveRun | undefined {
  if (!id) return undefined;
  return runs.get(id);
}

/** Generation of this chat's current turn. Another chat starting does not change it. */
export function busyGenFor(id: string | null | undefined): number {
  return liveRun(id)?.busyGen ?? 0;
}

export function liveRuns(): Iterable<LiveRun> {
  return runs.values();
}

export function backgroundChoiceCount(id: string): number {
  return runs.get(id)?.pendingPermissions.length ?? 0;
}

export function beginLiveRun(id: string, nowMs = Date.now()): LiveRun {
  const existing = runs.get(id);
  if (existing) {
    existing.lastEventAtMs = nowMs;
    return existing;
  }
  const run: LiveRun = {
    chatSessionId: id,
    backendSessionId: null,
    busyGen: 0,
    startedAtMs: nowMs,
    lastEventAtMs: nowMs,
    assistantMessageId: null,
    assistantRaw: "",
    pendingText: "",
    turnHadAssistantText: false,
    pendingPermissions: [],
    thinkingMessageId: null,
    thinkingText: "",
    turnErrors: [],
    turnReports: [],
    turnNoticeSaved: false,
  };
  runs.set(id, run);
  return run;
}

/** Refresh heartbeat timestamp whenever a stream event arrives for this chat. */
export function touchLiveRun(id: string | null | undefined, nowMs = Date.now()): void {
  if (!id) return;
  const run = runs.get(id);
  if (run) run.lastEventAtMs = nowMs;
}

/**
 * Return active runs that have received zero events for at least `idleThresholdMs`.
 * Runs waiting on a user permission card are never treated as stale.
 */
export function findStaleRuns(
  nowMs = Date.now(),
  idleThresholdMs = STALE_RUN_IDLE_MS,
): LiveRun[] {
  const stale: LiveRun[] = [];
  for (const run of runs.values()) {
    if (run.pendingPermissions.length > 0) continue;
    if (nowMs - run.lastEventAtMs >= idleThresholdMs) {
      stale.push(run);
    }
  }
  return stale;
}

export function endLiveRun(id: string): void {
  const run = runs.get(id);
  if (!run) return;
  if (run.backendSessionId) backendToChat.delete(run.backendSessionId);
  runs.delete(id);
}

export function bindBackendSession(chatId: string, backendId: string): void {
  if (!backendId) return;
  const run = runs.get(chatId);
  if (!run) return;
  if (run.backendSessionId && run.backendSessionId !== backendId) {
    backendToChat.delete(run.backendSessionId);
  }
  run.backendSessionId = backendId;
  backendToChat.set(backendId, chatId);
}

export function chatIdForBackend(backendId: string | undefined): string | null {
  if (!backendId) return null;
  const chatId = backendToChat.get(backendId);
  if (!chatId || !runs.has(chatId)) return null;
  return chatId;
}
