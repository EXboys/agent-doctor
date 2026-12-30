/** Task list and chat list linkage. */

import assert from "node:assert/strict";
import {
  highlightedSessionId,
  isTaskSession,
  scheduleChannelKey,
  setTaskFocus,
  setTaskLinkResolver,
  taskLinkFor,
} from "../src/chat/task-link.ts";

// A retry without a chat creates one under this key, so the next run finds it again.
assert.equal(scheduleChannelKey({ id: "7", chat: "" }), "phone:sched-7");
assert.equal(scheduleChannelKey({ id: "7", chat: "sched-7" }), "phone:sched-7");
assert.equal(scheduleChannelKey({ id: "7", chat: "phone:sched-7" }), "phone:sched-7");

assert.equal(isTaskSession({ channelKey: "phone:sched-7" }), true);
assert.equal(isTaskSession({ channelKey: "phone:task-ab12" }), true);
assert.equal(isTaskSession({ channelKey: "phone:9f3c" }), false);
assert.equal(isTaskSession({ channelKey: "feishu" }), false);
assert.equal(isTaskSession({}), false);

// Chat page: the open chat. Task page: only the selected task's chat.
assert.equal(highlightedSessionId("chat-1", false), "chat-1");
assert.equal(highlightedSessionId("chat-1", true), null);
setTaskFocus("chat-2");
assert.equal(highlightedSessionId("chat-1", true), "chat-2");
assert.equal(highlightedSessionId("chat-1", false), "chat-1");
setTaskFocus(null);

assert.equal(taskLinkFor("chat-2"), null);
setTaskLinkResolver((id) => (id === "chat-2" ? { label: "明天 08:54", title: "今日计划", state: "scheduled", open() {} } : null));
assert.equal(taskLinkFor("chat-2")?.label, "明天 08:54");
assert.equal(taskLinkFor("chat-1"), null);

console.log("task-link ok");
