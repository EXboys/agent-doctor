/**
 * Proactive end-to-end orchestrator tests (Layers 0 -> 5 wired together).
 *
 * Run from desktop/:
 *   node_modules/.bin/tsx tests/proactive-orchestrator.test.ts
 */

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
  value: { language: "zh-CN" },
});

const {
  finalizeProactiveTurn,
  inferTaskSpecFromScheduleJob,
  isScheduleChannel,
  prepareProactiveTurn,
  tryInterceptFeishuPlanReply,
} = await import("../src/chat/proactive/orchestrator.ts");
const { getPendingPlan } = await import("../src/chat/proactive/plan-store.ts");

let failures = 0;

async function check(name: string, fn: () => Promise<void> | void): Promise<void> {
  try {
    await fn();
    console.log(`  ok   ${name}`);
  } catch (error) {
    failures += 1;
    console.log(`  FAIL ${name}\n         ${(error as Error).message}`);
  }
}

function ok(condition: boolean, what: string): void {
  if (!condition) throw new Error(what);
}

await check("isScheduleChannel and inferTaskSpecFromScheduleJob classify plan, watch, and digest safely", () => {
  ok(isScheduleChannel("phone:sched-123"), "phone:sched-*");
  ok(isScheduleChannel("sched-abc"), "sched-*");
  ok(!isScheduleChannel("phone:oc_normal_chat"), "normal chat is not schedule");

  const planSpec = inferTaskSpecFromScheduleJob({
    chat: "phone:sched-1",
    prompt: "给出今天最值得做的 1 到 3 条建议，等我确认后再执行。",
    projectName: "demo",
    runtime: "claude-code",
  });
  ok(planSpec.mode === "plan", `mode=${planSpec.mode}`);
  ok(planSpec.permission === "readonly", "defaults readonly");

  const watchSpec = inferTaskSpecFromScheduleJob({
    chat: "phone:sched-2",
    prompt: "看构建有没有变化。有变化才告诉我；没有变化就不要发消息。",
    projectName: "demo",
    runtime: "openclaw",
  });
  ok(watchSpec.mode === "watch", `mode=${watchSpec.mode}`);
  ok(watchSpec.gate.kind === "workspace_mtime", "watch enables local mtime gate");
  ok(watchSpec.permission === "readonly", "watch defaults readonly");
});

await check("prepareProactiveTurn short-circuits when local gate reports unchanged", async () => {
  const spec = inferTaskSpecFromScheduleJob({
    chat: "phone:sched-watch",
    prompt: "有变化才告诉我",
    projectName: "demo",
    runtime: "codex",
  });
  let logRead = false;
  const res = await prepareProactiveTurn(
    { spec, projectPath: "/tmp/demo" },
    {
      gateCheck: async () => ({
        changed: false,
        fingerprint: "fp-same",
        reason: "unchanged",
        deltaSummary: "",
      }),
      readLog: async () => {
        logRead = true;
        return "";
      },
    },
  );
  ok(res.skip === true && res.reason === "unchanged", "short-circuited");
  ok(!logRead, "does not read memory log when gate skips");
});

await check("finalizeProactiveTurn suppresses NO_REPLY and commits real alerts to memory", async () => {
  const spec = inferTaskSpecFromScheduleJob({
    chat: "phone:sched-watch",
    prompt: "有变化才告诉我",
    projectName: "demo",
    runtime: "doctor",
  });

  let committed = 0;
  const quiet = await finalizeProactiveTurn(
    {
      spec,
      jobId: "j-quiet",
      channelKey: "phone:sched-watch",
      computerName: "Mac",
      projectPath: "/tmp/demo",
      rawReply: "NO_REPLY",
      recentHeadlines: [],
    },
    {
      commitOutcome: async () => {
        committed += 1;
        return true;
      },
    },
  );
  ok(quiet.decision.action === "suppress" && quiet.channelText === null, "NO_REPLY suppressed");
  ok(committed === 0, "NO_REPLY does not write proactive-log");

  const alert = await finalizeProactiveTurn(
    {
      spec,
      jobId: "j-alert",
      channelKey: "phone:sched-watch",
      computerName: "Mac",
      projectPath: "/tmp/demo",
      rawReply: "发现 2 个新错误\n详细日志...",
      recentHeadlines: [],
    },
    {
      commitOutcome: async () => {
        committed += 1;
        return true;
      },
    },
  );
  ok(alert.decision.action === "send_text", "real alert sent");
  ok(alert.channelText === "[demo · Mac] 发现 2 个新错误", `channelText=${alert.channelText}`);
  ok(committed === 1, "real alert committed to memory");
});

await check("DailyPlan round-trip: generate -> store -> Feishu reply '1' -> record rejected & approve task", async () => {
  storage.clear();
  const morning = new Date(2026, 11, 12, 9, 0, 0);
  const spec = inferTaskSpecFromScheduleJob({
    chat: "phone:sched-plan",
    prompt: "给出今天最值得做的 1 到 3 条建议，等我确认后再执行。",
    projectName: "demo",
    runtime: "claude-code",
  });

  const planJson = JSON.stringify({
    proposals: [
      { title: "整理发布清单", reason: "昨晚有 3 个提交", permission: "readonly", prompt: "整理昨晚 3 个提交的发布清单" },
      { title: "清理临时草稿", reason: "有旧草稿", permission: "write_with_backup", prompt: "清理超过 7 天的草稿" },
    ],
  });

  const finalized = await finalizeProactiveTurn({
    spec,
    jobId: "j-plan",
    channelKey: "phone:sched-plan",
    computerName: "Mac",
    projectPath: "/tmp/demo",
    rawReply: "```json\n" + planJson + "\n```",
    recentHeadlines: [],
    now: morning,
  });
  ok(finalized.decision.action === "send_plan_card", "plan card emitted");
  ok(finalized.channelText?.includes("1. 整理发布清单") === true, "fallback text lists item 1");
  ok(getPendingPlan("phone:sched-plan", morning.getTime()) !== null, "saved in pending store");

  // Normal chat is NOT intercepted.
  const normal = await tryInterceptFeishuPlanReply({
    channelKey: "phone:sched-plan",
    text: "帮我解释一下这个报错",
    projectPath: "/tmp/demo",
    now: new Date(2026, 11, 12, 9, 10, 0),
  });
  ok(normal === null, "normal chat passes through");

  // Explicit Feishu reply "1" approves proposal 1 and records proposal 2 as rejected.
  let rejectedRecorded = 0;
  const decided = await tryInterceptFeishuPlanReply(
    {
      channelKey: "phone:sched-plan",
      text: "1",
      projectPath: "/tmp/demo",
      now: new Date(2026, 11, 12, 9, 15, 0),
    },
    {
      commitRejected: async (args) => {
        rejectedRecorded = args.plan.rejectedIds.length;
        return true;
      },
    },
  );
  ok(decided !== null, "reply '1' intercepted");
  ok(decided!.approvedTasks.length === 1 && decided!.approvedTasks[0]!.title === "整理发布清单", "task 1 approved");
  ok(rejectedRecorded === 1, "rejected item 2 recorded to memory");
  ok(getPendingPlan("phone:sched-plan", new Date(2026, 11, 12, 9, 16, 0).getTime()) === null, "cleared after decision");
});

if (failures > 0) {
  console.error(`\n${failures} failure(s)`);
  process.exit(1);
}
console.log("\nAll proactive-orchestrator checks passed.");
