/**
 * Layer 3 (Runner): runtime-agnostic prompt assembly and permission isolation
 * for unattended proactive runs. Works identically across doctor, openclaw,
 * claude-code, codex, and hermes.
 */

import { SILENT_REPLY_TOKEN } from "./delivery";
import type { ChangeSignal, TaskPermission, TaskSpec } from "./types";

/**
 * Unattended proactive runs NEVER inherit interactive chat `autoApprove`.
 * - `readonly`: always false (writes must be blocked).
 * - `write_with_backup`: controlled explicitly by the task's saved permission
 *   after a backup snapshot has been created.
 */
export function effectiveTurnAutoApprove(opts: {
  isProactiveRun: boolean;
  sessionAutoApprove: boolean;
  taskPermission?: TaskPermission;
  backupCreated?: boolean;
}): boolean {
  if (!opts.isProactiveRun) {
    return opts.sessionAutoApprove === true;
  }
  if (opts.taskPermission === "write_with_backup") {
    return opts.backupCreated === true;
  }
  return false;
}

/**
 * Assemble the unattended prompt sent to whichever runtime is selected.
 * Injects:
 *   1. Change delta summary from Layer 2 (Gate), when available.
 *   2. Recent memory & rejected proposals from Layer 4 (Memory).
 *   3. Permission guardrail (read-only vs backup-protected write).
 *   4. Response contract (`NO_REPLY` for quiet watch runs, JSON for daily plans).
 */
export function buildProactivePrompt(opts: {
  spec: TaskSpec;
  signal?: ChangeSignal;
  memorySection?: string;
  principlesSection?: string;
}): string {
  const { spec, signal, memorySection, principlesSection } = opts;
  const sections: string[] = [];

  sections.push(
    "这是一次无人值守的定时执行：用户此刻不在电脑前，不要反问或等待确认，直接给出最终结果。",
  );

  if (spec.permission === "readonly") {
    sections.push("权限要求：只读。只能查看和汇报，不要修改、删除文件或执行有副作用的命令。");
  } else {
    sections.push("权限要求：允许修改当前项目文件（已自动备份）。改动尽量克制，并在结尾用一句话说明改了什么。");
  }

  if (principlesSection && principlesSection.trim()) {
    sections.push(principlesSection.trim());
  }

  if (signal && signal.changed && signal.deltaSummary.trim()) {
    sections.push(`本机预检发现的变化：\n${signal.deltaSummary.trim()}`);
  }

  if (memorySection && memorySection.trim()) {
    sections.push(memorySection.trim());
  }

  if (spec.mode === "watch") {
    sections.push(
      `静默约定：如果没有值得打扰用户的新变化，只回复 ${SILENT_REPLY_TOKEN}（不要加任何其他文字）。有变化时，第一行用一句话说清结论。`,
    );
  } else if (spec.mode === "plan") {
    sections.push(
      [
        "请基于当前项目状态和最近记录，给出今天最值得做的 1 到 3 条建议，严格输出 JSON：",
        '{"proposals":[{"title":"一句话标题","reason":"为什么建议做","permission":"readonly","prompt":"用户确认后要执行的具体指令"}]}',
        "如果今天没有值得主动做的事，只回复 " + SILENT_REPLY_TOKEN + "。",
      ].join("\n"),
    );
  } else {
    sections.push("输出约定：第一行用一句话说清核心结论（会推送到手机），后面再放简要明细。");
  }

  sections.push(`任务内容：\n${spec.prompt.trim()}`);
  return sections.join("\n\n");
}
