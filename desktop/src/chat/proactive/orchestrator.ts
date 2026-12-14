/**
 * Thin orchestrator connecting all six proactive layers into the existing
 * channel turn lifecycle without coupling chat-boot.ts to proactive internals.
 */

import { proactiveGateCheck, type ProactiveGateSignal } from "../../ipc";
import { buildAutonomyPrinciplesPrompt, loadAutonomyConfig } from "./autonomy";
import { classifyRunReply, decideDelivery, formatPlanFallbackText } from "./delivery";
import { proactiveMemoryPromptSection, recentSentHeadlines } from "./memory";
import {
  commitApprovedProposals,
  commitProactiveOutcome,
  commitRejectedProposals,
  readProactiveLog,
} from "./memory-store";
import {
  applyPlanDecision,
  approvedProposalsToTasks,
  parseDailyPlanReply,
  parseFeishuPlanReply,
} from "./plan";
import {
  clearPendingPlan,
  getPendingPlan,
  savePendingPlan,
} from "./plan-store";
import {
  drainDueQuietDeliveries,
  enqueueQuietDelivery,
  groupQuietDigestByChannel,
  type QuietChannelDigest,
} from "./quiet-queue";
import { buildProactivePrompt } from "./runner";
import type {
  ChangeSignal,
  DailyPlan,
  DeliveryDecision,
  QuietHoursPref,
  RunOutcome,
  TaskMode,
  TaskSpec,
} from "./types";

/** True when a channel conversation id belongs to a scheduled task (`sched-...`). */
export function isScheduleChannel(chat: string): boolean {
  const key = chat.trim().replace(/^phone:/, "");
  return key.startsWith("sched-");
}

export function scheduleTaskIdFromChat(chat: string): string {
  const key = chat.trim().replace(/^phone:/, "");
  return key || "sched-default";
}

/**
 * Infer a safe default TaskSpec for a scheduled job when the hub has not yet
 * attached explicit v1 fields (`mode` / `gate` / `permission`).
 * Permission ALWAYS defaults to `readonly` so unattended runs never escalate.
 */
export function inferTaskSpecFromScheduleJob(opts: {
  chat: string;
  prompt: string;
  projectName: string | null;
  runtime: string | null;
  clientId?: string;
}): TaskSpec {
  const text = opts.prompt.trim();
  const mode: TaskMode =
    /(1\s*到\s*3\s*条建议|今日计划|确认后再执行|propose\s+1\s+to\s+3\s+actions|wait for my confirmation)/i.test(
      text,
    )
      ? "plan"
      : /(有变化才告诉我|没有变化就不要发消息|有问题才告诉我|only when it changes|stay quiet|only when something is wrong)/i.test(
            text,
          )
        ? "watch"
        : "digest";

  const title =
    mode === "plan"
      ? "今日计划"
      : mode === "watch"
        ? "盯着变化"
        : text.split(/\r?\n/)[0]?.slice(0, 24).trim() || "定时任务";

  return {
    id: scheduleTaskIdFromChat(opts.chat),
    title,
    mode,
    prompt: text,
    schedule: {
      kind: "recurring",
      freq: "daily",
      hhmm: "09:00",
      weekdays: "",
      tz: Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai",
    },
    target: {
      clientId: opts.clientId ?? "",
      projectName: opts.projectName,
      runtime: opts.runtime,
    },
    gate: {
      kind: mode === "watch" && opts.projectName ? "workspace_mtime" : "none",
    },
    permission: "readonly",
    notify: {
      enabled: true,
      channel: "feishu",
      respectQuietHours: true,
    },
  };
}

export type ProactivePrepareResult =
  | { skip: true; reason: string; spec: TaskSpec }
  | { skip: false; spec: TaskSpec; prompt: string; recentHeadlines: string[] };

export type ProactivePrepareDeps = {
  gateCheck?: (args: {
    taskId: string;
    kind: "none" | "workspace_mtime" | "git_diff";
    workspacePath?: string | null;
  }) => Promise<ProactiveGateSignal>;
  readLog?: (projectPath: string | null) => Promise<string>;
  readPrinciples?: () => string;
};

/**
 * Layers 2 + 3 + 4 (pre-turn): run zero-token gate, read recent proactive
 * memory, and assemble the unattended runtime-agnostic prompt.
 */
export async function prepareProactiveTurn(
  opts: {
    spec: TaskSpec;
    projectPath: string | null;
  },
  deps: ProactivePrepareDeps = {},
): Promise<ProactivePrepareResult> {
  const { spec, projectPath } = opts;
  const gateCheck = deps.gateCheck ?? proactiveGateCheck;
  const readLog = deps.readLog ?? readProactiveLog;
  const readPrinciples =
    deps.readPrinciples ?? (() => buildAutonomyPrinciplesPrompt(loadAutonomyConfig()));

  let signal: ChangeSignal | undefined;
  if (spec.gate.kind !== "none") {
    try {
      const raw = await gateCheck({
        taskId: spec.id,
        kind: spec.gate.kind,
        workspacePath: projectPath,
      });
      signal = raw.changed
        ? { changed: true, fingerprint: raw.fingerprint, deltaSummary: raw.deltaSummary }
        : { changed: false, fingerprint: raw.fingerprint, reason: raw.reason };
      if (!signal.changed) {
        return { skip: true, reason: signal.reason, spec };
      }
    } catch {
      /* Gate errors degrade safely to running the turn rather than silently dropping it. */
    }
  }

  const logMarkdown = await readLog(projectPath).catch(() => "");
  const memorySection = proactiveMemoryPromptSection(logMarkdown);
  const autonomyConfig = loadAutonomyConfig();
  const principlesSection = readPrinciples();
  const prompt = buildProactivePrompt({
    spec,
    signal,
    memorySection,
    principlesSection,
    trustLevel: autonomyConfig.trustLevel,
  });

  return {
    skip: false,
    spec,
    prompt,
    recentHeadlines: recentSentHeadlines(logMarkdown),
  };
}

export type ProactiveFinalizeResult = {
  outcome: RunOutcome;
  decision: DeliveryDecision;
  /** Text to send back to the channel, or null when suppressed (`NO_REPLY` / duplicate). */
  channelText: string | null;
  plan?: DailyPlan;
};

export type ProactiveFinalizeDeps = {
  commitOutcome?: typeof commitProactiveOutcome;
  savePlan?: typeof savePendingPlan;
  enqueueQuiet?: typeof enqueueQuietDelivery;
};

/**
 * Layers 0 + 4 + 5 (post-turn): parse DailyPlan or `NO_REPLY`, commit facts
 * to the local knowledge log, and run the pure delivery decision table.
 */
export async function finalizeProactiveTurn(
  opts: {
    spec: TaskSpec;
    jobId: string;
    channelKey: string;
    computerName: string;
    projectPath: string | null;
    rawReply: string;
    recentHeadlines: readonly string[];
    quietHours?: QuietHoursPref;
    now?: Date;
  },
  deps: ProactiveFinalizeDeps = {},
): Promise<ProactiveFinalizeResult> {
  const now = opts.now ?? new Date();
  const quietHours = opts.quietHours ?? loadAutonomyConfig().quietHours;
  const commitOutcome = deps.commitOutcome ?? commitProactiveOutcome;
  const savePlan = deps.savePlan ?? savePendingPlan;
  const enqueueQuiet = deps.enqueueQuiet ?? enqueueQuietDelivery;

  let outcome: RunOutcome;
  let parsedPlan: DailyPlan | undefined;

  if (opts.spec.mode === "plan") {
    const plan = parseDailyPlanReply({
      rawReply: opts.rawReply,
      planId: `plan-${opts.jobId}`,
      clientId: opts.spec.target.clientId,
      computerName: opts.computerName,
      projectName: opts.spec.target.projectName,
      runtime: opts.spec.target.runtime,
      now,
    });
    if (plan && plan.proposals.length > 0) {
      parsedPlan = plan;
      savePlan(opts.channelKey, plan);
      outcome = {
        taskId: opts.spec.id,
        jobId: opts.jobId,
        status: "plan_ready",
        headline: `今日建议（${plan.proposals.length} 条）`,
        detailMarkdown: formatPlanFallbackText(plan),
        plan,
      };
    } else {
      // Graceful fallback to normal digest/silent classification when model wrote prose.
      const classified = classifyRunReply("digest", opts.rawReply);
      outcome = {
        taskId: opts.spec.id,
        jobId: opts.jobId,
        status: classified.status,
        headline: classified.headline,
        detailMarkdown: classified.detailMarkdown,
      };
    }
  } else {
    const classified = classifyRunReply(opts.spec.mode, opts.rawReply);
    outcome = {
      taskId: opts.spec.id,
      jobId: opts.jobId,
      status: classified.status,
      headline: classified.headline,
      detailMarkdown: classified.detailMarkdown,
    };
  }

  const decision = decideDelivery({
    spec: opts.spec,
    outcome,
    channelKey: opts.channelKey,
    computerName: opts.computerName,
    quietHours,
    recentHeadlines: opts.recentHeadlines,
    now,
  });

  if (decision.action !== "suppress" && outcome.status !== "plan_ready") {
    await commitOutcome({
      projectPath: opts.projectPath,
      spec: opts.spec,
      outcome,
      now,
    }).catch(() => {});
  }

  if (decision.action === "queue_quiet") {
    enqueueQuiet({
      channelKey: decision.channelKey,
      headline: decision.headline,
      deliverAtMs: decision.deliverAtMs,
      queuedAtMs: now.getTime(),
      taskTitle: opts.spec.title,
      projectName: opts.spec.target.projectName,
    });
  }

  const channelText =
    decision.action === "send_text"
      ? decision.text
      : decision.action === "send_plan_card"
        ? decision.fallbackText
        : decision.action === "queue_quiet"
          ? null
          : null;

  return { outcome, decision, channelText, plan: parsedPlan };
}

/**
 * Drain quiet-hours reminders whose `deliverAtMs <= now` and send one merged
 * morning digest per channel. Failed deliveries are re-queued so nothing is lost.
 */
export async function flushDueQuietDeliveries(
  opts: {
    now?: Date;
    zh?: boolean;
    send: (digest: QuietChannelDigest) => Promise<void>;
  },
  deps: {
    drain?: typeof drainDueQuietDeliveries;
    requeue?: typeof enqueueQuietDelivery;
  } = {},
): Promise<QuietChannelDigest[]> {
  const nowMs = (opts.now ?? new Date()).getTime();
  const drain = deps.drain ?? drainDueQuietDeliveries;
  const requeue = deps.requeue ?? enqueueQuietDelivery;
  const due = drain(nowMs);
  if (due.length === 0) return [];
  const digests = groupQuietDigestByChannel(due, opts.zh ?? true);
  const sent: QuietChannelDigest[] = [];
  for (const digest of digests) {
    try {
      await opts.send(digest);
      sent.push(digest);
    } catch {
      for (const item of digest.items) {
        requeue(item);
      }
    }
  }
  return sent;
}

export type FeishuPlanInterceptResult = {
  ackText: string;
  approvedTasks: TaskSpec[];
  plan: DailyPlan;
};

export type FeishuPlanInterceptDeps = {
  getPlan?: typeof getPendingPlan;
  clearPlan?: typeof clearPendingPlan;
  commitApproved?: typeof commitApprovedProposals;
  commitRejected?: typeof commitRejectedProposals;
};

/**
 * Layer 0 (inbound Feishu confirmation): if `text` answers a pending DailyPlan
 * ("1", "1 2", "全做", "不用"), apply the decision, record approved/skipped items to
 * memory, and return the approved one-shot TaskSpecs. Returns null for normal chat.
 */
export async function tryInterceptFeishuPlanReply(
  opts: {
    channelKey: string;
    text: string;
    projectPath: string | null;
    now?: Date;
  },
  deps: FeishuPlanInterceptDeps = {},
): Promise<FeishuPlanInterceptResult | null> {
  const now = opts.now ?? new Date();
  const getPlan = deps.getPlan ?? getPendingPlan;
  const clearPlan = deps.clearPlan ?? clearPendingPlan;
  const commitApproved = deps.commitApproved ?? commitApprovedProposals;
  const commitRejected = deps.commitRejected ?? commitRejectedProposals;

  const pending = getPlan(opts.channelKey, now.getTime());
  if (!pending) return null;

  const decision = parseFeishuPlanReply(opts.text, pending, now.getTime());
  if (!decision) return null;

  const applied = applyPlanDecision(pending, decision);
  if (!applied.accepted) return null;

  clearPlan(opts.channelKey, pending.planId);
  if (applied.plan.approvedIds.length > 0) {
    await commitApproved({
      projectPath: opts.projectPath,
      plan: applied.plan,
      now,
    }).catch(() => {});
  }
  if (applied.plan.rejectedIds.length > 0) {
    await commitRejected({
      projectPath: opts.projectPath,
      plan: applied.plan,
      now,
    }).catch(() => {});
  }

  const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
  const tz = Intl.DateTimeFormat().resolvedOptions().timeZone || "Asia/Shanghai";
  const approvedTasks = approvedProposalsToTasks(applied.plan, tz, hhmm);

  const ackText =
    approvedTasks.length === 0
      ? "好的，今天这几条先不做，后续也不会重复打扰。"
      : `收到，开始执行你确认的 ${approvedTasks.length} 项：${approvedTasks.map((item) => `「${item.title}」`).join("、")}。`;

  return {
    ackText,
    approvedTasks,
    plan: applied.plan,
  };
}
