/**
 * Run from desktop/: node --import tsx tests/island-feed-rows.test.ts
 */
import assert from "node:assert/strict";
import type { TaskRun } from "../src/types";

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
Object.defineProperty(globalThis, "navigator", { configurable: true, writable: true, value: { language: "zh" } });
Object.defineProperty(globalThis, "document", { configurable: true, writable: true, value: { documentElement: { lang: "zh" } } });

const { askingRowId, islandFeedRows } = await import("../src/island/feed-rows");
const { islandFailureText } = await import("../src/island/failure-copy");
const { projectPendingFromTaskRun, projectRowsFromTaskRuns, resolveActivePendingFromTaskRuns } = await import(
  "../src/island/task-runs-adapter"
);
const { resolveCollapsedIslandTitle } = await import("../src/island/collapsed-title");
const { mergeCompletionChipTitle } = await import("../src/island/outcome");

function makeRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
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
    started_at_ms: 1000,
    updated_at_ms: 1000,
    finished_at_ms: null,
    ...overrides,
  };
}

function waiting(id: string, mode: string, at: number): TaskRun {
  return makeRun({
    id,
    status: "waiting_approval",
    updated_at_ms: at,
    pending: [{ session_id: `s-${id}`, request_id: "1", tool_name: "tool", detail: "", input_json: "{}", input_mode: mode }],
  });
}

const none = new Set<string>();
const now = 100_000;

{
  const raw = "doctor_needs_login: official_provider_missing: official account is not signed in";
  const text = islandFailureText(raw);
  assert.match(text, /登录/);
  assert.doesNotMatch(text, /doctor_needs_login/);
  assert.match(islandFailureText("\u001b[31mprocess exited with code 3\u001b[0m"), /没有完成/);
  assert.match(islandFailureText("thread 'main' panicked", "failed", "en"), /didn't finish/);
  assert.equal(islandFailureText("项目文件夹不见了"), "项目文件夹不见了");
  assert.match(islandFailureText("", "timed_out"), /太久/);

  const failed = makeRun({ id: "f", status: "failed", summary: raw, finished_at_ms: now - 500, updated_at_ms: now - 500 });
  assert.doesNotMatch(mergeCompletionChipTitle([failed], "zh"), /doctor_needs_login/);
  for (const at of [now, now + 60_000]) {
    const [row] = islandFeedRows({ rows: projectRowsFromTaskRuns([failed]) }, [failed], none, at);
    assert.equal(row.spoken, text);
    assert.doesNotMatch(row.preview, /doctor_needs_login/);
  }
}

{
  const runs = [waiting("confirm", "choice", 3000), waiting("newer", "options", 2000), waiting("older", "line", 1000)];
  assert.equal(resolveActivePendingFromTaskRuns(runs, null)?.sessionId, "s-newer");
  assert.equal(resolveActivePendingFromTaskRuns(runs, projectPendingFromTaskRun(runs[0]))?.sessionId, "s-newer");
  const kept = resolveActivePendingFromTaskRuns(runs, projectPendingFromTaskRun(runs[2]));
  assert.equal(kept?.sessionId, "s-older");
  assert.equal(askingRowId(islandFeedRows({ rows: [] }, runs, none, now, kept)), "older");
}

{
  // The finished view arrives before the task list catches up.
  const done = makeRun({ id: "q", status: "succeeded", summary: "ok", finished_at_ms: now });
  const view = { expanded: false, attention: false, title: "", tone: "done", rows: projectRowsFromTaskRuns([done]) };
  const rows = islandFeedRows(view, [], none, now);
  const title = resolveCollapsedIslandTitle({ view, rows, taskRuns: [], dismissedInterrupted: none, now, hasResultToast: false });
  assert.equal(title?.tone, "done");
}

console.log("island-feed-rows ok");
