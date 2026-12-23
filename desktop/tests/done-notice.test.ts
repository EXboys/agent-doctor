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
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  value: { language: "zh" },
});

await import("./vite-shims.mjs");
const { chatDoneNoticeKey, shouldNotifyChatDone } = await import("../src/chat/done-notice.ts");

assert.equal(shouldNotifyChatDone({ viewing: true, windowAway: false }), false);
assert.equal(shouldNotifyChatDone({ viewing: true, windowAway: true }), true);
assert.equal(shouldNotifyChatDone({ viewing: false, windowAway: false }), true);
assert.equal(chatDoneNoticeKey("a", 2), "a:2");
console.log("done notice ok");
