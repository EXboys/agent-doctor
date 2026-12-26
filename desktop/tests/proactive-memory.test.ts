/**
 * Proactive Layer 4 (Memory log formatting, parsing, dedup, rejection memory) tests.
 *
 * Run from desktop/:
 *   node_modules/.bin/tsx tests/proactive-memory.test.ts
 */

import {
  appendProactiveLog,
  buildDirectDraftMarkdown,
  parseProactiveLog,
  proactiveMemoryPromptSection,
  recentApprovedTitles,
  recentRejectedTitles,
  recentSentHeadlines,
  summarizeRecentChatsForProactive,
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

check("summarizeRecentChatsForProactive extracts bounded recent user/assistant highlights", () => {
  const block = summarizeRecentChatsForProactive([
    {
      title: "周报整理",
      updatedAt: 200,
      messages: [
        { role: "user", content: "以后周报都用中文分点写，不要超过 5 条。" },
        { role: "assistant", content: "好的，已按 5 条中文要点整理好本周进展。" },
      ],
    },
    {
      title: "空对话",
      updatedAt: 300,
      messages: [],
    },
  ]);
  ok(block.includes("最近对话要点"), "includes heading");
  ok(block.includes("周报整理"), "includes session title");
  ok(block.includes("中文分点写"), "includes user preference");
  ok(!block.includes("空对话"), "skips empty sessions");
});

check("summarizeRecentChatsForProactive skips scan chats so the assistant does not quote itself", () => {
  const block = summarizeRecentChatsForProactive([
    {
      title: "今日计划",
      channelKey: "phone:sched-plan",
      updatedAt: 400,
      messages: [
        { role: "user", content: "这是一次无人值守的定时执行：给出今天最值得做的建议" },
        { role: "assistant", content: "昨晚的提交让构建检查失败了。" },
      ],
    },
    {
      title: "周报整理",
      updatedAt: 200,
      messages: [
        { role: "user", content: "以后周报都用中文分点写，不要超过 5 条。" },
        { role: "assistant", content: "好的，已按 5 条中文要点整理好本周进展。" },
      ],
    },
  ]);
  ok(block.includes("周报整理"), "keeps the user's own chat");
  ok(!block.includes("今日计划"), "drops the daily-plan scan chat");
  ok(!block.includes("构建检查失败"), "does not quote the scan reply");
});

check("buildDirectDraftMarkdown initializes and appends cleanly", () => {
  const first = buildDirectDraftMarkdown({
    existingMarkdown: "",
    category: "memory",
    title: "记住周报偏好",
    draftContent: "- 周报默认中文分点，最多 5 条",
    date: "2026-12-14",
  });
  ok(first.startsWith("# 个人偏好与记忆"), "initializes memory heading");
  ok(first.includes("## 2026-12-14 · 记住周报偏好"), "includes dated section");

  const second = buildDirectDraftMarkdown({
    existingMarkdown: first,
    category: "memory",
    title: "补充称呼习惯",
    draftContent: "- 结论放第一行",
    date: "2026-12-14",
  });
  ok(second.includes("记住周报偏好") && second.includes("补充称呼习惯"), "preserves existing content");
});

if (failures > 0) {
  console.error(`\n${failures} failure(s)`);
  process.exit(1);
}
console.log("\nAll proactive-memory checks passed.");
