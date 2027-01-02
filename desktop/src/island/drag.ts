import { CHIP_DRAG_SLOP } from "./state";
import { islandFollowDrag, islandPlaceChip } from "../ipc";
import { setHover } from "./ask-view";

export function bindStatusChipDrag(rootEl: HTMLElement | null): void {
  if (!rootEl || !document.documentElement.classList.contains("is-status-chip")) return;
  const root = rootEl;
  let label = "";
  let pending: { x: number; y: number; commit: boolean } | null = null;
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

  let native = true;
  void import("@tauri-apps/api/webviewWindow")
    .then(({ getCurrentWebviewWindow }) => {
      label = getCurrentWebviewWindow().label;
    })
    .catch(() => {});

  /** The backend follows the cursor, which survives moves too fast for the page. */
  function followNatively(pointerId: number): void {
    try {
      root.setPointerCapture(pointerId);
    } catch {}
    const wasOpen = root.classList.contains("is-expanded");
    void islandFollowDrag(label).then(
      (moved) => {
        if (!moved && !wasOpen && !root.classList.contains("is-expanded")) setHover(true, true);
      },
      () => {
        native = false;
      },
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
    if (native && label && event.pointerType === "mouse" && !root.classList.contains("is-expanded")) {
      followNatively(pointerId);
      return;
    }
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
    // The chip is only 28px tall, so the first move of a fast drag is already
    // outside it. Capture now or that move is lost.
    if (!root.classList.contains("is-expanded")) {
      try {
        root.setPointerCapture(pointerId);
      } catch {}
    }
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
      // Inside the card, capture only once a drag starts so clicks keep their own target.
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
      // Collapsed chip → open the card. Clicks inside the card keep it open.
      if (!root.classList.contains("is-expanded")) setHover(true, true);
      return;
    }
    if (current.originReady) {
      placeGesture(true);
      gesture = null;
    }
  }

  root.addEventListener("pointerup", (event) => finishDrag(event, true));
  root.addEventListener("pointercancel", (event) => finishDrag(event, false));
  root.addEventListener("lostpointercapture", (event) => {
    if (event.target === root && gesture && !gesture.done) finishDrag(event, false);
  });
}
