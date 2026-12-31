import type {
  AgentMemoryCompareReport,
  AgentMemorySyncRequest,
  MemoryCompareEntry,
  MemoryEntryStatus,
  MemorySyncItem,
  MemorySyncTargetAction,
} from "../ipc";

export type MemoryFilter = "all" | MemoryEntryStatus;

export function filterMemoryEntries(
  entries: MemoryCompareEntry[],
  filter: MemoryFilter,
  query = "",
): MemoryCompareEntry[] {
  const needle = query.trim().toLowerCase();
  return entries.filter((entry) => {
    if (filter !== "all" && entry.status !== filter) return false;
    if (!needle) return true;
    if (entry.heading.toLowerCase().includes(needle)) return true;
    return entry.occurrences.some(
      (occ) =>
        occ.rawText.toLowerCase().includes(needle) ||
        occ.runtimeLabel.toLowerCase().includes(needle) ||
        occ.sourceLabel.toLowerCase().includes(needle),
    );
  });
}

export function defaultSourceRuntimeForEntry(
  entry: MemoryCompareEntry,
  preferredRuntime?: string | null,
): string {
  if (
    preferredRuntime &&
    entry.occurrences.some((occ) => occ.runtime === preferredRuntime)
  ) {
    return preferredRuntime;
  }
  return entry.occurrences[0]?.runtime ?? "";
}

export function defaultTargetRuntimesForSelection(
  report: AgentMemoryCompareReport,
  selected: MemorySyncItem[],
): string[] {
  if (!selected.length) return [];
  const available = new Set(
    report.runtimes.filter((rt) => rt.available).map((rt) => rt.runtime),
  );
  const targets = new Set<string>();
  const byId = new Map(report.entries.map((entry) => [entry.id, entry]));

  for (const item of selected) {
    const entry = byId.get(item.entryId);
    if (!entry) continue;
    if (entry.status === "diverged") {
      for (const rt of available) {
        if (rt !== item.sourceRuntime) targets.add(rt);
      }
    } else {
      for (const rt of entry.missingIn) {
        if (available.has(rt) && rt !== item.sourceRuntime) targets.add(rt);
      }
    }
  }
  return [...targets];
}

export function buildSyncRequest(
  workspaceName: string | null,
  selected: MemorySyncItem[],
  targetRuntimes: string[],
): AgentMemorySyncRequest | null {
  const cleanItems = selected.filter(
    (item) => item.entryId.trim() && item.sourceRuntime.trim(),
  );
  const cleanTargets = [...new Set(targetRuntimes.map((t) => t.trim()).filter(Boolean))];
  if (!cleanItems.length || !cleanTargets.length) return null;
  return {
    workspaceName: workspaceName?.trim() || null,
    items: cleanItems,
    targetRuntimes: cleanTargets,
  };
}

export function formatStatusLabel(status: MemoryEntryStatus, zh: boolean): string {
  if (status === "diverged") return zh ? "有差异" : "Diverged";
  if (status === "unique") return zh ? "仅单端" : "Unique";
  return zh ? "共用" : "Shared";
}

export function formatActionLabel(action: MemorySyncTargetAction, zh: boolean): string {
  if (action === "create") return zh ? "新建文件" : "Create file";
  if (action === "update") return zh ? "更新文件" : "Update file";
  return zh ? "已一致，无需写入" : "Already synced";
}
