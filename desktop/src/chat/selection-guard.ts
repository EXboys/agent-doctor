/**
 * Streaming repaints rebuild the live tail (and sometimes the frozen head)
 * every ~80ms. Replacing those nodes while the reader has text selected
 * inside them drops the selection. This gate defers such a repaint while a
 * non-collapsed selection touches the target, and flushes the latest content
 * once the selection clears (selectionchange / mouseup) or on a retry tick.
 */

export type RangeLike = {
  intersectsNode?: (node: Node) => boolean;
  startContainer: Node;
  endContainer: Node;
  collapsed?: boolean;
};

export type SelectionLike = {
  isCollapsed: boolean;
  rangeCount: number;
  getRangeAt(index: number): RangeLike;
};

function rangeTouches(range: RangeLike, root: Node): boolean {
  if (range.collapsed) return false;
  if (typeof range.intersectsNode === "function") {
    try {
      return range.intersectsNode(root);
    } catch {
      /* fall through to containment */
    }
  }
  return root.contains(range.startContainer) || root.contains(range.endContainer);
}

export function selectionIntersects(root: Node, selection: SelectionLike | null | undefined): boolean {
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return false;
  for (let i = 0; i < selection.rangeCount; i += 1) {
    if (rangeTouches(selection.getRangeAt(i), root)) return true;
  }
  return false;
}

function liveSelection(): SelectionLike | null {
  try {
    return typeof window !== "undefined" && typeof window.getSelection === "function"
      ? (window.getSelection() as unknown as SelectionLike | null)
      : null;
  } catch {
    return null;
  }
}

export type SelectionPaintGate = {
  /** True when the repaint may touch `target` now; otherwise it is deferred and `flush` runs later. */
  allow(target: Node, flush: () => void): boolean;
  /** Re-check after the selection may have changed. */
  recheck(): void;
  deferred(): boolean;
  /** Drop a deferred repaint (the target is gone or was redrawn another way). */
  cancel(): void;
};

export function createSelectionPaintGate(opts?: {
  getSelection?: () => SelectionLike | null;
  retryMs?: number;
  listen?: boolean;
}): SelectionPaintGate {
  const getSelection = opts?.getSelection ?? liveSelection;
  const retryMs = opts?.retryMs ?? 600;
  let target: Node | null = null;
  let flush: (() => void) | null = null;
  let timer = 0;

  function clearTimer(): void {
    if (timer) {
      clearTimeout(timer);
      timer = 0;
    }
  }

  function blocked(): boolean {
    if (!target) return false;
    if ((target as HTMLElement).isConnected === false) return false;
    return selectionIntersects(target, getSelection());
  }

  function arm(): void {
    if (timer) return;
    timer = setTimeout(() => {
      timer = 0;
      recheck();
    }, retryMs);
  }

  function recheck(): void {
    if (!flush) return;
    if (blocked()) {
      arm();
      return;
    }
    const run = flush;
    flush = null;
    target = null;
    clearTimer();
    run();
  }

  if (opts?.listen !== false && typeof document !== "undefined") {
    document.addEventListener("selectionchange", () => recheck());
    document.addEventListener("mouseup", () => recheck());
    document.addEventListener("keyup", () => recheck());
  }

  return {
    allow(next: Node, run: () => void): boolean {
      if (selectionIntersects(next, getSelection())) {
        target = next;
        flush = run;
        arm();
        return false;
      }
      // A safe repaint of the same target paints the newest content, so its
      // deferred repaint is stale. A deferred repaint of another bubble (a
      // sealed segment the reader is still selecting) stays pending.
      if (target === next) {
        flush = null;
        target = null;
        clearTimer();
      }
      return true;
    },
    recheck,
    deferred: () => flush !== null,
    cancel(): void {
      flush = null;
      target = null;
      clearTimer();
    },
  };
}
