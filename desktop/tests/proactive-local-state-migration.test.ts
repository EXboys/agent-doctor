import assert from "node:assert/strict";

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

const {
  getSessionDispatch,
  hydrateDispatchLedgerFromDb,
  recordSessionDispatch,
  resetDispatchLedgerForTest,
  setDispatchLedgerDbSaverForTest,
} = await import("../src/chat/proactive/dispatch-ledger");
const {
  getScheduleBinding,
  hydrateScheduleBindingsFromDb,
  resetScheduleBindingsForTest,
  saveScheduleBinding,
  SCHEDULE_BINDINGS_KEY,
  setScheduleBindingsDbSaverForTest,
} = await import("../src/chat/proactive/schedule-bindings");

// 1. Smooth one-time migration: legacy localStorage -> empty Rust SQLite
resetDispatchLedgerForTest();
resetScheduleBindingsForTest();

mem.set(
  "agent-doctor.proactive.dispatch-ledger.v1",
  JSON.stringify([
    {
      sessionId: "legacy-sess-1",
      taskKind: "coding",
      runtime: "claude-code",
      slotId: "coding",
      roleLabel: "写代码",
      reason: "specialist",
      fellBack: false,
      decidedAtMs: 1700000000000,
    },
  ]),
);
mem.set(
  SCHEDULE_BINDINGS_KEY,
  JSON.stringify({
    "job-legacy": { projectName: "agent-doctor", runtime: "codex" },
  }),
);

let savedLedger: unknown[] = [];
let savedBindings: Record<string, unknown> = {};
setDispatchLedgerDbSaverForTest(async (entries) => {
  savedLedger = entries;
});
setScheduleBindingsDbSaverForTest(async (bindings) => {
  savedBindings = bindings;
});

const ledgerRes = hydrateDispatchLedgerFromDb([]);
assert.equal(ledgerRes.migrated, true);
assert.equal(ledgerRes.count, 1);
assert.equal(savedLedger.length, 1);
assert.equal(getSessionDispatch("legacy-sess-1")?.runtime, "claude-code");

const bindingsRes = hydrateScheduleBindingsFromDb({});
assert.equal(bindingsRes.migrated, true);
assert.equal(bindingsRes.count, 1);
assert.ok("job-legacy" in savedBindings);
assert.equal(getScheduleBinding("job-legacy")?.runtime, "codex");

// 2. When SQLite already has authoritative data, SQLite wins for matching keys
const dbLedgerRes = hydrateDispatchLedgerFromDb([
  {
    sessionId: "legacy-sess-1",
    taskKind: "coding",
    runtime: "doctor",
    slotId: null,
    roleLabel: "常驻大脑",
    reason: "db_authoritative",
    fellBack: true,
    decidedAtMs: 1700000099999,
  },
]);
assert.equal(dbLedgerRes.migrated, false);
assert.equal(getSessionDispatch("legacy-sess-1")?.runtime, "doctor");
assert.equal(getSessionDispatch("legacy-sess-1")?.fellBack, true);

const dbBindRes = hydrateScheduleBindingsFromDb({
  "job-legacy": { projectName: "new-proj", runtime: "claude-code" },
});
assert.equal(dbBindRes.migrated, false);
assert.equal(getScheduleBinding("job-legacy")?.projectName, "new-proj");

// 3. Subsequent writes write-through to SQLite immediately
recordSessionDispatch(
  "new-sess-2",
  "research",
  { runtime: "doctor", model: null, slotId: null, fellBack: false, reason: "brain_default" },
  null,
  1700000100000,
);
assert.equal(savedLedger.length, 2);

saveScheduleBinding("job-2", { projectName: "demo", runtime: "doctor" });
assert.ok("job-2" in savedBindings);

console.log("proactive-local-state-migration: ok");
