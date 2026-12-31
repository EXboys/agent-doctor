import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  buildDockAgents,
  computeDockWindowHeight,
  visibleDockAgents,
} from "../src/dock/state";
import type { DoctorReport, TaskRun } from "../src/types";

const sampleCatalog = [
  { id: "claude-code", label: "Claude Code", ask: true },
  { id: "codex", label: "Codex", ask: true },
  { id: "hermes", label: "Hermes", ask: true },
  { id: "pi", label: "Pi", ask: true },
];

const sampleReport: DoctorReport = {
  runtimes: [
    {
      id: "claude-code",
      display_name: "Claude Code",
      installed: true,
      profile: { gateway_url: "https://example.com", key_source: "env" },
    },
    {
      id: "codex",
      display_name: "Codex",
      installed: true,
      incomplete_install: true,
    },
    {
      id: "pi",
      display_name: "Pi",
      installed: true,
    },
  ],
} as unknown as DoctorReport;

describe("dock state", () => {
  it("reflects real context usage 1-to-1 and shows 0% for empty sessions", () => {
    const items = buildDockAgents({
      report: sampleReport,
      catalog: sampleCatalog,
      runs: [],
      contextByRuntime: { "claude-code": 42, codex: 80, pi: 0 },
      zh: true,
    });
    const pi = items.find((i) => i.id === "pi");
    assert.ok(pi);
    assert.equal(pi.contextPct, 0);
    assert.equal(pi.progress, 0);
    assert.equal(pi.status, "idle");

    const claude = items.find((i) => i.id === "claude-code");
    assert.ok(claude);
    assert.equal(claude.contextPct, 42);
    assert.equal(claude.progress, 0.42);
    assert.equal(claude.status, "ready");

    const codex = items.find((i) => i.id === "codex");
    assert.ok(codex);
    assert.equal(codex.status, "warning");
    assert.equal(codex.progress, 0.8);
  });

  it("elevates waiting_approval over running and marks >=90% context as danger", () => {
    const runs = [
      { runtime: "claude-code", status: "waiting_approval" },
      { runtime: "codex", status: "running" },
    ] as unknown as TaskRun[];
    const items = buildDockAgents({
      report: sampleReport,
      catalog: sampleCatalog,
      runs,
      contextByRuntime: { pi: 94 },
      zh: true,
    });
    assert.equal(items[0].id, "claude-code");
    assert.equal(items[0].status, "waiting");
    assert.equal(items.find((i) => i.id === "codex")?.status, "running");
    assert.equal(items.find((i) => i.id === "pi")?.status, "danger");
  });

  it("clamps dock window height to safe bounds", () => {
    assert.equal(computeDockWindowHeight(7, true), 298);
    assert.ok(computeDockWindowHeight(1, false) >= 96);
    assert.ok(computeDockWindowHeight(7, false) <= 560);
  });

  it("collapses to at most three top agents and restores the full list", () => {
    const runs = [{ runtime: "codex", status: "running" }] as unknown as TaskRun[];
    const items = buildDockAgents({
      report: sampleReport,
      catalog: sampleCatalog,
      runs,
      zh: true,
    });
    const folded = visibleDockAgents(items, true);
    assert.equal(folded.length, 3);
    assert.equal(folded[0].id, "codex");
    assert.equal(visibleDockAgents(items, false).length, items.length);
  });

  it("orders active agents first, then most recently used, then default fallback", () => {
    const report = {
      runtimes: [
        { id: "claude-code", display_name: "Claude Code", installed: true },
        { id: "codex", display_name: "Codex", installed: true },
        { id: "cursor", display_name: "Cursor", installed: true },
        { id: "pi", display_name: "Pi", installed: true },
      ],
    } as DoctorReport;

    const items = buildDockAgents({
      report,
      catalog: [],
      runs: [
        {
          id: "r1",
          runtime: "codex",
          status: "running",
        } as TaskRun,
      ],
      lastUsedByRuntime: {
        pi: 3000,
        cursor: 2000,
        "claude-code": 1000,
      },
      zh: true,
    });

    assert.deepEqual(
      items.map((i) => i.id),
      ["codex", "pi", "cursor", "claude-code", "doctor"],
    );

    const idleItems = buildDockAgents({
      report,
      catalog: [],
      runs: [],
      lastUsedByRuntime: {
        pi: 3000,
        cursor: 2000,
      },
      zh: true,
    });

    assert.deepEqual(
      idleItems.map((i) => i.id),
      ["pi", "cursor", "claude-code", "codex", "doctor"],
    );
    assert.deepEqual(
      visibleDockAgents(idleItems, true).map((i) => i.id),
      ["pi", "cursor", "claude-code"],
    );
  });
});
