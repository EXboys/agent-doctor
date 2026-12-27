/**
 * A signed-in subscription is enough for diagnosis: a missing key is not
 * "unavailable" when that login can run the agent.
 * Run from desktop/: node --import tsx tests/subscription-ready.test.ts
 */

import assert from "node:assert/strict";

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

const { poolRowCovers } = await import("../src/subscription-ready");
const { needsWiringFromPreview, isPreviewHealthy } = await import("../src/diagnose-flow");
const { plainRepairCheckCopy } = await import("../src/repair-plain");
type RepairPreviewResponse = import("../src/types").RepairPreviewResponse;

assert.equal(poolRowCovers("claude-code", "claude-code"), true);
assert.equal(poolRowCovers("codex", "codex"), true);
assert.equal(poolRowCovers("claude-code", ""), true, "old pool rows without a runtime cover Claude");
assert.equal(poolRowCovers("codex", "claude-code"), false);
assert.equal(poolRowCovers("hermes", "claude-code"), false);

const subscriptionPreview: RepairPreviewResponse = {
  runtime_id: "claude-code",
  display_name: "Claude Code",
  summary: { pass: 2, warn: 0, fail: 0, not_applicable: 0, not_checked: 0 },
  checks: [
    {
      id: "claude.api_key.configured",
      title: "Claude API key configured",
      status: "pass",
      message: "subscription login is available; an API key is not required",
      details: [],
    },
    {
      id: "binary.exists",
      title: "Binary exists",
      status: "pass",
      message: "found",
      details: [],
    },
  ],
  credential_source: "subscription",
  plan_summary: "no actions",
  suggested_repairs: [],
  can_apply_repair: false,
  backup_ids: [],
  last_execute: null,
};

assert.equal(
  needsWiringFromPreview(subscriptionPreview),
  false,
  "signed-in subscription does not send diagnosis back to the key form",
);
assert.equal(isPreviewHealthy(subscriptionPreview), true);

const missingKeyPreview: RepairPreviewResponse = {
  ...subscriptionPreview,
  summary: { pass: 1, warn: 1, fail: 0, not_applicable: 0, not_checked: 0 },
  checks: [
    {
      id: "claude.api_key.configured",
      title: "Claude API key configured",
      status: "warn",
      message: "ANTHROPIC_API_KEY is missing in settings and Agent Doctor wiring",
      details: [],
    },
    subscriptionPreview.checks[1],
  ],
  credential_source: undefined,
};

assert.equal(
  needsWiringFromPreview(missingKeyPreview),
  true,
  "without a subscription, a missing key still asks for wiring",
);

const copy = plainRepairCheckCopy(subscriptionPreview.checks[0]);
assert.equal(copy.title, "订阅号已登录");
assert.match(copy.message, /不用再填密钥/);

console.log("subscription-ready.test.ts ok");
