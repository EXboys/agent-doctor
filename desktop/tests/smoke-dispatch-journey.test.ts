/**
 * Smoke test 2: End-to-end specialist role routing -> dispatch ledger -> drawer copy.
 */

import assert from "node:assert/strict";
import {
  defaultBrainConfig,
  describeDispatchDecision,
  removeSpecialistSlot,
  taskKindLabel,
  upsertSpecialistSlot,
} from "../src/chat/proactive/brain";
import {
  buildDispatchRequest,
  getSessionDispatch,
  proposalCategoryToTaskKind,
  recordSessionDispatch,
  resetDispatchLedgerForTest,
  resolveSpecialistLabel,
} from "../src/chat/proactive/dispatch-ledger";

resetDispatchLedgerForTest();

// 1. Configure a specialist slot in BrainConfig
let brain = defaultBrainConfig();
brain = upsertSpecialistSlot(brain, {
  id: "coding-pro",
  label: "写代码专家",
  kinds: ["coding"],
  runtime: "claude-code",
  model: null,
  fallbackRuntime: "doctor",
  enabled: true,
});
assert.equal(brain.specialists.length, 1);

// 2. Proposal category -> task kind -> valid DispatchRequest
const kind = proposalCategoryToTaskKind("project");
assert.equal(kind, "coding");
assert.equal(taskKindLabel(kind, true), "写代码");
assert.equal(taskKindLabel(kind, false), "Coding");

const req = buildDispatchRequest({
  taskId: "smoke-1",
  title: "修复构建脚本",
  kind,
  prompt: "检查并修复构建脚本",
  workspaceName: "agent-doctor",
});
assert.equal(req.kind, "coding");
assert.equal(req.permission, "confirm_write");

// 3. Record specialist routing decision and verify lookup + drawer copy
const roleLabel = resolveSpecialistLabel("coding-pro", brain.specialists);
assert.equal(roleLabel, "写代码专家");

const normalDecision = {
  runtime: "claude-code",
  model: null,
  slotId: "coding-pro",
  fellBack: false,
  reason: "specialist",
};
recordSessionDispatch("smoke-sess-1", kind, normalDecision, roleLabel, 1700000000000);
const rec1 = getSessionDispatch("smoke-sess-1");
assert.ok(rec1);
assert.equal(rec1.roleLabel, "写代码专家");
assert.equal(rec1.fellBack, false);
assert.match(describeDispatchDecision(normalDecision, "Claude Code", true), /Claude Code/);

// 4. Fallback path explains clearly in both Chinese and English
const fallbackDecision = {
  runtime: "doctor",
  model: null,
  slotId: "coding-pro",
  fellBack: true,
  reason: "fallback_to_brain",
};
recordSessionDispatch("smoke-sess-2", kind, fallbackDecision, roleLabel, 1700000001000);
const rec2 = getSessionDispatch("smoke-sess-2");
assert.ok(rec2);
assert.equal(rec2.fellBack, true);
assert.match(describeDispatchDecision(fallbackDecision, "内置助手", true), /不可用|接手/);
assert.match(describeDispatchDecision(fallbackDecision, "Built-in", false), /Built-in/);

// 5. Removing slot cleanly updates config
brain = removeSpecialistSlot(brain, "coding-pro");
assert.equal(brain.specialists.length, 0);

console.log("smoke-dispatch-journey: ok");
