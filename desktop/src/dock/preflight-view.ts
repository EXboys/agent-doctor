import type { DockPreflightReport, PreflightHealth, RuntimePreflight } from "../ipc/dock";

export type PreflightMark = "warn" | "error";

/** Map runtime id → worst preflight mark (error wins over warn). */
export function preflightMarksByRuntime(
  report: DockPreflightReport | null | undefined,
): Record<string, PreflightMark> {
  const out: Record<string, PreflightMark> = {};
  if (!report) return out;
  for (const rt of report.runtimes) {
    if (rt.health === "ok") continue;
    const mark: PreflightMark = rt.health === "error" ? "error" : "warn";
    const prev = out[rt.runtimeId];
    if (!prev || (prev === "warn" && mark === "error")) {
      out[rt.runtimeId] = mark;
    }
  }
  return out;
}

const REASON_RULES: [RegExp, string][] = [
  [/^探针失败/, "暂时无法检查这个智能体，请稍后在工具箱中查看"],
  [/profile mode=|overlay|live gateway/i, "这个智能体的连接设置与当前使用的服务不一致"],
  [/key sources are out of sync|key.*out of sync/i, "这个智能体保存的密钥不一致，请在工具箱中更新"],
  [/permission/i, "这个智能体的文件权限有问题，请在工具箱中查看"],
  [/config file not found/i, "还没有找到这个智能体的设置文件，请在工具箱中完成设置"],
  [/failed to read/i, "无法读取这个智能体的设置，请在工具箱中查看"],
  [/invalid (JSON|TOML|YAML)|parse|syntax/i, "这个智能体的设置文件格式有误"],
  [/duplicate|appears \d+ times/i, "这个智能体的设置中有重复内容，请在工具箱中查看"],
  [/api[ _-]?key|credentials|auth|token/i, "这个智能体的密钥或登录信息有问题，请在工具箱中查看"],
  [/not found in PATH|not installed|binary.*not found/i, "没有找到这个智能体的程序，请检查是否已安装"],
  [/older than|timed out.*version/i, "这个智能体的版本过旧，请更新后再试"],
  [/Node\.js/i, "这个智能体所需的运行环境版本不合适"],
  [/DNS|TCP|unreachable|connect|gateway/i, "这个智能体暂时无法连接服务"],
  [/upstream|latest is|upgrading/i, "这个智能体有新版本可用"],
  [/MCP|browser|skill/i, "这个智能体的部分扩展功能需要检查"],
  [/model/i, "这个智能体选择的模型需要调整"],
  [/path references/i, "这个智能体设置中使用的部分文件找不到了"],
  [/base[_ ]?url/i, "这个智能体的服务地址未填写或设置不一致"],
  [/schema|\bexpected\b|must be|should be|unsupported|legacy|config|settings|is missing|is empty/i, "这个智能体的部分设置不完整或不正确"],
];

function plainReason(rt: RuntimePreflight, text: string): string {
  const reason = text.trim();
  const cooldown = /^服务商「(.*)」冷却中（(.*)，约 (\d+) 秒）$/.exec(reason);
  if (cooldown) {
    return `服务商「${cooldown[1]}」暂时不可用（${cooldown[2]}），请稍后重试`;
  }
  const chinese = /[\u4e00-\u9fff]/.test(reason);
  const technical =
    /探针|网关|协议|终端|MCP|CLI|[\\/]|(?:^|[^A-Za-z])(?:PATH|JSON|TOML|YAML|URL|API)(?:$|[^A-Za-z])/i.test(reason) ||
    /\.env|\.json|[=_`]/i.test(reason);
  if (chinese && !technical) return reason;
  for (const [pattern, message] of REASON_RULES) {
    if (pattern.test(reason)) return message;
  }
  return rt.health === "error"
    ? "这个智能体目前无法正常使用，请在工具箱中查看"
    : "这个智能体的设置可能有问题，请在工具箱中查看";
}

export function preflightReasonByRuntime(
  report: DockPreflightReport | null | undefined,
): Record<string, string> {
  const out: Record<string, string> = {};
  if (!report) return out;
  const marks = preflightMarksByRuntime(report);
  for (const rt of report.runtimes) {
    if (rt.health === "ok" || rt.health !== marks[rt.runtimeId]) continue;
    out[rt.runtimeId] = rt.reason
      .split(/；(?=服务商「)/)
      .map((part) => plainReason(rt, part))
      .join("；");
  }
  return out;
}

export function summarizePreflight(report: DockPreflightReport, zh: boolean): string {
  if (report.error === 0 && report.warn === 0) {
    return zh ? `全部正常（${report.ok}）` : `All clear (${report.ok})`;
  }
  const parts: string[] = [];
  if (zh) {
    if (report.error) parts.push(`异常 ${report.error}`);
    if (report.warn) parts.push(`警告 ${report.warn}`);
    if (report.ok) parts.push(`正常 ${report.ok}`);
    return parts.join(" · ");
  }
  if (report.error) parts.push(`${report.error} error`);
  if (report.warn) parts.push(`${report.warn} warn`);
  if (report.ok) parts.push(`${report.ok} ok`);
  return parts.join(" · ");
}

export function worstHealth(runtimes: RuntimePreflight[]): PreflightHealth {
  if (runtimes.some((r) => r.health === "error")) return "error";
  if (runtimes.some((r) => r.health === "warn")) return "warn";
  return "ok";
}
