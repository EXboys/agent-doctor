import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { dockDragBegin, dockDragCancel, dockDragEnd, dockDragMove, dockSnapEdge } from "../ipc";
import { createPositionSender, type PositionSender } from "./drag-coalesce";

// Seeded from the clock so a reloaded Dock page never reuses a generation
// the backend has already marked as finished.
let nextGeneration = Date.now();

interface Gesture {
  pointerId: number;
  generation: number;
  captureEl: HTMLElement;
  startX: number;
  startY: number;
  lastX: number;
  lastY: number;
  originX: number;
  originY: number;
  originReady: boolean;
  moved: boolean;
  done: boolean;
  sender: PositionSender | null;
}

export function bindDockDrag(
  gripEl: HTMLElement | null,
  isZh: () => boolean,
  onToggleCollapsed: () => void,
  capsuleEl?: HTMLElement | null,
): void {
  if (!gripEl) return;
  const dragTip = isZh() ? "拖动调整位置，双击收起或展开" : "Drag to move; double-click to collapse or expand";
  gripEl.title = dragTip;
  gripEl.setAttribute("aria-label", dragTip);

  const DRAG_SLOP = 3;
  const dragEl = capsuleEl ?? gripEl;
  const win = getCurrentWebviewWindow();
  let gesture: Gesture | null = null;
  let completion: Promise<void> = Promise.resolve();

  function capture(cur: Gesture): void {
    try {
      if (!cur.captureEl.hasPointerCapture(cur.pointerId)) cur.captureEl.setPointerCapture(cur.pointerId);
    } catch {}
  }

  function release(cur: Gesture): void {
    dragEl.classList.remove("is-dragging");
    try {
      if (cur.captureEl.hasPointerCapture(cur.pointerId)) cur.captureEl.releasePointerCapture(cur.pointerId);
    } catch {}
  }

  function startMoving(cur: Gesture): void {
    cur.moved = true;
    const generation = cur.generation;
    dragEl.classList.add("is-dragging");
    void dockDragBegin(generation).catch(() => {});
    cur.sender = createPositionSender((x, y) => dockDragMove(generation, x, y));
    capture(cur);
  }

  /** Apply the final position, then snap. Older in-flight moves settle first. */
  function completeDrag(cur: Gesture): void {
    const finalX = cur.originX + (cur.lastX - cur.startX);
    const finalY = cur.originY + (cur.lastY - cur.startY);
    completion = completion.then(async () => {
      try {
        await cur.sender?.settle();
        await dockDragEnd(cur.generation, Math.round(finalX), Math.round(finalY));
      } catch {}
      await dockSnapEdge().catch(() => {});
    });
  }

  // Stop scheduling further moves immediately, even if an earlier gesture is
  // still snapping.
  function stopSender(cur: Gesture): void {
    void cur.sender?.settle();
  }

  function finishDrag(cur: Gesture): void {
    if (cur.done) return;
    cur.done = true;
    release(cur);
    if (!cur.moved) {
      if (gesture === cur) gesture = null;
      return;
    }
    stopSender(cur);
    if (cur.originReady) {
      if (gesture === cur) gesture = null;
      completeDrag(cur);
    }
    // Otherwise the origin lookup is still pending; it completes the drag.
  }

  dragEl.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || !event.isPrimary) return;
    const target = event.target as Element | null;
    if (target?.closest?.("button")) return;
    event.preventDefault();
    if (gesture) finishDrag(gesture);
    if (event.detail > 1) return;

    nextGeneration += 1;
    // Capture on the grip when the press starts there, so the resulting
    // click and dblclick events still reach the grip.
    const cur: Gesture = {
      pointerId: event.pointerId,
      generation: nextGeneration,
      captureEl: target && gripEl.contains(target as Node) ? gripEl : dragEl,
      startX: event.screenX,
      startY: event.screenY,
      lastX: event.screenX,
      lastY: event.screenY,
      originX: 0,
      originY: 0,
      originReady: false,
      moved: false,
      done: false,
      sender: null,
    };
    gesture = cur;
    capture(cur);

    const previous = completion;
    void (async () => {
      try {
        await previous;
        const [pos, scale] = await Promise.all([win.outerPosition(), win.scaleFactor()]);
        if (!Number.isFinite(scale) || scale <= 0) throw new Error("Invalid dock scale factor");
        if (!cur.done && gesture !== cur) return;
        if (cur.done && !cur.moved) return;
        cur.originX = pos.x / scale;
        cur.originY = pos.y / scale;
        cur.originReady = true;
        if (cur.done) {
          if (gesture === cur) gesture = null;
          if (cur.moved) completeDrag(cur);
        } else if (cur.moved) {
          cur.sender?.push(cur.originX + (cur.lastX - cur.startX), cur.originY + (cur.lastY - cur.startY));
        }
      } catch {
        if (gesture === cur) {
          gesture = null;
          release(cur);
        }
        cur.done = true;
        if (cur.moved) {
          stopSender(cur);
          completion = completion.then(() => dockDragCancel(cur.generation)).catch(() => {});
        }
      }
    })();
  });

  // The grip is small: track the whole gesture on window so a quick move that
  // leaves the grip (or the capsule) is never lost.
  window.addEventListener("pointermove", (event) => {
    const cur = gesture;
    if (!cur || cur.pointerId !== event.pointerId || cur.done) return;
    cur.lastX = event.screenX;
    cur.lastY = event.screenY;
    const dx = cur.lastX - cur.startX;
    const dy = cur.lastY - cur.startY;
    if (!cur.moved && Math.hypot(dx, dy) < DRAG_SLOP) return;
    if (!cur.moved) startMoving(cur);
    if (cur.originReady) {
      cur.sender?.push(cur.originX + dx, cur.originY + dy);
    }
  });

  function onPointerEnd(event: PointerEvent): void {
    const cur = gesture;
    if (!cur || cur.pointerId !== event.pointerId || cur.done) return;
    if (event.type === "pointerup") {
      cur.lastX = event.screenX;
      cur.lastY = event.screenY;
    }
    finishDrag(cur);
  }

  window.addEventListener("pointerup", onPointerEnd);
  window.addEventListener("pointercancel", onPointerEnd);
  window.addEventListener("blur", (event) => {
    if (event.target !== window) return;
    if (gesture) finishDrag(gesture);
  });
  dragEl.addEventListener("dragstart", (event) => {
    const target = event.target as Element | null;
    if (!target?.closest?.("button")) event.preventDefault();
  });

  gripEl.addEventListener("dblclick", (event) => {
    event.preventDefault();
    onToggleCollapsed();
  });
}
