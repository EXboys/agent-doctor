import type { TaskRun } from "../types";
import { isFailedRun, islandFailureText } from "./failure-copy";
import { mergeIslandTaskChrome } from "./feed-merge";
import type { IslandFeedRow } from "./state";
import { mergeTaskRunsIntoIslandRows, pendingOwnerId, projectRowsFromTaskRuns } from "./task-runs-adapter";
import type { IslandPending, IslandView } from "./track";

function clip(text: string): string {
  return text.length > 42 ? `${text.slice(0, 42)}…` : text;
}

/** The rows for this frame. The chip title and the list both read them. */
export function islandFeedRows(
  view: Pick<IslandView, "rows">,
  runs: readonly TaskRun[],
  dismissed: ReadonlySet<string>,
  now: number,
  pending: IslandPending | null = null,
): IslandFeedRow[] {
  const base: IslandFeedRow[] = Array.isArray(view.rows) && view.rows.length > 0 ? view.rows : projectRowsFromTaskRuns(runs);
  const merged = runs.length ? mergeTaskRunsIntoIslandRows(base, runs) : base;
  const rows = mergeIslandTaskChrome(merged, runs, dismissed, now);
  const byId = new Map(runs.map((run) => [run.id, run]));
  const owner = pending ? pendingOwnerId(runs, pending) : "";
  const out = rows.map((row) => {
    const run = byId.get(row.id);
    if (!run || !isFailedRun(run) || row.working || row.needsYou) return row;
    const spoken = islandFailureText(run.summary || run.detail || row.spoken, run.status);
    return { ...row, spoken, preview: clip(spoken) };
  });
  // The question card is drawn on the first waiting row, so put its owner there.
  const at = owner ? out.findIndex((row) => row.id === owner) : -1;
  if (at > 0) out.unshift(...out.splice(at, 1));
  return out;
}

/** Only the row that asked gets the question card. */
export function askingRowId(rows: readonly IslandFeedRow[]): string {
  return rows.find((row) => row.needsYou)?.id ?? "";
}
