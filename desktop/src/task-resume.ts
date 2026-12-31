import type { TaskRun } from "./types";

/** Shape of the built-in agent's structured task working memory. */
interface TaskWorkingMemory {
  goal?: string;
  constraints?: string[];
  verified?: string[];
  artifacts?: string[];
  last_blocker?: string | null;
  step_count?: number;
}

const MAX_STEPS = 6;
const MAX_ARTIFACTS = 8;
const MAX_PLAN = 8;
const MAX_LINE = 120;

function clip(text: string, max = MAX_LINE): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > max ? `${flat.slice(0, max)}…` : flat;
}

function stepLabel(step: TaskRun["steps"][number]): string {
  const what = step.title || step.path || step.command || step.query || step.name || step.kind || "";
  const kind = step.kind || step.name || "";
  const status = step.status ? ` (${step.status})` : "";
  const head = kind && what && kind !== what ? `${kind}: ${what}` : what || kind;
  return clip(`${head}${status}`);
}

/**
 * Build the message sent when the user clicks 「继续」 on a task that was
 * interrupted by an app restart. Pure, so it can be unit tested.
 */
export function buildResumePrompt(run: TaskRun, locale: "zh" | "en" = "zh"): string {
  const en = locale === "en";
  const lines: string[] = [];
  lines.push(
    en
      ? "The previous run was interrupted because the app restarted. Check the current actual state first, then continue from where it stopped. Do not repeat irreversible actions that already finished."
      : "上次执行因应用重启中断，请先核对当前实际状态再从断点继续，不要重复已经完成的不可逆操作。",
  );
  const preview = (run.prompt_preview ?? "").trim();
  const memory = (run.working_memory ?? null) as TaskWorkingMemory | null;
  const goal = (memory?.goal ?? "").trim();
  if (goal) {
    lines.push("", en ? `Original task: ${clip(goal, 240)}` : `原任务：${clip(goal, 240)}`);
    if (preview && clip(preview, 240) !== clip(goal, 240) && !goal.includes(preview)) {
      lines.push(en ? `Original message: ${clip(preview, 240)}` : `原始消息：${clip(preview, 240)}`);
    }
  } else if (preview) {
    lines.push("", en ? `Original task: ${clip(preview, 240)}` : `原任务：${clip(preview, 240)}`);
  }
  const constraints = (memory?.constraints ?? []).map((c) => c.trim()).filter(Boolean).slice(0, MAX_PLAN);
  if (constraints.length) {
    lines.push("", en ? "Constraints to keep:" : "必须遵守的约束：");
    for (const item of constraints) lines.push(`- ${clip(item)}`);
  }
  const verified = (memory?.verified ?? []).map((c) => c.trim()).filter(Boolean).slice(-MAX_ARTIFACTS);
  if (verified.length) {
    lines.push("", en ? "Verified progress before the restart:" : "重启前已核验完成的进度：");
    for (const item of verified) lines.push(`- ${clip(item)}`);
  }
  const blocker = (memory?.last_blocker ?? "").trim();
  if (blocker) {
    lines.push("", en ? `Last blocker: ${clip(blocker, 240)}` : `最近的阻碍：${clip(blocker, 240)}`);
  }
  const plan = run.plan.filter((item) => item.text.trim()).slice(0, MAX_PLAN);
  if (plan.length) {
    lines.push("", en ? "Plan before the restart:" : "重启前的计划：");
    for (const item of plan) {
      const mark = item.state === "done" ? "[x]" : item.state === "doing" ? "[~]" : "[ ]";
      lines.push(`- ${mark} ${clip(item.text)}`);
    }
  }
  const steps = run.steps.slice(-MAX_STEPS);
  if (steps.length) {
    lines.push("", en ? "Recent steps before the restart:" : "重启前最近的步骤：");
    for (const step of steps) lines.push(`- ${stepLabel(step)}`);
  }
  const artifacts = run.artifacts.slice(-MAX_ARTIFACTS);
  if (artifacts.length) {
    lines.push("", en ? "Files changed:" : "修改过的文件：");
    for (const item of artifacts) lines.push(`- ${clip(item.path)} (+${item.additions}/-${item.deletions})`);
  }
  return lines.join("\n");
}

export const TASK_RUN_RESUME_EVENT = "task-run-resume";

export interface TaskRunResumeRequest {
  sessionId: string;
  text: string;
}
