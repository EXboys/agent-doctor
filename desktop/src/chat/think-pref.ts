const KEY = "agent-doctor-think-level";

export type ThinkLevel = "standard" | "quick";

export function readThinkLevel(): ThinkLevel {
  try {
    return localStorage.getItem(KEY) === "quick" ? "quick" : "standard";
  } catch {
    return "standard";
  }
}

export function writeThinkLevel(level: ThinkLevel): void {
  try {
    localStorage.setItem(KEY, level);
  } catch {
    /* ignore */
  }
}

/**
 * Only Claude Code starts every turn with its own effort. Codex keeps a low
 * effort for the rest of the thread, so switching back would do nothing there.
 */
export function supportsThinkLevel(runtime: string): boolean {
  return runtime === "claude-code";
}

/** Voice turns are always quick. Typed turns follow the person's choice. */
export function wantsQuickTurn(runtime: string, fromVoice: boolean): boolean {
  return fromVoice || (supportsThinkLevel(runtime) && readThinkLevel() === "quick");
}
