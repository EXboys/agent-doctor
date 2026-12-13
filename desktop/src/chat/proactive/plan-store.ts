/**
 * Local persistence for pending DailyPlans (keyed by normalized channel key).
 * Expired plans are cleaned lazily on read and never auto-executed.
 */

import {
  teamupsDecideProactivePlan,
  teamupsUpsertProactivePlan,
} from "../../ipc";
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
  const normalized = normalizeKey(channelKey);
  all[normalized] = plan;
  writeAll(all);
  if (plan.status === "pending" && plan.proposals.length > 0) {
    const firstRuntime = plan.proposals.find((p) => p.toTask.target.runtime)?.toTask.target.runtime ?? "";
    void teamupsUpsertProactivePlan({
      id: plan.planId,
      chat: normalized,
      date: plan.date,
      projectName: plan.projectName ?? "",
      runtime: firstRuntime,
      clientId: plan.clientId ?? "",
      clientName: plan.computerName ?? "",
      proposals: plan.proposals.map((p) => ({
        proposalId: p.proposalId,
        title: p.title,
        reason: p.reason,
        permission: p.permission,
        prompt: p.toTask.prompt,
        ...(p.expectedValue ? { expectedValue: p.expectedValue } : {}),
        ...(p.riskLevel ? { riskLevel: p.riskLevel } : {}),
        ...(p.riskNote ? { riskNote: p.riskNote } : {}),
        ...(p.draftSummary ? { draftSummary: p.draftSummary } : {}),
        ...(p.draftContent ? { draftContent: p.draftContent } : {}),
        ...(p.draftCheck ? { draftCheck: p.draftCheck } : {}),
        status: "pending",
      })),
    }).catch(() => {
      /* Offline or signed out — local plan stays intact. */
    });
  }
}

export function syncProposalDecisionToCloud(
  planId: string,
  proposalId: string,
  action: "approve" | "reject" | "dispatched",
): void {
  if (!planId || !proposalId) return;
  void teamupsDecideProactivePlan(planId, proposalId, action).catch(() => {
    /* Non-fatal if offline or signed out. */
  });
}

export function removeProposalFromPendingPlan(planId: string, proposalId: string): boolean {
  const all = readAll();
  let changed = false;
  for (const [k, plan] of Object.entries(all)) {
    if (plan.planId !== planId) continue;
    const next = plan.proposals.filter((p) => p.proposalId !== proposalId);
    if (next.length === plan.proposals.length) continue;
    changed = true;
    if (next.length === 0) {
      delete all[k];
    } else {
      all[k] = { ...plan, proposals: next };
    }
  }
  if (changed) writeAll(all);
  return changed;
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
