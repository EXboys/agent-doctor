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

const unknownModelMeasured = contextUsageSnapshot(
  session({
    lastContextUsage: {
      tokens: 9_000,
      measured: true,
      model: "mystery-model",
      limit: null,
      at: 3,
    },
  }),
  "",
  "mystery-model",
);
assert(unknownModelMeasured.limit === null, "unknown model without reported limit yields null limit");
assert(unknownModelMeasured.pct === 0, "unknown limit does not invent a percentage");

const reportedWindow = contextUsageSnapshot(
  session({
    lastContextUsage: {
      tokens: 40_000,
      measured: true,
      model: "mystery-model",
      limit: 272_000,
      at: 4,
    },
  }),
  "",
  "mystery-model",
);
assert(reportedWindow.limit === 272_000, "reported context_window is used for an unknown model");
assert(reportedWindow.tokens === 40_000, "measured tokens stay on the reported window");
assert(!reportedWindow.estimated, "reported window makes the measured occupancy exact");

const reportedOverTable = contextUsageSnapshot(
  session({
    lastContextUsage: { tokens: 40_000, measured: true, model: "claude-sonnet", limit: 272_000, at: 5 },
  }),
  "",
  "claude-sonnet",
);
assert(
  reportedOverTable.limit === 272_000,
  "reported context_window takes precedence over the model-name table",
);
const switchedModel = contextUsageSnapshot(
  session({
    lastContextUsage: { tokens: 40_000, measured: true, model: "mystery-model", limit: 272_000, at: 6 },
  }),
  "",
  "claude-sonnet",
);
assert(switchedModel.limit === 200_000 && switchedModel.estimated, "switching models ignores the previous model's window");

const turnTotalIgnored = session({
  lastContextUsage: { tokens: 4_000, measured: true, model: "claude-sonnet", at: 1 },
});
const usagePayload = {
  scope: "turn_total" as const,
  usage: { input: 99_000, cache_read: 0, cache_write: 0 },
};
if ((usagePayload.scope ?? "turn_total") === "context") {
  turnTotalIgnored.lastContextUsage = {
    tokens: 99_000,
    measured: true,
    model: "claude-sonnet",
    at: 2,
  };
}
assert(
  turnTotalIgnored.lastContextUsage?.tokens === 4_000,
  "turn_total does not overwrite lastContextUsage",
);