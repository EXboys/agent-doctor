import assert from "node:assert/strict";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => {
      storage.set(key, value);
    },
    removeItem: (key: string) => {
      storage.delete(key);
    },
  },
});

const { anchorForRepaint, forgetReadingAnchor, loadReadingAnchor, saveReadingAnchor } = await import(
  "../src/chat/reading-position.ts"
);

saveReadingAnchor("chat-a", { messageId: "m2", offset: 18, pin: false });
assert.deepEqual(loadReadingAnchor("chat-a"), { messageId: "m2", offset: 18, pin: false });
forgetReadingAnchor("chat-a");
assert.equal(loadReadingAnchor("chat-a"), null);

const stale = { messageId: "yesterday", offset: 60, pin: false };
const live = { messageId: "today", offset: 12, pin: false };
assert.deepEqual(
  anchorForRepaint({ keepPlace: false, pinned: true, live, saved: stale }),
  stale,
  "opening a chat still restores the place saved when it was left",
);
assert.deepEqual(
  anchorForRepaint({ keepPlace: true, pinned: true, live, saved: stale }),
  { messageId: "", offset: 0, pin: true },
  "a finished reply stays at the bottom when the reader was following it",
);
assert.deepEqual(
  anchorForRepaint({ keepPlace: true, pinned: false, live, saved: stale }),
  live,
  "a reader who scrolled up keeps that place across the redraw",
);
console.log("reading position ok");
