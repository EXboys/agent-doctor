/**
 * Project session list footer (src/chat/session-sidebar.ts#sessionListFooter).
 * Collapse stays available while more sessions are still hidden.
 *
 * Run from desktop/:
 *   node --import tsx tests/session-list-footer.test.ts
 */

import assert from "node:assert/strict";

const storage = new Map<string, string>([["agent-doctor.locale", "zh"]]);
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
    removeItem: (key: string) => storage.delete(key),
  },
});

const { SESSIONS_MORE_STEP, SESSIONS_PREVIEW_COUNT, sessionListFooter } = await import(
  "../src/chat/session-sidebar"
);

assert.equal(sessionListFooter(SESSIONS_PREVIEW_COUNT, SESSIONS_PREVIEW_COUNT), "none", "a short list has no controls");
assert.equal(sessionListFooter(2, SESSIONS_PREVIEW_COUNT), "none", "fewer than the preview has no controls");
assert.equal(
  sessionListFooter(SESSIONS_PREVIEW_COUNT + 1, SESSIONS_PREVIEW_COUNT),
  "more",
  "the first look only offers expand",
);
assert.equal(
  sessionListFooter(20, SESSIONS_PREVIEW_COUNT + SESSIONS_MORE_STEP),
  "both",
  "a partial expand keeps expand and collapse together",
);
assert.equal(
  sessionListFooter(20, 20),
  "less",
  "a fully open list only offers collapse",
);
assert.equal(
  sessionListFooter(4, SESSIONS_PREVIEW_COUNT + SESSIONS_MORE_STEP),
  "less",
  "one expand that reveals the rest offers collapse",
);

console.log("session-list-footer ok");
