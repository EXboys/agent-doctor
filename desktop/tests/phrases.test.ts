/**
 * Run from desktop/: node --import tsx tests/phrases.test.ts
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

const { addPhrase, insertPhrase, readPhrases, removePhrase } = await import("../src/chat/phrases.ts");

assert.ok(readPhrases().length >= 1);
addPhrase("先看这个项目");
assert.ok(readPhrases().includes("先看这个项目"));
removePhrase("先看这个项目");
assert.ok(!readPhrases().includes("先看这个项目"));

const prompt = {
  value: "你好",
  selectionStart: 2,
  selectionEnd: 2,
  focus() {},
  setSelectionRange() {},
  dispatchEvent() {
    return true;
  },
} as unknown as HTMLTextAreaElement;

insertPhrase(prompt, "再看一眼");
assert.equal(prompt.value, "你好 再看一眼");

console.log("phrases.test.ts ok");
