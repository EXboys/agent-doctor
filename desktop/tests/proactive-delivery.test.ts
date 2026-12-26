/**
 * Proactive Layer 5 (Delivery) & Layer 3 (Permission isolation) tests.
 *
 * Run from desktop/:
 *   node_modules/.bin/tsx tests/proactive-delivery.test.ts
 */

import {
  buildProactivePrompt,
  classifyRunReply,
  decideDelivery,
  effectiveTurnAutoApprove,
  headlineSimilarity,
  isDuplicateHeadline,
  isSilentReply,
  isWithinQuietHours,
  type QuietHoursPref,
  type RunOutcome,
  type TaskSpec,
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

function makeSpec(partial: Partial<TaskSpec> = {}): TaskSpec {
  return {
    id: "sched-1",
    title: "早上简报",
    mode: "watch",
    prompt: "检查项目变化",
    schedule: { kind: "recurring", freq: "daily", hhmm: "09:00", weekdays: "1,2,3,4,5", tz: "Asia/Shanghai" },
    target: { clientId: "mac-1", projectName: "agent-doctor", runtime: null },
    gate: { kind: "workspace_mtime" },
    permission: "readonly",
    notify: { enabled: true, channel: "feishu", respectQuietHours: true },
    ...partial,
  };
}

function makeOutcome(partial: Partial<RunOutcome> = {}): RunOutcome {
  return {
    taskId: "sched-1",
    jobId: "job-1",
    status: "alert",
    headline: "新增了 3 个提交，需要看一眼",
    detailMarkdown: "新增了 3 个提交，需要看一眼\n\n- commit a",
    ...partial,
  };
}

const quietNight: QuietHoursPref = { enabled: true, startHhmm: "22:00", endHhmm: "08:00" };

check("isSilentReply recognizes bare, lowercase, quoted, and punctuated NO_REPLY", () => {
  ok(isSilentReply("NO_REPLY"), "bare");
  ok(isSilentReply("  no_reply. "), "lowercase with dot");
  ok(isSilentReply("`NO_REPLY`"), "backticks");
  ok(isSilentReply("「NO_REPLY」"), "cjk quotes");
  ok(!isSilentReply("NO_REPLY 后面还有说明"), "trailing prose is not silent");
  ok(!isSilentReply("今天有 2 个更新"), "normal reply");
});

check("classifyRunReply maps watch mode to alert and NO_REPLY to no_change", () => {
  const quiet = classifyRunReply("watch", "NO_REPLY");
  ok(quiet.status === "no_change", `expected no_change, got ${quiet.status}`);

  const alert = classifyRunReply("watch", "## **构建失败**\n详细日志...");
  ok(alert.status === "alert", `expected alert, got ${alert.status}`);
  ok(alert.headline === "构建失败", `headline=${alert.headline}`);

  const digest = classifyRunReply("digest", "- 昨晚有 1 条更新\n- 其余正常");
  ok(digest.status === "digest", `expected digest, got ${digest.status}`);
  ok(digest.headline === "昨晚有 1 条更新", `headline=${digest.headline}`);
});

check("decideDelivery suppresses no_change, disabled notify, and duplicates", () => {
  const noon = new Date(2026, 11, 12, 12, 0, 0);

  const d1 = decideDelivery({
    spec: makeSpec(),
    outcome: makeOutcome({ status: "no_change", headline: "" }),
    channelKey: "phone:sched-1",
    computerName: "工作 Mac",
    quietHours: quietNight,
    recentHeadlines: [],
    now: noon,
  });
  ok(d1.action === "suppress" && d1.reason === "no_change", "no_change suppressed");

  const d2 = decideDelivery({
    spec: makeSpec({ notify: { enabled: false, channel: "feishu", respectQuietHours: true } }),
    outcome: makeOutcome(),
    channelKey: "phone:sched-1",
    computerName: "工作 Mac",
    quietHours: quietNight,
    recentHeadlines: [],
    now: noon,
  });
  ok(d2.action === "suppress" && d2.reason === "notify_off", "notify_off suppressed");

  const d3 = decideDelivery({
    spec: makeSpec(),
    outcome: makeOutcome({ headline: "新增了 3 个提交，需要看一眼" }),
    channelKey: "phone:sched-1",
    computerName: "工作 Mac",
    quietHours: quietNight,
    recentHeadlines: ["新增了3个提交需要看一眼！"],
    now: noon,
  });
  ok(d3.action === "suppress" && d3.reason === "duplicate", "duplicate suppressed");

  // Near-duplicate rephrasing is also suppressed via bigram similarity.
  ok(
    headlineSimilarity("发现 2 个未提交的文件改动，建议检查", "检测到 2 个未提交的文件改动，建议先检查") >= 0.72,
    "near-duplicate similarity >= 0.72",
  );
  ok(
    isDuplicateHeadline("发现 2 个未提交的文件改动，建议检查", ["检测到 2 个未提交的文件改动，建议先检查"]),
    "near-duplicate detected",
  );
  ok(
    !isDuplicateHeadline("依赖版本已过期，需要升级", ["检测到 2 个未提交的文件改动，建议先检查"]),
    "unrelated headline not suppressed",
  );
  // Short headlines require exact match to avoid false positives.
  ok(!isDuplicateHeadline("构建失败", ["测试失败"]), "short different headlines not suppressed");
});

check("decideDelivery formats project + computer prefix during daytime", () => {
  const noon = new Date(2026, 11, 12, 12, 0, 0);
  const res = decideDelivery({
    spec: makeSpec(),
    outcome: makeOutcome(),
    channelKey: "phone:sched-1",
    computerName: "工作 Mac",
    quietHours: quietNight,
    recentHeadlines: [],
    now: noon,
  });
  ok(res.action === "send_text", `expected send_text, got ${res.action}`);
  if (res.action === "send_text") {
    ok(res.text === "[agent-doctor · 工作 Mac] 新增了 3 个提交，需要看一眼", `text=${res.text}`);
    ok(res.channelKey === "phone:sched-1", "keeps original channelKey");
  }
});

check("quiet hours wraps overnight and queues until 08:00 next morning", () => {
  const late = new Date(2026, 11, 12, 23, 30, 0);
  const early = new Date(2026, 11, 13, 6, 15, 0);
  const day = new Date(2026, 11, 13, 9, 0, 0);
  ok(isWithinQuietHours(quietNight, late), "23:30 is quiet");
  ok(isWithinQuietHours(quietNight, early), "06:15 is quiet");
  ok(!isWithinQuietHours(quietNight, day), "09:00 is awake");

  const queued = decideDelivery({
    spec: makeSpec(),
    outcome: makeOutcome(),
    channelKey: "phone:sched-1",
    computerName: "工作 Mac",
    quietHours: quietNight,
    recentHeadlines: [],
    now: late,
  });
  ok(queued.action === "queue_quiet", `expected queue_quiet, got ${queued.action}`);
  if (queued.action === "queue_quiet") {
    const deliverAt = new Date(queued.deliverAtMs);
    ok(deliverAt.getDate() === 13 && deliverAt.getHours() === 8 && deliverAt.getMinutes() === 0, "next 08:00");
  }
});

check("unattended proactive runs never inherit interactive session autoApprove", () => {
  ok(
    effectiveTurnAutoApprove({ isProactiveRun: false, sessionAutoApprove: true }) === true,
    "interactive chat keeps autoApprove",
  );
  ok(
    effectiveTurnAutoApprove({
      isProactiveRun: true,
      sessionAutoApprove: true,
      taskPermission: "readonly",
    }) === false,
    "readonly proactive task blocks autoApprove",
  );
  ok(
    effectiveTurnAutoApprove({
      isProactiveRun: true,
      sessionAutoApprove: true,
      taskPermission: "write_with_backup",
      backupCreated: false,
    }) === false,
    "write_with_backup requires backupCreated=true",
  );
  ok(
    effectiveTurnAutoApprove({
      isProactiveRun: true,
      sessionAutoApprove: false,
      taskPermission: "write_with_backup",
      backupCreated: true,
    }) === true,
    "write_with_backup allowed once backup exists",
  );
});

check("buildProactivePrompt keeps daily plans quiet unless a decision is worth making", () => {
  const prompt = buildProactivePrompt({
    spec: makeSpec({
      mode: "plan",
      permission: "readonly",
      prompt: "只有值得决定的事才提出来，等我确认后再执行。没有值得做的，就保持安静。",
    }),
  });
  ok(prompt.includes("默认保持安静"), "defaults to silence");
  ok(prompt.includes("NO_REPLY"), "has NO_REPLY token");
  ok(!prompt.includes("给出今天最值得做的 1 到 3 条建议"), "does not demand a daily quota");
});

check("buildProactivePrompt rewrites a saved daily-plan quota into the silence gate", () => {
  const prompt = buildProactivePrompt({
    spec: makeSpec({
      mode: "plan",
      permission: "readonly",
      prompt: "结合当前项目变化和最近记录，给出今天最值得做的 1 到 3 条建议，等我确认后再执行。没有值得做的，就保持安静。",
    }),
  });
  ok(prompt.includes("默认保持安静"), "keeps silence gate");
  ok(!prompt.includes("1 到 3 条建议"), "drops the old daily quota from task content");
  ok(prompt.includes("只有今天不处理会拖住用户"), "uses the rewritten task content");
});

check("buildProactivePrompt injects NO_REPLY contract and readonly guardrail", () => {
  const prompt = buildProactivePrompt({
    spec: makeSpec({ mode: "watch", permission: "readonly" }),
    signal: { changed: true, fingerprint: "abc", deltaSummary: "2 个文件有更新" },
    memorySection: "最近已经告诉过用户的内容：\n- 昨天正常",
  });
  ok(prompt.includes("NO_REPLY"), "has NO_REPLY token");
  ok(prompt.includes("只读"), "has readonly guardrail");
  ok(prompt.includes("2 个文件有更新"), "has gate delta");
  ok(prompt.includes("昨天正常"), "has memory section");
});

if (failures > 0) {
  console.error(`\n${failures} failure(s)`);
  process.exit(1);
}
console.log("\nAll proactive-delivery checks passed.");
