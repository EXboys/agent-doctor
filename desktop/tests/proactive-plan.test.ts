/**
 * Proactive Layer 0 (DailyPlan state machine + Feishu reply parser) tests.
 *
 * Run from desktop/:
 *   node_modules/.bin/tsx tests/proactive-plan.test.ts
 */

import {
  applyPlanDecision,
  approvedProposalsToTasks,
  expirePlanIfNeeded,
  formatPlanFallbackText,
  keepValuableProposals,
  parseDailyPlanReply,
  parseFeishuPlanReply,
  plainProposalTitle,
  proposalWorthShowing,
  resolveProposalCategory,
  resolveUserPhoneChat,
  sanitizeWikiTargetPath,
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

const morning = new Date(2026, 11, 12, 9, 0, 0);

function samplePlan() {
  const raw = [
    "下面是今天建议：",
    "```json",
    JSON.stringify({
      proposals: [
        {
          title: "汇总昨晚改动的 5 个文档",
          reason: "昨晚有 5 处更新未整理",
          permission: "readonly",
          prompt: "把昨晚改动的 5 个文档整理成 3 条摘要",
        },
        {
          title: "清理过期临时笔记",
          reason: "有 2 份一周前的草稿",
          permission: "write_with_backup",
          prompt: "清理超过 7 天的临时草稿并说明清理清单",
        },
        {
          title: "屏幕录制权限还没开",
          reason: "开关还没开上，需要你打开后再试",
          permission: "readonly",
          prompt: "打开屏幕录制权限后再试一次",
        },
        {
          title: "第四条会被截断",
          reason: "最多只保留 3 条",
          permission: "readonly",
          prompt: "忽略",
        },
      ],
    }),
    "```",
  ].join("\n");
  const plan = parseDailyPlanReply({
    rawReply: raw,
    planId: "plan-20261212",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "agent-doctor",
    runtime: "claude-code",
    now: morning,
  });
  ok(plan !== null, "parsed plan");
  return plan!;
}

check("parseDailyPlanReply parses fenced JSON and caps proposals to 3", () => {
  const plan = samplePlan();
  ok(plan.status === "pending", "starts pending");
  ok(plan.date === "2026-12-12", `date=${plan.date}`);
  ok(plan.proposals.length === 3, `expected 3 proposals, got ${plan.proposals.length}`);
  ok(plan.proposals[1]!.permission === "write_with_backup", "keeps write_with_backup");
  const fallback = formatPlanFallbackText(plan);
  ok(fallback.includes("[agent-doctor · 工作 Mac] 今日建议"), "includes context");
  ok(fallback.includes("（会改文件，先备份）"), "marks write permission clearly");
  ok(fallback.includes("回数字就会开始"), "tells the phone how to reply");
});

check("resolveUserPhoneChat prefers the everyday phone chat over schedule threads", () => {
  const chat = resolveUserPhoneChat([
    { channelKey: "phone:sched-9", updatedAt: 90 },
    { channelKey: "phone:oc_daily", updatedAt: 40 },
    { channelKey: "phone:oc_newer", updatedAt: 70 },
  ]);
  ok(chat === "oc_newer", `expected oc_newer, got ${chat}`);
  ok(resolveUserPhoneChat([{ channelKey: "phone:sched-1", updatedAt: 1 }]) === "", "schedule-only falls back to shared chat");
});

check("parseDailyPlanReply reads numbered headings when the model skips JSON", () => {
  const plan = parseDailyPlanReply({
    rawReply: [
      "## 收尾报告",
      "### ① 定时播报功能（已验证，可提交）",
      "今早写入的改动检查都通过了。",
      "### ② 屏幕录制权限（卡在你手上）",
      "开关还没开上，需要你打开后再试。",
    ].join("\n"),
    planId: "plan-headings",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "agent-doctor",
    runtime: "claude-code",
    now: morning,
  });
  ok(plan !== null, "heading report becomes a plan");
  ok(plan!.proposals.length === 2, `expected 2 proposals, got ${plan?.proposals.length}`);
  ok(plan!.proposals[0]!.title.includes("定时播报"), "first heading is the title");
  ok(plan!.proposals[0]!.permission === "readonly", "heading proposals stay read-only");
});

check("proposalWorthShowing drops compiler nits, commit hashes, and routine checks", () => {
  ok(
    !proposalWorthShowing({
      title: "昨晚的 c24704a 让 tsc 挂了：send.ts 有 1 个未使用变量错误，下次构建会直接失败",
      reason: "send.ts:272 TS6133",
    }),
    "drops the stale tsc postmortem",
  );
  ok(
    !proposalWorthShowing({
      title: "检查依赖安全告警",
      reason: "本周还未查过",
    }),
    "drops routine checks with no found problem",
  );
  ok(
    proposalWorthShowing({
      title: "屏幕录制权限还没开",
      reason: "开关还没开上，需要你打开后再试",
    }),
    "keeps a decision the user can make",
  );
  ok(
    !proposalWorthShowing({
      title: "[项目]",
      reason: "昨晚的 c24704a 让 tsc 挂了：send.ts 有 1 个未使用变量错误",
    }),
    "drops a card whose title is only the category mark",
  );
  ok(
    !proposalWorthShowing({
      title: "下次构建会直接失败",
      reason: "send.ts 有 1 个未使用变量错误",
      prompt: "修复 send.ts",
    }),
    "drops a suggestion whose reason is a compiler nit",
  );
  ok(plainProposalTitle("[项目] 屏幕录制权限还没开") === "屏幕录制权限还没开", "strips the category mark");
});

check("parseDailyPlanReply ignores today's numbered tsc postmortem", () => {
  const plan = parseDailyPlanReply({
    rawReply: [
      "[desktop] 今日建议（2026-12-26）",
      "1. [项目] 昨晚的 c24704a 让 tsc 挂了：send.ts 有 1 个未使用变量错误，下次构建会直接失败（只看，不改文件） — 刚跑验证发现：昨夜写手提交 c24704a（隐藏回复运行中的 asking 行）删掉了 runtime 的所有使用点却留下声明，desktop 现在只有这 1 个 tsc 错误（send.ts:272 TS6133，真实退出码 2）。",
      "",
      "看完后直接回数字就会开始，例如「1」或「1 2」。今天不做就回「不用了」，也可以先不管。",
    ].join("\n"),
    planId: "plan-stale-tsc",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "desktop",
    runtime: "claude-code",
    now: morning,
  });
  ok(plan === null, "the numbered tsc line does not become a pending card");
});

check("parseDailyPlanReply keeps a numbered decision after stripping the category mark", () => {
  const plan = parseDailyPlanReply({
    rawReply: ["1. [项目] 屏幕录制权限还没开", "开关还没开上，需要你打开后再试。"].join("\n"),
    planId: "plan-readable-heading",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "desktop",
    runtime: "claude-code",
    now: morning,
  });
  ok(plan !== null && plan.proposals.length === 1, "keeps the readable item");
  ok(plan!.proposals[0]!.title === "屏幕录制权限还没开", `title=${plan?.proposals[0]?.title}`);
});

check("keepValuableProposals drops a saved card titled only [项目]", () => {
  const kept = keepValuableProposals({
    planId: "plan-saved-stale",
    date: "2026-12-26",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "desktop",
    status: "pending",
    createdAtMs: morning.getTime(),
    expiresAtMs: morning.getTime() + 86_400_000,
    approvedIds: [],
    rejectedIds: [],
    proposals: [
      {
        proposalId: "p1",
        title: "[项目]",
        reason: "昨晚的 c24704a 让 tsc 挂了：send.ts 有 1 个未使用变量错误，下次构建会直接失败",
        permission: "readonly",
        toTask: {
          title: "[项目]",
          mode: "digest",
          prompt: "请处理：[项目]。昨晚的 c24704a 让 tsc 挂了",
          target: { clientId: "mac-1", projectName: "desktop", runtime: "claude-code" },
          gate: { kind: "none" },
          permission: "readonly",
          notify: { enabled: true, channel: "feishu", respectQuietHours: false },
        },
      },
    ],
  });
  ok(kept === null, "saved stale card is cleared");
});

check("parseDailyPlanReply drops low-value items and returns null when none remain", () => {
  const mixed = parseDailyPlanReply({
    rawReply: JSON.stringify({
      proposals: [
        {
          title: "昨晚的 c24704a 让 tsc 挂了",
          reason: "send.ts unused",
          prompt: "修 tsc",
        },
        {
          title: "这个项目的工具连不上",
          reason: "还没填密钥，现在问什么都接不上",
          prompt: "带我把这个项目的工具接上",
        },
      ],
    }),
    planId: "plan-filter",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "agent-doctor",
    runtime: "claude-code",
    now: morning,
  });
  ok(mixed !== null && mixed.proposals.length === 1, "keeps only the valuable item");
  ok(mixed!.proposals[0]!.title.includes("连不上"), "kept title is the connection problem");

  const empty = parseDailyPlanReply({
    rawReply: JSON.stringify({
      proposals: [
        {
          title: "检查依赖安全告警",
          reason: "本周还未查过",
          prompt: "检查依赖",
        },
      ],
    }),
    planId: "plan-empty-filter",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "agent-doctor",
    runtime: "claude-code",
    now: morning,
  });
  ok(empty === null, "all-low-value reply becomes no plan");
});

check("parseDailyPlanReply returns null on plain prose so caller degrades safely", () => {
  const res = parseDailyPlanReply({
    rawReply: "今天项目很安静，没什么需要特别做的。",
    planId: "plan-empty",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: null,
    runtime: null,
    now: morning,
  });
  ok(res === null, "non-JSON prose returns null");
});

check("Feishu reply parser handles numbers, all, skip, and ignores normal chat", () => {
  const plan = samplePlan();
  const at10 = new Date(2026, 11, 12, 10, 0, 0).getTime();

  const d1 = parseFeishuPlanReply("1 3", plan, at10);
  ok(d1 !== null && d1.approvedIds.join(",") === "p1,p3" && d1.rejectedIds.join(",") === "p2", "1 3");

  const d2 = parseFeishuPlanReply("做 2", plan, at10);
  ok(d2 !== null && d2.approvedIds.join(",") === "p2", "做 2");

  const d3 = parseFeishuPlanReply("1、2", plan, at10);
  ok(d3 !== null && d3.approvedIds.join(",") === "p1,p2", "1、2");

  const all = parseFeishuPlanReply("全做", plan, at10);
  ok(all !== null && all.approvedIds.length === 3 && all.rejectedIds.length === 0, "全做");

  const skip = parseFeishuPlanReply("不用了", plan, at10);
  ok(skip !== null && skip.approvedIds.length === 0 && skip.rejectedIds.length === 3, "不用了");

  const chat = parseFeishuPlanReply("帮我看看昨天的报错日志", plan, at10);
  ok(chat === null, "normal chat is not hijacked");

  const outOfRange = parseFeishuPlanReply("1 5", plan, at10);
  ok(outOfRange === null, "out-of-range index is ignored");
});

check("applyPlanDecision promotes only approved proposals to one-shot TaskSpecs", () => {
  const plan = samplePlan();
  const at10 = new Date(2026, 11, 12, 10, 0, 0).getTime();
  const decision = parseFeishuPlanReply("1,2", plan, at10)!;
  const applied = applyPlanDecision(plan, decision);
  ok(applied.accepted, "first decision accepted");
  ok(applied.plan.status === "decided", "marked decided");

  const second = applyPlanDecision(applied.plan, decision);
  ok(!second.accepted, "duplicate decision is idempotently rejected");

  const tasks = approvedProposalsToTasks(applied.plan, "Asia/Shanghai", "10:00");
  ok(tasks.length === 2, `expected 2 tasks, got ${tasks.length}`);
  ok(tasks[0]!.schedule.kind === "once" && tasks[0]!.sourcePlanId === "plan-20261212", "one-shot task");
  ok(tasks[1]!.permission === "write_with_backup", "preserves proposal permission");
});

check("expired plan never accepts late decisions or auto-executes", () => {
  const plan = samplePlan();
  const nextDay = new Date(2026, 11, 13, 0, 5, 0).getTime();
  const expired = expirePlanIfNeeded(plan, nextDay);
  ok(expired.status === "expired", "expired after midnight");
  ok(parseFeishuPlanReply("1", plan, nextDay) === null, "late Feishu reply ignored");
  ok(approvedProposalsToTasks(expired, "Asia/Shanghai", "00:05").length === 0, "zero tasks");
});

check("parseDailyPlanReply preserves category & safe targetPath for knowledge/memory/skill", () => {
  const raw = [
    "```json",
    JSON.stringify({
      proposals: [
        {
          title: "沉淀本周发布排错要点",
          reason: "你昨晚查了三次打包失败原因，存下来下次直接看",
          category: "knowledge",
          targetPath: "notes/release-tips.md",
          draftContent: "- 记得先升级版本号再推标签",
          prompt: "把打包排错步骤整理进知识库",
          permission: "readonly",
        },
        {
          title: "记住周报偏好",
          reason: "你连续两次要求中文分点输出",
          category: "memory",
          targetPath: "../escape.md",
          draftContent: "- 周报默认中文分点，控制在 5 条以内",
          prompt: "记住周报偏好",
          permission: "readonly",
        },
        {
          title: "把整理周报做成固定技能",
          reason: "这周已经手动让 AI 做过 3 次同类整理",
          category: "skill",
          prompt: "把周报整理流程保存为可复用技能",
          permission: "readonly",
        },
      ],
    }),
    "```",
  ].join("\n");
  const plan = parseDailyPlanReply({
    rawReply: raw,
    planId: "plan-cats",
    clientId: "mac-1",
    computerName: "工作 Mac",
    projectName: "agent-doctor",
    runtime: "doctor",
    now: morning,
  });
  ok(plan !== null && plan.proposals.length === 3, "parsed 3 categorized proposals");
  ok(plan!.proposals[0]!.category === "knowledge", "keeps knowledge category");
  ok(plan!.proposals[0]!.targetPath === "notes/release-tips.md", "keeps safe relative targetPath");
  ok(plan!.proposals[1]!.category === "memory", "keeps memory category");
  ok(plan!.proposals[1]!.targetPath === undefined, "rejects path traversal targetPath");
  ok(plan!.proposals[2]!.category === "skill", "keeps skill category");
  ok(resolveProposalCategory(plan!.proposals[0]!, true).label === "知识库", "zh knowledge label");
  ok(resolveProposalCategory(plan!.proposals[1]!, true).label === "记忆", "zh memory label");
  ok(resolveProposalCategory(plan!.proposals[2]!, false).label === "Skill", "en skill label");
  ok(sanitizeWikiTargetPath("/etc/passwd") === undefined, "rejects absolute path");
  ok(sanitizeWikiTargetPath("preferences.md") === "preferences.md", "accepts simple md path");
});

if (failures > 0) {
  console.error(`\n${failures} failure(s)`);
  process.exit(1);
}
console.log("\nAll proactive-plan checks passed.");
