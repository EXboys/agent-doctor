/**
 * Layer 5 (Delivery): pure decision table for silent suppression, deduplication,
 * quiet-hours deferral, and concise phone formatting.
 */

import { resolveProposalCategory } from "./plan";
import type {
  DailyPlan,
  DeliveryDecision,
  QuietHoursPref,
  RunOutcome,
  TaskMode,
  TaskSpec,
} from "./types";

export const SILENT_REPLY_TOKEN = "NO_REPLY";

/**
 * True when an unattended turn explicitly indicates nothing worth interrupting
 * the user for. Accepts bare `NO_REPLY`, `no_reply`, or fenced/quoted forms.
 */
export function isSilentReply(raw: string): boolean {
  const cleaned = raw
    .trim()
    .replace(/^`+|`+$/g, "")
    .replace(/^["'「『]+|["'」』]+$/g, "")
    .replace(/[.。!！]+$/g, "")
    .trim();
  return cleaned.toUpperCase() === SILENT_REPLY_TOKEN;
}

/** First non-empty plain-text line, trimmed and clipped for a phone push. */
export function extractHeadline(markdown: string, maxChars = 120): string {
  const lines = markdown.split(/\r?\n/);
  for (const raw of lines) {
    const line = raw
      .replace(/^\s*#+\s*/, "")
      .replace(/^\s*([-•]|\*(?!\*))\s+/, "")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .replace(/`([^`]+)`/g, "$1")
      .trim();
    if (!line) continue;
    if (line.length <= maxChars) return line;
    return `${line.slice(0, Math.max(1, maxChars - 1)).trimEnd()}…`;
  }
  return "";
}

/** Classify raw assistant output into a RunOutcome status + headline. */
export function classifyRunReply(
  mode: TaskMode,
  rawReply: string,
): { status: "alert" | "digest" | "no_change"; headline: string; detailMarkdown: string } {
  const trimmed = rawReply.trim();
  if (!trimmed || isSilentReply(trimmed)) {
    return { status: "no_change", headline: "", detailMarkdown: "" };
  }
  const headline = extractHeadline(trimmed);
  if (!headline) {
    return { status: "no_change", headline: "", detailMarkdown: "" };
  }
  return {
    status: mode === "watch" ? "alert" : "digest",
    headline,
    detailMarkdown: trimmed,
  };
}

function parseHhmmMinutes(hhmm: string): number | null {
  const match = /^(\d{1,2}):(\d{2})$/.exec(hhmm.trim());
  if (!match) return null;
  const h = Number(match[1]);
  const m = Number(match[2]);
  if (h < 0 || h > 23 || m < 0 || m > 59) return null;
  return h * 60 + m;
}

/** True when `now` falls inside the configured quiet window (supports overnight wrap like 22:00-08:00). */
export function isWithinQuietHours(pref: QuietHoursPref, now: Date): boolean {
  if (!pref.enabled) return false;
  const start = parseHhmmMinutes(pref.startHhmm);
  const end = parseHhmmMinutes(pref.endHhmm);
  if (start === null || end === null || start === end) return false;
  const current = now.getHours() * 60 + now.getMinutes();
  if (start < end) {
    return current >= start && current < end;
  }
  // Overnight window, e.g. 22:00 -> 08:00.
  return current >= start || current < end;
}

/** Compute the next timestamp (ms) when the current quiet window ends. */
export function nextQuietWindowEndMs(pref: QuietHoursPref, now: Date): number {
  const end = parseHhmmMinutes(pref.endHhmm);
  if (end === null) return now.getTime();
  const target = new Date(now.getTime());
  target.setHours(Math.floor(end / 60), end % 60, 0, 0);
  if (target.getTime() <= now.getTime()) {
    target.setDate(target.getDate() + 1);
  }
  return target.getTime();
}

export function normalizeForDedup(text: string): string {
  return text
    .toLowerCase()
    .replace(/[\s\p{P}\p{S}]+/gu, "")
    .trim();
}

function charBigrams(norm: string): Map<string, number> {
  const counts = new Map<string, number>();
  for (let i = 0; i < norm.length - 1; i += 1) {
    const gram = norm.slice(i, i + 2);
    counts.set(gram, (counts.get(gram) ?? 0) + 1);
  }
  return counts;
}

/**
 * Character-bigram Dice similarity in [0, 1] after normalization.
 * Works equally well for Chinese and English without external tokenizers.
 */
export function headlineSimilarity(a: string, b: string): number {
  const na = normalizeForDedup(a);
  const nb = normalizeForDedup(b);
  if (!na || !nb) return 0;
  if (na === nb) return 1;
  if (na.length < 2 || nb.length < 2) return 0;
  const ga = charBigrams(na);
  const gb = charBigrams(nb);
  let overlap = 0;
  for (const [gram, countA] of ga.entries()) {
    const countB = gb.get(gram);
    if (countB) overlap += Math.min(countA, countB);
  }
  return (2 * overlap) / (na.length - 1 + (nb.length - 1));
}

export const DEFAULT_DEDUP_SIMILARITY = 0.72;

/** True when `headline` is identical or semantically near-duplicate to any recent headline. */
export function isDuplicateHeadline(
  headline: string,
  recentHeadlines: readonly string[],
  threshold = DEFAULT_DEDUP_SIMILARITY,
): boolean {
  const norm = normalizeForDedup(headline);
  if (!norm) return false;
  for (const item of recentHeadlines) {
    const prev = normalizeForDedup(item);
    if (!prev) continue;
    if (prev === norm) return true;
    // Short headlines (< 6 chars) require exact match to avoid false positives.
    if (norm.length >= 6 && prev.length >= 6 && headlineSimilarity(norm, prev) >= threshold) {
      return true;
    }
  }
  return false;
}

export function formatPhonePrefix(projectName: string | null, computerName: string): string {
  const parts = [projectName?.trim() || "", computerName.trim()].filter(Boolean);
  return parts.length > 0 ? `[${parts.join(" · ")}] ` : "";
}

export function formatPlanFallbackText(plan: DailyPlan): string {
  const prefix = formatPhonePrefix(plan.projectName, plan.computerName);
  const header = `${prefix}今日建议（${plan.date}）`;
  const lines = plan.proposals.map((item, idx) => {
    const cat = resolveProposalCategory(item, true);
    const tag = item.permission === "write_with_backup" ? "（会改文件，先备份）" : "（只看，不改文件）";
    const reason = item.reason.trim() ? ` — ${item.reason.trim()}` : "";
    return `${idx + 1}. [${cat.label}] ${item.title}${tag}${reason}`;
  });
  const footer = "看完后直接回数字就会开始，例如「1」或「1 2」。今天不做就回「不用了」，也可以先不管。";
  return [header, ...lines, "", footer].join("\n");
}

export type DecideDeliveryInput = {
  spec: TaskSpec;
  outcome: RunOutcome;
  channelKey: string;
  computerName: string;
  quietHours: QuietHoursPref;
  /** Recent headlines already pushed to the user for dedup. */
  recentHeadlines: readonly string[];
  now: Date;
};

/**
 * Pure delivery decision table.
 * - Suppresses `no_change`, disabled notifications, empty headlines, and duplicates.
 * - Defers to morning digest when inside quiet hours (unless opted out).
 * - Formats a single-line phone message with project + computer context.
 */
export function decideDelivery(input: DecideDeliveryInput): DeliveryDecision {
  const { spec, outcome, channelKey, computerName, quietHours, recentHeadlines, now } = input;

  if (outcome.status === "no_change") {
    return { action: "suppress", reason: "no_change" };
  }

  if (!spec.notify.enabled || spec.notify.channel === "none") {
    return { action: "suppress", reason: "notify_off" };
  }

  if (outcome.status === "plan_ready" && outcome.plan && outcome.plan.proposals.length > 0) {
    const fallbackText = formatPlanFallbackText(outcome.plan);
    if (spec.notify.respectQuietHours && isWithinQuietHours(quietHours, now)) {
      return {
        action: "queue_quiet",
        headline: fallbackText,
        deliverAtMs: nextQuietWindowEndMs(quietHours, now),
        channelKey,
      };
    }
    return {
      action: "send_plan_card",
      plan: outcome.plan,
      fallbackText,
      channelKey,
    };
  }

  const headline = outcome.headline.trim();
  if (!headline) {
    return { action: "suppress", reason: "empty" };
  }

  if (isDuplicateHeadline(headline, recentHeadlines)) {
    return { action: "suppress", reason: "duplicate" };
  }

  const prefix = formatPhonePrefix(spec.target.projectName, computerName);
  const text = `${prefix}${headline}`;

  if (spec.notify.respectQuietHours && isWithinQuietHours(quietHours, now)) {
    return {
      action: "queue_quiet",
      headline: text,
      deliverAtMs: nextQuietWindowEndMs(quietHours, now),
      channelKey,
    };
  }

  return {
    action: "send_text",
    text,
    channelKey,
  };
}
