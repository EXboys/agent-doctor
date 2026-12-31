import assert from "node:assert/strict";
import type { AgentMemoryCompareReport, MemoryCompareEntry } from "../src/ipc";
import {
  buildSyncRequest,
  defaultSourceRuntimeForEntry,
  defaultTargetRuntimesForSelection,
  filterMemoryEntries,
  formatActionLabel,
  formatStatusLabel,
} from "../src/chat/knowledge-memory-sync-model";

function test(name: string, fn: () => void): void {
  fn();
  console.log("ok - " + name);
}

const sampleEntries: MemoryCompareEntry[] = [
  {
    id: "h:style",
    heading: "Style",
    status: "diverged",
    presentIn: ["claude-code", "codex"],
    missingIn: ["deepseek-harness"],
    occurrences: [
      {
        runtime: "claude-code",
        runtimeLabel: "Claude Code",
        sourceLabel: "CLAUDE.md",
        sourcePath: "/proj/CLAUDE.md",
        heading: "Style",
        rawText: "## Style\nUse 2 spaces.",
        normalizedBody: "## Style\nUse 2 spaces.",
      },
      {
        runtime: "codex",
        runtimeLabel: "Codex",
        sourceLabel: "Codex memories/MEMORY.md",
        sourcePath: "/codex/memories/MEMORY.md",
        heading: "Style",
        rawText: "## Style\nUse 4 spaces.",
        normalizedBody: "## Style\nUse 4 spaces.",
      },
    ],
  },
  {
    id: "h:testing",
    heading: "Testing",
    status: "unique",
    presentIn: ["claude-code"],
    missingIn: ["codex", "deepseek-harness"],
    occurrences: [
      {
        runtime: "claude-code",
        runtimeLabel: "Claude Code",
        sourceLabel: "Claude memory/MEMORY.md",
        sourcePath: "/claude/MEMORY.md",
        heading: "Testing",
        rawText: "## Testing\nAlways run cargo test.",
        normalizedBody: "## Testing\nAlways run cargo test.",
      },
    ],
  },
  {
    id: "h:build",
    heading: "Build",
    status: "shared",
    presentIn: ["claude-code", "codex"],
    missingIn: ["deepseek-harness"],
    occurrences: [
      {
        runtime: "claude-code",
        runtimeLabel: "Claude Code",
        sourceLabel: "CLAUDE.md",
        sourcePath: "/proj/CLAUDE.md",
        heading: "Build",
        rawText: "## Build\nRun check.sh.",
        normalizedBody: "## Build\nRun check.sh.",
      },
    ],
  },
];

const sampleReport: AgentMemoryCompareReport = {
  workspaceName: "demo",
  workspacePath: "/proj",
  runtimes: [
    {
      runtime: "claude-code",
      label: "Claude Code",
      targetPath: "/claude/MEMORY.md",
      fileExists: true,
      entryCount: 3,
      available: true,
    },
    {
      runtime: "codex",
      label: "Codex",
      targetPath: "/codex/memories/MEMORY.md",
      fileExists: true,
      entryCount: 2,
      available: true,
    },
    {
      runtime: "hermes",
      label: "Hermes",
      targetPath: "",
      fileExists: false,
      entryCount: 0,
      available: false,
      unavailableReason: "no profile",
    },
    {
      runtime: "deepseek-harness",
      label: "DeepSeek Harness",
      targetPath: "/dsh/MEMORY.md",
      fileExists: false,
      entryCount: 0,
      available: true,
    },
  ],
  entries: sampleEntries,
  summary: { total: 3, shared: 1, unique: 1, diverged: 1 },
};

test("filters memory entries by status and query", () => {
  assert.equal(filterMemoryEntries(sampleEntries, "all").length, 3);
  assert.equal(filterMemoryEntries(sampleEntries, "diverged").length, 1);
  assert.equal(filterMemoryEntries(sampleEntries, "unique")[0]?.id, "h:testing");
  assert.equal(filterMemoryEntries(sampleEntries, "all", "cargo").length, 1);
});

test("picks preferred or first source runtime for an entry", () => {
  assert.equal(defaultSourceRuntimeForEntry(sampleEntries[0], "codex"), "codex");
  assert.equal(defaultSourceRuntimeForEntry(sampleEntries[0], "hermes"), "claude-code");
});

test("suggests available target runtimes excluding source and unavailable runtimes", () => {
  const uniqueTargets = defaultTargetRuntimesForSelection(sampleReport, [
    { entryId: "h:testing", sourceRuntime: "claude-code" },
  ]);
  assert.deepEqual(uniqueTargets.sort(), ["codex", "deepseek-harness"]);

  const divergedTargets = defaultTargetRuntimesForSelection(sampleReport, [
    { entryId: "h:style", sourceRuntime: "codex" },
  ]);
  assert.deepEqual(divergedTargets.sort(), ["claude-code", "deepseek-harness"]);
});

test("builds deduplicated sync request and rejects empty selections", () => {
  assert.equal(buildSyncRequest("demo", [], ["codex"]), null);
  assert.equal(
    buildSyncRequest("demo", [{ entryId: "h:testing", sourceRuntime: "claude-code" }], []),
    null,
  );
  const req = buildSyncRequest(
    " demo ",
    [{ entryId: "h:testing", sourceRuntime: "claude-code" }],
    ["codex", "codex", "deepseek-harness"],
  );
  assert.deepEqual(req, {
    workspaceName: "demo",
    items: [{ entryId: "h:testing", sourceRuntime: "claude-code" }],
    targetRuntimes: ["codex", "deepseek-harness"],
  });
});

test("formats localized status and action labels", () => {
  assert.equal(formatStatusLabel("diverged", true), "有差异");
  assert.equal(formatStatusLabel("unique", false), "Unique");
  assert.equal(formatActionLabel("alreadySynced", true), "已一致，无需写入");
  assert.equal(formatActionLabel("create", false), "Create file");
});
