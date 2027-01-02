import { withoutChatLogJump } from "./activity";
import { loadReadingAnchor } from "./reading-position";
import {
  chatReading,
  createThrottledPersist,
  persistReadingPlace,
  placeReadingAnchor,
} from "./reading-state";

/**
 * Transcript-side wiring for the reading-position state machine: anchor
 * persistence triggers, image-load re-placement, and the two-frame settle
 * that ends a restore. Kept out of bubbles.ts so the transcript renderer
 * stays small.
 */
export function createReadingLog(deps: {
  logEl: HTMLElement;
  activeSessionId: () => string;
  /** True while the history pump has a frame scheduled. */
  historyBusy: () => boolean;
  historyToken: () => number;
}) {
  const { logEl } = deps;

  /** While restoring, re-place the anchor; it is not cleared here. */
  function reapplyPendingRestore(): void {
    const pending = chatReading.pending();
    if (!pending || !chatReading.isRestoring(deps.activeSessionId())) return;
    withoutChatLogJump(() => chatReading.notePlaced(placeReadingAnchor(logEl, pending.anchor)));
  }

  /** Remember the reading place on blur, hide, page hide and settled scrolls. */
  const persistPlace = createThrottledPersist(() => persistReadingPlace(logEl, deps.activeSessionId()));
  window.addEventListener("blur", () => persistPlace.flush());
  window.addEventListener("pagehide", () => persistPlace.flush());
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") persistPlace.flush();
  });
  logEl.addEventListener(
    "scroll",
    () => {
      persistPlace.schedule();
    },
    { passive: true },
  );

  let settleToken = 0;

  /**
   * Earlier batches, images and markdown settle over a few frames. Once the
   * history pump is idle, re-place the anchor across two frames, then leave
   * restoring for reading. Never falls back to pinning the bottom.
   */
  function scheduleRestoreSettle(): void {
    if (!chatReading.isRestoring(deps.activeSessionId())) return;
    const token = ++settleToken;
    const history = deps.historyToken();
    window.requestAnimationFrame(() => {
      window.requestAnimationFrame(() => {
        if (token !== settleToken || history !== deps.historyToken()) return;
        if (!chatReading.isRestoring(deps.activeSessionId())) return;
        if (deps.historyBusy()) return; // the pump settles when it is done
        reapplyPendingRestore();
        chatReading.settle();
        persistPlace.schedule();
      });
    });
  }

  function onImageLoad(): void {
    if (chatReading.isRestoring(deps.activeSessionId())) {
      reapplyPendingRestore();
      return;
    }
    // A reader who scrolled up keeps that place when an image above settles.
    if (chatReading.mode() !== "reading" || logEl.dataset.pin !== "0") return;
    const saved = loadReadingAnchor(deps.activeSessionId());
    if (saved && !saved.pin) withoutChatLogJump(() => placeReadingAnchor(logEl, saved));
  }

  function holdChatImages(root: HTMLElement): void {
    for (const video of root.querySelectorAll<HTMLVideoElement>("video.chat-reply-video")) {
      if (video.dataset.holdBound === "1") continue;
      video.dataset.holdBound = "1";
      // A video learning its size moves rows, same as an image finishing layout.
      video.addEventListener("loadedmetadata", () => onImageLoad());
    }
    for (const img of root.querySelectorAll<HTMLImageElement>("img")) {
      if (img.dataset.holdBound === "1") continue;
      img.dataset.holdBound = "1";
      if (!img.getAttribute("width")) img.setAttribute("width", "240");
      if (!img.getAttribute("height")) img.setAttribute("height", "160");
      // An image finishing layout moves rows; put a restore's anchor back.
      img.addEventListener("load", () => onImageLoad());
    }
  }

  /** Start placing a restored anchor for a freshly painted transcript. */
  function beginRestore(sessionId: string, saved: Parameters<typeof placeReadingAnchor>[1] | null): boolean {
    settleToken += 1;
    const mode = chatReading.begin(sessionId, saved);
    if (mode !== "restoring" || !saved) return false;
    // Not mounted yet (it may sit in older history) or placed: either way stay
    // unpinned and keep restoring until the history pump settles.
    withoutChatLogJump(() => chatReading.notePlaced(placeReadingAnchor(logEl, saved)));
    logEl.dataset.pin = "0";
    return true;
  }

  return {
    holdChatImages,
    reapplyPendingRestore,
    scheduleRestoreSettle,
    beginRestore,
    /** Invalidate a settle scheduled by an earlier paint. */
    cancelSettle: () => {
      settleToken += 1;
    },
    isRestoring: () => chatReading.isRestoring(deps.activeSessionId()),
    persistSoon: () => persistPlace.schedule(),
  };
}

/** Prepend older rows while keeping the reader on the same place. */
export function prependKeepingScroll(log: HTMLElement, nodes: HTMLElement[]): void {
  if (nodes.length === 0) return;
  for (const node of nodes) node.style.setProperty("content-visibility", "visible");
  const pinned = log.dataset.pin !== "0";
  const before = log.scrollHeight;
  const top = log.scrollTop;
  withoutChatLogJump(() => {
    log.prepend(...nodes);
    const delta = log.scrollHeight - before;
    log.scrollTop = pinned ? log.scrollHeight : top + Math.max(0, delta);
  });
  // Row heights ride on WebKit's contain-intrinsic "auto" memory; no measuring.
  // The rows have been measured. A hand-set "visible" would keep them from
  // ever being skipped again, and a transcript that is never skipped is a
  // transcript that is slow to lay out on every line that arrives.
  for (const node of nodes) node.style.removeProperty("content-visibility");
  if (pinned) {
    withoutChatLogJump(() => {
      log.scrollTop = log.scrollHeight;
    });
  }
}
