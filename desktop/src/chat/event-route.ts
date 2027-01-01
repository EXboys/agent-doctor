/** Keep in sync with `KNOWLEDGE_RUN_PREFIX` in `knowledge-wiki.ts` (avoid importing that module in unit tests). */
const KNOWLEDGE_RUN_PREFIX = "knowledge:";
import {
  bindBackendSession,
  chatIdForBackend,
  isChatRunning,
  isTurnRetired,
  liveRun,
  liveRunByTurnId,
  setLiveRunTurnId,
  taskRunByTurnId,
} from "./live-runs";
import type { RoutedPromptSessionEvent } from "./types";

export type EventDropReason =
  | "knowledge"
  | "retired-turn"
  | "unknown-turn"
  | "unbound"
  | "not-running";

export type EventRoute =
  | { kind: "deliver"; chatSessionId: string }
  | { kind: "drop"; reason: EventDropReason };

/** Strict prompt-session event routing keyed by `turn_id`, with a bound-session fallback. */
export function resolveEventRoute(payload: RoutedPromptSessionEvent): EventRoute {
  const envelopeClientId = payload.client_run_id?.trim();
  if (envelopeClientId?.startsWith(KNOWLEDGE_RUN_PREFIX)) {
    return { kind: "drop", reason: "knowledge" };
  }

  const turnId = payload.turn_id?.trim() || null;
  if (turnId) {
    const active = liveRunByTurnId(turnId);
    if (active) {
      if (payload.type === "started") {
        bindBackendSession(active.chatSessionId, payload.session_id);
      }
      return { kind: "deliver", chatSessionId: active.chatSessionId };
    }
    if (isTurnRetired(turnId)) {
      return { kind: "drop", reason: "retired-turn" };
    }
    const reg = taskRunByTurnId(turnId);
    if (reg) {
      const local = liveRun(reg.id);
      if (local && !local.turnId) {
        setLiveRunTurnId(reg.id, turnId);
        if (payload.type === "started") {
          bindBackendSession(reg.id, payload.session_id);
        }
        return { kind: "deliver", chatSessionId: reg.id };
      }
    }
    return { kind: "drop", reason: "unknown-turn" };
  }

  const mapped = chatIdForBackend(payload.session_id);
  if (mapped && isChatRunning(mapped)) {
    return { kind: "deliver", chatSessionId: mapped };
  }
  return { kind: "drop", reason: mapped ? "not-running" : "unbound" };
}

/** Map a routed event to the chat session id, or null when the event should be ignored. */
export function resolveEventChatId(payload: RoutedPromptSessionEvent): string | null {
  const route = resolveEventRoute(payload);
  return route.kind === "deliver" ? route.chatSessionId : null;
}