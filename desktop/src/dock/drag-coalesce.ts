/**
 * Latest-wins position sender for Dock capsule dragging.
 *
 * Pointer moves can arrive faster than the window can be repositioned. This
 * keeps at most one position update in flight, remembers only the newest
 * coordinate while one is pending, and aligns sends to animation frames.
 */
export interface PositionSender {
  /** Queue a position; replaces any coordinate not yet sent. */
  push(x: number, y: number): void;
  /**
   * Stop accepting positions, drop anything not yet sent, and resolve once the
   * in-flight update (if any) has finished, so a final position applied
   * afterwards cannot be overwritten by an older one.
   */
  settle(): Promise<void>;
}

export type FrameScheduler = (callback: () => void) => void;

const scheduleFrame: FrameScheduler = (callback) => {
  if (typeof requestAnimationFrame === "function") requestAnimationFrame(() => callback());
  else setTimeout(callback, 16);
};

export function createPositionSender(
  send: (x: number, y: number) => Promise<unknown>,
  schedule: FrameScheduler = scheduleFrame,
): PositionSender {
  let pending: { x: number; y: number } | null = null;
  let inFlight: Promise<void> | null = null;
  let frameQueued = false;
  let stopped = false;

  function queueFrame(): void {
    if (stopped || frameQueued || inFlight || !pending) return;
    frameQueued = true;
    schedule(() => {
      frameQueued = false;
      flush();
    });
  }

  function flush(): void {
    if (stopped || inFlight || !pending) return;
    const next = pending;
    pending = null;
    inFlight = Promise.resolve()
      .then(() => send(next.x, next.y))
      .catch(() => {})
      .then(() => {
        inFlight = null;
        if (pending) queueFrame();
      });
  }

  return {
    push(x, y) {
      if (stopped) return;
      pending = { x, y };
      queueFrame();
    },
    async settle() {
      stopped = true;
      pending = null;
      if (inFlight) await inFlight;
    },
  };
}
