import { getLocale, t } from "../i18n";
import type { TaskEvent } from "../task-runs-client";
import type { TaskRun } from "../types";
import { islandFailureShort } from "./failure-copy";
import { interruptedBarTitle, visibleInterruptedRuns } from "./interrupted";
import {
  COMPLETION_WINDOW_MS,
  mergeCompletionChipTitle,
  recentTerminalTaskEvents,
  recentTerminalTaskRuns,
  shouldDeferCompletionToApproval,
} from "./outcome";
import type { IslandFeedRow } from "./state";
import type { IslandView } from "./track";

export interface CollapsedIslandResolution {
  title: string;
  tone?: string;
}

/**
 * Decide the collapsed bar title and tone from TaskRunRegistry state, unified
 * TaskEvents, and interrupted runs without letting lower-priority notices
 * override pending approvals or active work.
 */
export function resolveCollapsedIslandTitle(opts: {
  view: Pick<IslandView, "expanded" | "attention" | "title" | "tone"> & { pending?: IslandView["pending"] };
  rows: readonly IslandFeedRow[];
  taskRuns: readonly TaskRun[];
  taskEvents?: readonly TaskEvent[];
  dismissedInterrupted: ReadonlySet<string>;
  now: number;
  hasResultToast: boolean;
  locale?: "zh" | "en";
}): CollapsedIslandResolution | null {
  const { view, rows, taskRuns, taskEvents = [], dismissedInterrupted, now, hasResultToast, locale } = opts;
  if (view.expanded || hasResultToast) return null;

  const hasApproval =
    view.attention ||
    Boolean(view.pending) ||
    shouldDeferCompletionToApproval(taskRuns, rows);
  if (hasApproval) {
    if (view.title) return null;
    const kind = view.pending?.kind;
    const title =
      kind === "line" || kind === "secret"
        ? t("island.needsReply")
        : kind === "options"
          ? t("island.needsAnswer")
          : t("island.needsConfirm");
    return { title, tone: "waiting" };
  }

  const hasRunning =
    view.tone === "working" ||
    taskRuns.some((run) => run.status === "running") ||
    rows.some((row) => row.working);
  if (hasRunning) {
    return view.title ? null : { title: t("island.stateWorking"), tone: "working" };
  }

  const recentRuns = recentTerminalTaskRuns(taskRuns, now, COMPLETION_WINDOW_MS);
  if (recentRuns.length > 0) {
    const title = mergeCompletionChipTitle(recentRuns, locale);
    const allFailed = recentRuns.every((run) => run.status === "failed");
    return { title, tone: allFailed ? "failed" : "done" };
  }

  const recentEvents = recentTerminalTaskEvents(taskEvents, now, COMPLETION_WINDOW_MS);
  if (recentEvents.length > 0) {
    const en = (locale ?? getLocale()) === "en";
    const done = recentEvents.filter((ev) => ev.kind === "completed").length;
    const failed = recentEvents.filter((ev) => ev.kind === "failed").length;
    const title =
      recentEvents.length === 1
        ? failed
          ? islandFailureShort(recentEvents[0].summary, "failed", locale)
          : recentEvents[0].summary || t("island.done")
        : failed === 0
          ? en ? `${done} tasks done` : `${done} 个任务已完成`
          : done === 0
            ? en ? `${failed} tasks failed` : `${failed} 个任务失败`
            : en ? `${done} done · ${failed} failed` : `${done} 个已完成 · ${failed} 个失败`;
    return { title, tone: done === 0 ? "failed" : "done" };
  }

  // The backend can report the end before this page has the finished task.
  if (view.tone === "done") return { title: t("island.done"), tone: "done" };
  if (view.tone === "failed") return { title: t("island.turnFailed"), tone: "failed" };
  if (view.tone === "stopped") return { title: t("island.turnStopped"), tone: "stopped" };

  const interrupted = visibleInterruptedRuns(taskRuns, dismissedInterrupted);
  if (interrupted.length > 0) {
    return {
      title: interruptedBarTitle(interrupted.length, locale),
      tone: "waiting",
    };
  }

  return null;
}
