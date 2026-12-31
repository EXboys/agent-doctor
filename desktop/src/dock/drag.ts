import { LogicalPosition } from "@tauri-apps/api/dpi";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { dockSnapEdge } from "../ipc";

export function bindDockDrag(
  gripEl: HTMLElement | null,
  isZh: () => boolean,
  onToggleCollapsed: () => void,
): void {
  if (!gripEl) return;
  const dragTip = isZh() ? "拖动调整位置，双击收起或展开" : "Drag to move; double-click to collapse or expand";
  gripEl.title = dragTip;
  gripEl.setAttribute("aria-label", dragTip);

  const DRAG_SLOP = 4;
  const win = getCurrentWebviewWindow();
  let pendingPos: { x: number; y: number } | null = null;
  let pumping = false;
  let gesture: {
    pointerId: number;
    startX: number;
    startY: number;
    lastX: number;
    lastY: number;
    originX: number;
    originY: number;
    originReady: boolean;
    moved: boolean;
    done: boolean;
  } | null = null;

  function pumpPosition(x: number, y: number): void {
    pendingPos = { x, y };
    if (pumping) return;
    pumping = true;
    void (async () => {
      while (pendingPos) {
        const next = pendingPos;
        pendingPos = null;
        await win.setPosition(new LogicalPosition(Math.round(next.x), Math.round(next.y))).catch(() => {});
      }
      pumping = false;
    })();
  }

  gripEl.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || event.detail > 1) return;
    const pointerId = event.pointerId;
    gesture = {
      pointerId,
      startX: event.screenX,
      startY: event.screenY,
      lastX: event.screenX,
      lastY: event.screenY,
      originX: 0,
      originY: 0,
      originReady: false,
      moved: false,
      done: false,
    };
    void (async () => {
      try {
        const [pos, scale] = await Promise.all([win.outerPosition(), win.scaleFactor()]);
        const cur = gesture;
        if (!cur || cur.pointerId !== pointerId || scale <= 0) return;
        cur.originX = pos.x / scale;
        cur.originY = pos.y / scale;
        cur.originReady = true;
        if (cur.moved) {
          pumpPosition(cur.originX + (cur.lastX - cur.startX), cur.originY + (cur.lastY - cur.startY));
        }
        if (cur.done) {
          gesture = null;
          if (cur.moved) void dockSnapEdge().catch(() => {});
        }
      } catch {
        if (gesture?.pointerId === pointerId) gesture = null;
      }
    })();
  });

  gripEl.addEventListener("pointermove", (event) => {
    const cur = gesture;
    if (!cur || cur.pointerId !== event.pointerId) return;
    cur.lastX = event.screenX;
    cur.lastY = event.screenY;
    const dx = cur.lastX - cur.startX;
    const dy = cur.lastY - cur.startY;
    if (!cur.moved && Math.hypot(dx, dy) < DRAG_SLOP) return;
    if (!cur.moved) {
      cur.moved = true;
      try {
        gripEl.setPointerCapture(event.pointerId);
      } catch {}
    }
    if (cur.originReady) {
      pumpPosition(cur.originX + dx, cur.originY + dy);
    }
  });

  function finishDrag(event: PointerEvent): void {
    const cur = gesture;
    if (!cur || cur.pointerId !== event.pointerId) return;
    cur.lastX = event.screenX;
    cur.lastY = event.screenY;
    cur.done = true;
    try {
      if (gripEl?.hasPointerCapture(event.pointerId)) gripEl.releasePointerCapture(event.pointerId);
    } catch {}
    if (!cur.moved) {
      gesture = null;
      return;
    }
    if (cur.originReady) {
      const finalX = cur.originX + (cur.lastX - cur.startX);
      const finalY = cur.originY + (cur.lastY - cur.startY);
      gesture = null;
      void win
        .setPosition(new LogicalPosition(Math.round(finalX), Math.round(finalY)))
        .catch(() => {})
        .finally(() => {
          void dockSnapEdge().catch(() => {});
        });
    }
  }

  gripEl.addEventListener("pointerup", finishDrag);
  gripEl.addEventListener("pointercancel", finishDrag);
  gripEl.addEventListener("dblclick", (event) => {
    event.preventDefault();
    onToggleCollapsed();
  });
}
