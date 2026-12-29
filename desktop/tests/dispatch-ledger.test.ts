import assert from "node:assert/strict";
import {
  buildDispatchRequest,
  getSessionDispatch,
  proposalCategoryToTaskKind,
  recordSessionDispatch,
  resetDispatchLedgerForTest,
  resolveSpecialistLabel,
} from "../src/chat/proactive/dispatch-ledger";
import { describeDispatchDecision } from "../src/chat/proactive/brain";

resetDispatchLedgerForTest();

// 1. Structured category -> task kind mapping
assert.equal(proposalCategoryToTaskKind("project"), "coding");
assert.equal(proposalCategoryToTaskKind("knowledge"), "research");
assert.equal(proposalCategoryToTaskKind("memory"), "research");
assert.equal(proposalCategoryToTaskKind("skill"), "ops");
assert.equal(proposalCategoryToTaskKind(undefined), "general");

// 2. Specialist slot label lookup & DispatchRequest builder
const req = buildDispatchRequest({
  taskId: "t-1",
  title: "检查构建脚本",
  kind: "coding",
  prompt: "检查构建脚本",
  workspaceName: "demo",
});
assert.equal(req.kind, "coding");
assert.equal(req.permission, "confirm_write");

const roleLabel = resolveSpecialistLabel("coding-slot", [
  {
    id: "coding-slot",
    label: "写代码助手",
    kind: "coding",
    runtime: "claude-code",
    model: null,
    fallbackRuntime: null,
    enabled: true,
  },
]);
assert.equal(roleLabel, "写代码助手");

// 3. Recording & retrieving a specialist routing decision
const saved = recordSessionDispatch(
  "sess-1",
  "coding",
  {
    runtime: "claude-code",
    model: null,
    slotId: "coding-slot",
    fellBack: false,
    reason: "specialist",
  },
  roleLabel,
  1700000000000,
);
assert.equal(saved.runtime, "claude-code");
assert.equal(saved.roleLabel, "写代码助手");

const fetched = getSessionDispatch("sess-1");
assert.ok(fetched);
assert.equal(fetched.sessionId, "sess-1");
assert.equal(fetched.taskKind, "coding");
assert.equal(fetched.fellBack, false);

// 4. Fallback description in ZH and EN
const fbDecision = {
  runtime: "doctor",
  model: null,
  slotId: "coding-slot",
  fellBack: true,
  reason: "fallback_to_brain",
};
recordSessionDispatch("sess-2", "coding", fbDecision, "写代码助手", 1700000001000);
const fbRec = getSessionDispatch("sess-2");
assert.ok(fbRec);
assert.equal(fbRec.fellBack, true);
assert.match(describeDispatchDecision(fbDecision, "内置助手", true), /内置助手/);
assert.match(describeDispatchDecision(fbDecision, "Built-in Assistant", false), /Built-in Assistant/);

// 5. Cap at 60 newest records
for (let i = 0; i < 65; i += 1) {
  recordSessionDispatch(
    `sess-cap-${i}`,
    "general",
    {
      runtime: "doctor",
      model: null,
      slotId: null,
      fellBack: false,
      reason: "brain_default",
    },
    null,
    1700000010000 + i,
  );
}
assert.equal(getSessionDispatch("sess-cap-64")?.runtime, "doctor");
assert.equal(getSessionDispatch("sess-1"), null);

console.log("dispatch-ledger: ok");
