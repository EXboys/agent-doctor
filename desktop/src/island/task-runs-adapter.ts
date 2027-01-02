import { isTaskRunActive } from "../task-runs-client";
import type { TaskRun } from "../types";
import type { IslandFeedRow } from "./state";
import type { IslandPending, IslandPendingKind } from "./track";

const AGENT_LABELS: Record<string, { name: string; badge: string }> = {
  "claude-code": { name: "Claude Code", badge: "Claude" },
  codex: { name: "Codex", badge: "Codex" },
  hermes: { name: "Hermes", badge: "Hermes" },
  openclaw: { name: "OpenClaw", badge: "OpenClaw" },
  "deepseek-harness": { name: "DeepSeek", badge: "DeepSeek" },
  doctor: { name: "Agent Doctor", badge: "Doctor" },
  "node-pool": { name: "Node Pool", badge: "Pool" },
};

export function agentMeta(runtime: string): { name: string; badge: string } {
  return AGENT_LABELS[runtime] ?? { name: runtime || "Agent", badge: runtime || "Agent" };
}

function pendingKind(mode: string): IslandPendingKind {
  if (mode === "line") return "line";
  if (mode === "secret") return "secret";
  if (mode === "options") return "options";
  return "choice";
}

export function projectPendingFromTaskRun(run: TaskRun, index = 0): IslandPending | null {
  const first = run.pending[index];
  if (!first) return null;
  return {
    kind: pendingKind(first.input_mode),
    requestId: first.request_id,
    sessionId: first.session_id,
    title: "",
    detail: first.detail,
    inputJson: first.input_json,
    tool: first.tool_name,
  };
}

export function resolveActivePendingFromTaskRuns(
  runs: readonly TaskRun[],
  fallback: IslandPending | null,
): IslandPending | null {
  const all = waitingRequests(runs).map((item) => item.pending);
  if (all.length) {
    // Same order as the backend: a question outranks Allow/Deny, and the one
    // the backend chose stays on screen.
    const chosen = all.find((item) => item.requestId === fallback?.requestId && item.sessionId === fallback.sessionId);
    const question = all.find((item) => item.kind !== "choice");
    if (chosen && (chosen.kind !== "choice" || !question)) return chosen;
    return question ?? all[0];
  }
  // When registry reports active runs with zero pending approvals, clear stale fallback.
  if (runs.some(isTaskRunActive)) return null;
  return fallback;
}

function waitingRequests(runs: readonly TaskRun[]): { runId: string; pending: IslandPending }[] {
  return runs
    .filter((run) => run.status === "waiting_approval")
    .flatMap((run) =>
      run.pending.flatMap((_, index) => {
        const pending = projectPendingFromTaskRun(run, index);
        return pending ? [{ runId: run.id, pending }] : [];
      }),
    );
}

export function pendingOwnerId(runs: readonly TaskRun[], pending: IslandPending): string {
  const match = waitingRequests(runs).find(
    (item) => item.pending.requestId === pending.requestId && item.pending.sessionId === pending.sessionId,
  );
  return match?.runId ?? "";
}

function rowRank(row: IslandFeedRow): number {
  if (row.needsYou) return 2;
  if (row.working) return 1;
  return 0;
}

/**
 * Overlay authoritative TaskRunRegistry live states onto Island feed rows.
 * Existing rows keep their titles, previews, and turns from publish.ts/backing.ts;
 * active runs missing from baseRows are synthesized so Island reflects them immediately.
 */
export function mergeTaskRunsIntoIslandRows(
  baseRows: readonly IslandFeedRow[],
  runs: readonly TaskRun[],
): IslandFeedRow[] {
  if (!runs.length) return [...baseRows];
  const byId = new Map<string, TaskRun>();
  for (const run of runs) {
    if (run.kind === "chat") byId.set(run.id, run);
  }

  const seen = new Set<string>();
  const merged: IslandFeedRow[] = baseRows.map((row) => {
    const run = byId.get(row.id);
    if (!run) return row;
    seen.add(row.id);
    const needsYou = run.status === "waiting_approval";
    const working = run.status === "running";
    return {
      ...row,
      needsYou,
      working,
      plan: run.plan.length ? run.plan : row.plan,
      at: Math.max(row.at, run.updated_at_ms),
      project: row.project ?? (run.workspace_name || undefined),
    };
  });

  for (const run of byId.values()) {
    if (seen.has(run.id) || !isTaskRunActive(run)) continue;
    const agent = agentMeta(run.runtime);
    const preview = run.detail.trim() || run.workspace_name || agent.name;
    merged.push({
      id: run.id,
      agent: agent.name,
      badge: agent.badge,
      runtime: run.runtime,
      project: run.workspace_name || undefined,
      preview: preview.length > 42 ? `${preview.slice(0, 42)}…` : preview,
      sent: "",
      spoken: run.detail.trim(),
      at: run.updated_at_ms,
      current: false,
      needsYou: run.status === "waiting_approval",
      working: run.status === "running",
      plan: run.plan.length ? run.plan : undefined,
    });
  }

  return merged.sort((a, b) => rowRank(b) - rowRank(a) || b.at - a.at);
}

export function projectRowsFromTaskRuns(runs: readonly TaskRun[]): IslandFeedRow[] {
  return runs
    .filter((run) => run.kind === "chat")
    .map((run) => {
      const agent = agentMeta(run.runtime);
      const sent = (run.prompt_preview ?? "").trim();
      const spoken = run.summary.trim() || run.detail.trim();
      const previewSrc = spoken || sent || run.workspace_name || agent.name;
      return {
        id: run.id,
        agent: agent.name,
        badge: agent.badge,
        runtime: run.runtime,
        project: run.workspace_name?.trim() || undefined,
        preview: previewSrc.length > 42 ? `${previewSrc.slice(0, 42)}…` : previewSrc,
        sent,
        spoken,
        at: run.updated_at_ms,
        current: false,
        needsYou: run.status === "waiting_approval",
        working: run.status === "running",
        plan: run.plan.length ? run.plan : undefined,
      };
    })
    .sort((a, b) => rowRank(b) - rowRank(a) || b.at - a.at);
}
