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

const { createLiveTasks, isProgressCheckQuery, isDirectVoiceFollowUp, asksForNewVoiceChat, voicePermissionDecision } = await import("../src/chat/live-tasks.ts");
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
    resolved: [] as string[],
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
    resolvePermission: async (_sessionId, requestId, allow) => {
      state.resolved.push(`${requestId}:${allow ? "allow" : "deny"}`);
      const message = sessions.a!.messages.find((item) => (item.permission as { requestId?: string } | undefined)?.requestId === requestId);
      if (message?.permission && typeof message.permission === "object") {
        (message.permission as { allowed: boolean | null }).allowed = allow;
      }
      return true;
    },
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

// Pure progress questions, including common spoken fillers.
const progressQueries = [
  "进度怎么样", "到哪了", "到哪一步了", "做好了吗", "做完了吗", "好了吗", "好了没有",
  "完成没", "完事没", "怎么样了", "有结果了吗", "出来了吗", "还在跑吗", "卡住了吗",
  "怎么还没好", "还要多久", "查一下进度", "看看进度", "现在啥情况", "现在什么情况",
  "喂，好了吗？", "请问现在到哪一步了呢？", "帮我看看当前进度", "帮我查一下这个任务的进度",
  "这个任务做完了没啊", "现在 进度 怎么样 了", "结果出来了吗？", "好了吗？还要多久？",
  "Hey，你卡住了吗",
  "how is it going", "what's the status", "any update", "is it done", "are you done",
  "finished yet", "how long", "still running", "check progress", "status?", "progress?",
  "Hey, how's it going?", "Could you check the status of the task, please?",
  "IS IT STUCK??", "how’s it going", "What is the status of this task now?",
];
for (const query of progressQueries) {
  assert.equal(isProgressCheckQuery(query), true, query);
}

// Changes, additions, UI requirements and cancellations must keep their normal path.
const taskInstructions = [
  "", "   ", "？？？", "现在", "好了", "改成明天", "换成蓝色", "顺便再打开备忘录",
  "另外加上一个文件", "加上备注", "不要打开计算器", "别做了", "停下", "取消任务",
  "改成用 Python", "先去查天气", "帮我改一下", "顺便看看进度条样式",
  "帮我把进度条改成蓝色", "看看进度条样式", "检查进度条", "进度条怎么样",
  "好了吗？顺便打开备忘录", "做完了吗，没做完就停下", "看看进度，然后发给我",
  "如果还没好就取消", "不要查进度", "status + update", "stop", "cancel the task",
  "update", "check the progress bar styles", "is it done? stop it",
  "update the status to done", "how's it going, and also open Notes",
  "change the progress bar to blue", "how long is the report", "statusupdate",
  "is it done / restart", "progress 2",
  "请问这个任务现在进行到哪一步了，如果离完成还很远，你能不能先把已经整理好的内容发给我看看",
];
for (const instruction of taskInstructions) {
  assert.equal(isProgressCheckQuery(instruction), false, instruction);
}

for (const action of ["change_task", "speak_task"]) {
  // Asking for progress returns the same status as check_task and leaves the job alone.
  {
    const { say, api, state } = setup();
    await say("start_task", "打开计算器");
    api.onChatEvent("a", {
      type: "tool",
      session_id: "s",
      step: { id: "step-1", name: "custom_step", title: "正在打开计算器", status: "running" },
    } as never);
    const before = api.list();
    const reportsBefore = [...state.reports];
    let changes = 0;
    api.subscribe(() => { changes += 1; });

    const reply = await say(action, "喂，现在进度怎么样？");
    assert.notEqual(reply.isError, true);
    const jobs = reply.output.jobs as { request: string; state: string; current_step: string }[];
    assert.equal(jobs.length, 1);
    assert.equal(jobs[0]!.request, "打开计算器");
    assert.equal(jobs[0]!.state, "running");
    assert.equal(jobs[0]!.current_step, before[0]!.step);
    assert.ok(jobs[0]!.current_step.includes("正在打开计算器"));
    assert.match(String(reply.output.note), /Still running in the background/);

    const english = await say(action, "Is it done?");
    assert.deepEqual(english.output.jobs, jobs);
    assert.deepEqual(state.steered, []);
    assert.deepEqual(state.stopped, []);
    assert.deepEqual(state.queued, []);
    assert.deepEqual(state.reports, reportsBefore);
    assert.deepEqual(api.list(), before);
    assert.equal(changes, 0);

    // A normal completion is still reported: the progress check did not mark the job as restarting.
    for (const correction of ["改成打开备忘录", "帮我把进度条改成蓝色"]) {
      assert.equal((await say(action, correction)).output.status, "changed");
    }
    assert.deepEqual(state.steered, ["a:改成打开备忘录", "a:帮我把进度条改成蓝色"]);
  }

  // Completion after a progress check settles normally.
  {
    const { say, api, end } = setup();
    await say("start_task", "打开计算器");
    await say(action, "好了吗");
    end("a", "succeeded", "已打开计算器。");
    assert.equal(api.list()[0]!.state, "done");
    assert.equal(api.list()[0]!.result, "已打开计算器。");
  }

  // A chat job started outside voice is also checked without creating a tracked job.
  {
    const { say, api, state, running } = setup();
    running.add("a");
    const reply = await say(action, "进度怎么样");
    assert.deepEqual(reply.output.jobs, [{ state: "running", latest: "" }]);
    assert.deepEqual(api.list(), []);
    assert.deepEqual(state.steered, []);
  }
}

// With nothing running, the original behavior stays unchanged.
{
  const { say, state, sessions } = setup();
  const change = await say("change_task", "进度怎么样");
  assert.equal(change.output.status, "nothing_running");
  assert.equal(change.isError, true);
  assert.deepEqual(sessions.a!.messages, []);

  assert.deepEqual((await say("speak_task", "进度怎么样")).output, { status: "started" });
  assert.deepEqual(sessions.a!.messages, [{ role: "user", content: "进度怎么样" }]);
  assert.deepEqual(state.steered, []);
}


// Independent voice jobs get separate chats; explicit and recent direct follow-ups keep theirs.
function voiceSessions(history = false) {
  type TestSession = Partial<import("../src/chat/types.ts").ChatSession> & {
    id: string;
    messages: Message[];
  };
  const sessions: Record<string, TestSession> = {
    a: {
      id: "a",
      messages: history ? [{ role: "user", content: "以前的任务", at: 1_000_000 }] : [],
      runtimeThreadId: history ? "old-thread" : null,
      updatedAt: 1_000_000,
    },
  };
  const running = new Set<string>();
  const state = {
    active: "a",
    clock: 1_000_000,
    capped: false,
    failCreate: false,
    created: 0,
    sent: [] as string[],
    queued: [] as string[],
    queuedText: [] as string[],
    steered: [] as string[],
    stopped: [] as string[],
  };
  const api = createLiveTasks({
    activeId: () => state.active,
    createSession: (fromId) => {
      if (state.failCreate) throw new Error("cannot create");
      assert.ok(sessions[fromId]);
      state.created += 1;
      const id = "new-" + state.created;
      sessions[id] = { id, messages: [], runtimeThreadId: null };
      state.active = id;
      return id;
    },
    atCapacity: () => state.capped,
    sessionById: (id) => sessions[id] as never,
    isRunning: (id) => running.has(id),
    send: (draft) => {
      state.sent.push(draft.sessionId + ":" + draft.text);
      if (state.capped) return Promise.resolve("capped");
      running.add(draft.sessionId);
      sessions[draft.sessionId]!.messages.push({ role: "user", content: draft.text, at: state.clock });
      return new Promise(() => {});
    },
    queue: (draft) => {
      state.queued.push(draft.sessionId + ":" + draft.text);
      state.queuedText.push(draft.text);
    },
    queuedCount: (id) => state.queued.filter((item) => item.startsWith(id + ":")).length,
    steer: async (id, text) => {
      state.steered.push(id + ":" + text);
      return "added";
    },
    stop: async (id) => {
      state.stopped.push(id);
      running.delete(id);
      return "stopped";
    },
    report: () => {},
    wait: () => new Promise((done) => setTimeout(done, 0)),
    now: () => state.clock,
  });
  const say = (action: string, request: string, extra: Record<string, unknown> = {}) =>
    api.handle({ id: "voice", action, request, ...extra });
  const end = (id: string, reply = "完成。") => {
    sessions[id]!.messages.push({ role: "assistant", content: reply, at: state.clock });
    running.delete(id);
    api.onChatEvent(id, { type: "completed", session_id: id, status: "succeeded" } as never);
  };
  return { api, sessions, running, state, say, end };
}

for (const action of ["start_task", "speak_task"]) {
  // An empty chat is used as it is.
  const v = voiceSessions();
  assert.equal((await v.say(action, "打开计算器")).output.status, "started");
  assert.equal(v.state.created, 0);
  assert.equal(v.state.active, "a");
  assert.deepEqual(v.state.sent, ["a:打开计算器"]);
  v.end("a");
}

{
  // start_task still opens a fresh chat for the next independent job.
  const v = voiceSessions();
  await v.say("start_task", "打开计算器");
  v.end("a");
  const previous = structuredClone(v.sessions.a);
  assert.equal((await v.say("start_task", "查一下明天的天气")).output.status, "started");
  assert.equal(v.state.created, 1);
  assert.equal(v.state.active, "new-1");
  assert.equal(v.state.sent.at(-1), "new-1:查一下明天的天气");
  assert.equal(v.api.list()[0]?.sessionId, "new-1");
  assert.deepEqual(v.sessions.a, previous);
}

{
  // Direct speech in the same live call stays in the chat that just finished.
  const v = voiceSessions();
  await v.say("speak_task", "先说第一句。");
  v.end("a");
  v.state.clock += 60_000;
  assert.equal((await v.say("speak_task", "然后第三句。")).output.status, "started");
  assert.equal(v.state.created, 0);
  assert.equal(v.state.active, "a");
  assert.equal(v.state.sent.at(-1), "a:然后第三句。");
  v.end("a");
  v.state.clock += 60_000;
  assert.equal((await v.say("speak_task", "还有第五句。")).output.status, "started");
  assert.equal(v.state.created, 0);
  assert.equal(v.state.sent.at(-1), "a:还有第五句。");
}

// A native thread, an unread transcript, a running chat, or an external channel is not an empty chat.
for (const existing of [
  { runtimeThreadId: "old-thread" },
  { bodyLoaded: false, messageCount: 3 },
  { bodyLoaded: false },
  { channelKey: "feishu:conversation" },
] as const) {
  const v = voiceSessions();
  Object.assign(v.sessions.a!, existing);
  await v.say("start_task", "打开计算器");
  assert.equal(v.state.created, 1, JSON.stringify(existing));
  assert.deepEqual(v.state.sent, ["new-1:打开计算器"]);
}
{
  const v = voiceSessions();
  v.running.add("a");
  await v.say("start_task", "打开计算器");
  assert.deepEqual(v.state.sent, ["new-1:打开计算器"]);
  assert.equal(v.running.has("a"), true);
}
{
  const v = voiceSessions();
  Object.assign(v.sessions.a!, { bodyLoaded: false, messageCount: 0 });
  await v.say("start_task", "打开计算器");
  assert.equal(v.state.created, 0);
}

// The voice model must explicitly ask to continue. Even a phrase that sounds like a follow-up
// starts a new chat when start_task leaves the flag out.
{
  const v = voiceSessions(true);
  v.state.clock += 24 * 60 * 60_000;
  await v.say("start_task", "把结果发给我", { continueCurrent: true });
  assert.equal(v.state.created, 0);
  assert.equal(v.state.sent.at(-1), "a:把结果发给我");
  v.end("a");

  await v.say("start_task", "继续解释", { continue_current: true });
  assert.equal(v.state.created, 0);
  assert.equal(v.state.sent.at(-1), "a:继续解释");
  v.end("a");

  await v.say("start_task", "继续解释", { continueCurrent: false });
  assert.equal(v.state.created, 1);
  assert.equal(v.state.sent.at(-1), "new-1:继续解释");
}

// Direct voice stays in the same chat for five minutes after the last job.
for (const phrase of [
  "继续", "接着说", "再帮我改一下", "刚才那个再解释一下", "上面的内容保存下来",
  "把结果发给我", "顺便再检查一下", "把刚才的文件重命名", "好的，继续吧",
  "Continue with the next step", "Save the result",
  "打开浏览器", "查一下天气", "先说第一句。", "open the browser",
]) {
  const v = voiceSessions();
  await v.say("speak_task", "打开计算器");
  v.state.clock += 20 * 60_000; // A long job is recent once it ends.
  v.end("a");
  v.state.clock += 5 * 60_000;
  await v.say("speak_task", phrase);
  assert.equal(v.state.created, 0, phrase);
  assert.equal(v.state.sent.at(-1), "a:" + phrase);
}
for (const phrase of [
  "继续", "接着说", "再帮我改一下", "刚才那个再解释一下", "上面的内容保存下来",
  "把结果发给我", "顺便再检查一下", "把刚才的文件重命名", "好的，继续吧",
  "Continue with the next step", "Save the result",
]) {
  assert.equal(isDirectVoiceFollowUp(phrase), true, phrase);
}
for (const phrase of [
  "打开浏览器", "查一下天气", "继续讨论新任务", "开始一个新任务", "顺便开个新的对话",
  "open the browser", "don't continue", "继续" + "说明".repeat(31),
]) {
  assert.equal(isDirectVoiceFollowUp(phrase), false, phrase);
}
for (const phrase of ["继续讨论新任务", "开始一个新任务", "顺便开个新的对话", "new chat"]) {
  assert.equal(asksForNewVoiceChat(phrase), true, phrase);
  const v = voiceSessions();
  await v.say("speak_task", "打开计算器");
  v.end("a");
  await v.say("speak_task", phrase);
  assert.equal(v.state.created, 1, phrase);
  assert.equal(v.state.sent.at(-1), "new-1:" + phrase);
}
{
  const v = voiceSessions();
  await v.say("speak_task", "打开计算器");
  v.end("a");
  v.state.clock += 5 * 60_000 + 1;
  await v.say("speak_task", "继续");
  assert.equal(v.state.created, 1);
  assert.equal(v.state.sent.at(-1), "new-1:继续");
}
{
  const v = voiceSessions();
  await v.say("speak_task", "打开计算器");
  v.end("a");
  v.state.clock += 5 * 60_000 + 1;
  await v.say("speak_task", "查一下天气");
  assert.equal(v.state.created, 1);
  assert.equal(v.state.sent.at(-1), "new-1:查一下天气");
}
{
  // After reopening the app, the saved chat still tells whether it is recent.
  const recent = voiceSessions(true);
  recent.state.clock += 60_000;
  await recent.say("speak_task", "把结果发给我");
  assert.equal(recent.state.created, 0);

  const old = voiceSessions(true);
  old.state.clock += 30 * 24 * 60 * 60_000;
  await old.say("speak_task", "把结果发给我");
  assert.equal(old.state.created, 1);
}

// Independent jobs run beside an existing job; explicit continuations still queue.
{
  const v = voiceSessions();
  await v.say("start_task", "整理文件");
  assert.equal(
    (await v.say("start_task", "再加一个备注", { continueCurrent: true })).output.status,
    "queued",
  );
  assert.deepEqual(v.state.queued, ["a:再加一个备注"]);
  assert.equal(v.state.created, 0);

  assert.equal((await v.say("start_task", "查一下天气")).output.status, "started");
  assert.deepEqual(v.running, new Set(["a", "new-1"]));
  assert.equal(v.api.list().length, 2);

  // Changes and direct speech go to the latest running job without creating another chat.
  assert.equal((await v.say("change_task", "改成查明天")).output.status, "changed");
  assert.equal((await v.say("speak_task", "再加上风力")).output.status, "changed");
  assert.deepEqual(v.state.steered, ["new-1:改成查明天", "new-1:再加上风力"]);

  // When the user views another chat, corrections still target the running voice job.
  v.sessions.other = { id: "other", messages: [{ role: "user", content: "别的聊天" }] };
  v.state.active = "other";
  for (const action of ["change_task", "speak_task"]) {
    const reply = await v.say(action, "现在进度怎么样？");
    assert.ok(Array.isArray(reply.output.jobs));
    assert.notEqual(reply.isError, true);
  }
  assert.equal(v.state.steered.length, 2);
  assert.deepEqual(v.state.stopped, []);
  assert.equal((await v.say("change_task", "改成查后天")).output.status, "changed");
  assert.equal(v.state.steered.at(-1), "new-1:改成查后天");
  assert.equal(v.state.created, 1);
  assert.equal(v.running.has("a"), true);
  assert.equal(v.running.has("new-1"), true);
}

// Reaching the concurrency limit neither creates a chat nor stops existing work.
{
  const v = voiceSessions(true);
  v.running.add("a");
  v.state.capped = true;
  const reply = await v.say("start_task", "打开计算器");
  assert.equal(reply.output.status, "too_many");
  assert.equal(reply.isError, true);
  assert.equal(v.state.created, 0);
  assert.deepEqual(v.state.sent, []);
  assert.equal(v.running.has("a"), true);

  // If a new chat cannot be opened, never fall back into the old conversation.
  v.state.capped = false;
  v.state.failCreate = true;
  const failed = await v.say("start_task", "打开计算器");
  assert.equal(failed.output.status, "failed");
  assert.equal(failed.isError, true);
  assert.deepEqual(v.state.sent, []);
}

assert.equal(voicePermissionDecision("确认。"), "allow");
assert.equal(voicePermissionDecision("允许"), "allow");
assert.equal(voicePermissionDecision("拒绝"), "deny");
assert.equal(voicePermissionDecision("打开计算器"), null);

// A waiting confirmation can be answered by voice.
{
  const { say, sessions, api, last, state } = setup();
  await say("start_task", "打开计算器");
  sessions.a!.messages.push({
    role: "permission",
    content: "",
    permission: { requestId: "open-calc", allowed: null, inputMode: "choice" },
  });
  api.onChatEvent("a", { type: "permission_request", session_id: "s", request_id: "open-calc" } as never);
  await tick();
  assert.equal(last().state, "needs_you");
  const reply = await say("speak_task", "确认。");
  assert.equal(reply.output.status, "allowed");
  assert.deepEqual(state.resolved, ["open-calc:allow"]);
  assert.equal(state.steered.length, 0);
  assert.equal(api.list()[0]?.state, "running");
}

console.log("live tasks: ok");
