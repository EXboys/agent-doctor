/**
 * Local persistence for pending DailyPlans (keyed by normalized channel key).
 * Expired plans are cleaned lazily on read and never auto-executed.
 */

import { expirePlanIfNeeded } from "./plan";
import type { DailyPlan } from "./types";

const STORAGE_KEY = "agent-doctor.proactive.plans.v1";

type StoredPlans = Record<string, DailyPlan>;

function normalizeKey(channelKey: string): string {
  const trimmed = channelKey.trim();
  if (!trimmed) return "default";
  return trimmed.replace(/^phone:/, "");
}

function readAll(): StoredPlans {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" ? (parsed as StoredPlans) : {};
  } catch {
    return {};
  }
}

function writeAll(map: StoredPlans): void {
  try {
    const keys = Object.keys(map);
    if (keys.length === 0) {
      localStorage.removeItem(STORAGE_KEY);
      return;
    }
    localStorage.setItem(STORAGE_KEY, JSON.stringify(map));
  } catch {
    /* Non-fatal if storage is full. */
  }
}

export function savePendingPlan(channelKey: string, plan: DailyPlan): void {
  const all = readAll();
  all[normalizeKey(channelKey)] = plan;
  writeAll(all);
}

/** Return the active pending plan for `channelKey` (falling back to the latest pending plan). */
export function getPendingPlan(channelKey: string, nowMs = Date.now()): DailyPlan | null {
  const all = readAll();
  let dirty = false;
  const active: Array<{ key: string; plan: DailyPlan }> = [];
  for (const [key, plan] of Object.entries(all)) {
    const checked = expirePlanIfNeeded(plan, nowMs);
    if (checked.status !== "pending") {
      delete all[key];
      dirty = true;
    } else {
      active.push({ key, plan: checked });
    }
  }
  if (dirty) writeAll(all);

  const exactKey = normalizeKey(channelKey);
  const exact = active.find((item) => item.key === exactKey);
  if (exact) return exact.plan;
  if (active.length === 0) return null;
  active.sort((a, b) => b.plan.createdAtMs - a.plan.createdAtMs);
  return active[0]!.plan;
}

export function clearPendingPlan(channelKey: string, planId?: string): void {
  const all = readAll();
  const key = normalizeKey(channelKey);
  let changed = false;
  if (all[key] && (!planId || all[key]!.planId === planId)) {
    delete all[key];
    changed = true;
  }
  if (planId) {
    for (const [k, plan] of Object.entries(all)) {
      if (plan.planId === planId) {
        delete all[k];
        changed = true;
      }
    }
  }
  if (changed) writeAll(all);
}

export function listPendingPlans(nowMs = Date.now()): DailyPlan[] {
  const all = readAll();
  const out: DailyPlan[] = [];
  let dirty = false;
  for (const [key, plan] of Object.entries(all)) {
    const checked = expirePlanIfNeeded(plan, nowMs);
    if (checked.status !== "pending") {
      delete all[key];
      dirty = true;
    } else {
      out.push(checked);
    }
  }
  if (dirty) writeAll(all);
  out.sort((a, b) => b.createdAtMs - a.createdAtMs);
  return out;
}
