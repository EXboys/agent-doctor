import type { TaskRun, TaskRunUsage } from "../types";

export type IslandUsageLevel = "normal" | "warn" | "danger";

export interface IslandUsageView {
  context: string | null;
  cache: string | null;
  tokens: string | null;
  text: string;
  level: IslandUsageLevel;
  title: string;
}

function count(value: number | null | undefined): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 0;
}

function compactTokens(value: number): string {
  if (value >= 1_000_000) return (value / 1_000_000).toFixed(1).replace(/\.0$/, "") + "M";
  if (value >= 1_000) return (value / 1_000).toFixed(1).replace(/\.0$/, "") + "k";
  return String(Math.round(value));
}

/** Compact usage text for an island task. Returns null when nothing was reported. */
export function islandUsageView(
  usage: TaskRunUsage | null | undefined,
  locale: "zh" | "en" = "zh",
): IslandUsageView | null {
  if (!usage) return null;
  const input = count(usage.input_tokens);
  const output = count(usage.output_tokens);
  const cacheRead = count(usage.cache_read_tokens);
  const cacheWrite = count(usage.cache_write_tokens);
  const total = input + output + cacheRead + cacheWrite;
  const limit = count(usage.context_limit);
  const used =
    typeof usage.context_used === "number" &&
    Number.isFinite(usage.context_used) &&
    usage.context_used >= 0
      ? usage.context_used
      : null;

  let context: string | null = null;
  let cache: string | null = null;
  let tokens: string | null = null;
  let level: IslandUsageLevel = "normal";
  const details: string[] = [];

  if (used !== null && limit > 0) {
    const pct = (used / limit) * 100;
    level = pct >= 90 ? "danger" : pct >= 70 ? "warn" : "normal";
    context = "Ctx " + Math.min(100, Math.round(pct)) + "%";
    details.push(
      (locale === "en" ? "Context: " : "上下文：") +
        used.toLocaleString("en-US") + " / " + limit.toLocaleString("en-US"),
    );
  }
  if (input + cacheRead > 0 && cacheRead > 0) {
    cache = "Cache " + Math.round((cacheRead / (input + cacheRead)) * 100) + "%";
  }
  if (total > 0) {
    details.push(
      locale === "en"
        ? "Input " + input + " · Cache read " + cacheRead + " · Cache write " + cacheWrite + " · Output " + output
        : "输入 " + input + " · 缓存读取 " + cacheRead + " · 缓存写入 " + cacheWrite + " · 输出 " + output,
    );
    if (!context && !cache) tokens = compactTokens(total) + " tokens";
  }

  const parts = [context, cache, tokens].filter((part): part is string => part !== null);
  if (!parts.length) return null;
  return { context, cache, tokens, text: parts.join(" · "), level, title: details.join("\n") };
}

export function renderIslandUsage(view: IslandUsageView | null): HTMLElement | null {
  if (!view) return null;
  const line = document.createElement("span");
  line.className = "island-usage";
  line.title = view.title;
  Object.assign(line.style, {
    display: "flex",
    flexWrap: "wrap",
    gap: "0 6px",
    fontSize: "11px",
    lineHeight: "1.35",
    color: "rgba(255, 255, 255, 0.5)",
    fontVariantNumeric: "tabular-nums",
  });
  const parts = [view.context, view.cache, view.tokens].filter(
    (part): part is string => part !== null,
  );
  parts.forEach((part, index) => {
    if (index > 0) {
      const separator = document.createElement("span");
      separator.textContent = "·";
      separator.setAttribute("aria-hidden", "true");
      line.append(separator);
    }
    const span = document.createElement("span");
    span.textContent = part;
    if (index === 0 && view.context) {
      span.dataset.level = view.level;
      if (view.level === "warn") span.style.color = "color-mix(in srgb, var(--warn) 55%, white)";
      if (view.level === "danger") span.style.color = "color-mix(in srgb, var(--danger) 55%, white)";
    }
    line.append(span);
  });
  return line;
}

export function appendIslandUsage(
  item: HTMLElement,
  run: TaskRun | undefined,
  locale: "zh" | "en" = "zh",
): void {
  if (!run?.usage) return;
  const line = renderIslandUsage(islandUsageView(run.usage, locale));
  if (!line) return;
  const copy =
    item.querySelector<HTMLElement>(".island-row-head .island-copy") ??
    item.querySelector<HTMLElement>(".island-copy");
  if (copy) copy.append(line);
}
