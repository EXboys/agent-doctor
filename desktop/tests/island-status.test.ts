/**
 * Run from desktop/: node --import tsx tests/island-status.test.ts
 */
import assert from "node:assert/strict";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  writable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
    removeItem: (key: string) => storage.delete(key),
  },
});
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  writable: true,
  value: { language: "zh" },
});
Object.defineProperty(globalThis, "document", {
  configurable: true,
  writable: true,
  value: { documentElement: { lang: "zh" } },
});

const { islandOutcome } = await import("../src/island/track");
const { projectRowsFromTaskRuns } = await import("../src/island/task-runs-adapter");
const { resolveCollapsedIslandTitle } = await import("../src/island/collapsed-title");
const { latestExchange, conversationTurns } = await import("../src/island/backing");
import type { TaskRun } from "../src/types";

assert.equal(islandOutcome("succeeded"), "ok");
assert.equal(islandOutcome("cancelled"), "stopped");
assert.equal(islandOutcome("failed"), "failed");
assert.equal(islandOutcome("timed_out"), "failed");

function makeRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
  return {
    backend_session_id: null,
    owner: "ask",
    kind: "chat",
    runtime: "claude-code",
    cwd: "/tmp/demo",
    workspace_name: "agent-doctor",
    source: "chat",
    status: "running",
    phase: "running",
    detail: "Working",
    plan: [],
    steps: [],
    artifacts: [],
    pending: [],
    summary: "",
    prompt_preview: "修复灵动岛",
    started_at_ms: 1000,
    updated_at_ms: 1000,
    finished_at_ms: null,
    ...overrides,
  };
}

// Structured rows projected directly from TaskRunRegistry runs (no chat/store fallback).
const rows = projectRowsFromTaskRuns([
  makeRun({ id: "done-1", status: "succeeded", summary: "修好了", updated_at_ms: 3000, finished_at_ms: 3000 }),
  makeRun({ id: "run-1", runtime: "codex", status: "running", detail: "检查测试", updated_at_ms: 2000 }),
  makeRun({ id: "wait-1", status: "waiting_approval", detail: "允许执行", updated_at_ms: 1500 }),
  makeRun({ id: "knowledge:1", kind: "knowledge", status: "running", updated_at_ms: 4000 }),
]);
assert.equal(rows.length, 3);
assert.equal(rows[0].id, "wait-1");
assert.equal(rows[0].needsYou, true);
assert.equal(rows[1].id, "run-1");
assert.equal(rows[1].working, true);
assert.equal(rows[1].badge, "Codex");
assert.equal(rows[2].id, "done-1");
assert.equal(rows[2].project, "agent-doctor");

// Backing helpers read strictly from projected row fields (no localStorage or chat/store).
assert.deepEqual(latestExchange(rows[2]), { you: "修复灵动岛", reply: "修好了" });
assert.equal(conversationTurns(rows[2]).length, 2);

// Collapsed title consumes unified TaskEvents when runs are not yet lingering.
const fromEvents = resolveCollapsedIslandTitle({
  view: { expanded: false, attention: false, title: "", tone: "" },
  rows: [],
  taskRuns: [],
  taskEvents: [
    {
      id: "completed:r1:9500",
      kind: "completed",
      run_id: "r1",
      runtime: "claude-code",
      status: "succeeded",
      workspace_name: "agent-doctor",
      summary: "重构完成",
      at_ms: 9500,
    },
  ],
  dismissedInterrupted: new Set(),
  now: 10_000,
  hasResultToast: false,
  locale: "zh",
});
assert.equal(fromEvents?.title, "重构完成");
assert.equal(fromEvents?.tone, "done");

console.log("island-status ok");
