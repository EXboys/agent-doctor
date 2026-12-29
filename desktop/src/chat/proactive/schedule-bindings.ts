/**
 * Local per-schedule binding to a specific project (workspace) and agent (runtime).
 * Authoritative storage lives in Rust SQLite (`settings.db`); an in-memory cache
 * keeps synchronous reads zero-latency, and legacy `localStorage` bindings migrate
 * smoothly on first hydration.
 */

import { proactiveScheduleBindingsSave, type ScheduleBindingRecord } from "../../ipc";

export type ScheduleBinding = ScheduleBindingRecord;

export const SCHEDULE_BINDINGS_KEY = "agent-doctor.schedule.bindings.v1";

type BindingMap = Record<string, ScheduleBinding>;

let memoryMap: BindingMap | null = null;
let saveToDb: (bindings: BindingMap) => Promise<unknown> = (bindings) =>
  proactiveScheduleBindingsSave(bindings);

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

function normalizeMap(rawMap: Record<string, Partial<ScheduleBinding>>): BindingMap {
  const out: BindingMap = {};
  for (const [key, val] of Object.entries(rawMap)) {
    const cleanKey = key.trim();
    if (!cleanKey || !val || typeof val !== "object") continue;
    const projectName = typeof val.projectName === "string" ? val.projectName.trim() : "";
    const runtime = typeof val.runtime === "string" ? val.runtime.trim() : "";
    if (projectName || runtime) {
      out[cleanKey] = { projectName, runtime };
    }
  }
  return out;
}

function readLegacyLocalStorage(): BindingMap {
  const store = safeStorage();
  if (!store) return {};
  try {
    const raw = store.getItem(SCHEDULE_BINDINGS_KEY);
    if (!raw) return {};
    return normalizeMap(JSON.parse(raw) as Record<string, Partial<ScheduleBinding>>);
  } catch {
    return {};
  }
}

function mirrorToLocalStorage(map: BindingMap): void {
  const store = safeStorage();
  if (!store) return;
  try {
    store.setItem(SCHEDULE_BINDINGS_KEY, JSON.stringify(map));
  } catch {
    /* ignore quota errors */
  }
}

function readMap(): BindingMap {
  if (memoryMap) return memoryMap;
  memoryMap = readLegacyLocalStorage();
  return memoryMap;
}

function writeMap(map: BindingMap, syncDb = true): void {
  const normalized = normalizeMap(map);
  memoryMap = normalized;
  mirrorToLocalStorage(normalized);
  if (syncDb) {
    void saveToDb(normalized).catch(() => {});
  }
}

/**
 * Hydrate in-memory bindings from Rust SQLite (`settings.db`).
 * If SQLite is empty while legacy `localStorage` has bindings, migrates them
 * once to SQLite automatically.
 */
export function hydrateScheduleBindingsFromDb(
  dbBindings: BindingMap,
): { migrated: boolean; count: number } {
  const normalizedDb = normalizeMap(dbBindings);
  const localMap = readMap();
  const dbCount = Object.keys(normalizedDb).length;
  const localCount = Object.keys(localMap).length;

  if (dbCount === 0 && localCount > 0) {
    memoryMap = localMap;
    void saveToDb(localMap).catch(() => {});
    return { migrated: true, count: localCount };
  }
  // SQLite is authoritative; preserve any local keys missing from DB.
  let mergedDirty = false;
  const merged: BindingMap = { ...normalizedDb };
  for (const [k, v] of Object.entries(localMap)) {
    if (!merged[k]) {
      merged[k] = v;
      mergedDirty = true;
    }
  }
  memoryMap = merged;
  mirrorToLocalStorage(merged);
  if (mergedDirty) {
    void saveToDb(merged).catch(() => {});
  }
  return { migrated: false, count: Object.keys(merged).length };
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
  const map = { ...readMap() };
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
  const map = { ...readMap() };
  const idKey = normalizeScheduleId(scheduleId);
  const chatKey = chat ? normalizeScheduleId(chat) : "";
  if (idKey) delete map[idKey];
  if (chatKey) delete map[chatKey];
  writeMap(map);
}

export function setScheduleBindingsDbSaverForTest(
  saver?: (bindings: BindingMap) => Promise<unknown>,
): void {
  saveToDb = saver ?? ((bindings) => proactiveScheduleBindingsSave(bindings));
}

export function resetScheduleBindingsForTest(): void {
  memoryMap = null;
  saveToDb = (bindings) => proactiveScheduleBindingsSave(bindings);
  const store = safeStorage();
  try {
    store?.removeItem(SCHEDULE_BINDINGS_KEY);
  } catch {
    /* ignore */
  }
}
