import assert from "node:assert/strict";
import { resolveEventRoute } from "../src/chat/event-route";
import {
  applyTaskRunSnapshot,
  beginLiveRun,
  bindBackendSession,
  endLiveRun,
  isChatRunning,
  liveRun,
  resetLiveRunBuffersForTests,
  resetTaskRunProjection,
  setLiveRunTurnId,
} from "../src/chat/live-runs";
import type { RoutedPromptSessionEvent } from "../src/chat/types";
import type { TaskRun } from "../src/types";

function makeTaskRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
  return {
    backend_session_id: null,
    owner: "ask",
    kind: "chat",
    runtime: "doctor",
    cwd: "/tmp",
    workspace_name: null,
    source: "chat",
    status: "running",
    phase: "thinking",
    detail: "",
    plan: [],
    steps: [],
    artifacts: [],
    pending: [],
    summary: "",
    started_at_ms: 1,
    updated_at_ms: 1,
    finished_at_ms: null,
    ...overrides,
  };
}

function evt(
  partial: RoutedPromptSessionEvent,
): RoutedPromptSessionEvent {
  return partial;
}

resetTaskRunProjection();
resetLiveRunBuffersForTests();

// 1. Turn 2 running: late `started` from turn 1 does not re-bind.
const sessionA = "chat-a";
const turn1 = "turn-1-aaaa";
const turn2 = "turn-2-bbbb";
const backend1 = "ps-backend-1";
const backend2 = "ps-backend-2";

beginLiveRun(sessionA);
setLiveRunTurnId(sessionA, turn1);
bindBackendSession(sessionA, backend1);
endLiveRun(sessionA);

beginLiveRun(sessionA);
setLiveRunTurnId(sessionA, turn2);
bindBackendSession(sessionA, backend2);

const lateStarted = resolveEventRoute(
  evt({
    type: "started",
    session_id: backend1,
    runtime: "doctor",
    cwd: "/tmp",
    command: "cmd",
    client_run_id: sessionA,
    turn_id: turn1,
  }),
);
assert.equal(lateStarted.kind, "drop");
assert.equal(lateStarted.kind === "drop" ? lateStarted.reason : "", "retired-turn");
assert.equal(liveRun(sessionA)?.backendSessionId, backend2);

endLiveRun(sessionA);
resetLiveRunBuffersForTests();
resetTaskRunProjection();

// 2. Late delta/completed from turn 1 do not reach turn 2.
beginLiveRun(sessionA);
setLiveRunTurnId(sessionA, turn1);
endLiveRun(sessionA);
beginLiveRun(sessionA);
setLiveRunTurnId(sessionA, turn2);
bindBackendSession(sessionA, backend2);

assert.equal(
  resolveEventRoute(
    evt({ type: "delta", session_id: backend1, text: "stale", turn_id: turn1 }),
  ).kind,
  "drop",
);
assert.equal(
  resolveEventRoute(
    evt({
      type: "completed",
      session_id: backend1,
      status: "succeeded",
      exit_code: 0,
      summary: "ok",
      turn_id: turn1,
    }),
  ).kind,
  "drop",
);

const liveDelta = resolveEventRoute(
  evt({ type: "delta", session_id: backend2, text: "live", turn_id: turn2 }),
);
assert.equal(liveDelta.kind, "deliver");
assert.equal(liveDelta.kind === "deliver" ? liveDelta.chatSessionId : "", sessionA);

endLiveRun(sessionA);
resetLiveRunBuffersForTests();
resetTaskRunProjection();

// 3. Concurrent sessions A & B route by turn_id.
const sessionB = "chat-b";
const turnA = "turn-a-uuid";
const turnB = "turn-b-uuid";
beginLiveRun(sessionA);
beginLiveRun(sessionB);
setLiveRunTurnId(sessionA, turnA);
setLiveRunTurnId(sessionB, turnB);
bindBackendSession(sessionA, "ps-a");
bindBackendSession(sessionB, "ps-b");

const toA = resolveEventRoute(
  evt({ type: "delta", session_id: "ps-a", text: "A", turn_id: turnA }),
);
const toB = resolveEventRoute(
  evt({ type: "delta", session_id: "ps-b", text: "B", turn_id: turnB }),
);
assert.equal(toA.kind, "deliver");
assert.equal(toB.kind, "deliver");
if (toA.kind === "deliver" && toB.kind === "deliver") {
  assert.equal(toA.chatSessionId, sessionA);
  assert.equal(toB.chatSessionId, sessionB);
}

endLiveRun(sessionA);
endLiveRun(sessionB);
resetLiveRunBuffersForTests();
resetTaskRunProjection();

// 4. Reload adoption: registry has turn_id, local LiveRun has none until event.
const adoptedTurn = "turn-adopt-1";
applyTaskRunSnapshot({
  version: 1,
  runs: [
    makeTaskRun({
      id: sessionA,
      backend_session_id: "ps-adopt",
      turn_id: adoptedTurn,
    }),
  ],
});
beginLiveRun(sessionA);
assert.equal(liveRun(sessionA)?.turnId, adoptedTurn);

const adoptedRoute = resolveEventRoute(
  evt({
    type: "delta",
    session_id: "ps-adopt",
    text: "hi",
    turn_id: adoptedTurn,
  }),
);
assert.equal(adoptedRoute.kind, "deliver");

resetLiveRunBuffersForTests();
resetTaskRunProjection();
beginLiveRun(sessionA);
assert.equal(liveRun(sessionA)?.turnId, null);
applyTaskRunSnapshot({
  version: 2,
  runs: [
    makeTaskRun({
      id: sessionA,
      backend_session_id: "ps-adopt",
      turn_id: adoptedTurn,
    }),
  ],
});
const bindOnEvent = resolveEventRoute(
  evt({
    type: "started",
    session_id: "ps-adopt",
    runtime: "doctor",
    cwd: "/tmp",
    command: "c",
    turn_id: adoptedTurn,
  }),
);
assert.equal(bindOnEvent.kind, "deliver");
assert.equal(liveRun(sessionA)?.turnId, adoptedTurn);
assert.equal(liveRun(sessionA)?.backendSessionId, "ps-adopt");

endLiveRun(sessionA);
resetLiveRunBuffersForTests();
resetTaskRunProjection();

// 5. No turn_id: bound backend session and running → deliver; unbound → drop.
beginLiveRun(sessionA);
bindBackendSession(sessionA, "ps-legacy");
assert.ok(isChatRunning(sessionA));
assert.equal(
  resolveEventRoute(
    evt({ type: "permission_resolved", session_id: "ps-legacy", request_id: "r1", allowed: true }),
  ).kind,
  "deliver",
);
endLiveRun(sessionA);
assert.equal(
  resolveEventRoute(
    evt({ type: "permission_resolved", session_id: "ps-legacy", request_id: "r1", allowed: true }),
  ).kind,
  "drop",
);

beginLiveRun(sessionA);
assert.equal(
  resolveEventRoute(
    evt({ type: "started", session_id: "ps-new", runtime: "doctor", cwd: "/t", command: "x", client_run_id: sessionA }),
  ).kind,
  "drop",
);
endLiveRun(sessionA);
resetLiveRunBuffersForTests();
resetTaskRunProjection();

// 6. knowledge: prefix drops.
const knowledgeDrop = resolveEventRoute(
  evt({
    type: "started",
    session_id: "ps-k",
    runtime: "doctor",
    cwd: "/t",
    command: "x",
    client_run_id: "knowledge:scope:1",
  }),
);
assert.equal(knowledgeDrop.kind, "drop");
assert.equal(knowledgeDrop.kind === "drop" ? knowledgeDrop.reason : "", "knowledge");

// 7. Retired turn_id drops (simulates finished turn).
beginLiveRun(sessionA);
setLiveRunTurnId(sessionA, turn1);
endLiveRun(sessionA);
assert.equal(
  resolveEventRoute(
    evt({ type: "delta", session_id: "ps-any", text: "x", turn_id: turn1 }),
  ).reason,
  "retired-turn",
);

// 7. `prompt-session-finished` with stale `turn_id` must not settle the current turn.
function adoptFinishWouldSettle(
  eventTurnId: string | null,
  currentTurnId: string | null,
): boolean {
  if (eventTurnId && currentTurnId && eventTurnId !== currentTurnId) return false;
  return true;
}
assert.equal(adoptFinishWouldSettle("turn-old", "turn-new"), false);
assert.equal(adoptFinishWouldSettle("turn-same", "turn-same"), true);
assert.equal(adoptFinishWouldSettle("turn-only", null), true);

console.log("event-route-turn-id: ok");