/**
 * Run from desktop/: node --import tsx tests/usage-group.test.ts
 *
 * Same model name on two services or two assistants stays two rows.
 */
import type { UsageDayRow } from "../src/types";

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
Object.defineProperty(globalThis, "document", {
  configurable: true,
  writable: true,
  value: {
    documentElement: { lang: "zh" },
    querySelector: () => null,
  },
});

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
  console.log(`ok - ${msg}`);
}

const { usageGroupKey, formatTokens } = await import("../src/wiring/usage.ts");

const row = (extra: Partial<UsageDayRow>): UsageDayRow => ({
  day: 1,
  runtime: "claude-code",
  provider_id: "svc-a",
  provider: "同一家",
  model: "same-model",
  input: 0,
  output: 0,
  cache_read: 0,
  cache_write: 0,
  turns: 1,
  ...extra,
});

assert(
  usageGroupKey(row({ provider_id: "svc-a" })) !== usageGroupKey(row({ provider_id: "svc-b" })),
  "the same model on two services stays two rows",
);
assert(
  usageGroupKey(row({ runtime: "claude-code" })) !== usageGroupKey(row({ runtime: "codex" })),
  "the same model on two assistants stays two rows",
);
assert(formatTokens(0) === "0", "a real zero still shows as zero");
