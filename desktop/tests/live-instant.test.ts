/**
 * Local zero-model fast path for jobs handed over by voice.
 *
 * Run from desktop/:
 *   bash scripts/run-tests.sh tests/live-instant.test.ts
 */
import assert from "node:assert/strict";

const storage = new Map<string, string>([["agent-doctor-locale", "zh"]]);
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: { getItem: (k: string) => storage.get(k) ?? null, setItem: () => {}, removeItem: () => {} },
});
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { language: "zh-CN" } });

const { createLiveTasks } = await import("../src/chat/live-tasks.ts");

type Session = { id: string; runtime: string; messages: Array<Record<string, unknown>>; runtimeThreadId: string | null };

function harness(opts: {
  instant: (request: string) => Promise<{ handled: boolean; answer: string }>;
  runtime?: string;
  history?: boolean;
}) {
  const clock = 1_000_000;
  const sessions: Record<string, Session> = {
    a: {
      id: "a",
      runtime: opts.runtime ?? "claude-code",
      messages: opts.history === false ? [] : [{ role: "user", content: "旧问题", at: clock }],
      runtimeThreadId: null,
    },
  };
  const running = new Set<string>();
  const state = {
    active: "a",
    created: 0,
    sent: [] as Array<{ sessionId: string; text: string }>,
    queued: [] as Array<{ sessionId: string; text: string }>,
    instantCalls: [] as string[],
    records: [] as Array<{ sessionId: string; request: string; answer: string }>,
    reports: [] as Array<{ state: string; text: string; speech: string }>,
  };
  const api = createLiveTasks({
    activeId: () => state.active,
    createSession: (fromId) => {
      state.created += 1;
      const id = "new-" + state.created;
      sessions[id] = { id, runtime: sessions[fromId]!.runtime, messages: [], runtimeThreadId: null };
      state.active = id;
      return id;
    },
    atCapacity: () => false,
    sessionById: (id) => sessions[id] as never,
    isRunning: (id) => running.has(id),
    send: (draft) => {
      state.sent.push({ sessionId: draft.sessionId, text: draft.text });
      running.add(draft.sessionId);
      sessions[draft.sessionId]!.messages.push({ role: "user", content: draft.text });
      return new Promise(() => {});
    },
    queue: (draft) => void state.queued.push({ sessionId: draft.sessionId, text: draft.text }),
    queuedCount: (id) => state.queued.filter((item) => item.sessionId === id).length,
    steer: async () => "added",
    stop: async () => "stopped",
    report: (taskState, text, speech) => void state.reports.push({ state: taskState, text, speech }),
    wait: () => new Promise((done) => setTimeout(done, 0)),
    now: () => clock,
    tryInstant: (request) => {
      state.instantCalls.push(request);
      return opts.instant(request);
    },
    recordInstant: (sessionId, request, answer) => {
      state.records.push({ sessionId, request, answer });
      sessions[sessionId]!.messages.push({ role: "user", content: request }, { role: "assistant", content: answer });
    },
  });
  return { api, state, sessions, running };
}

const hit = async () => ({ handled: true, answer: "已打开 计算器。" });

// A hit answers at once for every runtime, records the action, and starts no runtime.
for (const runtime of ["claude-code", "codex", "doctor"]) {
  const h = harness({ instant: hit, runtime });
  const reply = await h.api.handle({ id: "1", action: "start_task", request: "打开计算器" });
  assert.equal(reply.output.status, "done");
  assert.equal(reply.output.result, "已打开 计算器。");
  assert.equal(reply.output.runtime, "instant-local");
  assert.deepEqual(h.state.sent, []);
  assert.equal(h.state.created, 1);
  assert.deepEqual(h.state.records, [{ sessionId: "new-1", request: "打开计算器", answer: "已打开 计算器。" }]);
  assert.equal(h.sessions["new-1"]!.runtime, runtime);
  const view = h.api.list()[0]!;
  assert.equal(view.state, "done");
  assert.equal(view.result, "已打开 计算器。");
  // Tool-mode reply carries the result, so the computer does not speak it twice.
  assert.equal(h.state.reports.at(-1)?.speech, "");
}

// Direct voice drops tool results, so an idle direct turn speaks a hit itself.
{
  const h = harness({ instant: async () => ({ handled: true, answer: "已打开 备忘录。" }), history: false });
  const reply = await h.api.handle({ id: "2", action: "speak_task", request: "打开备忘录" });
  assert.equal(reply.output.status, "done");
  assert.equal(h.state.created, 0);
  assert.equal(h.state.records[0]?.sessionId, "a");
  assert.equal(h.state.reports.at(-1)?.speech, "已打开 备忘录。");
  assert.deepEqual(h.state.sent, []);
}

// A miss, a failed action, or an error dispatches normally on the chat's own runtime.
const fallbacks: Array<() => Promise<{ handled: boolean; answer: string }>> = [
  async () => ({ handled: false, answer: "" }),
  async () => ({ handled: true, answer: "  " }),
  async () => {
    throw new Error("ipc down");
  },
];
for (const instant of fallbacks) {
  {
    const h = harness({ instant });
    const reply = await h.api.handle({ id: "3", action: "start_task", request: "打开计算器算 1+1" });
    assert.equal(reply.output.status, "started");
    assert.deepEqual(h.state.instantCalls, ["打开计算器算 1+1"]);
    assert.deepEqual(h.state.sent, [{ sessionId: "new-1", text: "打开计算器算 1+1" }]);
    assert.equal(h.sessions["new-1"]!.runtime, "claude-code");
    assert.deepEqual(h.state.records, []);
  }
  {
    // Direct speech stays in the recent chat; a miss still tried the fast path.
    const h = harness({ instant });
    const reply = await h.api.handle({ id: "3", action: "speak_task", request: "打开计算器算 1+1" });
    assert.equal(reply.output.status, "started");
    assert.deepEqual(h.state.instantCalls, ["打开计算器算 1+1"]);
    assert.equal(h.state.created, 0);
    assert.deepEqual(h.state.sent, [{ sessionId: "a", text: "打开计算器算 1+1" }]);
    assert.deepEqual(h.state.records, []);
  }
}

// A later spoken job in the same live call still uses the fast path, and writes
// the result into the chat that is already open.
{
  const h = harness({ instant: async () => ({ handled: true, answer: "已打开 计算器。" }) });
  const reply = await h.api.handle({ id: "3b", action: "speak_task", request: "打开计算器" });
  assert.equal(reply.output.status, "done");
  assert.equal(reply.output.runtime, "instant-local");
  assert.equal(h.state.created, 0);
  assert.deepEqual(h.state.instantCalls, ["打开计算器"]);
  assert.deepEqual(h.state.records, [{ sessionId: "a", request: "打开计算器", answer: "已打开 计算器。" }]);
  assert.deepEqual(h.state.sent, []);
  assert.equal(h.state.reports.at(-1)?.speech, "已打开 计算器。");
}

// Explicit follow-ups skip the fast path and stay in the current chat.
for (const flag of [{ continueCurrent: true }, { continue_current: true }]) {
  const h = harness({ instant: hit });
  const reply = await h.api.handle({ id: "4", action: "start_task", request: "打开计算器", ...flag });
  assert.equal(reply.output.status, "started");
  assert.deepEqual(h.state.instantCalls, []);
  assert.equal(h.state.created, 0);
  assert.deepEqual(h.state.sent, [{ sessionId: "a", text: "打开计算器" }]);
}

// A direct voice continuation of a recent chat skips the fast path too.
{
  const h = harness({ instant: hit });
  const reply = await h.api.handle({ id: "5", action: "speak_task", request: "继续刚才的操作" });
  assert.equal(reply.output.status, "started");
  assert.deepEqual(h.state.instantCalls, []);
  assert.deepEqual(h.state.sent, [{ sessionId: "a", text: "继续刚才的操作" }]);
}

// While a voice job runs, the fast path does not touch the computer.
{
  const h = harness({ instant: async (request) => ({ handled: request === "打开计算器", answer: "已打开。" }) });
  await h.api.handle({ id: "6", action: "start_task", request: "整理一下思路" });
  assert.equal(h.running.has("new-1"), true);
  h.state.instantCalls.length = 0;
  const reply = await h.api.handle({ id: "7", action: "start_task", request: "打开计算器" });
  assert.equal(reply.output.status, "started");
  assert.deepEqual(h.state.instantCalls, []);
  assert.equal(h.state.sent.at(-1)?.text, "打开计算器");
  assert.deepEqual(h.state.records, []);
}

// A running typed chat also skips the fast path.
{
  const h = harness({ instant: hit });
  h.running.add("a");
  await h.api.handle({ id: "8", action: "start_task", request: "打开计算器" });
  assert.deepEqual(h.state.instantCalls, []);
  assert.deepEqual(h.state.records, []);
  assert.equal(h.state.sent.length + h.state.queued.length, 1);
}

// Long or multiline requests go straight to the normal dispatch.
for (const request of ["打开计算器\n再打开备忘录", "打开".concat("很长的说明".repeat(40))]) {
  const h = harness({ instant: hit });
  const reply = await h.api.handle({ id: "9", action: "start_task", request });
  assert.equal(reply.output.status, "started");
  assert.deepEqual(h.state.instantCalls, []);
  assert.equal(h.state.sent.length, 1);
}

console.log("live instant: ok");
