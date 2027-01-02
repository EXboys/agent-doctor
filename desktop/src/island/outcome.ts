import { stripMarkdown } from "../chat/format";
import { getLocale } from "../i18n";
import { isTaskRunActive } from "../task-runs-client";
import type { TaskRun } from "../types";
import type { IslandFeedRow } from "./state";
import { agentMeta } from "./task-runs-adapter";
import { isFailedRun, islandFailureText } from "./failure-copy";
import type { TaskEvent } from "../task-runs-client";
import { islandOutcome, type IslandOutcome, type IslandRow } from "./track";

export const COMPLETION_WINDOW_MS = 6000;
const CHIP_PREVIEW = 36;
const CARD_PREVIEW = 88;

export function normalizeReplySummary(text: string, max = CARD_PREVIEW): string {
  const line =
    stripMarkdown(text)
      .split("\n")
      .map((part) => part.replace(/\s+/g, " ").trim())
      .find(Boolean) ?? "";
  if (!line) return "";
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

export function recentTerminalTaskRuns(
  runs: readonly TaskRun[],
  now: number,
  windowMs = COMPLETION_WINDOW_MS,
): TaskRun[] {
  return runs
    .filter((run) => {
      if (run.status !== "succeeded" && run.status !== "failed") return false;
      const at = run.finished_at_ms ?? run.updated_at_ms;
      return at > 0 && now - at <= windowMs;
    })
    .sort((a, b) => (b.finished_at_ms ?? b.updated_at_ms) - (a.finished_at_ms ?? a.updated_at_ms));
}

export function shouldDeferCompletionToApproval(
  runs: readonly TaskRun[],
  rows: readonly IslandFeedRow[],
): boolean {
  if (runs.some((run) => run.status === "waiting_approval" && run.pending.length > 0)) return true;
  return rows.some((row) => row.needsYou);
}

export function mergeCompletionChipTitle(runs: readonly TaskRun[], locale?: "zh" | "en"): string {
  const en = (locale ?? getLocale()) === "en";
  if (!runs.length) return "";
  if (runs.length === 1) return singleCompletionChipTitle(runs[0], en);
  const done = runs.filter((run) => run.status === "succeeded").length;
  const failed = runs.filter((run) => run.status === "failed").length;
  if (failed === 0) {
    return en ? `${done} tasks done` : `${done} 个任务已完成`;
  }
  if (done === 0) {
    return en ? `${failed} tasks failed` : `${failed} 个任务失败`;
  }
  return en ? `${done} done · ${failed} failed` : `${done} 个已完成 · ${failed} 个失败`;
}

function singleCompletionChipTitle(run: TaskRun, en: boolean): string {
  const agent = agentMeta(run.runtime).badge;
  const project = run.workspace_name?.trim();
  if (isFailedRun(run)) {
    // The chip is narrow, so the reason comes first.
    return normalizeReplySummary(islandFailureText(run.summary || run.detail, run.status, en ? "en" : "zh"), CHIP_PREVIEW);
  }
  const summary = normalizeReplySummary(run.summary || run.detail, CHIP_PREVIEW);
  const status =
    run.status === "succeeded"
      ? en
        ? "Done"
        : "已完成"
      : en
        ? "Failed"
        : "失败";
  const bits = [agent];
  if (project) bits.push(project.length > 12 ? `${project.slice(0, 12)}…` : project);
  if (summary) bits.push(summary);
  else bits.push(status);
  return bits.join(" · ");
}

export function outcomeFromTaskRun(
  run: TaskRun,
  feedRows: readonly IslandFeedRow[],
): IslandFeedRow {
  const existing = feedRows.find((row) => row.id === run.id);
  const agent = agentMeta(run.runtime);
  const raw = run.summary || run.detail || existing?.spoken || "";
  const spoken = normalizeReplySummary(isFailedRun(run) ? islandFailureText(raw, run.status) : raw);
  const preview = spoken || existing?.preview || agent.badge;
  const outcome: IslandOutcome = islandOutcome(
    run.status === "succeeded"
      ? "succeeded"
      : run.status === "failed"
        ? "failed"
        : "cancelled",
  );
  return {
    id: run.id,
    agent: existing?.agent ?? agent.name,
    badge: existing?.badge ?? agent.badge,
    runtime: run.runtime,
    project: existing?.project ?? (run.workspace_name?.trim() || undefined),
    preview,
    sent: existing?.sent ?? (run.prompt_preview ?? "").trim(),
    spoken: spoken || existing?.spoken || "",
    at: run.finished_at_ms ?? run.updated_at_ms,
    current: existing?.current ?? false,
    needsYou: false,
    working: false,
    outcome,
    plan: existing?.plan,
    turns: existing?.turns,
  };
}

export function outcomeFeedRows(
  runs: readonly TaskRun[],
  feedRows: readonly IslandFeedRow[],
  now: number,
  windowMs = COMPLETION_WINDOW_MS,
): IslandFeedRow[] {
  if (shouldDeferCompletionToApproval(runs, feedRows)) return [];
  return recentTerminalTaskRuns(runs, now, windowMs).map((run) => outcomeFromTaskRun(run, feedRows));
}

export function islandLingerRich(
  track: { outcome: IslandOutcome },
  row: IslandRow | undefined,
  labels: { done: string; failed: string; stopped: string },
  locale?: "zh" | "en",
): { title: string; tone: "done" | "failed" | "stopped" } {
  if (track.outcome === "failed") {
    const title = row ? singleCompletionChipTitle(asTaskish(row, "failed"), (locale ?? getLocale()) === "en") : labels.failed;
    return { title: title || labels.failed, tone: "failed" };
  }
  if (track.outcome === "stopped") {
    return { title: labels.stopped, tone: "stopped" };
  }
  const title = row
    ? singleCompletionChipTitle(asTaskish(row, "succeeded"), (locale ?? getLocale()) === "en")
    : labels.done;
  return { title: title || labels.done, tone: "done" };
}

function asTaskish(row: IslandRow, status: "succeeded" | "failed"): TaskRun {
  return {
    id: row.id,
    backend_session_id: null,
    owner: "ask",
    kind: "chat",
    runtime: row.runtime,
    cwd: "",
    workspace_name: row.project ?? null,
    source: "chat",
    status,
    phase: status,
    detail: row.spoken || row.preview,
    plan: [],
    steps: [],
    artifacts: [],
    pending: [],
    summary: row.spoken,
    started_at_ms: row.at,
    updated_at_ms: row.at,
    finished_at_ms: row.at,
  };
}

export function hasActiveIslandWork(runs: readonly TaskRun[], activeHint = false): boolean {
  return activeHint || runs.some(isTaskRunActive);
}

export function recentTerminalTaskEvents(events: readonly TaskEvent[], now: number, windowMs = COMPLETION_WINDOW_MS): TaskEvent[] {
  return events.filter((ev) => (ev.kind === "completed" || ev.kind === "failed") && ev.at_ms > 0 && now - ev.at_ms <= windowMs);
}