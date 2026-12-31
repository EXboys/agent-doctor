import assert from "node:assert/strict";
import { createTaskRunStore, summarizeHomeTasks } from "../src/task-runs-client";
import {
  mergeTaskRunsIntoIslandRows,
  resolveActivePendingFromTaskRuns,
} from "../src/island/task-runs-adapter";
import type { TaskRun } from "../src/types";
import type { IslandFeedRow } from "../src/island/state";

function makeRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
  return {
    backend_session_id: null,
    owner: "ask",
    kind: "chat",
    runtime: "claude-code",
    cwd: "/tmp/demo",
    workspace_name: "demo",
    source: "chat",
    status: "running",
    phase: "thinking",
    detail: "Working",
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

// 1. Version guard drops stale or duplicate snapshots.
{
  const store = createTaskRunStore();
  assert.equal(store.apply({ version: 0, runs: [] }), true);
  assert.equal(store.version(), 0);
  assert.equal(store.apply({ version: 0, runs: [makeRun({ id: "a" })] }), false);
  assert.equal(store.apply({ version: 3, runs: [makeRun({ id: "a" })] }), true);
  assert.equal(store.version(), 3);
  assert.equal(store.isActive("a"), true);
  // Out-of-order older version is ignored.
  assert.equal(store.apply({ version: 2, runs: [] }), false);
  assert.equal(store.version(), 3);
  assert.equal(store.runs().length, 1);
}

// 2. Home summary hides when empty, separates active/waiting/recent (cap 6).
{
  assert.equal(summarizeHomeTasks([]).visible, false);
  const runs: TaskRun[] = [
    makeRun({ id: "r1", status: "running", updated_at_ms: 5000 }),
    makeRun({ id: "r2", status: "waiting_approval", updated_at_ms: 4900 }),
    ...Array.from({ length: 8 }, (_, idx) =>
      makeRun({
        id: `done-${idx}`,
        status: "succeeded",
        updated_at_ms: 3000 - idx,
        finished_at_ms: 3000 - idx,
      }),
    ),
  ];
  const summary = summarizeHomeTasks(runs);
  assert.equal(summary.visible, true);
  assert.equal(summary.active.length, 2);
  assert.equal(summary.waiting.length, 1);
  assert.equal(summary.recent.length, 6);
  assert.equal(summary.rows.length, 8);
}

// 3. Island projection overlays registry live state and synthesizes missing active runs.
{
  const baseRows: IslandFeedRow[] = [
    {
      id: "chat-1",
      agent: "Claude Code",
      badge: "Claude",
      runtime: "claude-code",
      preview: "Old title",
      sent: "Fix bug",
      spoken: "",
      at: 1000,
      current: true,
      needsYou: false,
      working: false,
    },
  ];
  const runs: TaskRun[] = [
    makeRun({
      id: "chat-1",
      status: "waiting_approval",
      plan: [{ text: "Step 1", state: "doing" }],
      updated_at_ms: 2000,
      pending: [
        {
          session_id: "ps-1",
          request_id: "req-1",
          tool_name: "Bash",
          detail: "cargo test",
          input_json: "{}",
          input_mode: "choice",
        },
      ],
    }),
    makeRun({
      id: "chat-2",
      runtime: "codex",
      status: "running",
      detail: "Inspecting tests",
      updated_at_ms: 2500,
    }),
    makeRun({
      id: "knowledge:demo:1",
      kind: "knowledge",
      status: "running",
      updated_at_ms: 2600,
    }),
  ];

  const merged = mergeTaskRunsIntoIslandRows(baseRows, runs);
  // Knowledge runs stay out of chat feed rows; chat-1 (needsYou) comes before chat-2 (working).
  assert.equal(merged.length, 2);
  assert.equal(merged[0].id, "chat-1");
  assert.equal(merged[0].needsYou, true);
  assert.equal(merged[0].working, false);
  assert.equal(merged[0].plan?.length, 1);
  assert.equal(merged[0].sent, "Fix bug");
  assert.equal(merged[1].id, "chat-2");
  assert.equal(merged[1].working, true);

  const pending = resolveActivePendingFromTaskRuns(runs, null);
  assert.equal(pending?.requestId, "req-1");
  assert.equal(pending?.sessionId, "ps-1");
  assert.equal(pending?.kind, "choice");

  // Once waiting_approval resolves to running with empty pending, stale fallback is cleared.
  const resolvedRuns = [makeRun({ id: "chat-1", status: "running", pending: [] })];
  assert.equal(resolveActivePendingFromTaskRuns(resolvedRuns, pending), null);
}

// 4. Store preserves deduplicated TaskEvents from snapshots.
{
  const store = createTaskRunStore();
  store.apply({
    version: 5,
    runs: [],
    events: [
      {
        id: "completed:r1:500",
        kind: "completed",
        run_id: "r1",
        runtime: "claude-code",
        status: "succeeded",
        workspace_name: "demo",
        summary: "Done",
        at_ms: 500,
      },
    ],
  });
  assert.equal(store.events().length, 1);
  assert.equal(store.events()[0].id, "completed:r1:500");
}

console.log("task-runs-projection tests passed");
