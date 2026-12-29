/**
 * Smoke test 3: Beginner-friendly failure explanation, ANSI stripping, and single-surface bubble.
 */

import assert from "node:assert/strict";
import { parseHTML } from "linkedom";

const mem = new Map<string, string>();
(globalThis as unknown as { localStorage: Storage }).localStorage = {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => {
    mem.set(k, String(v));
  },
  removeItem: (k: string) => {
    mem.delete(k);
  },
  clear: () => mem.clear(),
  key: (i: number) => [...mem.keys()][i] ?? null,
  get length() {
    return mem.size;
  },
};

const { document } = parseHTML("<!doctype html><html><body><div id='log'></div></body></html>");
(globalThis as unknown as { document: Document }).document = document;

const { explainChatFailure, formatChatFailureLine } = await import("../src/friendly-error");
const { isRuntimeLog, stripLogAnsi, turnErrorIsSentence } = await import("../src/chat/format");
const { mountChatFailureBubble } = await import("../src/chat/chat-failure-ui");

// 1. ANSI color codes (including bare leftover [31m / [0m) are stripped & logs detected by shape
const dirty = "\u001b[31mError\u001b[0m: [31mfailed to connect[0m to gateway";
const cleaned = stripLogAnsi(dirty);
assert.ok(!cleaned.includes("\u001b"), "ESC sequences must be stripped");
assert.ok(!cleaned.includes("[31m") && !cleaned.includes("[0m"), "leftover ANSI tags must be stripped");
assert.equal(isRuntimeLog(dirty), true);
assert.equal(isRuntimeLog("2026-12-29T10:00:00Z ERROR worker crashed"), true);
assert.equal(turnErrorIsSentence(true, 'HTTP 502 {"error":"bad_gateway"}'), false);

// 2. Common raw technical errors map to plain-language explanations with actions
const authExplain = explainChatFailure("401 Unauthorized: invalid_api_key");
assert.ok(authExplain, "401 should produce a friendly explanation");
const authLine = formatChatFailureLine(authExplain);
assert.ok(authLine.length > 0 && !authLine.includes("invalid_api_key"), "user line should be plain language");

const rateExplain = explainChatFailure("429 Too Many Requests: rate limit exceeded");
assert.ok(rateExplain, "429 should produce a friendly explanation");

// 3. Mounting failure bubble renders one failure sentence + action group + report escape hatch
const logEl = document.getElementById("log") as HTMLElement;

const bubble = mountChatFailureBubble(logEl, authExplain, {
  setStatus: () => {},
  selectedRuntime: () => "doctor",
});
assert.ok(bubble.textContent && bubble.textContent.trim().length > 0);
assert.equal(logEl.querySelectorAll(".chat-bubble.is-failure").length, 1);
const buttons = [...logEl.querySelectorAll<HTMLButtonElement>(".chat-failure-btn")];
assert.ok(buttons.some((btn) => btn.dataset.failureAction === "report"), "must include report escape hatch");

console.log("smoke-chat-failure-surface: ok");
