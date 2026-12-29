/**
 * Smoke test 4: Assistant task board proposal lifecycle & clean card summaries.
 */

import assert from "node:assert/strict";
import {
  applyPlanDecision,
  approvedProposalsToTasks,
  createDailyPlan,
  keepValuableProposals,
} from "../src/chat/proactive/plan";
import {
  summarizeAssistantReply,
  summarizeSchedulePrompt,
} from "../src/chat/schedule/flow";

const now = new Date("2026-12-29T09:00:00+08:00");

// 1. Create a daily plan and filter out empty/low-value items
const plan = createDailyPlan({
  planId: "plan-smoke-1",
  clientId: "pc-local",
  computerName: "MacBook",
  projectName: "agent-doctor",
  proposals: [
    {
      proposalId: "p-1",
      title: "修复打包脚本里的路径检查",
      reason: "最近一次构建出现告警",
      risk: "write_project",
      category: "project",
      toTask: {
        title: "修复打包脚本里的路径检查",
        prompt: "检查 scripts/release.sh 里的路径检查并补一个单元测试",
      },
    },
    {
      proposalId: "p-2",
      title: "整理本周会议纪要到知识库",
      reason: "有 2 条新记录尚未归档",
      risk: "readonly",
      category: "knowledge",
      toTask: {
        title: "整理本周会议纪要到知识库",
        prompt: "将本周记录整理成一页知识库摘要",
      },
    },
  ],
  now,
});

const kept = keepValuableProposals(plan);
assert.ok(kept);
assert.equal(kept.proposals.length, 2);

// 2. Approve one proposal, reject the other -> only approved turns into runnable tasks
const res = applyPlanDecision(kept, {
  planId: kept.planId,
  approvedIds: ["p-1"],
  rejectedIds: ["p-2"],
  decidedAtMs: now.getTime() + 1000,
});
assert.equal(res.accepted, true);
assert.equal(res.plan.status, "decided");
const tasks = approvedProposalsToTasks(res.plan, "Asia/Shanghai", "09:05");
assert.equal(tasks.length, 1);
assert.equal(tasks[0].id, "plan-smoke-1:p-1");

// 3. Board card summaries strip markdown noise into crisp 1-line text
const summary = summarizeAssistantReply([
  {
    id: "m-1",
    role: "assistant",
    content: "## 完成结果\n- 已修复 `scripts/release.sh` 的路径校验\n- 全部测试通过",
    at: Date.now(),
  },
]);
assert.ok(summary.includes("完成结果"));
assert.ok(!summary.includes("##") && !summary.includes("`"), "markdown noise must be stripped");

const promptPreview = summarizeSchedulePrompt("   请帮我检查\n\n构建状态并汇报   ");
assert.equal(promptPreview, "请帮我检查 构建状态并汇报");

console.log("smoke-schedule-board: ok");
