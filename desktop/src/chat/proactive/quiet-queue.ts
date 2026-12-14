/**
 * Layer 5 (Delivery): local persistence for messages deferred during quiet hours
 * (`queue_quiet`), so overnight proactive reminders are never dropped and are
 * delivered together as a calm morning digest once the quiet window ends.
 *
 * Pure core with optional localStorage persistence (safe in Node tests).
 */

import { normalizeForDedup } from "./delivery";

export const QUIET_QUEUE_STORAGE_KEY = "agent-doctor.proactive.quiet-queue.v1";
const MAX_QUEUED_ITEMS = 30;

export type QueuedQuietItem = {
  id: string;
  channelKey: string;
  headline: string;
  deliverAtMs: number;
  queuedAtMs: number;
  taskTitle: string;
  projectName: string | null;
  /** Pending DailyPlan this reminder is confirming, if any. */
  planId?: string;
};

function safeStorage(): Storage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

export function listQuietQueue(): QueuedQuietItem[] {
  const store = safeStorage();
  if (!store) return [];
  try {
    const raw = store.getItem(QUIET_QUEUE_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    const out: QueuedQuietItem[] = [];
    for (const row of parsed) {
      if (!row || typeof row !== "object") continue;
      const item = row as Partial<QueuedQuietItem>;
      if (
        typeof item.id !== "string" ||
        typeof item.channelKey !== "string" ||
        typeof item.headline !== "string" ||
        typeof item.deliverAtMs !== "number"
      ) {
        continue;
      }
      out.push({
        id: item.id,
        channelKey: item.channelKey,
        headline: item.headline,
        deliverAtMs: item.deliverAtMs,
        queuedAtMs: typeof item.queuedAtMs === "number" ? item.queuedAtMs : item.deliverAtMs,
        taskTitle: typeof item.taskTitle === "string" ? item.taskTitle : "",
        projectName: typeof item.projectName === "string" ? item.projectName : null,
        ...(typeof item.planId === "string" && item.planId.trim()
          ? { planId: item.planId.trim() }
          : {}),
      });
    }
    return out;
  } catch {
    return [];
  }
}

function writeQuietQueue(items: QueuedQuietItem[]): void {
  const store = safeStorage();
  if (!store) return;
  try {
    if (items.length === 0) {
      store.removeItem(QUIET_QUEUE_STORAGE_KEY);
      return;
    }
    store.setItem(QUIET_QUEUE_STORAGE_KEY, JSON.stringify(items.slice(-MAX_QUEUED_ITEMS)));
  } catch {
    /* ignore storage quota errors */
  }
}

export function clearQuietQueue(): void {
  writeQuietQueue([]);
}

/**
 * Append a deferred quiet-hours reminder. Deduplicates identical headlines on
 * the same channel so a noisy overnight job produces one calm morning item.
 */
export function enqueueQuietDelivery(item: Omit<QueuedQuietItem, "id" | "queuedAtMs"> & {
  id?: string;
  queuedAtMs?: number;
}): QueuedQuietItem[] {
  const headline = item.headline.trim();
  const channelKey = item.channelKey.trim() || "default";
  if (!headline) return listQuietQueue();

  const existing = listQuietQueue();
  const norm = normalizeForDedup(headline);
  const dup = existing.some(
    (entry) => entry.channelKey === channelKey && normalizeForDedup(entry.headline) === norm,
  );
  if (dup) return existing;

  const queuedAtMs = item.queuedAtMs ?? Date.now();
  const entry: QueuedQuietItem = {
    id: item.id ?? `q-${queuedAtMs}-${existing.length + 1}`,
    channelKey,
    headline,
    deliverAtMs: item.deliverAtMs,
    queuedAtMs,
    taskTitle: item.taskTitle.trim(),
    projectName: item.projectName,
    ...(item.planId?.trim() ? { planId: item.planId.trim() } : {}),
  };
  const next = [...existing, entry].slice(-MAX_QUEUED_ITEMS);
  writeQuietQueue(next);
  return next;
}

/** Remove and return all items whose `deliverAtMs <= nowMs`. */
export function drainDueQuietDeliveries(nowMs = Date.now()): QueuedQuietItem[] {
  const existing = listQuietQueue();
  if (existing.length === 0) return [];
  const due: QueuedQuietItem[] = [];
  const remaining: QueuedQuietItem[] = [];
  for (const item of existing) {
    if (item.deliverAtMs <= nowMs) due.push(item);
    else remaining.push(item);
  }
  if (due.length > 0) {
    writeQuietQueue(remaining);
  }
  return due;
}

export type QuietChannelDigest = {
  channelKey: string;
  text: string;
  items: QueuedQuietItem[];
};

/** Merge due items per channel into a single calm morning digest message. */
export function groupQuietDigestByChannel(
  items: readonly QueuedQuietItem[],
  zh = true,
): QuietChannelDigest[] {
  const byChannel = new Map<string, QueuedQuietItem[]>();
  for (const item of items) {
    const list = byChannel.get(item.channelKey) ?? [];
    list.push(item);
    byChannel.set(item.channelKey, list);
  }
  const digests: QuietChannelDigest[] = [];
  for (const [channelKey, list] of byChannel.entries()) {
    if (list.length === 1) {
      const only = list[0]!;
      const text = zh
        ? `昨夜静默期间有 1 条提醒：\n${only.headline}`
        : `1 reminder from quiet hours:\n${only.headline}`;
      digests.push({ channelKey, text, items: list });
      continue;
    }
    const header = zh
      ? `早间汇总（昨夜静默期间共 ${list.length} 条提醒）：`
      : `Morning digest (${list.length} reminders from quiet hours):`;
    const body = list.map((item, idx) => `${idx + 1}. ${item.headline}`).join("\n");
    digests.push({
      channelKey,
      text: `${header}\n${body}`,
      items: list,
    });
  }
  return digests;
}
