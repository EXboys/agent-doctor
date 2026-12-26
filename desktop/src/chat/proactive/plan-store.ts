/**
 * Local persistence for pending DailyPlans (keyed by normalized channel key).
 * Expired plans are cleaned lazily on read and never auto-executed.
 */

import {
  teamupsDecideProactivePlan,
  teamupsUpsertProactivePlan,
} from "../../ipc";
import { expirePlanIfNeeded, keepValuableProposals } from "./plan";
import type { DailyPlan } from "./types";

const STORAGE_KEY = "agent-doctor.proactive.plans.v1";
const DELIVERY_KEY = "agent-doctor.proactive.plan-delivery.v1";

type StoredPlans = Record<string, DailyPlan>;
type DeliveryRecord = { chats: string[]; sentAtMs: number };
type DeliveryMap = Record<string, DeliveryRecord>;

function normalizeKey(channelKey: string): string {
  const trimmed = channelKey.trim();
  if (!trimmed) return "default";
  const bare = trimmed.replace(/^phone:/, "");
  if (!bare || bare === "feishu") return "default";
  return bare;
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

function readDeliveries(): DeliveryMap {
  try {
    const raw = localStorage.getItem(DELIVERY_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" ? (parsed as DeliveryMap) : {};
  } catch {
    return {};
  }
}

function writeDeliveries(map: DeliveryMap): void {
  try {
    if (Object.keys(map).length === 0) {
      localStorage.removeItem(DELIVERY_KEY);
      return;
    }
    localStorage.setItem(DELIVERY_KEY, JSON.stringify(map));
  } catch {
    /* Non-fatal if storage is full. */
  }
}

/** Remember that this pending plan was shown in `channelKey`, so a later number reply can confirm it. */
export function markPlanDelivered(planId: string, channelKey: string, nowMs = Date.now()): void {
  const id = planId.trim();
  if (!id) return;
  const chat = normalizeKey(channelKey);
  const all = readDeliveries();
  const prev = all[id];
  const chats = prev ? [...prev.chats] : [];
  if (!chats.includes(chat)) chats.push(chat);
  all[id] = { chats, sentAtMs: nowMs };
  writeDeliveries(all);
}

export function planWasDeliveredTo(planId: string, channelKey: string): boolean {
  const record = readDeliveries()[planId.trim()];
  if (!record) return false;
  return record.chats.includes(normalizeKey(channelKey));
}

export function planDeliveryChats(planId: string): string[] {
  return [...(readDeliveries()[planId.trim()]?.chats ?? [])];
}

function clearPlanDelivery(planId: string): void {
  const id = planId.trim();
  if (!id) return;
  const all = readDeliveries();
  if (!all[id]) return;
  delete all[id];
  writeDeliveries(all);
}

export function savePendingPlan(channelKey: string, plan: DailyPlan): void {
  const kept = keepValuableProposals(plan);
  if (!kept) return;
  const all = readAll();
  const normalized = normalizeKey(channelKey);
  all[normalized] = kept;
  writeAll(all);
  if (kept.status === "pending" && kept.proposals.length > 0) {
    const firstRuntime = kept.proposals.find((p) => p.toTask.target.runtime)?.toTask.target.runtime ?? "";
    void teamupsUpsertProactivePlan({
      id: kept.planId,
      chat: normalized,
      date: kept.date,
      projectName: kept.projectName ?? "",
      runtime: firstRuntime,
      clientId: kept.clientId ?? "",
      clientName: kept.computerName ?? "",
      proposals: kept.proposals.map((p) => ({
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
        ...(p.category ? { category: p.category } : {}),
        ...(p.targetPath ? { targetPath: p.targetPath } : {}),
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

function listActivePlans(nowMs: number): Array<{ key: string; plan: DailyPlan }> {
  const all = readAll();
  let dirty = false;
  const active: Array<{ key: string; plan: DailyPlan }> = [];
  for (const [key, plan] of Object.entries(all)) {
    const checked = expirePlanIfNeeded(plan, nowMs);
    const kept = checked.status === "pending" ? keepValuableProposals(checked) : null;
    if (!kept) {
      delete all[key];
      clearPlanDelivery(plan.planId);
      dirty = true;
    } else {
      if (kept.proposals.length !== checked.proposals.length) {
        all[key] = kept;
        dirty = true;
      }
      active.push({ key, plan: kept });
    }
  }
  if (dirty) writeAll(all);
  return active;
}

/** Return the active pending plan for `channelKey` (falling back to the latest pending plan). */
export function getPendingPlan(channelKey: string, nowMs = Date.now()): DailyPlan | null {
  const active = listActivePlans(nowMs);
  const exactKey = normalizeKey(channelKey);
  const exact = active.find((item) => item.key === exactKey);
  if (exact) return exact.plan;
  if (active.length === 0) return null;
  active.sort((a, b) => b.plan.createdAtMs - a.plan.createdAtMs);
  return active[0]!.plan;
}

/**
 * Pending plan a phone reply may confirm. Only chats that already received
 * the numbered confirmation text can answer with `1` / `全做` / `不用了`.
 */
export function getPendingPlanForReply(channelKey: string, nowMs = Date.now()): DailyPlan | null {
  const active = listActivePlans(nowMs);
  const exactKey = normalizeKey(channelKey);
  for (const item of active) {
    if (planWasDeliveredTo(item.plan.planId, exactKey)) return item.plan;
  }
  return null;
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
  const clearedId = planId?.trim() || "";
  if (clearedId) clearPlanDelivery(clearedId);
}

export function listPendingPlans(nowMs = Date.now()): DailyPlan[] {
  const all = readAll();
  const out: DailyPlan[] = [];
  let dirty = false;
  for (const [key, plan] of Object.entries(all)) {
    const checked = expirePlanIfNeeded(plan, nowMs);
    const kept = checked.status === "pending" ? keepValuableProposals(checked) : null;
    if (!kept) {
      delete all[key];
      dirty = true;
    } else {
      if (kept.proposals.length !== checked.proposals.length) {
        all[key] = kept;
        dirty = true;
      }
      out.push(kept);
    }
  }
  if (dirty) writeAll(all);
  out.sort((a, b) => b.createdAtMs - a.createdAtMs);
  return out;
}
