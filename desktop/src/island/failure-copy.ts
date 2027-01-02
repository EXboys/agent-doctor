import { explainChatFailure, type ChatFailureKind } from "../friendly-error";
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

const SHORT: Partial<Record<ChatFailureKind, [string, string]>> = {
  session_expired: ["需要重新登录", "Sign in again"],
  provider_key: ["需要检查密钥", "Check your key"],
  account_balance: ["额度用完了", "Out of credit"],
  rate_limit: ["请求太频繁", "Too many requests"],
  network: ["网络连不上", "Can't connect"],
  provider_url: ["连不上服务", "Can't connect"],
  glm_codex_url: ["连不上服务", "Can't connect"],
  stream_interrupted: ["连接中断了", "Connection lost"],
  provider_model: ["模型不可用", "Model unavailable"],
  account_model: ["模型不可用", "Model unavailable"],
  model_no_vision: ["模型看不了图", "Can't read images"],
};

/** A few words that fit the 156px chip. The card has the full sentence. */
export function islandFailureShort(raw: string, status: TaskRun["status"] = "failed", locale?: "zh" | "en"): string {
  const en = (locale ?? getLocale()) === "en";
  const pick = ([zh, english]: [string, string]) => (en ? english : zh);
  if (status === "timed_out") return pick(["等太久，停下了", "Took too long"]);
  const explained = explainChatFailure(raw.replace(COLOR_CODES, "").trim());
  if (explained?.actions.some((action) => action === "officialLogin" || action === "relogin")) {
    return pick(["需要先登录", "Sign in first"]);
  }
  if (explained?.actions.includes("officialBuy")) return pick(["额度用完了", "Out of credit"]);
  return pick((explained && SHORT[explained.kind]) || ["任务失败了", "Task failed"]);
}
