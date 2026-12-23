/**
 * Run from desktop/: node --import tsx tests/wiki-fold-pref.test.ts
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

const { readCollapsedFolders, writeCollapsedFolders } = await import("../src/chat/wiki-fold-pref.ts");

writeCollapsedFolders("global", new Set(["guides", "~maintenance"]));
assert.deepEqual([...readCollapsedFolders("global")].sort(), ["guides", "~maintenance"]);
assert.equal(readCollapsedFolders("project:demo").size, 0);

console.log("wiki-fold-pref.test.ts ok");
