/**
 * Run from desktop/: node --import tsx tests/context-usage.test.ts
 *
 * The context ring prefers this turn's real occupancy when the model window is known.
 */
import type { ChatSession } from "../src/chat/types";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  writable: true,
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
  writable: true,
  value: { language: "zh" },
});

const { contextUsageSnapshot, estimateSessionTokens } = await import("../src/chat/context.ts");

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
  console.log(`ok - ${msg}`);
}

const session = (extra: Partial<ChatSession> = {}): ChatSession => ({
  id: "a",
  title: "甲",
  runtime: "claude-code",
  createdAt: 1,
  updatedAt: 1,
  messages: [{ id: "m1", role: "user", content: "你好，请帮我看看这段说明。", at: 1 }],
  ...extra,
});

const estimated = contextUsageSnapshot(session(), "", "claude-sonnet");
assert(estimated.estimated, "without a real request the ring stays an estimate");
assert(estimated.tokens === estimateSessionTokens(session()), "the estimate still counts the chat text");

const measured = contextUsageSnapshot(
  session({
    lastContextUsage: { tokens: 12_000, measured: true, model: "claude-sonnet", at: 2 },
  }),
  "",
  "claude-sonnet",
);
assert(!measured.estimated, "a real occupancy with a known window is shown as measured");
assert(measured.tokens === 12_000, "the ring uses this turn's real occupancy");

const unknownWindow = contextUsageSnapshot(
  session({
    lastContextUsage: { tokens: 12_000, measured: true, model: "claude-sonnet", at: 2 },
  }),
  "",
  "",
);
assert(unknownWindow.estimated, "without a known window the ring stays an estimate");

const withDraft = contextUsageSnapshot(
  session({
    lastContextUsage: { tokens: 12_000, measured: true, model: "claude-sonnet", at: 2 },
  }),
  "还没发出去的草稿",
  "claude-sonnet",
);
assert(withDraft.estimated, "unsent draft is added as an estimate");
assert(withDraft.tokens > 12_000, "the draft is counted on top of the real occupancy");
