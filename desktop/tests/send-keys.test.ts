/**
 * Run from desktop/: node --import tsx tests/send-keys.test.ts
 */
import assert from "node:assert/strict";

const store = new Map<string, string>();
(globalThis as { localStorage?: Storage }).localStorage = {
  getItem: (key: string) => store.get(key) ?? null,
  setItem: (key: string, value: string) => {
    store.set(key, value);
  },
  removeItem: (key: string) => {
    store.delete(key);
  },
  clear: () => store.clear(),
  key: () => null,
  length: 0,
};

const { enterSends, setEnterSends, shouldSendOnEnter } = await import("../src/chat/send-keys.ts");

assert.equal(enterSends(), true);
assert.equal(
  shouldSendOnEnter({ key: "Enter", shiftKey: false, metaKey: false, ctrlKey: false, altKey: false }),
  true,
);
assert.equal(
  shouldSendOnEnter({ key: "Enter", shiftKey: true, metaKey: false, ctrlKey: false, altKey: false }),
  false,
);
assert.equal(
  shouldSendOnEnter({
    key: "Enter",
    shiftKey: false,
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    isComposing: true,
  }),
  false,
);

setEnterSends(false);
assert.equal(enterSends(), false);
assert.equal(
  shouldSendOnEnter({ key: "Enter", shiftKey: false, metaKey: false, ctrlKey: false, altKey: false }),
  false,
);
assert.equal(
  shouldSendOnEnter({ key: "Enter", shiftKey: false, metaKey: true, ctrlKey: false, altKey: false }),
  true,
);

console.log("send-keys.test.ts ok");
