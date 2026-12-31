import { DOCTOR_RUNTIME_ID } from "../agent-tiles";
import type { DoctorReport, RuntimeDoctorResult, TaskRun } from "../types";

export type DockRingStatus = "waiting" | "running" | "danger" | "ready" | "warning" | "idle";

export interface DockAgentItem {
  id: string;
  label: string;
  status: DockRingStatus;
  /** Real context-window usage fraction in [0, 1] (0 for empty/no session). */
  progress: number;
  /** Real context-window usage percentage in [0, 100]. */
  contextPct: number;
  installed: boolean;
  activeRuns: number;
  tooltip: string;
}

export interface DockCatalogEntry {
  id: string;
  label: string;
  ask: boolean;
}

const PREFERRED_ORDER = [
  "claude-code",
  "codex",
  "hermes",
  "openclaw",
  "deepseek-harness",
  "cursor",
  "pi",
  DOCTOR_RUNTIME_ID,
] as const;

const MAX_DOCK_AGENTS = 8;
const COLLAPSED_DOCK_AGENTS = 3;

function runtimeRank(id: string): number {
  const idx = PREFERRED_ORDER.indexOf(id as (typeof PREFERRED_ORDER)[number]);
  return idx === -1 ? 100 : idx;
}

function clampPct(value: number | undefined): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return 0;
  return Math.min(100, Math.round(value));
}

function healthNote(rt: RuntimeDoctorResult | undefined, id: string, zh: boolean): string {
  if (id === DOCTOR_RUNTIME_ID) return zh ? "就绪" : "Ready";
  if (!rt || !rt.installed) return zh ? "未安装" : "Not installed";
  if (rt.incomplete_install) return zh ? "待修复" : "Needs repair";
  const hasGateway = Boolean(rt.profile?.gateway_url?.trim());
  const hasKey = Boolean(rt.profile?.key_source?.trim());
  if ((hasGateway && !hasKey) || (!hasGateway && hasKey)) {
    return zh ? "待配置" : "Needs setup";
  }
  return zh ? "就绪" : "Ready";
}

/**
 * Derive the vertical dock's agent items from real doctor results, runtime
 * catalog entries, live task runs, and each runtime's real context-window %
 * (matching the chat window's context-meter 1-to-1).
 */
export function buildDockAgents(args: {
  report: DoctorReport | null;
  catalog: DockCatalogEntry[];
  runs: TaskRun[];
  contextByRuntime?: Record<string, number>;
  lastUsedByRuntime?: Record<string, number>;
  activeRuntime?: string | null;
  zh: boolean;
}): DockAgentItem[] {
  const { report, catalog, runs, contextByRuntime = {}, lastUsedByRuntime = {}, activeRuntime = null, zh } = args;
  const byId = new Map<string, RuntimeDoctorResult>();
  for (const rt of report?.runtimes ?? []) {
    byId.set(rt.id, rt);
  }
  const labelById = new Map<string, string>();
  for (const entry of catalog) {
    labelById.set(entry.id, entry.label);
  }
  for (const rt of report?.runtimes ?? []) {
    if (!labelById.has(rt.id)) labelById.set(rt.id, rt.display_name || rt.id);
  }
  labelById.set(DOCTOR_RUNTIME_ID, zh ? "智能体管家" : "Agent Doctor");

  const activeByRuntime = new Map<string, { running: number; waiting: number }>();
  for (const run of runs) {
    if (run.status !== "running" && run.status !== "waiting_approval") continue;
    const cur = activeByRuntime.get(run.runtime) ?? { running: 0, waiting: 0 };
    if (run.status === "waiting_approval") cur.waiting += 1;
    else cur.running += 1;
    activeByRuntime.set(run.runtime, cur);
  }

  const candidateIds = new Set<string>();
  for (const rt of report?.runtimes ?? []) {
    if (rt.installed) candidateIds.add(rt.id);
  }
  for (const id of activeByRuntime.keys()) {
    candidateIds.add(id);
  }

  if (candidateIds.size === 0) {
    const askable = catalog.filter((c) => c.ask).map((c) => c.id);
    const fallback = askable.length ? askable : ["claude-code", "codex", "hermes"];
    for (const id of fallback.slice(0, 3)) candidateIds.add(id);
  }

  // Always keep the built-in Agent Doctor assistant accessible from the dock.
  candidateIds.add(DOCTOR_RUNTIME_ID);

  const activityPriority = (id: string): number => {
    const live = activeByRuntime.get(id);
    if (!live) return 2;
    return live.waiting > 0 ? 0 : 1;
  };

  const sorted = [...candidateIds]
    .sort((a, b) => {
      const aPri = activityPriority(a);
      const bPri = activityPriority(b);
      if (aPri !== bPri) return aPri - bPri;
      const aInst = a === DOCTOR_RUNTIME_ID || byId.get(a)?.installed ? 0 : 1;
      const bInst = b === DOCTOR_RUNTIME_ID || byId.get(b)?.installed ? 0 : 1;
      if (aInst !== bInst) return aInst - bInst;
      const aUsed = lastUsedByRuntime[a] ?? 0;
      const bUsed = lastUsedByRuntime[b] ?? 0;
      if (aUsed !== bUsed) return bUsed - aUsed;
      return runtimeRank(a) - runtimeRank(b) || a.localeCompare(b);
    })
;
  const picked = sorted.slice(0, MAX_DOCK_AGENTS);
  if (!picked.includes(DOCTOR_RUNTIME_ID) && sorted.includes(DOCTOR_RUNTIME_ID)) {
    picked[picked.length - 1] = DOCTOR_RUNTIME_ID;
  }
  if (activeRuntime && !picked.includes(activeRuntime) && sorted.includes(activeRuntime)) {
    const slot = picked[picked.length - 1] === DOCTOR_RUNTIME_ID && picked.length > 1
      ? picked.length - 2
      : picked.length - 1;
    picked[slot] = activeRuntime;
  }

  return picked.map((id) => {
    const rt = byId.get(id);
    const live = activeByRuntime.get(id);
    const label = labelById.get(id) ?? id;
    const contextPct = clampPct(contextByRuntime[id]);
    const progress = contextPct / 100;

    let status: DockRingStatus;
    let stateText: string;
    if (live && live.waiting > 0) {
      status = "waiting";
      stateText = zh ? "等待确认" : "Needs approval";
    } else if (live && live.running > 0) {
      status = "running";
      stateText = zh ? "运行中" : "Running";
    } else if (contextPct >= 90) {
      status = "danger";
      stateText = healthNote(rt, id, zh);
    } else if (contextPct >= 75) {
      status = "warning";
      stateText = healthNote(rt, id, zh);
    } else if (contextPct > 0) {
      status = "ready";
      stateText = healthNote(rt, id, zh);
    } else {
      status = "idle";
      stateText = healthNote(rt, id, zh);
    }

    const activeRuns = (live?.running ?? 0) + (live?.waiting ?? 0);
    const ctxText = zh ? `上下文 ${contextPct}%` : `Context ${contextPct}%`;
    return {
      id,
      label,
      status,
      progress,
      contextPct,
      installed: id === DOCTOR_RUNTIME_ID || Boolean(rt?.installed),
      activeRuns,
      tooltip: `${label} · ${ctxText} · ${stateText}`,
    };
  });
}

/** Keep up to 3 top-priority (active or most recently used) agents when collapsed. */
export function visibleDockAgents(items: DockAgentItem[], collapsed: boolean): DockAgentItem[] {
  if (!collapsed) return items;
  return items.slice(0, COLLAPSED_DOCK_AGENTS);
}

/** Calculate the logical window height for the vertical capsule. */
export function computeDockWindowHeight(agentCount: number, collapsed = false): number {
  const cap = collapsed ? COLLAPSED_DOCK_AGENTS : MAX_DOCK_AGENTS;
  const count = Math.max(1, Math.min(agentCount, cap));
  return Math.max(190, Math.min(600, 190 + count * 50));
}
