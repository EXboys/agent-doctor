import { getLocale } from "../i18n";
import { isTaskRunInterrupted } from "../task-runs-client";
import type { TaskRun } from "../types";
import type { IslandFeedRow } from "./state";
import { agentMeta } from "./task-runs-adapter";

const TITLE_CLIP = 44;

function clip(text: string, max = TITLE_CLIP): string {
  const flat = text.replace(/\s+/g, " ").trim();
  if (!flat) return "";
  return flat.length > max ? `${flat.slice(0, max)}…` : flat;
}

export function canResumeTaskRun(run: Pick<TaskRun, "status" | "kind" | "runtime">): boolean {
  return isTaskRunInterrupted(run) && run.kind === "chat" && run.runtime !== "node-pool";
}

export function interruptedBarTitle(count: number, locale?: "zh" | "en"): string {
  const en = (locale ?? getLocale()) === "en";
  if (count <= 0) return "";
  if (count === 1) {
    return en ? "1 task interrupted by restart" : "1 个任务因重启中断";
  }
  return en ? `${count} tasks interrupted by restart` : `${count} 个任务因重启中断`;
}

function rowTitle(run: TaskRun, en: boolean): string {
  const detail = run.detail.trim() || run.summary.trim() || (run.prompt_preview ?? "").trim();
  if (detail) return clip(detail);
  if (run.workspace_name) return clip(run.workspace_name);
  return run.kind === "knowledge"
    ? en
      ? "Knowledge sync"
      : "知识库整理"
    : agentMeta(run.runtime).badge;
}

export function interruptedIslandRows(
  runs: readonly TaskRun[],
  dismissed: ReadonlySet<string> = new Set(),
): IslandFeedRow[] {
  const en = getLocale() === "en";
  return runs
    .filter(isTaskRunInterrupted)
    .filter((run) => !dismissed.has(run.id))
    .map((run) => {
      const agent = agentMeta(run.runtime);
      const preview = rowTitle(run, en);
      return {
        id: run.id,
        agent: agent.name,
        badge: agent.badge,
        runtime: run.runtime,
        project: run.workspace_name?.trim() || undefined,
        preview,
        sent: (run.prompt_preview ?? "").trim() || preview,
        spoken: run.summary.trim() || run.detail.trim(),
        at: run.updated_at_ms,
        current: false,
        needsYou: false,
        working: false,
        interrupted: true,
        plan: run.plan.length ? run.plan.map((item) => ({ text: item.text, state: item.state })) : undefined,
      };
    })
    .sort((a, b) => b.at - a.at);
}

export function visibleInterruptedRuns(
  runs: readonly TaskRun[],
  dismissed: ReadonlySet<string> = new Set(),
): TaskRun[] {
  return runs.filter(isTaskRunInterrupted).filter((run) => !dismissed.has(run.id));
}