import { createTaskRunStore, isTaskRunActive } from "../task-runs-client";
import type { TaskArtifact, TaskRun, TaskRunSnapshot } from "../types";
import type { PendingPermission } from "./types";

/** How many chats may be working at the same time (matches node pool cap 5). */
export const MAX_PARALLEL_RUNS = 5;

/** Idle window with zero stream events before a non-waiting run is considered wedged. */
export const STALE_RUN_IDLE_MS = 12 * 60_000;

/**
 * Per-chat local streaming render buffer.
 * Cross-window lifecycle state (running/waiting/finished, pending approvals,
 * steps, plan, artifacts) is owned by Rust's TaskRunRegistry and projected via
 * \`applyTaskRunSnapshot\`.
 */
export type LiveRun = {
  chatSessionId: string;
  backendSessionId: string | null;
  /** Client-generated id for this turn; routes prompt-session events. */
  turnId: string | null;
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
const retiredTurnIdsByChat = new Map<string, string[]>();
const retiredTurnIdGlobal = new Set<string>();
const MAX_RETIRED_TURNS_PER_SESSION = 8;
let registryStore = createTaskRunStore();

/**
 * Apply a versioned snapshot from Rust's TaskRunRegistry.
 * Older or duplicate versions are ignored. Returns true when state changed.
 */
export function applyTaskRunSnapshot(snapshot: TaskRunSnapshot | null | undefined): boolean {
  if (!registryStore.apply(snapshot)) {
    return false;
  }
  for (const regRun of registryStore.runs()) {
    if (regRun.kind !== "chat") continue;
    const local = runs.get(regRun.id);
    if (isTaskRunActive(regRun)) {
      if (regRun.backend_session_id) {
        backendToChat.set(regRun.backend_session_id, regRun.id);
        if (local) local.backendSessionId = regRun.backend_session_id;
      }
      if (local && regRun.updated_at_ms > local.lastEventAtMs) {
        local.lastEventAtMs = regRun.updated_at_ms;
      }
    } else if (regRun.backend_session_id && backendToChat.get(regRun.backend_session_id) === regRun.id && !local) {
      backendToChat.delete(regRun.backend_session_id);
    }
  }
  return true;
}

/** Reset the registry projection (used by isolated unit tests). */
export function resetTaskRunProjection(): void {
  registryStore = createTaskRunStore();
}

/** Reset live-run buffers and retired-turn memory (unit tests only). */
export function resetLiveRunBuffersForTests(): void {
  runs.clear();
  backendToChat.clear();
  retiredTurnIdsByChat.clear();
  retiredTurnIdGlobal.clear();
}

export function recordRetiredTurn(chatSessionId: string, turnId: string | null | undefined): void {
  const id = turnId?.trim();
  if (!id) return;
  retiredTurnIdGlobal.add(id);
  const list = retiredTurnIdsByChat.get(chatSessionId) ?? [];
  if (!list.includes(id)) {
    list.push(id);
    while (list.length > MAX_RETIRED_TURNS_PER_SESSION) {
      const dropped = list.shift();
      if (dropped) retiredTurnIdGlobal.delete(dropped);
    }
    retiredTurnIdsByChat.set(chatSessionId, list);
  }
}

export function isTurnRetired(turnId: string): boolean {
  return retiredTurnIdGlobal.has(turnId);
}

export function retiredTurnIdsFor(chatSessionId: string): readonly string[] {
  return retiredTurnIdsByChat.get(chatSessionId) ?? [];
}

export function setLiveRunTurnId(chatSessionId: string, turnId: string): void {
  const run = runs.get(chatSessionId);
  if (run) run.turnId = turnId;
}

export function liveRunByTurnId(turnId: string): LiveRun | undefined {
  for (const run of runs.values()) {
    if (run.turnId === turnId) return run;
  }
  return undefined;
}

export function taskRunByTurnId(turnId: string): TaskRun | undefined {
  const key = turnId.trim();
  if (!key) return undefined;
  return registryStore.runs().find((run) => run.kind === "chat" && run.turn_id === key);
}

export function taskRunVersion(): number {
  return registryStore.version();
}

export function taskRunFor(id: string | null | undefined): TaskRun | undefined {
  return registryStore.runById(id);
}

export function taskArtifactsFor(id: string | null | undefined): TaskArtifact[] {
  return registryStore.runById(id)?.artifacts ?? [];
}

export function isChatRunning(id: string | null | undefined): boolean {
  if (!id) return false;
  const reg = registryStore.runById(id);
  if (reg && reg.kind === "chat") {
    return isTaskRunActive(reg) || runs.has(id);
  }
  return runs.has(id);
}

export function runningCount(): number {
  const activeIds = new Set<string>(runs.keys());
  for (const reg of registryStore.activeRuns()) {
    if (reg.kind === "chat") activeIds.add(reg.id);
  }
  return activeIds.size;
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
  const reg = registryStore.runById(id);
  if (reg && isTaskRunActive(reg)) {
    return reg.pending.length;
  }
  return runs.get(id)?.pendingPermissions.length ?? 0;
}

export function beginLiveRun(id: string, nowMs = Date.now()): LiveRun {
  const existing = runs.get(id);
  if (existing) {
    existing.lastEventAtMs = nowMs;
    return existing;
  }
  const reg = registryStore.runById(id);
  const run: LiveRun = {
    chatSessionId: id,
    backendSessionId: reg?.backend_session_id ?? null,
    turnId: reg?.turn_id?.trim() || null,
    busyGen: 0,
    startedAtMs: reg?.started_at_ms ?? nowMs,
    lastEventAtMs: Math.max(nowMs, reg?.updated_at_ms ?? 0),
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
  if (run.backendSessionId) {
    backendToChat.set(run.backendSessionId, id);
  }
  return run;
}

/** Refresh heartbeat timestamp whenever a stream event arrives for this chat. */
export function touchLiveRun(id: string | null | undefined, nowMs = Date.now()): void {
  if (!id) return;
  const run = runs.get(id);
  if (run) run.lastEventAtMs = nowMs;
}

/**
 * Return active runs that have received zero events for at least \`idleThresholdMs\`.
 * Runs waiting on a user permission card (either locally or in TaskRunRegistry)
 * are never treated as stale.
 */
export function findStaleRuns(
  nowMs = Date.now(),
  idleThresholdMs = STALE_RUN_IDLE_MS,
): LiveRun[] {
  const stale: LiveRun[] = [];
  for (const run of runs.values()) {
    const reg = registryStore.runById(run.chatSessionId);
    const waitingInRegistry = Boolean(reg && (reg.status === "waiting_approval" || reg.pending.length > 0));
    if (waitingInRegistry || run.pendingPermissions.length > 0) continue;
    if (nowMs - run.lastEventAtMs >= idleThresholdMs) {
      stale.push(run);
    }
  }
  return stale;
}

export function endLiveRun(id: string): void {
  const run = runs.get(id);
  if (!run) return;
  recordRetiredTurn(id, run.turnId);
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
  if (chatId && (runs.has(chatId) || registryStore.isActive(chatId))) {
    return chatId;
  }
  const fromReg = registryStore.runs().find(
    (r) => r.kind === "chat" && isTaskRunActive(r) && r.backend_session_id === backendId,
  );
  return fromReg ? fromReg.id : null;
}
