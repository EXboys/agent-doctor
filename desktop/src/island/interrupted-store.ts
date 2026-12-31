const STORAGE_KEY = "agent-doctor.island.interrupted-dismissed";

function readRaw(): string[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is string => typeof item === "string" && item.trim().length > 0);
  } catch {
    return [];
  }
}

export function readDismissedInterruptedIds(): Set<string> {
  return new Set(readRaw());
}

export function dismissInterruptedTask(id: string): void {
  const trimmed = id.trim();
  if (!trimmed || typeof localStorage === "undefined") return;
  const next = readDismissedInterruptedIds();
  next.add(trimmed);
  localStorage.setItem(STORAGE_KEY, JSON.stringify([...next]));
}

export function clearDismissedInterruptedForTests(): void {
  if (typeof localStorage === "undefined") return;
  localStorage.removeItem(STORAGE_KEY);
}