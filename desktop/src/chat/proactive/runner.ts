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
  contextSection?: string;
  principlesSection?: string;
  trustLevel?: "propose_only" | "draft_ready";
}): string {
  const {
    spec,
    signal,
    memorySection,
    contextSection,
    principlesSection,
    trustLevel = "propose_only",
  } = opts;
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

  if (contextSection && contextSection.trim()) {
    sections.push(contextSection.trim());
  }

  if (memorySection && memorySection.trim()) {
    sections.push(memorySection.trim());
  }

  if (spec.mode === "watch") {
    sections.push(
      `静默约定：如果没有值得打扰用户的新变化，只回复 ${SILENT_REPLY_TOKEN}（不要加任何其他文字）。有变化时，第一行用一句话说清结论。`,
    );
  } else if (spec.mode === "plan") {
    const categoryGuide =
      "建议可以来自以下 4 类中最有价值的维度（总共 1 到 3 条，宁缺毋滥，不要为了凑齐类别而硬凑）：\n" +
      "- project：当前项目的未收尾事项、潜在风险或汇报清单；\n" +
      "- knowledge：把近期对话里的关键结论/方案沉淀成知识库页面，或更新过时知识页（可附 targetPath 如 notes/xxx.md）；\n" +
      "- memory：把用户近期反复强调的风格、格式或工作边界记住为长期偏好（targetPath 可用 preferences.md）；\n" +
      "- skill：发现用户反复做同一套多步流程时，提议沉淀为可一键复用的技能，或启用已有合适技能。";
    if (trustLevel === "draft_ready") {
      sections.push(
        [
          "请基于当前项目状态、近期对话和已有记录，给出今天最值得做的 1 到 3 条建议；每条建议写清分类（category: project/knowledge/memory/skill）、预期价值（expectedValue）、风险等级（riskLevel: low/medium/high）和风险与退路提示（riskNote）。",
          categoryGuide,
          "对低风险、可直接产出成品的事项（例如知识库页面草稿、偏好记忆条目、技能草稿、日报/周报或具体修复草稿），请直接把完整草稿放进 draftContent（不要直接改动磁盘文件），严格输出 JSON：",
          '{"proposals":[{"category":"project","title":"一句话标题","reason":"为什么建议做","expectedValue":"做完能带来什么具体价值或省下什么","riskLevel":"low","riskNote":"是否改文件、有什么风险、能不能撤销","permission":"readonly","targetPath":"notes/example.md（仅 knowledge/memory 可选）","prompt":"用户确认后要执行的具体指令","draftSummary":"一句话概括草稿成品（可选）","draftCheck":"你核对过哪些事实或检查项（可选）","draftContent":"完整可直接采纳的草稿正文或补丁方案（可选）"}]}',
          "如果今天没有值得主动做的事，只回复 " + SILENT_REPLY_TOKEN + "。",
        ].join("\n"),
      );
    } else {
      sections.push(
        [
          "请基于当前项目状态、近期对话和已有记录，给出今天最值得做的 1 到 3 条建议；每条建议写清分类（category: project/knowledge/memory/skill）、预期价值（expectedValue）、风险等级（riskLevel: low/medium/high）和风险与退路提示（riskNote）。",
          categoryGuide,
          "如果建议是知识库或记忆沉淀（knowledge/memory），也可以直接附带精简草稿放进 draftContent 方便用户一键保存。严格输出 JSON：",
          '{"proposals":[{"category":"project","title":"一句话标题","reason":"为什么建议做","expectedValue":"做完能带来什么具体价值或省下什么","riskLevel":"low","riskNote":"是否改文件、有什么风险、能不能撤销","permission":"readonly","targetPath":"notes/example.md（仅 knowledge/memory 可选）","prompt":"用户确认后要执行的具体指令","draftContent":"可直接保存的草稿正文（可选）"}]}',
          "如果今天没有值得主动做的事，只回复 " + SILENT_REPLY_TOKEN + "。",
        ].join("\n"),
      );
    }
  } else {
    sections.push("输出约定：第一行用一句话说清核心结论（会推送到手机），后面再放简要明细。");
  }

  sections.push(`任务内容：\n${spec.prompt.trim()}`);
  return sections.join("\n\n");
}
