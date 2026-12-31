import type { TaskRun } from "../types";
import type { IslandView } from "./track";
import { interruptedBarTitle, visibleInterruptedRuns } from "./interrupted";
import { hasActiveIslandWork, mergeCompletionChipTitle, recentTerminalTaskRuns } from "./outcome";
import { shouldDeferCompletionToApproval } from "./outcome";
import type { IslandFeedRow } from "./state";

export type CollapsedTitle = {
  title: string;
  tone?: string;
};

export function resolveCollapsedIslandTitle(input: {
  view: IslandView;
  rows: readonly IslandFeedRow[];
  taskRuns: readonly TaskRun[];
  dismissedInterrupted: ReadonlySet<string>;
  now: number;
  hasResultToast: boolean;
}): CollapsedTitle | null {
  if (input.hasResultToast || input.view.expanded) return null;
  const interrupted = visibleInterruptedRuns(input.taskRuns, input.dismissedInterrupted);
  const waiting = input.rows.some((row) => row.needsYou) || Boolean(input.view.pending);
  const working =
    input.view.tone === "working" ||
    input.view.tone === "waiting" ||
    input.rows.some((row) => row.working) ||
    Boolean(input.view.attention && input.view.tone === "waiting");

  if (waiting || working) return null;

  if (interrupted.length > 0) {
    return { title: interruptedBarTitle(interrupted.length), tone: "waiting" };
  }

  if (input.view.tone === "done" || input.view.tone === "failed" || input.view.tone === "stopped") {
    return null;
  }

  if (shouldDeferCompletionToApproval(input.taskRuns, input.rows)) return null;

  const recent = recentTerminalTaskRuns(input.taskRuns, input.now);
  if (recent.length > 0) {
    const title = mergeCompletionChipTitle(recent);
    const tone = recent.every((run) => run.status === "succeeded")
      ? "done"
      : recent.every((run) => run.status === "failed")
        ? "failed"
        : "done";
    return { title, tone };
  }

  if (!hasActiveIslandWork(input.taskRuns)) return null;
  return null;
}