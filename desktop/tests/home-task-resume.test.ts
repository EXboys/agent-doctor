export {};
import assert from "node:assert/strict";
import { parseHTML } from "linkedom";
import type { TaskRun } from "../src/types";

const { document, window } = parseHTML('<html><body><div id="home-tasks"></div></body></html>');

function makeRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
  return {
    backend_session_id: null,
    owner: "ask",
    kind: "chat",
    runtime: "doctor",
    cwd: "/tmp/demo",
    workspace_name: "demo",
    source: "chat",
    status: "interrupted",
    phase: "interrupted",
    detail: overrides.id,
    plan: [],
    steps: [],
    artifacts: [],
    pending: [],
    summary: "",
    prompt_preview: "修复登录页的样式",
    started_at_ms: 1000,
    updated_at_ms: 1000,
    finished_at_ms: 1001,
    ...overrides,
  };
}

const runs = [
  makeRun({ id: "local-chat" }),
  makeRun({ id: "pool-chat", runtime: "node-pool", prompt_preview: "在节点上运行测试" }),
  makeRun({ id: "knowledge:sync", kind: "knowledge", runtime: "claude-code" }),
  makeRun({ id: "finished-chat", status: "succeeded", phase: "done" }),
];
const calls: Array<{ cmd: string; args: Record<string, any> }> = [];
const storage = new Map<string, string>();

function define(name: string, value: unknown) {
  Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
}
define("document", document);
define("window", window);
define("navigator", { language: "zh-CN" });
define("localStorage", {
  getItem: (key: string) => storage.get(key) ?? null,
  setItem: (key: string, value: string) => { storage.set(key, value); },
  removeItem: (key: string) => { storage.delete(key); },
});
window.setTimeout = (() => 1) as any;
(window as any).__TAURI_INTERNALS__ = {
  transformCallback: () => 1,
  metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
  invoke: async (cmd: string, args: Record<string, any> = {}) => {
    calls.push({ cmd, args });
    if (cmd === "list_task_runs_command") return { version: 1, runs };
    if (cmd === "plugin:event|listen") return 1;
    return null;
  },
};

const { initHomeTasks } = await import("../src/home-tasks.ts");
const { mergeTaskRunsIntoIslandRows } = await import("../src/island/task-runs-adapter.ts");
const { buildResumePrompt, TASK_RUN_RESUME_EVENT } = await import("../src/task-resume.ts");
const { getLocale } = await import("../src/i18n.ts");

async function flush() {
  for (let i = 0; i < 5; i++) await new Promise((resolve) => setImmediate(resolve));
}
function click(el: Element | null) {
  assert.ok(el);
  el.dispatchEvent(new window.Event("click", { bubbles: true }));
}

initHomeTasks();
await flush();
const root = document.getElementById("home-tasks")!;
click(root.querySelector(".home-tasks-bar"));

function row(id: string): Element {
  const found = Array.from(root.querySelectorAll(".home-task-row")).find(
    (el) => el.querySelector(".home-task-title")?.textContent === id,
  );
  assert.ok(found, "missing row " + id);
  return found;
}

const zh = getLocale() === "zh";
for (const id of ["local-chat", "pool-chat", "knowledge:sync"]) {
  assert.equal(row(id).querySelector(".home-task-status")?.textContent, zh ? "已中断" : "Interrupted");
}
for (const id of ["pool-chat", "knowledge:sync", "finished-chat"]) {
  assert.equal(row(id).querySelector(".home-task-resume"), null, id + " must not offer local resume");
  click(row(id).querySelector(".home-task-main"));
  await flush();
}
assert.equal(calls.filter((c) => c.cmd === "plugin:event|emit").length, 0);

calls.length = 0;
const resume = row("local-chat").querySelector<HTMLButtonElement>(".home-task-resume");
assert.ok(resume);
assert.equal(resume.textContent, zh ? "继续" : "Continue");
click(resume);
await flush();
assert.deepEqual(
  calls.filter((c) => c.cmd === "island_open_session_command").map((c) => c.args),
  [{ sessionId: "local-chat" }],
);
assert.deepEqual(
  calls.filter((c) => c.cmd === "plugin:event|emit").map((c) => c.args),
  [{
    event: TASK_RUN_RESUME_EVENT,
    payload: {
      sessionId: "local-chat",
      text: buildResumePrompt(runs[0], zh ? "zh" : "en"),
    },
  }],
);
assert.equal(
  calls.filter((c) => c.args?.event === TASK_RUN_RESUME_EVENT)[0].args.payload.text.includes("修复登录页的样式"),
  true,
);

// Pool tasks still appear in the island while they are active.
const island = mergeTaskRunsIntoIslandRows([], [
  makeRun({ id: "pool-active", runtime: "node-pool", status: "running", phase: "thinking" }),
  ...runs,
]);
assert.equal(island.length, 1);
assert.equal(island[0].id, "pool-active");

console.log("home-task-resume tests passed");
