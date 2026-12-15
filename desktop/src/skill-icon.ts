import type { SkillCategoryId } from "./skill-categories";

const stroke =
  'fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"';

const GLYPHS: Record<string, string> = {
  web: `<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8" ${stroke}/><path d="M4 12h16M12 4c2.2 2.5 3.4 5.2 3.4 8s-1.2 5.5-3.4 8c-2.2-2.5-3.4-5.2-3.4-8s1.2-5.5 3.4-8z" ${stroke}/></svg>`,
  data: `<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4.5" width="16" height="15" rx="2" ${stroke}/><path d="M4 9.5h16M4 14.5h16M10 4.5v15" ${stroke}/></svg>`,
  docs: `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 3.5h7l4.5 4.5V20a1.5 1.5 0 0 1-1.5 1.5H7A1.5 1.5 0 0 1 5.5 20V5A1.5 1.5 0 0 1 7 3.5z" ${stroke}/><path d="M14 3.5V8h4.5M8.5 13h7M8.5 16.5h4.5" ${stroke}/></svg>`,
  office: `<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3.5" y="8" width="17" height="11.5" rx="2" ${stroke}/><path d="M8.5 8V6.2A1.7 1.7 0 0 1 10.2 4.5h3.6A1.7 1.7 0 0 1 15.5 6.2V8M3.5 13h17" ${stroke}/></svg>`,
  design: `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4.5 19.5l4.2-1.1L19 8.1a1.9 1.9 0 0 0-2.7-2.7L6 15.7l-1.5 3.8z" ${stroke}/><path d="M14.2 6.6l3.2 3.2" ${stroke}/></svg>`,
  ops: `<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4" width="16" height="6" rx="1.6" ${stroke}/><rect x="4" y="14" width="16" height="6" rx="1.6" ${stroke}/><path d="M7.5 7h.1M7.5 17h.1" ${stroke}/></svg>`,
  ai: `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3.2l1.3 4.3 4.3 1.3-4.3 1.3L12 14.4l-1.3-4.3-4.3-1.3 4.3-1.3L12 3.2zM17.6 14.2l.7 2.2 2.2.7-2.2.7-.7 2.2-.7-2.2-2.2-.7 2.2-.7.7-2.2z" ${stroke}/></svg>`,
  dev: `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8.5 8L4.5 12l4 4M15.5 8l4 4-4 4M13.2 5.5l-2.4 13" ${stroke}/></svg>`,
  pack: `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3.5l8 4-8 4-8-4 8-4zM4 11.5l8 4 8-4M4 15.5l8 4 8-4" ${stroke}/></svg>`,
  mcp: `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 7V3.5M15 7V3.5M8 7h8v5.2a4 4 0 0 1-8 0V7zM12 16.2V20.5" ${stroke}/></svg>`,
  other: `<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="4.5" y="4.5" width="6.2" height="6.2" rx="1.4" ${stroke}/><rect x="13.3" y="4.5" width="6.2" height="6.2" rx="1.4" ${stroke}/><rect x="4.5" y="13.3" width="6.2" height="6.2" rx="1.4" ${stroke}/><rect x="13.3" y="13.3" width="6.2" height="6.2" rx="1.4" ${stroke}/></svg>`,
};

export function paintSkillIcon(
  el: HTMLElement,
  opts: { category?: SkillCategoryId; kind?: "skill" | "pack" | "mcp" },
): void {
  const tone = opts.kind === "pack" ? "pack" : opts.kind === "mcp" ? "mcp" : (opts.category ?? "other");
  el.classList.add("has-glyph");
  el.dataset.skillTone = tone;
  el.setAttribute("aria-hidden", "true");
  el.innerHTML = GLYPHS[tone] ?? GLYPHS.other;
}
