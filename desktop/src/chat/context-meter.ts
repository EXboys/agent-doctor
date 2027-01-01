import { emit } from "@tauri-apps/api/event";
const lastEmittedDockPct = new Map<string, number>();
import { perfMark } from "./perf-probe";
import { getLocale, t } from "../i18n";
import type { ContextBreakdown } from "./context";
import {
  COMPACT_KEEP_TURNS,
  CONTEXT_RING_LENGTH,
  type ChatSession,
} from "./types";

function trimOneDecimal(n: number): string {
  const fixed = n.toFixed(1);
  return fixed.endsWith(".0") ? fixed.slice(0, -2) : fixed;
}

function formatTokenCount(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0";
  if (getLocale() === "zh") {
    if (tokens >= 10_000) return `${trimOneDecimal(tokens / 10_000)}万`;
    if (tokens >= 1_000) return `${trimOneDecimal(tokens / 1_000)}千`;
    return String(Math.round(tokens));
  }
  if (tokens >= 1_000_000) return `${trimOneDecimal(tokens / 1_000_000)}M`;
  if (tokens >= 1_000) return `${trimOneDecimal(tokens / 1_000)}K`;
  return String(Math.round(tokens));
}

function formatPct(pct: number): string {
  if (!Number.isFinite(pct) || pct <= 0) return "0%";
  if (pct < 0.1) return "<0.1%";
  return `${trimOneDecimal(pct)}%`;
}

export type ContextMeterEls = {
  contextMeterEl: HTMLButtonElement | null;
  contextRingFillEl: SVGCircleElement | null;
  contextLabelEl: HTMLElement | null;
  contextPopoverEl: HTMLElement | null;
  contextPopoverTitleEl: HTMLElement | null;
  contextPopoverBodyEl: HTMLElement | null;
  contextCompactEl: HTMLButtonElement | null;
  composerBoxEl: HTMLElement;
  composerEl: HTMLElement;
  promptEl: HTMLTextAreaElement;
};

export type ContextMeterDeps = ContextMeterEls & {
  activeSession: () => ChatSession;
  contextUsagePercent: (session: ChatSession, draft?: string) => number;
  contextUsageSnapshot?: (
    session: ChatSession,
    draft?: string,
  ) => {
    pct: number;
    exactPct?: number;
    estimated: boolean;
    tokens?: number;
    limit?: number | null;
    breakdown?: ContextBreakdown;
  };
  isComposerLocked: () => boolean;
  closeModelMenu: () => void;
};

export type ContextMeterApi = ReturnType<typeof createContextMeterController>;

export function createContextMeterController(deps: ContextMeterDeps) {
  function closeContextPopover(): void {
    if (!deps.contextPopoverEl || !deps.contextMeterEl) return;
    deps.contextPopoverEl.hidden = true;
    deps.contextPopoverEl.classList.remove("is-open");
    deps.contextMeterEl.classList.remove("is-open");
    deps.contextMeterEl.setAttribute("aria-expanded", "false");
    deps.contextMeterEl.closest(".chat-context-wrap")?.classList.remove("is-open");
    deps.composerBoxEl.classList.remove("is-context-open");
    deps.composerEl.classList.remove("is-context-open");
    deps.contextPopoverEl.style.left = "";
    deps.contextPopoverEl.style.right = "";
    deps.contextPopoverEl.style.top = "";
    deps.contextPopoverEl.style.bottom = "";
    deps.contextPopoverEl.style.width = "";
  }

  function positionContextPopover(): void {
    if (!deps.contextPopoverEl || !deps.contextMeterEl || deps.contextPopoverEl.hidden) return;
    const rect = deps.contextMeterEl.getBoundingClientRect();
    const gap = 8;
    const width = Math.min(308, window.innerWidth - 24);
    const popH = Math.max(deps.contextPopoverEl.offsetHeight, 120);
    let left = rect.right - width;
    if (left < 12) left = 12;
    if (left + width > window.innerWidth - 12) {
      left = Math.max(12, window.innerWidth - 12 - width);
    }
    let top = rect.top - gap - popH;
    if (top < 12) {
      top = Math.min(rect.bottom + gap, window.innerHeight - popH - 12);
    }
    deps.contextPopoverEl.style.position = "fixed";
    deps.contextPopoverEl.style.left = `${Math.round(left)}px`;
    deps.contextPopoverEl.style.right = "auto";
    deps.contextPopoverEl.style.width = `${Math.round(width)}px`;
    deps.contextPopoverEl.style.top = `${Math.round(Math.max(12, top))}px`;
    deps.contextPopoverEl.style.bottom = "auto";
    deps.contextPopoverEl.style.zIndex = "10000";
  }

  function openContextPopover(): void {
    if (!deps.contextPopoverEl || !deps.contextMeterEl) return;
    deps.closeModelMenu();
    // Keep the panel on <body> so composer overflow cannot clip it.
    if (deps.contextPopoverEl.parentElement !== document.body) {
      document.body.appendChild(deps.contextPopoverEl);
    }
    deps.contextPopoverEl.hidden = false;
    deps.contextPopoverEl.classList.add("is-open");
    deps.contextMeterEl.classList.add("is-open");
    deps.contextMeterEl.setAttribute("aria-expanded", "true");
    deps.contextMeterEl.closest(".chat-context-wrap")?.classList.add("is-open");
    deps.composerBoxEl.classList.add("is-context-open");
    deps.composerEl.classList.add("is-context-open");
    updateContextMeter();
    // Measure after paint so height is correct for flip-above/below.
    positionContextPopover();
    window.requestAnimationFrame(() => positionContextPopover());
  }

  function toggleContextPopover(): void {
    if (!deps.contextPopoverEl || deps.contextMeterEl?.hidden) return;
    if (deps.contextPopoverEl.hidden) openContextPopover();
    else closeContextPopover();
  }

  function updateContextMeter(): void {
    perfMark("context-meter");
    if (!deps.contextMeterEl || !deps.contextRingFillEl || !deps.contextLabelEl) return;
    const session = deps.activeSession();
    let turnCount = 0;
    for (const m of session.messages) {
      if (m.role === "user" || m.role === "assistant") {
        turnCount += 1;
        if (turnCount > COMPACT_KEEP_TURNS) break;
      }
    }
    const hasContent = turnCount > 0 || Boolean(deps.promptEl.value.trim());
    // Always show the meter so a new empty chat can still open the tip panel.
    if (deps.contextMeterEl.hidden) deps.contextMeterEl.hidden = false;
    const snapshot = hasContent
      ? (deps.contextUsageSnapshot?.(session, deps.promptEl.value) ?? {
          pct: deps.contextUsagePercent(session, deps.promptEl.value),
          exactPct: deps.contextUsagePercent(session, deps.promptEl.value),
          estimated: true,
          tokens: 0,
          limit: null,
        })
      : {
          pct: 0,
          exactPct: 0,
          estimated: true,
          tokens: 0,
          limit: deps.contextUsageSnapshot?.(session, "")?.limit ?? null,
          breakdown: { messages: 0, tools: 0, system: 0, attachments: 0 },
        };
    const pct = snapshot.pct;
    const exactPct = snapshot.exactPct ?? pct;
    const tokens = snapshot.tokens ?? 0;
    const limit = snapshot.limit;
    const limitUnknown = limit == null;
    const offset = String(CONTEXT_RING_LENGTH * (1 - pct / 100));
    const ring = String(CONTEXT_RING_LENGTH);
    if (deps.contextRingFillEl.style.strokeDasharray !== ring) {
      deps.contextRingFillEl.style.strokeDasharray = ring;
    }
    if (deps.contextRingFillEl.style.strokeDashoffset !== offset) {
      deps.contextRingFillEl.style.strokeDashoffset = offset;
    }
    const label = limitUnknown
      ? tokens > 0
        ? formatTokenCount(tokens)
        : "0"
      : `${pct}%`;
    if (session.runtime && lastEmittedDockPct.get(session.runtime) !== pct) {
      lastEmittedDockPct.set(session.runtime, pct);
      void emit("dock-context-usage", { runtime: session.runtime, pct }).catch(() => {});
    }
    if (deps.contextLabelEl.textContent !== label) deps.contextLabelEl.textContent = label;
    const title = t("chat.contextMeterTitle");
    if (deps.contextMeterEl.title !== title) deps.contextMeterEl.title = title;
    deps.contextMeterEl.classList.toggle("is-warn", !limitUnknown && pct >= 70 && pct < 90);
    deps.contextMeterEl.classList.toggle("is-full", !limitUnknown && pct >= 90);
    const popoverTitle = hasContent
      ? t("chat.contextPopoverTitle", { pct: String(pct) })
      : t("chat.contextPopoverTitleEmpty");
    if (deps.contextPopoverTitleEl && deps.contextPopoverTitleEl.textContent !== popoverTitle) {
      deps.contextPopoverTitleEl.textContent = popoverTitle;
    }
    const summaryEl = deps.contextPopoverEl?.querySelector<HTMLElement>("#chat-context-summary");
    if (summaryEl) {
      const summaryText = limitUnknown
        ? getLocale() === "zh"
          ? `已用 ${formatTokenCount(tokens)}`
          : `${formatTokenCount(tokens)} used`
        : `${formatTokenCount(tokens)}/${formatTokenCount(limit)} (${formatPct(exactPct)})`;
      if (summaryEl.textContent !== summaryText) summaryEl.textContent = summaryText;
    }
    const barEl = deps.contextPopoverEl?.querySelector<HTMLElement>(".chat-context-bar");
    if (barEl) barEl.hidden = limitUnknown;
    const barFillEl = deps.contextPopoverEl?.querySelector<HTMLElement>("#chat-context-bar-fill");
    if (barFillEl) {
      const barWidth = hasContent && !limitUnknown ? `${Math.min(100, Math.max(2, exactPct))}%` : "0%";
      if (barFillEl.style.width !== barWidth) barFillEl.style.width = barWidth;
      barFillEl.classList.toggle("is-warn", !limitUnknown && pct >= 70 && pct < 90);
      barFillEl.classList.toggle("is-full", !limitUnknown && pct >= 90);
    }
    const breakdown = snapshot.breakdown;
    if (deps.contextPopoverEl) {
      const sum = breakdown
        ? breakdown.messages + breakdown.tools + breakdown.system + breakdown.attachments
        : 0;
      const items: Array<[keyof ContextBreakdown, number]> = [
        ["messages", breakdown?.messages ?? 0],
        ["tools", breakdown?.tools ?? 0],
        ["system", breakdown?.system ?? 0],
        ["attachments", breakdown?.attachments ?? 0],
      ];
      for (const [key, val] of items) {
        const valEl = deps.contextPopoverEl.querySelector<HTMLElement>(
          `[data-context-item="${key}"] .chat-context-row-val`,
        );
        if (!valEl) continue;
        const share = sum > 0 && val > 0 ? (val / sum) * 100 : 0;
        const nextText = formatPct(share);
        if (valEl.textContent !== nextText) valEl.textContent = nextText;
      }
    }
    const popoverBody = !hasContent
      ? t("chat.contextPopoverBodyEmpty")
      : limitUnknown
        ? getLocale() === "zh"
          ? "当前模型未提供容量上限，以上为已用上下文；对话较长时点「精简对话」会更稳。"
          : "This model does not report a context limit. Showing tokens used — compact if the chat gets long."
        : pct >= 70
          ? t("chat.contextNearFull")
          : snapshot.estimated
            ? t("chat.contextPopoverBody", { pct: String(pct) })
            : t("chat.contextPopoverBodyMeasured", { pct: String(pct) });
    if (deps.contextPopoverBodyEl && deps.contextPopoverBodyEl.textContent !== popoverBody) {
      deps.contextPopoverBodyEl.textContent = popoverBody;
    }
    const canCompact = turnCount > COMPACT_KEEP_TURNS && !deps.isComposerLocked();
    if (deps.contextCompactEl) {
      deps.contextCompactEl.disabled = !canCompact;
      deps.contextCompactEl.hidden = !hasContent;
    }
    if (deps.contextPopoverEl && !deps.contextPopoverEl.hidden) {
      positionContextPopover();
    }
  }

  return {
    closeContextPopover,
    positionContextPopover,
    openContextPopover,
    toggleContextPopover,
    updateContextMeter,
  };
}
