/**
 * Silent scheduled/proactive turn folding (`NO_REPLY`).
 *
 * Run from desktop/:
 *   node --import tsx tests/silent-turns.test.ts
 */
import assert from "node:assert/strict";
import { parseHTML } from "linkedom";
import { pruneSilentProactiveTurn } from "../src/chat/silent-turn-prune";
import { buildUnifiedTaskTimeline } from "../src/chat/proactive/run-history";
import type { ChatSession } from "../src/chat/types";

const { document } = parseHTML("<!doctype html><html><body><div id='log'></div></body></html>");
Object.defineProperty(globalThis, "document", { configurable: true, value: document });
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  value: { getItem: () => "zh", setItem: () => {}, removeItem: () => {} },
});
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { language: "zh-CN" } });

const { foldSilentTurns } = await import("../src/chat/silent-turns.ts");

function makeUser(text: string, id?: string): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "chat-msg chat-msg-user";
  const bubble = document.createElement("div");
  bubble.className = "chat-bubble user";
  if (id) bubble.dataset.messageId = id;
  bubble.textContent = text;
  wrap.appendChild(bubble);
  return wrap;
}

function makeWork(label: string): HTMLElement {
  const details = document.createElement("details");
  details.className = "chat-work";
  const summary = document.createElement("summary");
  summary.textContent = label;
  details.appendChild(summary);
  return details;
}

function makeAssistant(text: string, opts?: { id?: string; time?: string; streaming?: boolean }): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "chat-msg chat-msg-assistant is-turn-owner";
  const bubble = document.createElement("div");
  bubble.className = "chat-bubble assistant chat-md" + (opts?.streaming ? " is-streaming" : "");
  if (opts?.id) bubble.dataset.messageId = opts.id;
  bubble.textContent = text;
  const actions = document.createElement("div");
  actions.className = "chat-msg-actions";
  const time = document.createElement("time");
  time.className = "chat-msg-time";
  time.textContent = opts?.time ?? "";
  actions.appendChild(time);
  wrap.append(bubble, actions);
  return wrap;
}

const textOf = (bubble: HTMLElement) => bubble.textContent ?? "";

// 1. Single silent check in a scheduled task session folds the whole turn and hides raw NO_REPLY.
{
  const log = document.createElement("div");
  log.append(
    makeUser("结合当前项目变化和最近记录，给出今天最值得做的 1 到 3 条建议"),
    makeWork("执行 4 条命令"),
    makeAssistant("仓库实际位于 ~/Documents/agent-doctor，我去看那里的状态。"),
    makeWork("查阅 1 个文件 · 执行 4 条命令"),
    makeAssistant("NO_REPLY", { time: "2小时前" }),
  );
  foldSilentTurns(log, { busy: false, session: { channelKey: "phone:sched-1" }, textOf, locale: "zh" });

  assert.equal(log.children.length, 1);
  const row = log.children[0] as HTMLDetailsElement;
  assert.equal(row.tagName, "DETAILS");
  assert.equal(row.className, "chat-silent-turn");
  assert.equal(row.open, false);
  assert.equal(
    row.querySelector(".chat-silent-turn-label")?.textContent,
    "已巡检 · 暂无新变化 · 2小时前",
  );
  assert.ok(!row.textContent?.includes("NO_REPLY"), "raw NO_REPLY token must not appear");
  assert.ok(row.textContent?.includes("执行 4 条命令"), "process steps stay preserved inside");
}

// 2. Consecutive silent checks merge into one summary row while real findings stay visible.
{
  const log = document.createElement("div");
  log.append(
    makeUser("巡检 1"),
    makeWork("执行 2 条命令"),
    makeAssistant("NO_REPLY", { time: "4小时前" }),
    makeUser("巡检 2"),
    makeWork("执行 3 条命令"),
    makeAssistant("`NO_REPLY`", { time: "2小时前" }),
    makeUser("巡检 3"),
    makeAssistant("今天有 1 条值得处理的建议：升级 zbus 到 5.19.3。", { time: "刚刚" }),
    makeUser("巡检 4"),
    makeAssistant("NO_REPLY", { time: "刚才" }),
  );
  foldSilentTurns(log, { busy: false, session: { channelKey: "phone:sched-1" }, textOf, locale: "zh" });

  // Expected top-level children: [merged silent x2, user(巡检3), assistant(建议), silent x1]
  assert.equal(log.children.length, 4);
  const first = log.children[0] as HTMLDetailsElement;
  assert.equal(first.dataset.silentCount, "2");
  assert.equal(
    first.querySelector(".chat-silent-turn-label")?.textContent,
    "连续 2 次巡检无新变化 · 2小时前",
  );
  assert.equal(first.querySelectorAll(".chat-silent-turn-item").length, 2);

  assert.ok(log.children[1]!.classList.contains("chat-msg-user"));
  assert.ok(log.children[2]!.classList.contains("chat-msg-assistant"));
  assert.ok(log.children[2]!.textContent?.includes("升级 zbus"));

  const tail = log.children[3] as HTMLDetailsElement;
  assert.equal(tail.dataset.silentCount, "1");
  assert.ok(tail.classList.contains("is-empty"), "bare NO_REPLY in task session drops lead prompt and has no empty box");
}

// 2b. Internal unattended prompts are never shown inside expanded silent turns,
//     orphan prompts prepended before a silent row are cleaned up, and non-silent
//     unattended prompts collapse into a quiet trigger row.
{
  const log = document.createElement("div");
  const bigPrompt = "这是一次无人值守的定时执行：用户此刻不在电脑前。\n【主动助手宪章 — 请严格按以下世界观】";
  log.append(
    makeUser(bigPrompt),
    makeWork("执行 4 条命令"),
    makeAssistant("NO_REPLY", { time: "3小时前" }),
    makeUser(bigPrompt),
    makeAssistant("发现 1 条需要处理的改动。", { time: "刚刚" }),
  );
  foldSilentTurns(log, { busy: false, session: { channelKey: "phone:sched-1" }, textOf, locale: "zh" });

  assert.equal(log.children.length, 3);
  const silent = log.children[0] as HTMLDetailsElement;
  assert.ok(!silent.textContent?.includes("主动助手宪章"), "expanded silent turn must not contain system prompt");
  assert.ok(silent.textContent?.includes("执行 4 条命令"), "expanded silent turn keeps tool steps");

  const trigger = log.children[1] as HTMLDetailsElement;
  assert.equal(trigger.tagName, "DETAILS");
  assert.equal(trigger.className, "chat-scheduled-trigger");
  assert.equal(Boolean(trigger.open), false);
  assert.equal(trigger.querySelector(".chat-scheduled-trigger-label")?.textContent, "定时巡检");

  // Simulate history prepend inserting an orphan unattended prompt right above the folded silent row.
  log.insertBefore(makeUser(bigPrompt), silent);
  foldSilentTurns(log, { busy: false, session: { channelKey: "phone:sched-1" }, textOf, locale: "zh" });
  assert.equal(log.children.length, 3, "orphan unattended prompt before silent row is removed");
  assert.equal(log.children[0], silent);
}

// 3. A subsequent live silent turn merges into the previous folded silent row.
{
  const log = document.createElement("div");
  log.append(makeUser("巡检 1"), makeWork("查状态"), makeAssistant("NO_REPLY", { time: "2小时前" }));
  foldSilentTurns(log, { busy: false, session: { channelKey: "phone:sched-1" }, textOf, locale: "en" });
  assert.equal(log.querySelector(".chat-silent-turn-label")?.textContent, "Checked · No new changes · 2小时前");

  log.append(makeUser("巡检 2"), makeWork("查日志"), makeAssistant("NO_REPLY", { time: "just now" }));
  foldSilentTurns(log, { busy: false, session: { channelKey: "phone:sched-1" }, textOf, locale: "en" });
  assert.equal(log.children.length, 1);
  assert.equal(
    log.querySelector(".chat-silent-turn-label")?.textContent,
    "2 checks · No new changes · just now",
  );
}

// 3b. Exact session timestamps render clear timeline spans and divider clocks.
{
  const log = document.createElement("div");
  const now = new Date(2027, 0, 1, 12, 0, 0).getTime();
  const t1 = new Date(2027, 0, 1, 8, 55, 0).getTime();
  const t2 = new Date(2027, 0, 1, 11, 5, 0).getTime();
  const t3 = new Date(2027, 0, 1, 11, 22, 0).getTime();
  const bigPrompt = "这是一次无人值守的定时执行：用户此刻不在电脑前。";
  const session = {
    channelKey: "phone:sched-1",
    messages: [
      { id: "a1", at: t1 },
      { id: "a2", at: t2 },
      { id: "u3", at: t3 },
    ],
  };
  log.append(
    makeUser(bigPrompt),
    makeWork("执行 2 条命令"),
    makeAssistant("NO_REPLY", { id: "a1" }),
    makeUser(bigPrompt),
    makeWork("执行 3 条命令"),
    makeAssistant("NO_REPLY", { id: "a2" }),
    makeUser(bigPrompt, "u3"),
    makeAssistant("发现 1 条待处理项。"),
  );
  foldSilentTurns(log, { busy: false, session, textOf, locale: "zh", now });

  assert.equal(
    log.children[0]!.querySelector(".chat-silent-turn-label")?.textContent,
    "连续 2 次巡检无新变化 · 今天 08:55 – 11:05",
  );
  assert.equal(
    log.children[1]!.querySelector(".chat-scheduled-trigger-label")?.textContent,
    "定时巡检 · 今天 11:22",
  );
}

// 4. Never fold an actively streaming / busy last turn, and keep the user's message in non-task chats.
{
  const log = document.createElement("div");
  log.append(makeUser("帮我看一下"), makeAssistant("NO_REPLY", { time: "刚刚" }));
  foldSilentTurns(log, { busy: true, session: { channelKey: "phone:sched-1" }, textOf, locale: "zh" });
  assert.equal(log.querySelectorAll(".chat-silent-turn").length, 0, "busy tail turn stays untouched");

  foldSilentTurns(log, { busy: false, session: { channelKey: null }, textOf, locale: "zh" });
  assert.equal(log.children.length, 2, "human user message stays visible in normal chat");
  assert.ok(log.children[0]!.classList.contains("chat-msg-user"));
  assert.ok(log.children[1]!.classList.contains("chat-silent-turn"));
  assert.ok(log.children[1]!.classList.contains("is-empty"), "bare NO_REPLY without steps has no empty expand box");
}

// 5. Prune silent proactive turns from persisted session and restore updatedAt.
{
  const priorAt = new Date(2027, 0, 1, 9, 0, 0).getTime();
  const startedAt = new Date(2027, 0, 1, 10, 0, 0).getTime();
  const prompt = "这是一次无人值守的定时执行：检查有没有新邮件。";
  const session: ChatSession = {
    id: "sess-1",
    title: "定时巡检",
    runtime: "claude",
    createdAt: priorAt - 10_000,
    updatedAt: startedAt + 8_000,
    runtimeThreadId: "claude-thread-42",
    messageCount: 5,
    messages: [
      { id: "m1", role: "user", content: "上次巡检", at: priorAt - 5_000 },
      { id: "m2", role: "assistant", content: "发现 1 封重要邮件。", at: priorAt },
      { id: "m3", role: "user", content: prompt, at: startedAt + 100 },
      { id: "m4", role: "tool", content: "检查收件箱", at: startedAt + 2_000 },
      { id: "m5", role: "assistant", content: "NO_REPLY", at: startedAt + 8_000 },
    ],
  };

  // Real findings suppressed only because phone notifications are off must NOT be pruned.
  assert.equal(
    pruneSilentProactiveTurn(session, { startedAt, prompt, priorUpdatedAt: priorAt, reason: "notify_off" }),
    false,
  );
  assert.equal(session.messages.length, 5);

  // Silent no_change run is pruned cleanly; prior messages and runtimeThreadId stay intact.
  assert.equal(
    pruneSilentProactiveTurn(session, { startedAt, prompt, priorUpdatedAt: priorAt, reason: "no_change" }),
    true,
  );
  assert.deepEqual(
    session.messages.map((m) => m.id),
    ["m1", "m2"],
  );
  assert.equal(session.messageCount, 2);
  assert.equal(session.updatedAt, priorAt);
  assert.equal(session.runtimeThreadId, "claude-thread-42");
}

// 6. Preserve a follow-up user message sent right after a silent turn started.
{
  const priorAt = new Date(2027, 0, 1, 9, 0, 0).getTime();
  const startedAt = new Date(2027, 0, 1, 10, 0, 0).getTime();
  const prompt = "这是一次无人值守的定时执行：巡检";
  const session: ChatSession = {
    id: "sess-2",
    title: "定时巡检",
    runtime: "claude",
    createdAt: priorAt,
    updatedAt: startedAt + 9_000,
    messages: [
      { id: "m1", role: "assistant", content: "早报", at: priorAt },
      { id: "m2", role: "user", content: prompt, at: startedAt + 50 },
      { id: "m3", role: "assistant", content: "NO_REPLY", at: startedAt + 5_000 },
      { id: "m4", role: "user", content: "顺便帮我看下今天日程", at: startedAt + 9_000 },
    ],
  };
  assert.equal(
    pruneSilentProactiveTurn(session, { startedAt, prompt, priorUpdatedAt: priorAt, reason: "no_change" }),
    true,
  );
  assert.deepEqual(
    session.messages.map((m) => m.id),
    ["m1", "m4"],
  );
}

// 7. Unified task history timeline: merges stored runs + task sessions, groups by day, compresses silent streaks.
{
  const t1 = new Date(2027, 0, 1, 9, 0, 0).getTime();
  const t2 = new Date(2027, 0, 1, 10, 0, 0).getTime();
  const t3 = new Date(2027, 0, 1, 11, 20, 0).getTime();
  const yesterday = new Date(2026, 11, 31, 18, 0, 0).getTime();

  const stored = [
    {
      id: "r1",
      at: t1,
      taskTitle: "结合当前项目变化",
      projectName: "agent-doctor",
      sessionId: "s-task",
      channelKey: "phone:sched-1",
      status: "no_change" as const,
      headline: "",
      detailMarkdown: "",
    },
    {
      id: "r2",
      at: t2,
      taskTitle: "结合当前项目变化",
      projectName: "agent-doctor",
      sessionId: "s-task",
      channelKey: "phone:sched-1",
      status: "no_change" as const,
      headline: "",
      detailMarkdown: "",
    },
    {
      id: "r3",
      at: t3,
      taskTitle: "结合当前项目变化",
      projectName: "agent-doctor",
      sessionId: "s-task",
      channelKey: "phone:sched-1",
      status: "alert" as const,
      headline: "发现 2 处新提交",
      detailMarkdown: "发现 2 处新提交\n- feat: timeline",
    },
  ];

  const sessions: ChatSession[] = [
    {
      id: "s-task",
      title: "结合当前项目变化",
      runtime: "claude",
      createdAt: yesterday,
      updatedAt: t3,
      workspaceName: "agent-doctor",
      channelKey: "phone:sched-1",
      messages: [
        { id: "m-old", role: "assistant", content: "昨日巡检总结：一切正常。", at: yesterday },
      ],
    },
    {
      id: "s-human",
      title: "普通对话",
      runtime: "codex",
      createdAt: t3,
      updatedAt: t3,
      workspaceName: "agent-doctor",
      messages: [{ id: "m-h", role: "assistant", content: "你好", at: t3 }],
    },
  ];

  const { days, totalCount } = buildUnifiedTaskTimeline(stored, sessions);
  assert.equal(totalCount, 4, "human chat excluded; 3 stored + 1 historical task message merged");
  assert.equal(days.length, 2, "grouped into 2 days (newest first)");
  assert.equal(days[0]!.items.length, 2, "today has 1 alert card + 1 compressed 2-run silent streak");
  assert.equal(days[0]!.items[0]!.kind, "entry");
  assert.equal(days[0]!.items[1]!.kind, "silent_streak");
  if (days[0]!.items[1]!.kind === "silent_streak") {
    assert.equal(days[0]!.items[1]!.count, 2);
    assert.equal(days[0]!.items[1]!.earliestAt, t1);
    assert.equal(days[0]!.items[1]!.latestAt, t2);
  }
  assert.equal(days[1]!.items.length, 1, "yesterday has the historical task report");
}

console.log("silent-turns: ok");
