
import assert from "node:assert/strict";
import { createTaskRunStore, isTaskRunActive, summarizeHomeTasks } from "../src/task-runs-client";
import { mergeTaskRunsIntoIslandRows } from "../src/island/task-runs-adapter";
import { buildResumePrompt } from "../src/task-resume";
import type { TaskRun } from "../src/types";

function makeRun(overrides: Partial<TaskRun> & { id: string }): TaskRun {
  return {
    backend_session_id: null,
    owner: "ask",
    kind: "chat",
    runtime: "claude-code",
    cwd: "/tmp/demo",
    workspace_name: "demo",
    source: "chat",
    status: "running",
    phase: "thinking",
    detail: "",
    plan: [],
    steps: [],
    artifacts: [],
    pending: [],
    summary: "",
    started_at_ms: 1000,
    updated_at_ms: 1000,
    finished_at_ms: null,
    ...overrides,
  };
}

// interrupted is not active, and survives the version-guarded projection.
{
  const interrupted = makeRun({ id: "i1", status: "interrupted", phase: "interrupted" });
  assert.equal(isTaskRunActive(interrupted), false);
  const store = createTaskRunStore();
  assert.equal(store.apply({ version: 1, runs: [interrupted] }), true);
  assert.equal(store.activeRuns().length, 0);
  assert.equal(store.runById("i1")?.status, "interrupted");
}

// Home summary keeps interrupted tasks visible and separate from recent ones.
{
  const summary = summarizeHomeTasks([
    makeRun({ id: "i1", status: "interrupted" }),
    makeRun({ id: "d1", status: "succeeded" }),
  ]);
  assert.equal(summary.visible, true);
  assert.equal(summary.interrupted.length, 1);
  assert.equal(summary.recent.length, 1);
  assert.deepEqual(summary.rows.map((r) => r.id), ["i1", "d1"]);

  const many = Array.from({ length: 10 }, (_, i) => makeRun({ id: "d" + i, status: "succeeded" }));
  const withOld = summarizeHomeTasks([...many, makeRun({ id: "i2", status: "interrupted" })]);
  assert.ok(withOld.rows.some((r) => r.id === "i2"));

  assert.equal(summarizeHomeTasks([]).visible, false);
}

// Island does not show an interrupted task as working or needing approval.
{
  const rows = mergeTaskRunsIntoIslandRows([], [makeRun({ id: "i1", status: "interrupted" })]);
  assert.equal(rows.length, 0);
  const base = mergeTaskRunsIntoIslandRows(
    [{
      id: "i1", agent: "Claude Code", badge: "Claude", runtime: "claude-code", preview: "p",
      sent: "", spoken: "", at: 1, current: false, needsYou: true, working: true,
    }],
    [makeRun({ id: "i1", status: "interrupted" })],
  );
  assert.equal(base[0].working, false);
  assert.equal(base[0].needsYou, false);
}

// Resume prompt: restart notice, original task, plan, recent steps, changed files.
{
  const run = makeRun({
    id: "i1",
    status: "interrupted",
    prompt_preview: "修复登录页样式",
    plan: [
      { text: "检查样式", state: "done" },
      { text: "修改 CSS", state: "doing" },
    ],
    steps: Array.from({ length: 8 }, (_, i) => ({
      id: "s" + i,
      kind: "edit",
      status: "done",
      path: "src/f" + i + ".css",
    })),
    artifacts: [{ path: "src/login.css", additions: 3, deletions: 1 }],
  });
  const zh = buildResumePrompt(run, "zh");
  assert.ok(zh.includes("上次执行因应用重启中断"));
  assert.ok(zh.includes("不要重复已经完成的不可逆操作"));
  assert.ok(zh.includes("原任务：修复登录页样式"));
  assert.ok(zh.includes("[x] 检查样式"));
  assert.ok(zh.includes("[~] 修改 CSS"));
  assert.ok(!zh.includes("src/f0.css"));
  assert.ok(!zh.includes("src/f1.css"));
  assert.ok(zh.includes("src/f7.css"));
  assert.ok(zh.includes("src/login.css (+3/-1)"));

  const en = buildResumePrompt(makeRun({ id: "i2", status: "interrupted" }), "en");
  assert.ok(en.includes("interrupted because the app restarted"));
  assert.ok(!en.includes("Original task"));
}

console.log("task-run-resume tests passed");

// Resume prompt uses structured working memory when the interrupted run has it.
{
  const run = makeRun({
    id: "i3",
    status: "interrupted",
    prompt_preview: "导出报表",
    working_memory: {
      goal: "把报表导出到 /tmp/r.csv，不要删除原始文件",
      constraints: ["不要删除原始文件"],
      verified: ["write_file /tmp/r.csv"],
      artifacts: ["/tmp/r.csv"],
      last_blocker: "bash zip: not verified",
      step_count: 4,
    },
  });
  const zh = buildResumePrompt(run, "zh");
  assert.ok(zh.includes("原任务：把报表导出到 /tmp/r.csv，不要删除原始文件"));
  assert.ok(zh.includes("必须遵守的约束："));
  assert.ok(zh.includes("- 不要删除原始文件"));
  assert.ok(zh.includes("重启前已核验完成的进度："));
  assert.ok(zh.includes("- write_file /tmp/r.csv"));
  assert.ok(zh.includes("最近的阻碍：bash zip: not verified"));
  const en = buildResumePrompt(run, "en");
  assert.ok(en.includes("Original task: 把报表导出到 /tmp/r.csv"));
  assert.ok(en.includes("Constraints to keep:"));
  assert.ok(en.includes("Last blocker: bash zip: not verified"));
}

// Without working memory (or with an empty sheet) the resume prompt falls back to promptPreview.
{
  const plain = buildResumePrompt(makeRun({ id: "i4", status: "interrupted", prompt_preview: "修复登录页样式" }), "zh");
  assert.ok(plain.includes("原任务：修复登录页样式"));
  assert.ok(!plain.includes("必须遵守的约束"));
  const empty = buildResumePrompt(
    makeRun({ id: "i5", status: "interrupted", prompt_preview: "修复登录页样式", working_memory: { goal: "" } }),
    "zh",
  );
  assert.ok(empty.includes("原任务：修复登录页样式"));
}
