const KEY = "agent-doctor-think-level";

/** Lowest first. */
export const THINK_LEVELS = ["quick", "standard", "deep", "max"] as const;
export type ThinkLevel = (typeof THINK_LEVELS)[number];

function isThinkLevel(value: unknown): value is ThinkLevel {
  return THINK_LEVELS.includes(value as ThinkLevel);
}

export function readThinkLevel(): ThinkLevel {
  try {
    const saved = localStorage.getItem(KEY);
    return isThinkLevel(saved) ? saved : "standard";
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

/** Every assistant may take a level. The backend says which ones its route offers. */
export function supportsThinkLevel(runtime: string | null | undefined): boolean {
  return Boolean(runtime?.trim());
}

export function knownThinkLevels(value: unknown): ThinkLevel[] {
  return Array.isArray(value) ? THINK_LEVELS.filter((level) => value.includes(level)) : [];
}

/**
 * The level a route really runs at: the saved one, else the closest lower one.
 * Matches `ThinkPlan::effort` in the backend.
 */
export function effectiveThinkLevel(saved: ThinkLevel, offered: readonly ThinkLevel[]): ThinkLevel {
  const rank = THINK_LEVELS.indexOf(saved);
  for (let i = rank; i >= 0; i -= 1) {
    const level = THINK_LEVELS[i]!;
    if (offered.includes(level)) return level;
  }
  return "standard";
}

/**
 * Voice turns are always quick. Typed turns send the saved choice as is; the
 * backend fits it to the route that turn takes.
 */
export function thinkLevelForTurn(runtime: string, fromVoice: boolean): ThinkLevel | null {
  if (fromVoice) return "quick";
  return supportsThinkLevel(runtime) ? readThinkLevel() : null;
}
