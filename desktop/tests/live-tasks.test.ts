/**
 * Standalone check for jobs handed over by voice (src/chat/live-tasks.ts).
 *
 * Run from desktop/:
 *   bash scripts/run-tests.sh tests/live-tasks.test.ts
 */
import assert from "node:assert/strict";

const storage = new Map<string, string>([["agent-doctor-locale", "zh"]]);
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: { getItem: (k: string) => storage.get(k) ?? null, setItem: () => {}, removeItem: () => {} },
});
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { language: "zh-CN" } });

const { createLiveTasks } = await import("../src/chat/live-tasks.ts");
const { t } = await import("../src/i18n.ts");

type Message = Record<string, unknown>;

function setup() {
  const sessions: Record<string, { id: string; messages: Message[] }> = {
    a: { id: "a", messages: [] },
    b: { id: "b", messages: [] },
  };
  const running = new Set<string>();
  const endTurn: Record<string, (result: string) => void> = {};
  const state = {
    active: "a",
    sendResult: null as string | null,
    steer: "added" as "added" | "restarted" | "idle",
    duringSteer: () => {},
    queued: [] as string[],
    steered: [] as string[],
    stopped: [] as string[],
    reports: [] as { state: string; text: string; speech: string }[],
  };
  const api = createLiveTasks({
    activeId: () => state.active,
    sessionById: (id) => sessions[id] as never,
    isRunning: (id) => running.has(id),
    send: (draft) => {
      if (state.sendResult) return Promise.resolve(state.sendResult);
      running.add(draft.sessionId);
      sessions[draft.sessionId]!.messages.push({ role: "user", content: draft.text });
      return new Promise((done) => (endTurn[draft.sessionId] = done));
    },
    queue: (draft) => void state.queued.push(draft.text),
    queuedCount: () => state.queued.length,
    steer: async (id, text) => {
      state.steered.push(`${id}:${text}`);
      state.duringSteer();
      return state.steer;
    },
    stop: async (id) => {
      state.stopped.push(id);
      return "stopped";
    },
    report: (taskState, text, speech) => void state.reports.push({ state: taskState, text, speech }),
    wait: () => new Promise((done) => setTimeout(done, 0)),
  });
  const say = (action: string, request = "") => api.handle({ id: "x", action, request });
  const end = (id: string, status: string, reply = "") => {
    if (reply) sessions[id]!.messages.push({ role: "assistant", content: reply });
    running.delete(id);
    api.onChatEvent(id, { type: "completed", session_id: "s", status } as never);
  };
  return { api, state, sessions, running, endTurn, say, end, last: () => state.reports.at(-1)! };
}

const tick = () => new Promise((done) => setTimeout(done, 5));

// The speech handoff uses the same Ask send path as a typed message.
{
  const { api, sessions, state, end } = setup();
  const reply = await api.handle({ id: "local-1", action: "start_task", request: "打开一下计算器" });
  assert.equal(reply.output.status, "started");
  assert.deepEqual(sessions.a!.messages, [{ role: "user", content: "打开一下计算器" }]);
  assert.equal(api.list()[0]?.sending, false);
  assert.equal(state.reports[0]?.speech, "");
  end("a", "succeeded", "已打开计算器。");
  assert.equal(api.list()[0]?.result, "已打开计算器。");
  assert.equal(state.reports.filter((report) => report.speech).length, 1);
}

{
  const { say, end, last, api } = setup();
  assert.deepEqual((await say("start_task", "数一下发票")).output, { status: "started" });
  assert.equal(last().state, "running");
  assert.equal(api.speaksFor("a"), true);
  end("a", "succeeded", "一共 **三张** 发票。");
  assert.deepEqual(last(), {
    state: "done",
    text: "数一下发票",
    speech: t("live.saidDone", { result: "一共 三张 发票。" }),
  });
  assert.equal(api.speaksFor("a"), false);
  const jobs = (await say("check_task")).output.jobs as { result: string }[];
  assert.equal(jobs[0]!.result, "一共 三张 发票。");
}

// The correction goes to the job's own chat, not the one on screen.
{
  const { say, state, last } = setup();
  await say("start_task", "订今天的会议室");
  state.active = "b";
  assert.deepEqual((await say("change_task", "不对，改成明天")).output, { status: "changed" });
  assert.deepEqual(state.steered, ["a:不对，改成明天"]);
  assert.deepEqual(last(), { state: "running", text: "不对，改成明天", speech: "" });
  await say("stop_task");
  assert.deepEqual(state.stopped, ["a"]);
  assert.equal(last().state, "idle");
}

// Another agent has to stop first. That stop is not the end of the job.
{
  const { say, state, end, running, api, last } = setup();
  await say("start_task", "订今天的会议室");
  state.steer = "restarted";
  state.duringSteer = () => end("a", "cancelled");
  await say("change_task", "改成明天");
  assert.equal(last().state, "running");
  running.add("a");
  api.onChatEvent("a", { type: "started", session_id: "s2" } as never);
  end("a", "succeeded", "订好了。");
  assert.equal(last().state, "done");
}

// It finished just before the correction arrived: say so once, do not hang.
{
  const { say, state, end, last } = setup();
  await say("start_task", "订会议室");
  state.steer = "idle";
  state.duringSteer = () => end("a", "succeeded", "订好了。");
  assert.equal((await say("change_task", "改成明天")).output.status, "nothing_running");
  assert.equal(last().state, "done");
  assert.equal(state.reports.filter((item) => item.speech).length, 1);
}

// Only a card that stays needs a click. Auto-approved ones are never mentioned.
{
  const { say, sessions, api, last, state } = setup();
  await say("start_task", "发邮件");
  const ask = (id: string, allowed: boolean | null) => {
    sessions.a!.messages.push({ role: "permission", content: "", permission: { requestId: id, allowed } });
    api.onChatEvent("a", { type: "permission_request", session_id: "s", request_id: id } as never);
  };
  ask("auto", true);
  await tick();
  assert.equal(last().state, "running");
  ask("card", null);
  await tick();
  assert.deepEqual(last(), { state: "needs_you", text: "发邮件", speech: t("live.saidNeedsYou") });
  api.onChatEvent("a", { type: "permission_resolved", session_id: "s", request_id: "card", allowed: true } as never);
  assert.equal(last().state, "running");
  assert.equal(state.reports.filter((item) => item.speech).length, 1);
}

// A second request waits, and the first result is still told.
{
  const { say, state, end, last } = setup();
  await say("start_task", "数发票");
  assert.equal((await say("start_task", "再发给小王")).output.status, "queued");
  end("a", "succeeded", "三张。");
  assert.deepEqual(last(), {
    state: "running",
    text: "再发给小王",
    speech: t("live.saidDone", { result: "三张。" }),
  });
  state.queued = [];
  end("a", "succeeded", "发了。");
  assert.equal(last().state, "done");
}

// Refused before it began: the voice model says why, and nothing hangs or speaks twice.
{
  const { say, state } = setup();
  for (const [result, status] of [["blocked", "needs_switch"], ["capped", "too_many"], ["started", "failed"]]) {
    state.sendResult = result!;
    const reply = await say("start_task", "打开计算器");
    assert.equal(reply.output.status, status);
    assert.equal(reply.isError, true);
  }
  assert.deepEqual(state.reports, []);
  assert.deepEqual((await say("check_task")).output, { jobs: [] });
}

// The agent died without a closing event.
{
  const { say, running, endTurn, last } = setup();
  await say("start_task", "打开计算器");
  running.delete("a");
  endTurn.a!("started");
  await tick();
  assert.deepEqual(last(), { state: "failed", text: "打开计算器", speech: t("live.saidFailed") });
}

// Multiple tasks in the same session are all preserved, with step timelines and anti-polling check_task.
{
  const { say, end, api } = setup();
  await say("start_task", "打开计算器");
  api.onChatEvent("a", {
    type: "tool",
    session_id: "s",
    step: { id: "step-1", name: "computer_screenshot", title: "查看屏幕", status: "running" },
  } as never);
  api.onChatEvent("a", {
    type: "tool",
    session_id: "s",
    step: { id: "step-2", name: "computer_click", title: "点击 985", status: "running" },
  } as never);

  const firstCheck = (await say("check_task")).output;
  assert.equal(firstCheck.status, undefined);
  assert.equal(typeof firstCheck.note, "string");
  const repeatCheck = (await say("check_task")).output;
  assert.equal(repeatCheck.status, "unchanged");

  end("a", "succeeded", "结果是 986。");
  await say("start_task", "再算 100 加 200");
  const listed = api.list();
  assert.equal(listed.length, 2);
  assert.equal(listed[0]!.request, "再算 100 加 200");
  assert.equal(listed[0]!.state, "running");
  assert.equal(listed[1]!.request, "打开计算器");
  assert.equal(listed[1]!.state, "done");
  assert.equal(listed[1]!.steps.length, 2);
  assert.equal(listed[1]!.steps[0]!.status, "done");
  assert.equal(listed[1]!.steps[1]!.status, "done");
}

// Direct voice turns start when idle, steer mid-task when running, and fall back to start if the job just ended.
{
  const { say, state, running, end } = setup();
  assert.equal((await say("speak_task", "打开计算器")).output.status, "started");
  assert.equal((await say("speak_task", "别打开了，改成打开备忘录")).output.status, "changed");
  assert.deepEqual(state.steered, ["a:别打开了，改成打开备忘录"]);
  assert.deepEqual(state.queued, []);

  state.steer = "idle";
  state.duringSteer = () => {
    running.delete("a");
  };
  assert.equal((await say("speak_task", "再查一下天气")).output.status, "started");
  end("a", "succeeded", "今天晴。");
}

// Long-running tasks speak throttled plain-language progress updates after 6s, never spamming short jobs.
{
  let clock = 1_000_000;
  const reports: Array<{ state: string; text: string; speech: string }> = [];
  const running = new Set<string>();
  const api = createLiveTasks({
    activeId: () => "a",
    sessionById: () => undefined,
    isRunning: (id) => running.has(id),
    send: async (draft) => {
      running.add(draft.sessionId);
      return "started";
    },
    queue: () => {},
    queuedCount: () => 0,
    steer: async () => "idle",
    stop: async () => "stopped",
    report: (state, text, speech) => reports.push({ state, text, speech }),
    wait: async () => {},
    now: () => clock,
  });

  await api.handle({ id: "p1", action: "speak_task", request: "帮我整理桌面文件" });
  // At +2s (< 6s threshold): silent.
  clock += 2_000;
  api.onChatEvent("a", {
    type: "tool",
    session_id: "s",
    step: { id: "t1", name: "screen_snapshot", title: "正在看屏幕", status: "running" },
  } as never);
  assert.equal(reports.filter((r) => r.speech).length, 0);

  // At +7s (>= 6s): first progress update spoken.
  clock += 5_000;
  api.onChatEvent("a", {
    type: "tool",
    session_id: "s",
    step: { id: "t2", name: "screen_open", title: "正在打开访达", status: "running" },
  } as never);
  const firstSpoken = reports.filter((r) => r.speech);
  assert.equal(firstSpoken.length, 1);
  assert.ok(firstSpoken[0]!.speech.endsWith("。"));

  // At +10s (gap 3s < 9s): throttled.
  clock += 3_000;
  api.onChatEvent("a", {
    type: "tool",
    session_id: "s",
    step: { id: "t3", name: "screen_click", title: "正在点击整理", status: "running" },
  } as never);
  assert.equal(reports.filter((r) => r.speech).length, 1);

  // At +20s (gap 13s >= 9s): second progress update spoken.
  clock += 10_000;
  api.onChatEvent("a", {
    type: "tool",
    session_id: "s",
    step: { id: "t4", name: "screen_click", title: "正在整理文件", status: "running" },
  } as never);
  assert.equal(reports.filter((r) => r.speech).length, 2);
}

console.log("live tasks: ok");
