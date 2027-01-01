import {
  applyReadingAnchor,
  captureReadingAnchor,
  saveReadingAnchor,
  type ReadingAnchor,
} from "./reading-position";

/**
 * Where the reader's eyes are, as one explicit mode:
 * - following: pinned to the newest line; streaming may keep sticking to the bottom.
 * - reading: the reader scrolled up; nothing may pull the view to the bottom.
 * - restoring: a saved place is being put back across async history mounts,
 *   hydration, images and markdown settling. Only following may auto-pin.
 */
export type ReadingMode = "following" | "reading" | "restoring";

export type PendingRestore = { sessionId: string; anchor: ReadingAnchor };

export type ReadingSnapshot = {
  mode: ReadingMode;
  pending: PendingRestore | null;
  /** The anchor row was placed at least once during this restore. */
  placed: boolean;
};

export function createReadingState() {
  let mode: ReadingMode = "following";
  let pending: PendingRestore | null = null;
  let placed = false;

  return {
    snapshot: (): ReadingSnapshot => ({ mode, pending, placed }),
    mode: (): ReadingMode => mode,
    pending: (): PendingRestore | null => pending,
    isRestoring(sessionId?: string): boolean {
      return mode === "restoring" && pending !== null && (sessionId === undefined || pending.sessionId === sessionId);
    },
    /** Auto stick-to-bottom is allowed only while following. */
    allowsAutoPin: (): boolean => mode === "following",

    /**
     * A session was opened or repainted. An unpinned saved place starts a
     * restore; anything else (no anchor, or a pinned one) follows the bottom.
     */
    begin(sessionId: string, anchor: ReadingAnchor | null): ReadingMode {
      placed = false;
      if (!anchor || anchor.pin) {
        mode = "following";
        pending = null;
      } else {
        mode = "restoring";
        pending = { sessionId, anchor };
      }
      return mode;
    },

    /** Result of one attempt to put the anchor back. A miss keeps restoring. */
    notePlaced(ok: boolean): void {
      if (mode === "restoring" && ok) placed = true;
    },

    /**
     * History finished mounting and the layout settled. The reader stays
     * where the anchor put them (reading), even if the anchor never matched:
     * a restore miss must not fall back to the bottom.
     */
    settle(): ReadingMode {
      if (mode !== "restoring") return mode;
      mode = "reading";
      pending = null;
      placed = false;
      return mode;
    },

    /** The reader scrolled, jumped to an earlier message, or sent: they own the view now. */
    userMoved(pinnedToBottom: boolean): void {
      mode = pinnedToBottom ? "following" : "reading";
      pending = null;
      placed = false;
    },

    /** An explicit jump to the newest line (open, send). */
    followBottom(): void {
      mode = "following";
      pending = null;
      placed = false;
    },

    /** Scroll position observed after layout; ignored while restoring. */
    notePin(pinned: boolean): void {
      if (mode === "restoring") return;
      mode = pinned ? "following" : "reading";
    },
  };
}

export type ReadingState = ReturnType<typeof createReadingState>;

/** Shared by the transcript, the scroll tracker and session switching. */
export const chatReading: ReadingState = createReadingState();

/**
 * Put an anchor back. An unpinned anchor without a message id remembers a
 * plain scrollTop (a log with no stamped rows). Returns false when the
 * anchor's message is not mounted yet.
 */
export function placeReadingAnchor(log: HTMLElement, anchor: ReadingAnchor): boolean {
  if (anchor.pin) return false;
  if (anchor.messageId) return applyReadingAnchor(log, anchor);
  log.dataset.pin = "0";
  log.scrollTop = Math.max(0, anchor.offset);
  return true;
}

/**
 * The place to remember for a session. While a restore is still under way the
 * viewport may sit somewhere transient, so the pending anchor is kept instead
 * of capturing whatever happens to be on screen.
 */
export function anchorToPersist(log: HTMLElement, sessionId: string, state: ReadingState = chatReading): ReadingAnchor | null {
  const pending = state.pending();
  if (state.isRestoring(sessionId) && pending) return pending.anchor;
  return captureReadingAnchor(log);
}

export function persistReadingPlace(log: HTMLElement, sessionId: string, state: ReadingState = chatReading): void {
  if (!sessionId) return;
  const anchor = anchorToPersist(log, sessionId, state);
  if (anchor) saveReadingAnchor(sessionId, anchor);
}

/** Trailing-edge throttle for persisting on scroll. */
export function createThrottledPersist(run: () => void, waitMs = 250) {
  let timer = 0;
  return {
    schedule(): void {
      if (timer) return;
      timer = setTimeout(() => {
        timer = 0;
        run();
      }, waitMs);
    },
    flush(): void {
      if (timer) {
        clearTimeout(timer);
        timer = 0;
      }
      run();
    },
  };
}
