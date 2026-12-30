/**
 * 3-stage schedule flow (waiting / running & scheduled / recent results) tests.
 *
 * Run from desktop/:
 *   node_modules/.bin/tsx tests/schedule-flow.test.ts
 */

import {
  collectWaitingSchedules,
  sortSchedulesForFlow,
  summarizeAssistantReply,
} from "../src/chat/schedule/flow.ts";
import type { ChatMessage, ChatSession } from "../src/chat/types.ts";
import type { TeamupsSchedule } from "../src/ipc.ts";

let failures = 0;

function check(name: string, fn: () => void): void {
  try {
    fn();
    console.log(`  ok   ${name}`);
  } catch (error) {
    failures += 1;
    console.log(`  FAIL ${name}\n         ${(error as Error).message}`);
  }
}

function assertEq<T>(actual: T, expected: T, label: string): void {
  const a = JSON.stringify(actual);
  const b = JSON.stringify(expected);
  if (a !== b) throw new Error(`${label}: expected ${b}, got ${a}`);
}

function fakeSchedule(id: number, overrides: Partial<TeamupsSchedule> = {}): TeamupsSchedule {
  return {
    id,
    chat: `sched-${id}`,
    client_id: "c1",
    client_name: "Mac",
    title: `Task ${id}`,
    prompt: `Run task ${id}`,
    freq: "daily",
    hhmm: "09:00",
    weekdays: "1,2,3,4,5",
    tz: "Asia/Shanghai",
    enabled: true,
    next_run_at: 0,
    last_run_at: 0,
    last_status: "ok",
    ...overrides,
  };
}

function fakeSession(id: string, messages: ChatMessage[], overrides: Partial<ChatSession> = {}): ChatSession {
  return {
    id,
    title: id,
    runtime: "claude-code",
    createdAt: 1000,
    updatedAt: 2000,
    messages,
    ...overrides,
  };
}

check("summarizeAssistantReply strips markdown and picks latest assistant reply", () => {
  const summary = summarizeAssistantReply([
    { id: "1", role: "user", content: "hi", at: 1 },
    { id: "2", role: "assistant", content: "old reply", at: 2 },
    {
      id: "3",
      role: "assistant",
      content: "## 晨报\n- 已检查 [构建日志](https://example.com)，发现 **0 个报错**\n```sh\necho hi\n```",
      at: 3,
    },
    { id: "4", role: "meta", content: "raw log", at: 4, log: true },
  ]);
  assertEq(summary, "晨报：已检查 构建日志，发现 0 个报错", "summary");
});

check("sortSchedulesForFlow pins running first, then enabled, then disabled", () => {
  const s1 = fakeSchedule(1, { enabled: false });
  const s2 = fakeSchedule(2, { enabled: true });
  const s3 = fakeSchedule(3, { enabled: true });
  const s4 = fakeSchedule(4, { enabled: false });
  const ordered = sortSchedulesForFlow([s1, s2, s3, s4], (s) => s.id === 4);
  assertEq(
    ordered.map((s) => s.id),
    [4, 2, 3, 1],
    "order",
  );
});

check("collectWaitingSchedules returns non-skipped waiting sessions only", () => {
  const s1 = fakeSchedule(1);
  const s2 = fakeSchedule(2);
  const sessions = new Map<number, ChatSession>([
    [1, fakeSession("chat-1", [])],
    [2, fakeSession("chat-2", [])],
  ]);
  const waiting = collectWaitingSchedules({
    schedules: [s1, s2],
    findSession: (s) => sessions.get(s.id),
    isWaiting: (id) => id === "chat-1" || id === "chat-2",
    skipSchedule: (s) => s.id === 1,
  });
  assertEq(
    waiting.map((w) => w.schedule.id),
    [2],
    "waiting ids",
  );
});

if (failures > 0) {
  console.error(`\n${failures} failure(s)`);
  process.exit(1);
}
console.log("\nschedule-flow tests passed.");
