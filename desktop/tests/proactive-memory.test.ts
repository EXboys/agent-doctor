/**
 * Proactive Layer 4 (Memory log formatting, parsing, dedup, rejection memory) tests.
 *
 * Run from desktop/:
 *   node_modules/.bin/tsx tests/proactive-memory.test.ts
 */

import {
  appendProactiveLog,
  parseProactiveLog,
  proactiveMemoryPromptSection,
  recentApprovedTitles,
  recentRejectedTitles,
  recentSentHeadlines,
} from "../src/chat/proactive/index.ts";

let failures = 0;

function check(name: string, fn: () => void): void {
  try {
    fn();
    console.log(`  ok   ${name}`);
  } catch (error) {
    failures += 1;
    console.log(`  FAIL ${name}\n         ${(error as Error).message}`);
  }
}

function ok(condition: boolean, what: string): void {
  if (!condition) throw new Error(what);
}

check("appendProactiveLog round-trips sent, approved, rejected, and fact entries", () => {
  const md1 = appendProactiveLog("", [
    { date: "2026-12-12", time: "09:00", kind: "sent", taskTitle: "早上简报", summary: "昨晚有 2 个提交" },
    { date: "2026-12-12", time: "09:02", kind: "approved", taskTitle: "今日建议", summary: "整理发布清单" },
    { date: "2026-12-12", time: "09:05", kind: "rejected", taskTitle: "今日建议", summary: "清理旧草稿" },
    { date: "2026-12-12", time: "18:00", kind: "fact", taskTitle: "下班收尾", summary: "发布脚本已通过" },
  ]);
  const parsed = parseProactiveLog(md1);
  ok(parsed.length === 4, `expected 4 entries, got ${parsed.length}`);
  ok(recentSentHeadlines(md1)[0] === "昨晚有 2 个提交", "sent headline extracted");
  ok(recentApprovedTitles(md1)[0] === "整理发布清单", "approved title extracted");
  ok(recentRejectedTitles(md1)[0] === "清理旧草稿", "rejected title extracted");

  const section = proactiveMemoryPromptSection(md1);
  ok(section.includes("昨晚有 2 个提交"), "prompt includes sent");
  ok(section.includes("整理发布清单"), "prompt includes approved positive feedback");
  ok(section.includes("清理旧草稿"), "prompt includes rejected");
});

check("appendProactiveLog bounds total entries to avoid unbounded growth", () => {
  let md = "";
  const batch = Array.from({ length: 80 }, (_, i) => ({
    date: "2026-12-12",
    time: "09:00",
    kind: "sent" as const,
    taskTitle: "检查",
    summary: `条目 ${i + 1}`,
  }));
  md = appendProactiveLog(md, batch);
  const parsed = parseProactiveLog(md);
  ok(parsed.length === 60, `expected 60 entries, got ${parsed.length}`);
  ok(parsed[0]!.summary === "条目 21", `oldest kept should be 21, got ${parsed[0]!.summary}`);
  ok(parsed[59]!.summary === "条目 80", `newest kept should be 80, got ${parsed[59]!.summary}`);
});

if (failures > 0) {
  console.error(`\n${failures} failure(s)`);
  process.exit(1);
}
console.log("\nAll proactive-memory checks passed.");
