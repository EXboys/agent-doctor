import { CHIP_DRAG_SLOP, islandState } from "./state";
import { islandPlaceChip, islandSetHover } from "../ipc";
import { setHover } from "./ask-view";

export function bindStatusChipDrag(rootEl: HTMLElement | null): void {
  if (!rootEl || !document.documentElement.classList.contains("is-status-chip")) return;
  const root = rootEl;
  let label = "";
  let pending: { x: number; y: number; commit: boolean } | null = null;
  let pumping = false;
  let gesture: {
    pointerId: number;
    target: Element | null;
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

  function sendPlace(x: number, y: number, commit: boolean): void {
    if (!label) return;
    pending = pending?.commit === true ? pending : { x, y, commit };
    if (pumping) return;
    pumping = true;
    void (async () => {
      while (pending) {
        const next = pending;
        pending = null;
        await islandPlaceChip(label, next.x, next.y, next.commit).catch(() => {});
      }
      pumping = false;
    })();
  }

  function placeGesture(commit: boolean): void {
    const current = gesture;
    if (!current || !current.originReady) return;
    sendPlace(
      current.originX + (current.lastX - current.startX),
      current.originY + (current.lastY - current.startY),
      commit,
    );
  }

  root.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    const target = event.target instanceof Element ? event.target : null;
    if (
      target?.closest("input, textarea, button, a, label, .island-row-body, .island-shot-card")
    ) {
      return;
    }
    const pointerId = event.pointerId;
    gesture = {
      pointerId,
      target,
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
    void import("@tauri-apps/api/webviewWindow")
      .then(async ({ getCurrentWebviewWindow }) => {
        const win = getCurrentWebviewWindow();
        label = win.label;
        const pos = await win.outerPosition();
        const scale = await win.scaleFactor();
        const current = gesture;
        if (!current || current.pointerId !== pointerId || scale <= 0) return;
        current.originX = pos.x / scale;
        current.originY = pos.y / scale;
        current.originReady = true;
        if (current.moved) placeGesture(current.done);
        if (current.done) gesture = null;
      })
      .catch(() => {});
  });

  root.addEventListener("pointermove", (event) => {
    const current = gesture;
    if (!current || current.pointerId !== event.pointerId) return;
    current.lastX = event.screenX;
    current.lastY = event.screenY;
    const dx = current.lastX - current.startX;
    const dy = current.lastY - current.startY;
    if (!current.moved && Math.hypot(dx, dy) < CHIP_DRAG_SLOP) return;
    if (!current.moved) {
      current.moved = true;
      // Capture only once a drag starts so clicks inside the card keep their own target.
      try {
        root.setPointerCapture(event.pointerId);
      } catch {}
    }
    root.classList.add("is-dragging");
    placeGesture(false);
  });

  function finishDrag(event: PointerEvent, restoreOnClick: boolean): void {
    const current = gesture;
    if (!current || current.pointerId !== event.pointerId) return;
    current.lastX = event.screenX;
    current.lastY = event.screenY;
    current.done = true;
    root.classList.remove("is-dragging");
    if (!current.moved) {
      gesture = null;
      if (!restoreOnClick) return;
      // Collapsed chip → open the card. Clicking the top pill bar again folds
      // it back; clicks inside the card body keep it open.
      if (!root.classList.contains("is-expanded")) {
        setHover(true, true);
      } else if (!islandState.shot && current.target?.closest(".island-pill")) {
        window.clearTimeout(islandState.hoverTimer);
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        islandState.pointerInside = false;
        void islandSetHover(false, false).catch(() => {});
      }
      return;
    }
    if (current.originReady) {
      placeGesture(true);
      gesture = null;
    }
  }

  root.addEventListener("pointerup", (event) => finishDrag(event, true));
  root.addEventListener("pointercancel", (event) => finishDrag(event, false));
}
