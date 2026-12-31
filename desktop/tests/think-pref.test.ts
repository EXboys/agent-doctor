/**
 * Run from desktop/: node --import tsx tests/think-pref.test.ts
 */
import assert from "node:assert/strict";

const saved = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => void saved.set(key, value),
  },
});

const { readThinkLevel, wantsQuickTurn, writeThinkLevel } = await import("../src/chat/think-pref");

assert.equal(readThinkLevel(), "standard", "nothing changes until the person picks quick");
assert.equal(wantsQuickTurn("claude-code", false), false);
assert.equal(wantsQuickTurn("claude-code", true), true, "voice stays quick");

writeThinkLevel("quick");
assert.equal(wantsQuickTurn("claude-code", false), true);
assert.equal(wantsQuickTurn("codex", false), false, "an assistant without the switch ignores it");
assert.equal(wantsQuickTurn("codex", true), true);

writeThinkLevel("standard");
assert.equal(wantsQuickTurn("claude-code", false), false, "switching back works");

console.log("think pref ok");
