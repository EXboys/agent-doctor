/**
 * Local per-schedule binding to a specific project (workspace) and agent (runtime).
 * Hub schedules are shared across devices, while workspace paths and installed
 * agents live on each computer — so bindings are stored locally and applied
 * automatically whenever a scheduled turn (`sched-<id>`) starts on this machine.
 */

export type ScheduleBinding = {
  /** Workspace/project name from workspaces.json, or "" to follow default project. */
  projectName: string;
  /** Runtime/agent id (e.g. "claude-code", "codex", "doctor"), or "" to follow default. */
  runtime: string;
};

export const SCHEDULE_BINDINGS_KEY = "agent-doctor.schedule.bindings.v1";

type BindingMap = Record<string, ScheduleBinding>;

function safeStorage(): Storage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

function normalizeScheduleId(raw: string): string {
  return raw
    .trim()
    .replace(/^phone:/, "")
    .replace(/^sched-/, "");
}

function readMap(): BindingMap {
  const store = safeStorage();
  if (!store) return {};
  try {
    const raw = store.getItem(SCHEDULE_BINDINGS_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, Partial<ScheduleBinding>>;
    const out: BindingMap = {};
    for (const [key, val] of Object.entries(parsed)) {
      if (!val || typeof val !== "object") continue;
      const projectName = typeof val.projectName === "string" ? val.projectName.trim() : "";
      const runtime = typeof val.runtime === "string" ? val.runtime.trim() : "";
      if (projectName || runtime) {
        out[key] = { projectName, runtime };
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeMap(map: BindingMap): void {
  const store = safeStorage();
  if (!store) return;
  try {
    store.setItem(SCHEDULE_BINDINGS_KEY, JSON.stringify(map));
  } catch {
    /* ignore quota errors */
  }
}

export function getScheduleBinding(scheduleId: string, chat?: string): ScheduleBinding | null {
  const map = readMap();
  const idKey = normalizeScheduleId(scheduleId);
  if (idKey && map[idKey]) return map[idKey]!;
  const chatKey = chat ? normalizeScheduleId(chat) : "";
  if (chatKey && map[chatKey]) return map[chatKey]!;
  return null;
}

export function getScheduleBindingForChat(chat: string): ScheduleBinding | null {
  const key = normalizeScheduleId(chat);
  if (!key) return null;
  const map = readMap();
  return map[key] ?? null;
}

export function saveScheduleBinding(
  scheduleId: string,
  binding: ScheduleBinding,
  chat?: string,
): void {
  const map = readMap();
  const projectName = binding.projectName.trim();
  const runtime = binding.runtime.trim();
  const keys = Array.from(
    new Set([normalizeScheduleId(scheduleId), chat ? normalizeScheduleId(chat) : ""].filter(Boolean)),
  );
  if (keys.length === 0) return;

  if (!projectName && !runtime) {
    for (const k of keys) delete map[k];
  } else {
    for (const k of keys) map[k] = { projectName, runtime };
  }
  writeMap(map);
}

export function deleteScheduleBinding(scheduleId: string, chat?: string): void {
  const map = readMap();
  const idKey = normalizeScheduleId(scheduleId);
  const chatKey = chat ? normalizeScheduleId(chat) : "";
  if (idKey) delete map[idKey];
  if (chatKey) delete map[chatKey];
  writeMap(map);
}
