/**
 * Layer 4 (Memory, pure core): formatting, parsing, dedup, and rejection memory
 * for `wiki/proactive-log.md`. Zero DOM or IPC dependencies.
 */

import type { ProactiveLogEntry } from "./types";

export const PROACTIVE_LOG_PATH = "proactive-log.md";
const LOG_HEADER = "# 主动记录";
const MAX_STORED_ENTRIES = 60;

function kindTag(kind: ProactiveLogEntry["kind"]): string {
  if (kind === "approved") return "已采纳";
  if (kind === "rejected") return "已跳过";
  if (kind === "fact") return "结论";
  return "已提醒";
}

function parseKindTag(tag: string): ProactiveLogEntry["kind"] {
  if (tag === "已采纳") return "approved";
  if (tag === "已跳过") return "rejected";
  if (tag === "结论") return "fact";
  return "sent";
}

/** Format one log entry as a single scannable markdown bullet. */
export function formatLogEntry(entry: ProactiveLogEntry): string {
  const safeTitle = entry.taskTitle.replace(/\r?\n/g, " ").trim();
  const safeSummary = entry.summary.replace(/\r?\n/g, " ").trim();
  return `- ${entry.date} ${entry.time} [${kindTag(entry.kind)}] ${safeTitle}：${safeSummary}`;
}

/** Parse existing entries from `proactive-log.md`. */
export function parseProactiveLog(markdown: string): ProactiveLogEntry[] {
  const entries: ProactiveLogEntry[] = [];
  const lineRe = /^-\s+(\d{4}-\d{2}-\d{2})\s+(\d{2}:\d{2})\s+\[(已提醒|已采纳|已跳过|结论)\]\s+([^：:]+)[：:]\s*(.+)$/;
  for (const raw of markdown.split(/\r?\n/)) {
    const match = lineRe.exec(raw.trim());
    if (!match) continue;
    entries.push({
      date: match[1]!,
      time: match[2]!,
      kind: parseKindTag(match[3]!),
      taskTitle: match[4]!.trim(),
      summary: match[5]!.trim(),
    });
  }
  return entries;
}

/** Append entries while keeping the log bounded to the newest `MAX_STORED_ENTRIES`. */
export function appendProactiveLog(
  existingMarkdown: string,
  additions: readonly ProactiveLogEntry[],
): string {
  const existing = parseProactiveLog(existingMarkdown);
  const merged = [...existing, ...additions].slice(-MAX_STORED_ENTRIES);
  const body = merged.map(formatLogEntry).join("\n");
  return `${LOG_HEADER}\n\n${body}\n`;
}

/** Recent headlines pushed to the user (used by Layer 5 dedup). */
export function recentSentHeadlines(markdown: string, limit = 15): string[] {
  return parseProactiveLog(markdown)
    .filter((entry) => entry.kind === "sent")
    .slice(-limit)
    .map((entry) => entry.summary);
}

/** Recent rejected proposal titles (used by Layer 0 Planner to avoid nagging). */
export function recentRejectedTitles(markdown: string, limit = 10): string[] {
  return parseProactiveLog(markdown)
    .filter((entry) => entry.kind === "rejected")
    .slice(-limit)
    .map((entry) => entry.summary);
}

/** Recent approved proposal titles (positive feedback so the planner learns what the user values). */
export function recentApprovedTitles(markdown: string, limit = 10): string[] {
  return parseProactiveLog(markdown)
    .filter((entry) => entry.kind === "approved")
    .slice(-limit)
    .map((entry) => entry.summary);
}

/** Build a compact prompt section summarizing recent proactive memory. */
export function proactiveMemoryPromptSection(markdown: string, limit = 8): string {
  const entries = parseProactiveLog(markdown);
  if (entries.length === 0) return "";
  const sent = entries.filter((e) => e.kind === "sent" || e.kind === "fact").slice(-limit);
  const approved = entries.filter((e) => e.kind === "approved").slice(-limit);
  const rejected = entries.filter((e) => e.kind === "rejected").slice(-limit);
  const parts: string[] = [];
  if (sent.length > 0) {
    parts.push(
      "最近已经告诉过用户的内容（不要重复提醒同一件事）：\n" +
        sent.map((e) => `- ${e.date} ${e.taskTitle}：${e.summary}`).join("\n"),
    );
  }
  if (approved.length > 0) {
    parts.push(
      "用户最近采纳过、觉得有价值的建议方向（同类机会可优先留意）：\n" +
        approved.map((e) => `- ${e.date} ${e.summary}`).join("\n"),
    );
  }
  if (rejected.length > 0) {
    parts.push(
      "用户最近跳过的建议（近期不要再反复推荐）：\n" +
        rejected.map((e) => `- ${e.date} ${e.summary}`).join("\n"),
    );
  }
  return parts.join("\n\n");
}
