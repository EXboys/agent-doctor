/**
 * Run from desktop/: node --import tsx tests/island-computer-fold.test.ts
 */
import assert from "node:assert/strict";
import { islandComputerCanCollapse, islandComputerCollapsed } from "../src/island/computer-chrome";
import { mergeConsecutiveComputerSteps } from "../src/island/computer-step-merge";

const base = {
  armed: false,
  listening: false,
  liveActive: false,
  liveDropped: false,
  phase: "idle",
  userExpanded: false,
  modesOpen: false,
};

// Idle and finished fold to one line by default.
assert.equal(islandComputerCollapsed(base), true);
assert.equal(islandComputerCollapsed({ ...base, phase: "done" }), true);
assert.equal(islandComputerCanCollapse(base), true);
assert.equal(islandComputerCanCollapse({ ...base, phase: "done", userExpanded: true }), true);

// The user opened it, or the mode picker is open.
assert.equal(islandComputerCollapsed({ ...base, userExpanded: true }), false);
assert.equal(islandComputerCollapsed({ ...base, phase: "done", modesOpen: true }), false);

// States that need attention stay expanded.
assert.equal(islandComputerCollapsed({ ...base, armed: true, phase: "working" }), false);
assert.equal(islandComputerCollapsed({ ...base, listening: true }), false);
assert.equal(islandComputerCollapsed({ ...base, liveActive: true }), false);
assert.equal(islandComputerCollapsed({ ...base, liveDropped: true }), false);
assert.equal(islandComputerCollapsed({ ...base, phase: "paused" }), false);
assert.equal(islandComputerCollapsed({ ...base, phase: "error" }), false);
assert.equal(islandComputerCollapsed({ ...base, phase: "thinking" }), false);
for (const phase of ["paused", "error", "thinking"]) {
  assert.equal(islandComputerCanCollapse({ ...base, phase }), false, phase + " offers no collapse");
}
assert.equal(islandComputerCanCollapse({ ...base, armed: true, phase: "done" }), false);

// Step merging.
type Step = { id: number; label: string; status: "doing" | "done" | "error" };
const step = (id: number, label: string, status: Step["status"] = "done"): Step => ({ id, label, status });
const summary = (steps: Step[]) =>
  mergeConsecutiveComputerSteps(steps).map((item) => item.label + "/" + item.status + "/" + item.repeat);

assert.deepEqual(mergeConsecutiveComputerSteps([]), []);
assert.deepEqual(
  summary([step(1, "打开浏览器"), step(2, "查看打开的软件"), step(3, "点击")]),
  ["打开浏览器/done/1", "查看打开的软件/done/1", "点击/done/1"],
);
assert.deepEqual(
  summary([step(1, "随机任务"), step(2, "查看打开的软件"), step(3, "查看打开的软件"), step(4, "完成")]),
  ["随机任务/done/1", "查看打开的软件/done/2", "完成/done/1"],
);
assert.deepEqual(
  summary([step(1, "查看打开的软件"), step(2, "查看打开的软件"), step(3, "查看打开的软件")]),
  ["查看打开的软件/done/3"],
);
// Non-consecutive repeats stay separate.
assert.deepEqual(
  summary([step(1, "查看打开的软件"), step(2, "点击"), step(3, "查看打开的软件")]),
  ["查看打开的软件/done/1", "点击/done/1", "查看打开的软件/done/1"],
);
// Same label but different status does not merge.
assert.deepEqual(
  summary([step(1, "查看打开的软件", "done"), step(2, "查看打开的软件", "doing")]),
  ["查看打开的软件/done/1", "查看打开的软件/doing/1"],
);
assert.deepEqual(
  summary([step(1, "点击", "error"), step(2, "点击", "done")]),
  ["点击/error/1", "点击/done/1"],
);

// Input is not mutated.
const input = [step(1, "a"), step(2, "a")];
mergeConsecutiveComputerSteps(input);
assert.equal("repeat" in input[0], false);
assert.equal(input.length, 2);

console.log("island computer fold + step merge ok");
