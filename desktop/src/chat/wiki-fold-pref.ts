const STORAGE_KEY = "ad.ask.wikiCollapsed";

type FoldMap = Record<string, string[]>;

function readMap(): FoldMap {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object") return {};
    const next: FoldMap = {};
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (!Array.isArray(value)) continue;
      next[key] = value.filter((item): item is string => typeof item === "string");
    }
    return next;
  } catch {
    return {};
  }
}

export function readCollapsedFolders(scopeKey: string): Set<string> {
  return new Set(readMap()[scopeKey] ?? []);
}

export function writeCollapsedFolders(scopeKey: string, folders: Set<string>): void {
  const map = readMap();
  const list = [...folders];
  if (list.length) map[scopeKey] = list;
  else delete map[scopeKey];
  try {
    if (Object.keys(map).length) localStorage.setItem(STORAGE_KEY, JSON.stringify(map));
    else localStorage.removeItem(STORAGE_KEY);
  } catch {
    /* ignore */
  }
}
