import { getCurrentWebview } from "@tauri-apps/api/webview";

export interface DropPoint {
  x: number;
  y: number;
}

export interface DockAgentRect {
  runtime: string;
  left: number;
  top: number;
  right: number;
  bottom: number;
}

const GAP_TOLERANCE_PX = 4;

export function isMacOsNavigator(): boolean {
  if (typeof navigator === "undefined") return false;
  const hint = navigator.platform || navigator.userAgent || "";
  return /mac/i.test(hint);
}

/**
 * Convert Tauri's DragDropEvent cursor coordinates into CSS logical viewport
 * coordinates for hit-testing against getBoundingClientRect().
 *
 * Platform quirk in wry/tauri-runtime-wry:
 * - macOS (WKWebView): `NSDraggingInfo.draggingLocation` is already in AppKit
 *   logical points (= CSS px), even though Tauri wraps it as PhysicalPosition.
 *   Dividing by `devicePixelRatio` on Retina halves `y` and shifts hits upward.
 * - Windows (WebView2) / others: `ScreenToClient` reports physical pixels and
 *   must be divided by `devicePixelRatio`.
 */
export function resolveDropClientPoint(
  position: DropPoint,
  dpr: number,
  viewport?: { width: number; height: number },
  isMac: boolean = isMacOsNavigator(),
): DropPoint {
  const scale = Number.isFinite(dpr) && dpr > 0 ? dpr : 1;
  const raw = { x: position.x, y: position.y };
  if (scale === 1) return raw;
  const scaled = { x: position.x / scale, y: position.y / scale };
  const inBounds = (pt: DropPoint): boolean =>
    Boolean(
      viewport &&
        viewport.width > 0 &&
        viewport.height > 0 &&
        pt.x >= -16 &&
        pt.x <= viewport.width + 16 &&
        pt.y >= -16 &&
        pt.y <= viewport.height + 16,
    );
  if (isMac) {
    if (!viewport || inBounds(raw)) return raw;
    return inBounds(scaled) ? scaled : raw;
  }
  if (!viewport || inBounds(scaled)) return scaled;
  return inBounds(raw) ? raw : scaled;
}

/**
 * Hit-test a logical point against Dock agent buttons, allowing a small
 * vertical tolerance so drops in the gap between icons snap cleanly.
 */
export function hitTestDockAgent(point: DropPoint, rects: DockAgentRect[]): string | null {
  for (const rect of rects) {
    if (
      point.x >= rect.left - GAP_TOLERANCE_PX &&
      point.x <= rect.right + GAP_TOLERANCE_PX &&
      point.y >= rect.top &&
      point.y <= rect.bottom
    ) {
      return rect.runtime;
    }
  }
  let closest: { runtime: string; dist: number } | null = null;
  for (const rect of rects) {
    if (
      point.x < rect.left - GAP_TOLERANCE_PX ||
      point.x > rect.right + GAP_TOLERANCE_PX
    ) {
      continue;
    }
    const dist =
      point.y < rect.top
        ? rect.top - point.y
        : point.y > rect.bottom
          ? point.y - rect.bottom
          : 0;
    if (dist <= GAP_TOLERANCE_PX && (!closest || dist < closest.dist)) {
      closest = { runtime: rect.runtime, dist };
    }
  }
  return closest?.runtime ?? null;
}

export function pickDropTargetRuntime(
  hovered: string | null,
  activeRuntime: string | null,
  availableRuntimes: string[],
): string | null {
  if (hovered && hovered.trim()) return hovered.trim();
  if (activeRuntime && activeRuntime.trim()) return activeRuntime.trim();
  const first = availableRuntimes.find((r) => Boolean(r && r.trim()));
  return first ? first.trim() : null;
}

export function normalizeDroppedPaths(paths: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of paths) {
    const trimmed = raw.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
  }
  return out;
}

export interface BindDockFileDropDeps {
  capsuleEl: HTMLElement | null;
  agentsEl: HTMLElement | null;
  getActiveRuntime: () => string | null;
  onDrop: (runtime: string | null, paths: string[]) => void | Promise<void>;
}

/**
 * Bind native Tauri file drag-and-drop on the Dock capsule without interfering
 * with pointer-based capsule dragging on #dock-grip.
 */
export async function bindDockFileDrop(deps: BindDockFileDropDeps): Promise<void> {
  let hoveredRuntime: string | null = null;

  function readAgentRects(): DockAgentRect[] {
    if (!deps.agentsEl) return [];
    const out: DockAgentRect[] = [];
    for (const btn of deps.agentsEl.querySelectorAll<HTMLElement>(".dock-agent-btn[data-runtime]")) {
      const runtime = btn.dataset.runtime;
      if (!runtime) continue;
      const r = btn.getBoundingClientRect();
      out.push({ runtime, left: r.left, top: r.top, right: r.right, bottom: r.bottom });
    }
    return out;
  }

  function applyHighlight(active: boolean, runtime: string | null): void {
    hoveredRuntime = active ? runtime : null;
    deps.capsuleEl?.classList.toggle("is-file-drop-active", active);
    if (!deps.agentsEl) return;
    for (const btn of deps.agentsEl.querySelectorAll<HTMLElement>(".dock-agent-btn[data-runtime]")) {
      btn.classList.toggle("is-drop-target", Boolean(active && runtime && btn.dataset.runtime === runtime));
    }
  }

  function resolveHover(position: DropPoint | undefined): string | null {
    if (!position) return null;
    const pt = resolveDropClientPoint(position, window.devicePixelRatio || 1, {
      width: window.innerWidth,
      height: window.innerHeight,
    });
    return hitTestDockAgent(pt, readAgentRects());
  }

  try {
    await getCurrentWebview().onDragDropEvent((event) => {
      const payload = event.payload;
      if (payload.type === "enter" || payload.type === "over") {
        const hit = resolveHover(payload.position);
        applyHighlight(true, hit);
        return;
      }
      if (payload.type === "leave") {
        applyHighlight(false, null);
        return;
      }
      if (payload.type === "drop") {
        const rects = readAgentRects();
        const hit = resolveHover(payload.position) ?? hoveredRuntime;
        applyHighlight(false, null);
        const paths = normalizeDroppedPaths(payload.paths ?? []);
        if (paths.length === 0) return;
        const target = pickDropTargetRuntime(
          hit,
          deps.getActiveRuntime(),
          rects.map((r) => r.runtime),
        );
        void deps.onDrop(target, paths);
      }
    });
  } catch {
    /* browser preview without Tauri drag-drop */
  }
}
