/**
 * Remember the user prompt that led to a chat failure, so "再问一次" can
 * resend it without making the beginner retype.
 */

const pendingBySession = new Map<string, string>();

/** Store the plain user text for a failed turn (no mention scaffolding). */
export function rememberFailurePrompt(sessionId: string, text: string): void {
  const trimmed = text.trim();
  if (!sessionId || !trimmed) return;
  pendingBySession.set(sessionId, trimmed);
}

export function peekFailurePrompt(sessionId: string): string | null {
  const text = pendingBySession.get(sessionId)?.trim() ?? "";
  return text || null;
}

export function clearFailurePrompt(sessionId: string): void {
  pendingBySession.delete(sessionId);
}

/** Prefer the remembered failure text; else the last user message on the session. */
export function resolveFailureRetryPrompt(
  sessionId: string,
  lastUserMessage?: string | null,
): string | null {
  return peekFailurePrompt(sessionId) ?? (lastUserMessage?.trim() || null);
}
