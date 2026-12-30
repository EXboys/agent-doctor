import assert from "node:assert/strict";
import {
  applyTaskRunSnapshot,
  backgroundChoiceCount,
  beginLiveRun,
  chatIdForBackend,
  endLiveRun,
  findStaleRuns,
  isChatRunning,
  liveRun,
  resetTaskRunProjection,
  runningCount,
  taskArtifactsFor,
  taskRunVersion,
} from "../src/chat/live-runs";
import type { TaskRun } from "../src/types";

function makeRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
  return {
    backend_session_id: "ps-1",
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
    updated_at_ms: 1500,
    finished_at_ms: null,
    ...overrides,
  };
}

resetTaskRunProjection();

// 1. Registry snapshot drives running status, backend mapping, pending approvals, and artifacts.
assert.equal(
  applyTaskRunSnapshot({
    version: 1,
    runs: [
      makeRun({
        id: "chat-sync-1",
        backend_session_id: "ps-sync-1",
        status: "waiting_approval",
        artifacts: [{ path: "src/app.ts", additions: 10, deletions: 2 }],
        pending: [
          {
            session_id: "ps-sync-1",
            request_id: "req-1",
            tool_name: "Edit",
            detail: "src/app.ts",
            input_json: "{}",
            input_mode: "choice",
          },
        ],
      }),
    ],
  }),
  true,
);

assert.equal(taskRunVersion(), 1);
assert.equal(isChatRunning("chat-sync-1"), true);
assert.equal(runningCount(), 1);
assert.equal(backgroundChoiceCount("chat-sync-1"), 1);
assert.equal(chatIdForBackend("ps-sync-1"), "chat-sync-1");
assert.deepEqual(taskArtifactsFor("chat-sync-1"), [
  { path: "src/app.ts", additions: 10, deletions: 2 },
]);

// 2. Local render buffer coexists with registry projection and is preserved across updates.
const local = beginLiveRun("chat-sync-1", 1500);
local.assistantRaw = "Streaming reply...";
local.thinkingText = "Reasoning...";
local.busyGen = 3;

// Stale version is ignored.
assert.equal(applyTaskRunSnapshot({ version: 1, runs: [] }), false);
assert.equal(isChatRunning("chat-sync-1"), true);

// Waiting approval in registry prevents watchdog from flagging as stale even after 20 min.
assert.equal(findStaleRuns(1500 + 20 * 60_000).length, 0);

// 3. Approval resolved -> running -> finished clears running state once local buffer ends.
assert.equal(
  applyTaskRunSnapshot({
    version: 2,
    runs: [
      makeRun({
        id: "chat-sync-1",
        backend_session_id: "ps-sync-1",
        status: "running",
        pending: [],
        updated_at_ms: 2000,
      }),
    ],
  }),
  true,
);
assert.equal(backgroundChoiceCount("chat-sync-1"), 0);
assert.equal(liveRun("chat-sync-1")?.assistantRaw, "Streaming reply...");
assert.equal(liveRun("chat-sync-1")?.busyGen, 3);

assert.equal(
  applyTaskRunSnapshot({
    version: 3,
    runs: [
      makeRun({
        id: "chat-sync-1",
        backend_session_id: "ps-sync-1",
        status: "succeeded",
        pending: [],
        finished_at_ms: 3000,
        updated_at_ms: 3000,
      }),
    ],
  }),
  true,
);
endLiveRun("chat-sync-1");
assert.equal(isChatRunning("chat-sync-1"), false);
assert.equal(runningCount(), 0);
assert.equal(chatIdForBackend("ps-sync-1"), null);

resetTaskRunProjection();
console.log("chat-live-runs-sync tests passed");
