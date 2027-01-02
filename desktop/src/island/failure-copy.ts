import { explainChatFailure } from "../friendly-error";
import { getLocale } from "../i18n";
import type { TaskRun } from "../types";

const COLOR_CODES = /(?:\u001b\[|\u009b)[0-9;?]*[A-Za-z]|\[(?:\d{1,3}(?:;\d{1,3})*)?m/g;

const TECHNICAL =
  /^[a-z0-9]+(?:_[a-z0-9]+)+\s*:|\b(?:error|exception|panic(?:ked)?|errno|exit(?:ed)? (?:code|status|with)|traceback|stack backtrace|os error|stderr|econn\w*|enoent|eacces|spawn)\b|[{}<>]|[a-z]:\\|\/(?:usr|home|Users|var|tmp|opt)\/|https?:\/\//i;

export function isFailedRun(run: Pick<TaskRun, "status">): boolean {
  return run.status === "failed" || run.status === "timed_out";
}

function generic(en: boolean): string {
  return en ? "This task didn't finish. Open the chat to see why." : "这个任务没有完成，打开对话看看原因。";
}

/** One plain sentence for a failed task. The raw text stays in the chat. */
export function islandFailureText(raw: string, status: TaskRun["status"] = "failed", locale?: "zh" | "en"): string {
  const en = (locale ?? getLocale()) === "en";
  if (status === "timed_out") return en ? "This task took too long and stopped." : "这个任务等得太久，已经停下了。";
  const text = raw.replace(COLOR_CODES, "").trim();
  if (!text) return generic(en);
  const explained = explainChatFailure(text);
  if (explained && explained.kind !== "unknown" && explained.message.trim()) return explained.message.trim();
  const firstLine = text.split("\n").map((line) => line.trim()).find(Boolean) ?? "";
  const technical = Boolean(explained) || TECHNICAL.test(text) || text.includes("\n") || firstLine.length > 160;
  const foreign = !en && !/[\u4e00-\u9fff]/.test(firstLine);
  return technical || foreign ? generic(en) : firstLine;
}
