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
      "如果确实有值得开口的事，可以来自下面 4 类，但不要为了凑齐类别而硬凑：\n" +
      "- project：没收尾、已经坏掉、或卡在用户手上的事；\n" +
      "- knowledge：把近期反复用到的结论沉淀成知识库页面（可附 targetPath 如 notes/xxx.md）；\n" +
      "- memory：把用户反复强调的风格、格式或工作边界记住为长期偏好（targetPath 可用 preferences.md）；\n" +
      "- skill：用户已经多次手做同一套多步流程时，提议做成可一键复用的技能。";
    const speakGate =
      "默认保持安静。只有同时满足这三件事才开口：① 今天不处理，事情会变糟或拖住用户；② 现在就能做完，而且用户一眼能判断要不要做；③ 用户最近没有跳过同类建议。最多 3 条。没有同时满足的事，只回复 " +
      SILENT_REPLY_TOKEN +
      "，不要为了交差找出代码风格、未使用变量、提交记录、例行检查这类小事。交出前先核对问题现在还在；已经修好、已经做完、或只是猜测的，不要提。标题用用户已经有的词，例如项目、工具、连不上、要填密钥、有一处改动没收尾、权限还没开。不要把提交号、文件名、行号、命令或英文报错写进标题。";
    if (trustLevel === "draft_ready") {
      sections.push(
        [
          speakGate,
          "请基于当前项目状态、近期对话和已有记录做判断。每条建议写清分类（category: project/knowledge/memory/skill）、预期价值（expectedValue）、风险等级（riskLevel: low/medium/high）和风险与退路提示（riskNote）。",
          categoryGuide,
          "对低风险、可直接产出成品的事项（例如知识库页面草稿、偏好记忆条目、技能草稿、日报/周报或具体修复草稿），请直接把完整草稿放进 draftContent（不要直接改动磁盘文件），严格输出 JSON：",
          '{"proposals":[{"category":"project","title":"一句话标题","reason":"为什么建议做","expectedValue":"做完能带来什么具体价值或省下什么","riskLevel":"low","riskNote":"是否改文件、有什么风险、能不能撤销","permission":"readonly","targetPath":"notes/example.md（仅 knowledge/memory 可选）","prompt":"用户确认后要执行的具体指令","draftSummary":"一句话概括草稿成品（可选）","draftCheck":"你核对过哪些事实或检查项（可选）","draftContent":"完整可直接采纳的草稿正文或补丁方案（可选）"}]}',
          "如果今天没有值得主动做的事，只回复 " + SILENT_REPLY_TOKEN + "。",
        ].join("\n"),
      );
    } else {
      sections.push(
        [
          speakGate,
          "请基于当前项目状态、近期对话和已有记录做判断。每条建议写清分类（category: project/knowledge/memory/skill）、预期价值（expectedValue）、风险等级（riskLevel: low/medium/high）和风险与退路提示（riskNote）。",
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

  const taskPrompt =
    spec.mode === "plan" ? rewriteLegacyPlanQuota(spec.prompt) : spec.prompt.trim();
  sections.push(`任务内容：\n${taskPrompt}`);
  return sections.join("\n\n");
}

/** Old daily-plan jobs still ask for 1 to 3 items. Keep the silence gate in charge. */
export function rewriteLegacyPlanQuota(prompt: string): string {
  const text = prompt.trim();
  if (
    /1\s*到\s*3\s*条/.test(text) ||
    /1\s*to\s*3/i.test(text) ||
    text.includes("给出今天最值得做的") ||
    /propose\s+1\s+to\s+3/i.test(text)
  ) {
    return "先看当前项目。只有今天不处理会拖住用户、而且现在就能做的事，才提出来等确认后再执行。没有值得做的，就保持安静。";
  }
  return text;
}
