/** One state per task, shared by the task list and the chat list. */

import assert from "node:assert/strict";
import { isFinishedOnce, taskOutcome, taskState } from "../src/chat/task-state.ts";
import type { ChatMessage, ChatSession } from "../src/chat/types.ts";

const reply = (at: number): ChatMessage => ({ id: `r${at}`, role: "assistant", content: "ok", at });
const chat = (at: number | null, interrupted: ChatSession["interrupted"] = null) => ({
  messages: at === null ? [] : [reply(at)],
  interrupted,
});
const plan = (over = {}) => ({ freq: "daily", enabled: true, last_status: "", last_run_at: 0, ...over });
const idle = { running: false, waiting: false };

// A one-off that was cut short is not "done", even with a partial reply.
assert.equal(taskState({ session: chat(10), ...idle }), "done");
assert.equal(taskState({ session: chat(10, { status: "failed", at: 11 }), ...idle }), "failed");
assert.equal(taskState({ session: chat(null, { status: "timed_out", at: 11 }), ...idle }), "failed");
assert.equal(taskState({ session: chat(10, { status: "cancelled", at: 11 }), ...idle }), "stopped");
assert.equal(taskState({ session: chat(null), ...idle }), null);

// A repeating task stays one upcoming row after a good run.
const daily = plan({ last_status: "done", last_run_at: 5 });
assert.equal(taskState({ schedule: daily, session: chat(10), ...idle }), "scheduled");
assert.equal(isFinishedOnce(daily, chat(10)), false);
assert.equal(taskState({ schedule: plan({ enabled: false }), session: chat(10), ...idle }), "paused");
assert.equal(taskState({ schedule: plan({ last_status: "failed", last_run_at: 20 }), session: chat(10), ...idle }), "failed");

// A retry that replied after the failed run clears the failure.
assert.equal(taskState({ schedule: plan({ last_status: "failed", last_run_at: 20 }), session: chat(30), ...idle }), "scheduled");
// A later success elsewhere clears an old interruption.
assert.equal(
  taskOutcome(chat(10, { status: "failed", at: 11 }), plan({ last_status: "done", last_run_at: 20 })),
  "done",
);

// One-time tasks finish; one turned off before running is only paused.
const once = plan({ freq: "once", enabled: false });
assert.equal(taskState({ schedule: once, ...idle }), "paused");
assert.equal(taskState({ schedule: { ...once, last_status: "sent" }, session: chat(10), ...idle }), "done");
assert.equal(taskState({ schedule: { ...once, last_status: "missed" }, ...idle }), "failed");

assert.equal(taskState({ session: chat(10), running: true, waiting: false }), "running");
assert.equal(taskState({ session: chat(10), running: true, waiting: true }), "waiting");

console.log("task-state ok");
