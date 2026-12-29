/**
 * Run from desktop/: node --import tsx tests/proactive-brain.test.ts
 */
import assert from "node:assert/strict";
import {
  DEFAULT_BRAIN_RUNTIME,
  defaultBrainConfig,
  describeDispatchDecision,
  removeSpecialistSlot,
  taskKindLabel,
  upsertSpecialistSlot,
} from "../src/chat/proactive/brain.ts";

const initial = defaultBrainConfig();
assert.equal(initial.brainRuntime, DEFAULT_BRAIN_RUNTIME);
assert.equal(initial.rememberOutcomes, true);
assert.deepEqual(initial.specialists, []);

const withCoding = upsertSpecialistSlot(initial, {
  id: "coding",
  label: "写代码",
  kinds: ["coding"],
  runtime: "claude-code",
  model: "  claude-sonnet  ",
  fallbackRuntime: "codex",
  enabled: true,
});
assert.equal(withCoding.specialists.length, 1);
assert.equal(withCoding.specialists[0].model, "claude-sonnet");
assert.equal(withCoding.specialists[0].fallbackRuntime, "codex");

const updated = upsertSpecialistSlot(withCoding, {
  id: "coding",
  label: "项目开发",
  kinds: ["coding", "ops"],
  runtime: "codex",
  model: "",
  fallbackRuntime: null,
  enabled: true,
});
assert.equal(updated.specialists.length, 1);
assert.equal(updated.specialists[0].runtime, "codex");
assert.equal(updated.specialists[0].model, null);

const cleared = removeSpecialistSlot(updated, "coding");
assert.equal(cleared.specialists.length, 0);

assert.equal(taskKindLabel("coding", true), "写代码");
assert.equal(taskKindLabel("ops", false), "Diagnose & repair");

assert.equal(
  describeDispatchDecision(
    { runtime: "claude-code", fellBack: false, reason: "matched" },
    "Claude Code",
    true,
  ),
  "这件事会交给 Claude Code 处理。",
);
assert.equal(
  describeDispatchDecision(
    { runtime: "doctor", fellBack: true, reason: "fallback" },
    "Agent Doctor",
    true,
  ),
  "原定助手当前不可用，这次改由 Agent Doctor 接手。",
);
assert.equal(
  describeDispatchDecision(
    { runtime: "doctor", fellBack: true, reason: "fallback" },
    "Agent Doctor",
    false,
  ),
  "The preferred assistant is unavailable, so Agent Doctor will handle this one.",
);

console.log("proactive-brain: ok");
