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

const { forgetReadingAnchor, loadReadingAnchor, saveReadingAnchor } = await import(
  "../src/chat/reading-position.ts"
);

saveReadingAnchor("chat-a", { messageId: "m2", offset: 18, pin: false });
assert.deepEqual(loadReadingAnchor("chat-a"), { messageId: "m2", offset: 18, pin: false });
forgetReadingAnchor("chat-a");
assert.equal(loadReadingAnchor("chat-a"), null);
console.log("reading position ok");
