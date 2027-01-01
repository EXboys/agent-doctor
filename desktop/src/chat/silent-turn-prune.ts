/**
 * Prune silent (`NO_REPLY` / `no_change`) scheduled/proactive turns from a
 * session's persisted message list once the turn finishes with nothing to
 * report, and restore `session.updatedAt` so the conversation does not jump to
 * the top of the sidebar.
 *
 * Non-silent runs (including runs with real findings whose phone notification
 * was simply disabled via `notify_off`) are left untouched.
 */
import type { ChatSession } from "./types";

export interface PruneSilentTurnOpts {
  /** Timestamp (ms) captured right before the silent proactive turn started. */
  startedAt: number;
  /** Exact prompt text sent for this silent proactive turn. */
  prompt: string;
  /** Session `updatedAt` captured before this turn began. */
  priorUpdatedAt?: number | null;
  /** Suppression reason from `finalizeProactiveTurn`; only silent reasons prune. */
  reason?: string;
}

const PRUNABLE_REASONS = new Set(["no_change", "empty"]);

export function shouldPruneSuppressedReason(reason: string | undefined): boolean {
  if (reason === undefined) return true;
  return PRUNABLE_REASONS.has(reason);
}

/**
 * Remove the messages appended by a silent proactive turn and restore
 * `session.updatedAt`. Preserves `runtimeThreadId` and all earlier messages
 * (and any follow-up user message sent after this turn began).
 *
 * Returns `true` if at least one message was removed.
 */
export function pruneSilentProactiveTurn(
  session: ChatSession | null | undefined,
  opts: PruneSilentTurnOpts,
): boolean {
  if (!shouldPruneSuppressedReason(opts.reason)) return false;
  if (!session || !Array.isArray(session.messages) || session.messages.length === 0) {
    return false;
  }

  const promptTrimmed = opts.prompt.trim();
  const minAt = opts.startedAt - 2000;

  let startIdx = -1;
  for (let i = session.messages.length - 1; i >= 0; i -= 1) {
    const msg = session.messages[i]!;
    if (msg.role !== "user") continue;
    if (msg.at < minAt) break;
    if (!promptTrimmed || msg.content.trim() === promptTrimmed) {
      startIdx = i;
      break;
    }
  }
  if (startIdx < 0) {
    for (let i = session.messages.length - 1; i >= 0; i -= 1) {
      const msg = session.messages[i]!;
      if (msg.at < minAt) break;
      if (msg.role === "user" && !msg.added) {
        startIdx = i;
        break;
      }
    }
  }
  if (startIdx < 0) return false;

  // Never delete a newer user message typed after this turn opened.
  let endIdx = session.messages.length;
  for (let i = startIdx + 1; i < session.messages.length; i += 1) {
    const msg = session.messages[i]!;
    if (msg.role === "user" && !msg.added) {
      endIdx = i;
      break;
    }
  }

  const removed = endIdx - startIdx;
  if (removed <= 0) return false;

  session.messages.splice(startIdx, removed);
  session.messageCount = session.messages.length;
  if (typeof opts.priorUpdatedAt === "number" && opts.priorUpdatedAt > 0) {
    session.updatedAt = opts.priorUpdatedAt;
  } else {
    const last = session.messages[session.messages.length - 1];
    if (last && typeof last.at === "number" && last.at > 0) {
      session.updatedAt = last.at;
    }
  }
  return true;
}
