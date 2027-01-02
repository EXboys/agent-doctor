import { listen } from "@tauri-apps/api/event";
import { listTaskRuns } from "./ipc";
import type { TaskRun, TaskRunSnapshot } from "./types";

export const TASK_RUNS_CHANGED_EVENT = "task-runs-changed";

export type TaskEventKind = "completed" | "failed" | "waiting_approval" | "interrupted";

export interface TaskEvent {
  id: string;
  kind: TaskEventKind;
  run_id: string;
  runtime: string;
  status: TaskRun["status"];
  workspace_name?: string | null;
  summary: string;
  request_id?: string | null;
  at_ms: number;
}

export function isTaskRunActive(run: Pick<TaskRun, "status"> | null | undefined): boolean {
  return Boolean(run && (run.status === "running" || run.status === "waiting_approval"));
}

export interface TaskRunStoreClient {
  /** Apply a snapshot only when its version is strictly newer. Returns true if applied. */
  apply(snapshot: TaskRunSnapshot | null | undefined): boolean;
  version(): number;
  snapshot(): TaskRunSnapshot;
  runs(): TaskRun[];
  events(): TaskEvent[];
  activeRuns(): TaskRun[];
  runById(id: string | null | undefined): TaskRun | undefined;
  isActive(id: string | null | undefined): boolean;
}

/** Pure, version-guarded in-memory projection of Rust's TaskRunRegistry. */
export function createTaskRunStore(): TaskRunStoreClient {
  let lastVersion = -1;
  let currentRuns: TaskRun[] = [];
  let currentEvents: TaskEvent[] = [];
  let byId = new Map<string, TaskRun>();

  return {
    apply(snapshot) {
      if (!snapshot || typeof snapshot.version !== "number" || !Array.isArray(snapshot.runs)) {
        return false;
      }
      if (snapshot.version <= lastVersion) {
        return false;
      }
      lastVersion = snapshot.version;
      currentRuns = snapshot.runs;
      currentEvents = Array.isArray(snapshot.events) ? snapshot.events : [];
      byId = new Map(currentRuns.map((run) => [run.id, run]));
      return true;
    },
    version() {
      return lastVersion < 0 ? 0 : lastVersion;
    },
    snapshot() {
      return {
        version: lastVersion < 0 ? 0 : lastVersion,
        runs: currentRuns,
        events: currentEvents,
      };
    },
    runs() {
      return currentRuns;
    },
    events() {
      return currentEvents;
    },
    activeRuns() {
      return currentRuns.filter(isTaskRunActive);
    },
    runById(id) {
      if (!id) return undefined;
      return byId.get(id);
    },
    isActive(id) {
      if (!id) return false;
      return isTaskRunActive(byId.get(id));
    },
  };
}

/**
 * Subscribe to `task-runs-changed` BEFORE fetching `listTaskRuns` so no update
 * between listen and initial fetch can be lost, and older versions are dropped.
 */
export async function subscribeTaskRuns(
  onSnapshot: (snapshot: TaskRunSnapshot) => void,
  store: TaskRunStoreClient = createTaskRunStore(),
): Promise<() => void> {
  let disposed = false;
  const deliver = (snap: TaskRunSnapshot | null | undefined) => {
    if (disposed) return;
    if (store.apply(snap)) {
      onSnapshot(store.snapshot());
    }
  };

  let unlisten: (() => void) | null = null;
  try {
    unlisten = await listen<TaskRunSnapshot>(TASK_RUNS_CHANGED_EVENT, (event) => {
      deliver(event.payload);
    });
  } catch {
    unlisten = null;
  }

  try {
    const initial = await listTaskRuns();
    deliver(initial);
  } catch {
    /* keep listener active for later updates */
  }

  try {
    const { reattachExecHostTurns } = await import("./ipc/chat");
    void reattachExecHostTurns();
  } catch {
    /* exec host optional in tests / non-tauri shells */
  }

  return () => {
    disposed = true;
    unlisten?.();
  };
}

export const MAX_HOME_RECENT_RUNS = 6;

export interface HomeTasksSummary {
  visible: boolean;
  active: TaskRun[];
  waiting: TaskRun[];
  /** Tasks that were running when the app stopped. Never resumed automatically. */
  interrupted: TaskRun[];
  recent: TaskRun[];
  rows: TaskRun[];
}

export function isTaskRunInterrupted(run: Pick<TaskRun, "status"> | null | undefined): boolean {
  return Boolean(run && run.status === "interrupted");
}

export function summarizeHomeTasks(runs: readonly TaskRun[]): HomeTasksSummary {
  const active = runs.filter(isTaskRunActive);
  const waiting = active.filter((run) => run.status === "waiting_approval");
  const interrupted = runs.filter(isTaskRunInterrupted);
  const recent = runs
    .filter((run) => !isTaskRunActive(run) && !isTaskRunInterrupted(run))
    .slice(0, MAX_HOME_RECENT_RUNS);
  const rows = [...active, ...interrupted, ...recent];
  return {
    visible: rows.length > 0,
    active,
    waiting,
    interrupted,
    recent,
    rows,
  };
}
