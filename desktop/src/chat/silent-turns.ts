/**
 * Clean up unattended scheduled/proactive transcripts into a clear timeline:
 * 1. Fold silent checks (`NO_REPLY`) into one quiet collapsed timeline row
 *    with exact time (or time span when consecutive silent checks merge).
 * 2. Hide internal unattended system prompts ("这是一次无人值守的定时执行…")
 *    inside silent turns, and turn them into timestamped timeline dividers on
 *    non-silent turns so each patrol run has a clear boundary and time.
 */
import { getLocale } from "../i18n";
import { isSilentReply } from "./proactive/delivery";
import { isTaskSession } from "./task-link";

export type SilentTurnSession = {
  channelKey?: string | null;
  messages?: readonly { id?: string; at?: number }[];
};

export type FoldSilentTurnsOptions = {
  busy: boolean;
  session: SilentTurnSession;
  textOf: (bubble: HTMLElement) => string;
  locale?: "zh" | "en";
  now?: number;
};

const UNATTENDED_PROMPT_MARKERS = [
  "这是一次无人值守的定时执行",
  "【主动助手宪章",
];

export function isUnattendedPromptText(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed) return false;
  return UNATTENDED_PROMPT_MARKERS.some((marker) => trimmed.includes(marker));
}

function isUnattendedUserNode(node: Element): boolean {
  if (!node.classList.contains("chat-msg-user")) return false;
  const bubble = node.querySelector<HTMLElement>(":scope > .chat-bubble.user");
  return isUnattendedPromptText(bubble?.textContent ?? node.textContent ?? "");
}

function currentLocale(explicit?: "zh" | "en"): "zh" | "en" {
  if (explicit) return explicit;
  return getLocale() === "en" ? "en" : "zh";
}

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

function dayKey(d: Date): string {
  return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;
}

export function formatTimelineClock(at: number, nowMs: number, locale: "zh" | "en"): string {
  const d = new Date(at);
  const now = new Date(nowMs);
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  if (dayKey(d) === dayKey(now)) {
    return locale === "en" ? `Today ${hm}` : `今天 ${hm}`;
  }
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (dayKey(d) === dayKey(yesterday)) {
    return locale === "en" ? `Yesterday ${hm}` : `昨天 ${hm}`;
  }
  return `${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${hm}`;
}

export function formatTimelineSpan(
  firstAt: number | null,
  lastAt: number | null,
  fallbackLabel: string,
  nowMs: number,
  locale: "zh" | "en",
): string {
  if (firstAt && lastAt && firstAt > 0 && lastAt > 0) {
    const start = Math.min(firstAt, lastAt);
    const end = Math.max(firstAt, lastAt);
    if (start === end) return formatTimelineClock(end, nowMs, locale);
    const sd = new Date(start);
    const ed = new Date(end);
    const startText = formatTimelineClock(start, nowMs, locale);
    if (dayKey(sd) === dayKey(ed)) {
      return `${startText} – ${pad2(ed.getHours())}:${pad2(ed.getMinutes())}`;
    }
    return `${startText} – ${formatTimelineClock(end, nowMs, locale)}`;
  }
  if (lastAt && lastAt > 0) return formatTimelineClock(lastAt, nowMs, locale);
  if (firstAt && firstAt > 0) return formatTimelineClock(firstAt, nowMs, locale);
  return fallbackLabel.trim();
}

function silentSummaryText(
  count: number,
  firstAt: number | null,
  lastAt: number | null,
  fallbackLabel: string,
  nowMs: number,
  locale: "zh" | "en",
): string {
  const time = formatTimelineSpan(firstAt, lastAt, fallbackLabel, nowMs, locale);
  if (count <= 1) {
    if (locale === "en") return time ? `Checked · No new changes · ${time}` : "Checked · No new changes";
    return time ? `已巡检 · 暂无新变化 · ${time}` : "已巡检 · 暂无新变化";
  }
  if (locale === "en") {
    return time ? `${count} checks · No new changes · ${time}` : `${count} checks · No new changes`;
  }
  return time ? `连续 ${count} 次巡检无新变化 · ${time}` : `连续 ${count} 次巡检无新变化`;
}

function scheduledTriggerText(at: number | null, nowMs: number, locale: "zh" | "en"): string {
  const base = locale === "en" ? "Scheduled check" : "定时巡检";
  if (!at || at <= 0) return base;
  return `${base} · ${formatTimelineClock(at, nowMs, locale)}`;
}

function buildTimeIndex(session: SilentTurnSession): Map<string, number> {
  const map = new Map<string, number>();
  for (const msg of session.messages ?? []) {
    if (msg.id && typeof msg.at === "number" && Number.isFinite(msg.at) && msg.at > 0) {
      map.set(msg.id, msg.at);
    }
  }
  return map;
}

function nodeTimestamp(node: Element, timeIndex: Map<string, number>): number | null {
  const bubble = node.querySelector<HTMLElement>(":scope > .chat-bubble");
  const id = bubble?.dataset.messageId;
  if (id) {
    const found = timeIndex.get(id);
    if (found) return found;
  }
  const timeEl = node.querySelector<HTMLTimeElement>(":scope > .chat-msg-actions time.chat-msg-time");
  const iso = timeEl?.getAttribute("datetime");
  if (iso) {
    const parsed = Date.parse(iso);
    if (Number.isFinite(parsed) && parsed > 0) return parsed;
  }
  return null;
}

function extractTimeLabel(assistantWrap: Element): string {
  const time = assistantWrap.querySelector(":scope > .chat-msg-actions time.chat-msg-time");
  return time?.textContent?.trim() ?? "";
}

function parseDatasetMs(raw: string | undefined): number | null {
  if (!raw) return null;
  const n = Number(raw);
  return Number.isFinite(n) && n > 0 ? n : null;
}

function buildSilentRow(
  doc: Document,
  count: number,
  firstAt: number | null,
  lastAt: number | null,
  fallbackLabel: string,
  items: HTMLElement[],
  nowMs: number,
  locale: "zh" | "en",
): HTMLDetailsElement {
  const details = doc.createElement("details");
  details.className = "chat-silent-turn";
  details.dataset.silentCount = String(count);
  details.dataset.silentTime = fallbackLabel;
  if (firstAt) details.dataset.silentFirstAt = String(firstAt);
  if (lastAt) details.dataset.silentLastAt = String(lastAt);

  const summary = doc.createElement("summary");
  summary.className = "chat-silent-turn-summary";

  const dot = doc.createElement("span");
  dot.className = "chat-silent-turn-dot";
  dot.setAttribute("aria-hidden", "true");

  const label = doc.createElement("span");
  label.className = "chat-silent-turn-label";
  label.textContent = silentSummaryText(count, firstAt, lastAt, fallbackLabel, nowMs, locale);

  const chevron = doc.createElement("span");
  chevron.className = "chat-silent-turn-chevron";
  chevron.setAttribute("aria-hidden", "true");

  summary.append(dot, label, chevron);
  details.appendChild(summary);

  const body = doc.createElement("div");
  body.className = "chat-silent-turn-body";
  for (const item of items) body.appendChild(item);
  details.appendChild(body);
  syncEmptyState(details);
  return details;
}

function buildCollapsedPromptRow(
  doc: Document,
  userNode: Element,
  at: number | null,
  nowMs: number,
  locale: "zh" | "en",
): HTMLDetailsElement {
  const details = doc.createElement("details");
  details.className = "chat-scheduled-trigger";
  if (at) details.dataset.triggerAt = String(at);

  const summary = doc.createElement("summary");
  summary.className = "chat-scheduled-trigger-summary";

  const lineBefore = doc.createElement("span");
  lineBefore.className = "chat-scheduled-trigger-line";
  lineBefore.setAttribute("aria-hidden", "true");

  const pill = doc.createElement("span");
  pill.className = "chat-scheduled-trigger-pill";

  const label = doc.createElement("span");
  label.className = "chat-scheduled-trigger-label";
  label.textContent = scheduledTriggerText(at, nowMs, locale);

  const chevron = doc.createElement("span");
  chevron.className = "chat-silent-turn-chevron";
  chevron.setAttribute("aria-hidden", "true");

  pill.append(label, chevron);

  const lineAfter = doc.createElement("span");
  lineAfter.className = "chat-scheduled-trigger-line";
  lineAfter.setAttribute("aria-hidden", "true");

  summary.append(lineBefore, pill, lineAfter);
  details.appendChild(summary);

  const body = doc.createElement("div");
  body.className = "chat-scheduled-trigger-body";
  const bubble = userNode.querySelector<HTMLElement>(":scope > .chat-bubble.user");
  const pre = doc.createElement("div");
  pre.className = "chat-scheduled-trigger-text";
  pre.textContent = (bubble?.textContent ?? userNode.textContent ?? "").trim();
  body.appendChild(pre);
  details.appendChild(body);
  return details;
}

function syncEmptyState(details: HTMLDetailsElement): void {
  const body = details.querySelector<HTMLElement>(":scope > .chat-silent-turn-body");
  const hasItems = Boolean(body && body.children.length > 0);
  details.classList.toggle("is-empty", !hasItems);
  if (!hasItems) details.open = false;
}

function updateSummary(details: HTMLDetailsElement, nowMs: number, locale: "zh" | "en"): void {
  const count = Math.max(1, Number(details.dataset.silentCount) || 1);
  const firstAt = parseDatasetMs(details.dataset.silentFirstAt);
  const lastAt = parseDatasetMs(details.dataset.silentLastAt);
  const fallbackLabel = details.dataset.silentTime ?? "";
  const label = details.querySelector<HTMLElement>(":scope > .chat-silent-turn-summary .chat-silent-turn-label");
  if (label) label.textContent = silentSummaryText(count, firstAt, lastAt, fallbackLabel, nowMs, locale);
  syncEmptyState(details);
}

function wrapTurnItem(doc: Document, nodes: Element[], timeText: string): HTMLElement | null {
  if (!nodes.length) return null;
  const item = doc.createElement("div");
  item.className = "chat-silent-turn-item";
  if (timeText) {
    const meta = doc.createElement("div");
    meta.className = "chat-silent-turn-time";
    meta.textContent = timeText;
    item.appendChild(meta);
  }
  for (const node of nodes) {
    if (node.classList.contains("chat-msg-assistant")) {
      node.classList.remove("is-turn-owner");
      const actions = node.querySelector<HTMLElement>(":scope > .chat-msg-actions");
      if (actions) actions.hidden = true;
    }
    item.appendChild(node);
  }
  return item;
}

type Segment = { kind: "folded"; node: HTMLDetailsElement } | { kind: "turn"; nodes: Element[]; hasUser: boolean };

function segmentChildren(logEl: HTMLElement): Segment[] {
  const segments: Segment[] = [];
  let current: { nodes: Element[]; hasUser: boolean } | null = null;

  const flush = () => {
    if (current && current.nodes.length > 0) {
      segments.push({ kind: "turn", nodes: current.nodes, hasUser: current.hasUser });
    }
    current = null;
  };

  for (const child of Array.from(logEl.children)) {
    if (child.classList.contains("chat-silent-turn") && child.tagName === "DETAILS") {
      flush();
      segments.push({ kind: "folded", node: child as HTMLDetailsElement });
      continue;
    }
    if (child.classList.contains("chat-msg-user") || child.classList.contains("chat-scheduled-trigger")) {
      flush();
      current = { nodes: [child], hasUser: true };
      continue;
    }
    if (!current) current = { nodes: [], hasUser: false };
    current.nodes.push(child);
  }
  flush();
  return segments;
}

function dropOrphanTriggerBeforeSilent(logEl: HTMLElement): void {
  for (const child of Array.from(logEl.children)) {
    if (!child.classList.contains("chat-silent-turn")) continue;
    const prev = child.previousElementSibling;
    if (prev && (prev.classList.contains("chat-scheduled-trigger") || isUnattendedUserNode(prev))) {
      prev.remove();
    }
  }
}

function collapseRemainingUnattendedPrompts(
  logEl: HTMLElement,
  doc: Document,
  timeIndex: Map<string, number>,
  nowMs: number,
  locale: "zh" | "en",
): void {
  for (const child of Array.from(logEl.children)) {
    if (child.classList.contains("chat-scheduled-trigger")) {
      const at = parseDatasetMs((child as HTMLElement).dataset.triggerAt);
      const label = child.querySelector<HTMLElement>(".chat-scheduled-trigger-label");
      if (label) label.textContent = scheduledTriggerText(at, nowMs, locale);
      continue;
    }
    if (!isUnattendedUserNode(child)) continue;
    const at = nodeTimestamp(child, timeIndex);
    const collapsed = buildCollapsedPromptRow(doc, child, at, nowMs, locale);
    logEl.insertBefore(collapsed, child);
    child.remove();
  }
}

function mergeAdjacentSilentRows(logEl: HTMLElement, nowMs: number, locale: "zh" | "en"): void {
  const children = Array.from(logEl.children);
  let anchor: HTMLDetailsElement | null = null;
  for (const child of children) {
    if (!(child.classList.contains("chat-silent-turn") && child.tagName === "DETAILS")) {
      anchor = null;
      continue;
    }
    const details = child as HTMLDetailsElement;
    if (!anchor) {
      anchor = details;
      updateSummary(anchor, nowMs, locale);
      continue;
    }
    const prevCount = Math.max(1, Number(anchor.dataset.silentCount) || 1);
    const nextCount = Math.max(1, Number(details.dataset.silentCount) || 1);
    anchor.dataset.silentCount = String(prevCount + nextCount);

    const aFirst = parseDatasetMs(anchor.dataset.silentFirstAt);
    const aLast = parseDatasetMs(anchor.dataset.silentLastAt);
    const bFirst = parseDatasetMs(details.dataset.silentFirstAt);
    const bLast = parseDatasetMs(details.dataset.silentLastAt);
    const allTimes = [aFirst, aLast, bFirst, bLast].filter((v): v is number => v !== null);
    if (allTimes.length > 0) {
      anchor.dataset.silentFirstAt = String(Math.min(...allTimes));
      anchor.dataset.silentLastAt = String(Math.max(...allTimes));
    }
    const nextTime = (details.dataset.silentTime ?? "").trim();
    if (nextTime) anchor.dataset.silentTime = nextTime;

    const anchorBody = anchor.querySelector<HTMLElement>(":scope > .chat-silent-turn-body");
    const nextBody = details.querySelector<HTMLElement>(":scope > .chat-silent-turn-body");
    if (anchorBody && nextBody) {
      for (const item of Array.from(nextBody.children)) {
        anchorBody.appendChild(item);
      }
    }
    details.remove();
    updateSummary(anchor, nowMs, locale);
  }
}

/**
 * Replace completed silent (`NO_REPLY`) turns in `logEl` with a collapsed
 * timeline row, merge consecutive silent rows with their time span, and turn
 * internal unattended scheduled prompts into timestamped timeline dividers.
 */
export function foldSilentTurns(logEl: HTMLElement, opts: FoldSilentTurnsOptions): void {
  const doc = logEl.ownerDocument;
  if (!doc) return;
  const locale = currentLocale(opts.locale);
  const nowMs = opts.now ?? Date.now();
  const taskSession = isTaskSession(opts.session);
  const timeIndex = buildTimeIndex(opts.session);
  const segments = segmentChildren(logEl);
  let lastTurnIndex = -1;
  for (let i = segments.length - 1; i >= 0; i -= 1) {
    if (segments[i]!.kind === "turn") {
      lastTurnIndex = i;
      break;
    }
  }

  for (let i = 0; i < segments.length; i += 1) {
    const seg = segments[i]!;
    if (seg.kind !== "turn") continue;
    if (opts.busy && i === lastTurnIndex) continue;

    let lastAssistant: Element | null = null;
    for (let k = seg.nodes.length - 1; k >= 0; k -= 1) {
      if (seg.nodes[k]!.classList.contains("chat-msg-assistant")) {
        lastAssistant = seg.nodes[k]!;
        break;
      }
    }
    if (!lastAssistant) continue;
    const bubble = lastAssistant.querySelector<HTMLElement>(":scope > .chat-bubble.assistant");
    if (!bubble || bubble.classList.contains("is-streaming")) continue;

    const text = opts.textOf(bubble);
    if (!isSilentReply(text)) continue;

    const firstNode = seg.nodes[0]!;
    const turnAt =
      nodeTimestamp(lastAssistant, timeIndex) ??
      (seg.hasUser ? nodeTimestamp(firstNode, timeIndex) : null);
    const fallbackLabel = extractTimeLabel(lastAssistant);
    const itemTimeText = turnAt ? formatTimelineClock(turnAt, nowMs, locale) : fallbackLabel;
    const dropLeadPrompt =
      seg.hasUser &&
      (taskSession || firstNode.classList.contains("chat-scheduled-trigger") || isUnattendedUserNode(firstNode));
    const foldStart = seg.hasUser && !dropLeadPrompt ? 1 : 0;
    const foldedNodes = seg.nodes.slice(foldStart);
    if (!foldedNodes.length) continue;

    const insertBefore = foldedNodes[0]!;
    const detailNodes = foldedNodes.filter((node) => {
      if (node === lastAssistant) return false;
      if (node === firstNode && dropLeadPrompt) return false;
      return true;
    });
    const row = buildSilentRow(doc, 1, turnAt, turnAt, fallbackLabel, [], nowMs, locale);
    logEl.insertBefore(row, insertBefore);
    const item = wrapTurnItem(doc, detailNodes, itemTimeText);
    if (item) {
      row.querySelector<HTMLElement>(":scope > .chat-silent-turn-body")?.appendChild(item);
      syncEmptyState(row);
    }
    if (dropLeadPrompt) firstNode.remove();
    lastAssistant.remove();
  }

  dropOrphanTriggerBeforeSilent(logEl);
  mergeAdjacentSilentRows(logEl, nowMs, locale);
  collapseRemainingUnattendedPrompts(logEl, doc, timeIndex, nowMs, locale);
}
