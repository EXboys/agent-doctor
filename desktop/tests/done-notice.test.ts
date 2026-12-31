import assert from "node:assert/strict";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => {
      storage.set(key, value);
    },
    removeItem: (key: string) => {
      storage.delete(key);
    },
  },
});
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  value: { language: "zh" },
});

await import("./vite-shims.mjs");
const {
  chatDoneNoticeKey,
  formatTaskEventNotice,
  selectNotifiableTaskEvents,
  shouldNotifyChatDone,
} = await import("../src/chat/done-notice.ts");

assert.equal(shouldNotifyChatDone({ viewing: true, windowAway: false }), false);
assert.equal(shouldNotifyChatDone({ viewing: true, windowAway: true }), true);
assert.equal(shouldNotifyChatDone({ viewing: false, windowAway: false }), true);
assert.equal(chatDoneNoticeKey("a", 2), "a:2");

const events = [
  {
    id: "completed:c1:100",
    kind: "completed" as const,
    run_id: "c1",
    runtime: "claude-code",
    status: "succeeded" as const,
    workspace_name: "agent-doctor",
    summary: "修好了登录页样式",
    at_ms: 100,
  },
  {
    id: "waiting_approval:c2:req-1",
    kind: "waiting_approval" as const,
    run_id: "c2",
    runtime: "codex",
    status: "waiting_approval" as const,
    workspace_name: null,
    summary: "Run cargo test",
    request_id: "req-1",
    at_ms: 110,
  },
  {
    id: "failed:c3:120",
    kind: "failed" as const,
    run_id: "c3",
    runtime: "codex",
    status: "timed_out" as const,
    workspace_name: "api",
    summary: "",
    at_ms: 120,
  },
];

const seen = new Set<string>(["completed:c1:100"]);
const pending = selectNotifiableTaskEvents(events, seen);
assert.equal(pending.length, 1);
assert.equal(pending[0].id, "failed:c3:120");

const doneNotice = formatTaskEventNotice(events[0], "zh");
assert.equal(doneNotice.title, "Agent Doctor");
assert.ok(doneNotice.body.includes("Claude"));
assert.ok(doneNotice.body.includes("agent-doctor"));
assert.ok(doneNotice.body.includes("修好了登录页样式"));

const timeoutNotice = formatTaskEventNotice(events[2], "zh");
assert.ok(timeoutNotice.body.includes("Codex"));
assert.ok(timeoutNotice.body.includes("已超时"));

console.log("done notice ok");
