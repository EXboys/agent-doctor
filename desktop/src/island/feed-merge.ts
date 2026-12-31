import type { IslandFeedRow } from "./state";
import { interruptedIslandRows } from "./interrupted";
import { outcomeFeedRows } from "./outcome";
import type { TaskRun } from "../types";

function rowRank(row: IslandFeedRow): number {
  if (row.needsYou) return 4;
  if (row.working) return 3;
  if (row.interrupted) return 2;
  if (row.outcome) return 0;
  return 1;
}

/** Merge interrupted and recent outcome cards into the island feed without hiding active work. */
export function mergeIslandTaskChrome(
  baseRows: readonly IslandFeedRow[],
  runs: readonly TaskRun[],
  dismissedInterrupted: ReadonlySet<string>,
  now: number,
): IslandFeedRow[] {
  const byId = new Map<string, IslandFeedRow>();
  for (const row of baseRows) {
    if (!row.outcome && !row.interrupted) byId.set(row.id, row);
  }
  const interrupted = interruptedIslandRows(runs, dismissedInterrupted);
  for (const row of interrupted) byId.set(row.id, row);

  const mergedBase = [...byId.values()];
  const outcomes = outcomeFeedRows(runs, mergedBase, now);
  const outcomeIds = new Set(outcomes.map((row) => row.id));
  const withoutStaleOutcomes = mergedBase.filter((row) => !outcomeIds.has(row.id) || row.needsYou || row.working);
  const combined = [...withoutStaleOutcomes];
  for (const row of outcomes) {
    if (!combined.some((item) => item.id === row.id)) combined.push(row);
    else {
      const idx = combined.findIndex((item) => item.id === row.id);
      if (idx >= 0) combined[idx] = { ...combined[idx], ...row, needsYou: combined[idx].needsYou, working: combined[idx].working };
    }
  }
  return combined.sort((a, b) => rowRank(b) - rowRank(a) || b.at - a.at);
}