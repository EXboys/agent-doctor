import assert from "node:assert/strict";

const mem = new Map<string, string>();
(globalThis as unknown as { localStorage: Storage }).localStorage = {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => {
    mem.set(k, String(v));
  },
  removeItem: (k: string) => {
    mem.delete(k);
  },
  clear: () => mem.clear(),
  key: (i: number) => [...mem.keys()][i] ?? null,
  get length() {
    return mem.size;
  },
};

const {
  beginLiveRun,
  endLiveRun,
  findStaleRuns,
  isChatRunning,
  STALE_RUN_IDLE_MS,
  touchLiveRun,
} = await import("../src/chat/live-runs");
const { reapStaleRuns } = await import("../src/chat/run-watchdog");

const t0 = 1_700_000_000_000;

// 1. Fresh run is not stale
beginLiveRun("chat-active", t0);
assert.equal(findStaleRuns(t0 + STALE_RUN_IDLE_MS - 1).length, 0);

// 2. Heartbeat resets idle clock
touchLiveRun("chat-active", t0 + 60_000);
assert.equal(findStaleRuns(t0 + STALE_RUN_IDLE_MS + 30_000).length, 0);

// 3. Run waiting on a user permission card is NEVER treated as stale
const waiting = beginLiveRun("chat-waiting", t0);
waiting.pendingPermissions.push({
  sessionId: "backend-1",
  requestId: "req-1",
  toolName: "Bash",
  detail: "rm -rf build",
});
const farFutureStale = findStaleRuns(t0 + STALE_RUN_IDLE_MS * 5).map((r) => r.chatSessionId);
assert.equal(farFutureStale.includes("chat-waiting"), false);

// 4. Stale foreground & background runs are reaped with backend cancel + clean release
beginLiveRun("chat-fg-stuck", t0);
beginLiveRun("chat-bg-stuck", t0);

const cancelled: string[] = [];
const fgReleased: Array<{ id: string; notice: string }> = [];
const bgReleased: string[] = [];

const reaped = reapStaleRuns(
  {
    isForegroundChat: (id) => id === "chat-fg-stuck",
    releaseForegroundChat: (id, notice) => fgReleased.push({ id, notice }),
    releaseBackgroundChat: (id) => bgReleased.push(id),
    cancelBackend: async (id) => {
      cancelled.push(id);
      return true;
    },
  },
  t0 + STALE_RUN_IDLE_MS + 1000,
);

assert.deepEqual(reaped.sort(), ["chat-bg-stuck", "chat-fg-stuck"]);
assert.deepEqual(cancelled.sort(), ["chat-bg-stuck", "chat-fg-stuck"]);
assert.equal(fgReleased.length, 1);
assert.equal(fgReleased[0].id, "chat-fg-stuck");
assert.ok(fgReleased[0].notice.length > 0);
assert.deepEqual(bgReleased, ["chat-bg-stuck"]);

assert.equal(isChatRunning("chat-fg-stuck"), false);
assert.equal(isChatRunning("chat-bg-stuck"), false);
assert.equal(isChatRunning("chat-waiting"), true);
assert.equal(isChatRunning("chat-active"), true);

endLiveRun("chat-waiting");
endLiveRun("chat-active");

console.log("run-watchdog: ok");
