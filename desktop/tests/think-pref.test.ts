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

const { effectiveThinkLevel, knownThinkLevels, readThinkLevel, thinkLevelForTurn, writeThinkLevel } =
  await import("../src/chat/think-pref");

assert.equal(readThinkLevel(), "standard", "nothing changes until the person picks a level");
assert.equal(thinkLevelForTurn("claude-code", false), "standard");
assert.equal(thinkLevelForTurn("claude-code", true), "quick", "voice stays quick");

saved.set("agent-doctor-think-level", "quick");
assert.equal(thinkLevelForTurn("claude-code", false), "quick", "the earlier quick choice is kept");
assert.equal(thinkLevelForTurn("codex", false), "quick");
for (const runtime of ["doctor", "openclaw", "hermes", "deepseek-harness", "acp", "zcode", "qoder", "cursor", "workbuddy", "pi", "antigravity"]) {
  assert.equal(thinkLevelForTurn(runtime, false), "quick", `${runtime} takes the level`);
}
assert.equal(thinkLevelForTurn("", false), null, "no assistant, no level");
assert.equal(thinkLevelForTurn(undefined as unknown as string, false), null, "a chat saved without one still sends");
assert.equal(thinkLevelForTurn("doctor", true), "quick");

writeThinkLevel("max");
assert.equal(thinkLevelForTurn("codex", false), "max", "the backend fits it to the route");
assert.equal(thinkLevelForTurn("codex", true), "quick");

writeThinkLevel("standard");
assert.equal(thinkLevelForTurn("codex", false), "standard", "switching back works");

saved.set("agent-doctor-think-level", "nonsense");
assert.equal(readThinkLevel(), "standard");

assert.equal(effectiveThinkLevel("max", ["quick", "standard", "deep"]), "deep");
assert.equal(effectiveThinkLevel("deep", ["quick", "standard"]), "standard");
assert.equal(effectiveThinkLevel("quick", ["standard", "deep"]), "standard");
assert.equal(effectiveThinkLevel("quick", []), "standard");
assert.deepEqual(knownThinkLevels(["deep", "quick", "other"]), ["quick", "deep"]);
assert.deepEqual(knownThinkLevels(null), []);

console.log("think pref ok");
