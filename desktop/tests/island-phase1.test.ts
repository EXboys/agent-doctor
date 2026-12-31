/**
 * Run from desktop/: node --import tsx tests/island-phase1.test.ts
 */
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

import assert from "node:assert/strict";

const { mergeTaskRunsIntoIslandRows } = await import("../src/island/task-runs-adapter");
const { interruptedIslandRows, interruptedBarTitle, canResumeTaskRun } = await import("../src/island/interrupted");
const { mergeIslandTaskChrome } = await import("../src/island/feed-merge");
const {
  mergeCompletionChipTitle,
  normalizeReplySummary,
  outcomeFeedRows,
  recentTerminalTaskRuns,
  shouldDeferCompletionToApproval,
} = await import("../src/island/outcome");
const { resolveCollapsedIslandTitle } = await import("../src/island/collapsed-title");
const { clearDismissedInterruptedForTests } = await import("../src/island/interrupted-store");
import type { TaskRun } from "../src/types";
import type { IslandFeedRow } from "../src/island/state";

function makeRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
  return {
    backend_session_id: null,
    owner: "ask",
    kind: "chat",
    runtime: "claude-code",
    cwd: "/tmp",
    workspace_name: "demo",
    source: "chat",
    status: "running",
    phase: "thinking",
    detail: "",
    plan: [],
    steps: [],
    artifacts: [],
    pending: [],
    summary: "",
    started_at_ms: 1000,
    updated_at_ms: 1000,
    finished_at_ms: null,
    ...overrides,
  };
}

clearDismissedInterruptedForTests();

{
  const rows = interruptedIslandRows([makeRun({ id: "i1", status: "interrupted", detail: "修登录" })]);
  assert.equal(rows.length, 1);
  assert.equal(rows[0].interrupted, true);
  assert.equal(rows[0].working, false);
  assert.equal(rows[0].preview.includes("修登录"), true);
}

{
  assert.equal(interruptedBarTitle(2, "zh"), "2 个任务因重启中断");
  assert.ok(interruptedBarTitle(1, "en").includes("interrupted"));
}

{
  assert.equal(canResumeTaskRun(makeRun({ id: "p", status: "interrupted", runtime: "node-pool" })), false);
}

{
  const base = mergeTaskRunsIntoIslandRows([], [makeRun({ id: "i1", status: "interrupted" })]);
  assert.equal(base.length, 0);
  const feed = mergeIslandTaskChrome(base, [makeRun({ id: "i1", status: "interrupted", detail: "x" })], new Set(), 5000);
  assert.equal(feed.length, 1);
  assert.equal(feed[0].interrupted, true);
}

{
  const now = 10_000;
  const done = makeRun({
    id: "d1",
    status: "succeeded",
    summary: "  已修好登录页  ",
    finished_at_ms: now - 1000,
    updated_at_ms: now - 1000,
  });
  assert.deepEqual(recentTerminalTaskRuns([done], now).map((r) => r.id), ["d1"]);
  assert.equal(normalizeReplySummary(done.summary), "已修好登录页");
  const chip = mergeCompletionChipTitle([done], "zh");
  assert.ok(chip.includes("Claude"));
  assert.ok(chip.includes("demo"));
}

{
  const rows: IslandFeedRow[] = [
    {
      id: "w1",
      agent: "Claude",
      badge: "Claude",
      runtime: "claude-code",
      preview: "p",
      sent: "",
      spoken: "",
      at: 1,
      current: false,
      needsYou: true,
      working: false,
    },
  ];
  assert.equal(shouldDeferCompletionToApproval([], rows), true);
  assert.equal(
    outcomeFeedRows(
      [makeRun({ id: "d1", status: "succeeded", finished_at_ms: 9999, updated_at_ms: 9999 })],
      rows,
      10_000,
    ).length,
    0,
  );
}

{
  const title = resolveCollapsedIslandTitle({
    view: { shown: true, expanded: false, title: "就绪", detail: "", attention: false },
    rows: [],
    taskRuns: [makeRun({ id: "i1", status: "interrupted" })],
    dismissedInterrupted: new Set(),
    now: 10_000,
    hasResultToast: false,
  });
  assert.ok(title?.title.includes("中断"));
}

console.log("island-phase1 tests passed");