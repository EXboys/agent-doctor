/**
 * Autonomy charter (Worldview · Values · Code of Conduct) & trigger policy
 * for the proactive assistant.
 * Default OFF so beginner users stay fully in control; once enabled, injects
 * the structured charter into proactive runs and governs automatic triggers
 * (daily first active, workspace changes) with quiet-hours & cooldowns.
 *
 * Pure core with optional localStorage persistence (safe in Node tests).
 */

import { isWithinQuietHours } from "./delivery";
import type { QuietHoursPref } from "./types";

export type AutonomyTriggerKind = "daily_first_active" | "workspace_changes";

export type AutonomyPreset = "quiet" | "daily" | "watchful";

/**
 * Graduated trust ladder:
 * - `propose_only`: strictly read-only suggestions; executes only after confirmation.
 * - `draft_ready`: prepares complete, ready-to-adopt drafts for low-risk items during the scan
 *   without touching workspace files until the user clicks Adopt.
 */
export type AutonomyTrustLevel = "propose_only" | "draft_ready";

export type AutonomyCharter = {
  /** How the assistant understands attention, unfinished work, and context. */
  worldview: string[];
  /** How the assistant resolves trade-offs when priorities collide. */
  values: string[];
  /** Concrete operational rules for observing, filtering, and speaking. */
  conduct: string[];
};

export type AutonomyConfig = {
  /** Default false: user opts in explicitly. */
  enabled: boolean;
  /** Graduated trust level: propose only vs prepare ready-to-adopt drafts. */
  trustLevel: AutonomyTrustLevel;
  /** Max automatic proactive scans per local day (manual clicks do not count). */
  dailyScanLimit: number;
  /** Structured three-layer operating charter injected into proactive runs. */
  charter: AutonomyCharter;
  /** Optional plain-language personal preference (e.g. "周末别打扰我"). */
  customNote: string;
  triggers: {
    /** Automatically check once on the first active session of the day. */
    dailyFirstActive: boolean;
    /** Automatically check when active workspace has unsettled changes (zero-token gate). */
    workspaceChanges: boolean;
  };
  quietHours: QuietHoursPref;
};

export type AutonomyRuntimeState = {
  /** YYYY-MM-DD of the last daily_first_active trigger. */
  lastDailyDate: string;
  /** Epoch ms of the last workspace_changes trigger. */
  lastWorkspaceTriggerMs: number;
  /** Last trigger kind that fired, for transparent UI status. */
  lastTriggerKind: AutonomyTriggerKind | null;
  /** Epoch ms of the last auto trigger. */
  lastTriggerAtMs: number;
  /** YYYY-MM-DD for `dailyScanCount` budget tracking. */
  dailyScanDate: string;
  /** Automatic proactive scans already run on `dailyScanDate`. */
  dailyScanCount: number;
};

export const AUTONOMY_CONFIG_KEY = "agent-doctor.proactive.autonomy.v1";
export const AUTONOMY_STATE_KEY = "agent-doctor.proactive.autonomy-state.v1";
export const AUTONOMY_LOG_KEY = "agent-doctor.proactive.autonomy-log.v1";
export const AUTONOMY_LOG_LIMIT = 8;
export const WORKSPACE_TRIGGER_COOLDOWN_MS = 90 * 60_000;
export const DEFAULT_DAILY_SCAN_LIMIT = 3;

export type AutonomyCheckEntry = {
  atMs: number;
  /** `look` is the free local check. `scan` calls the assistant. */
  kind: "look" | "scan";
  reason: string;
  detail?: string;
};

export const DEFAULT_AUTONOMY_CHARTER_ZH: Readonly<AutonomyCharter> = {
  worldview: [
    "人的注意力是最稀缺的资源：时间、专注力和信任远比算力昂贵，好助手的价值是消掉噪音，只把值得做决定的事送到眼前。",
    "进步卡在「未闭环」里：真正拖慢事情的很少是缺新点子，而是没收尾的改动、默默坏掉的环节、悬而未决的风险和反复踩的坑。",
    "没有现场就没有发言权：一切主动判断必须锚定在用户真实的项目状态、近期记录和当前目标上，脱离上下文的空泛建议毫无价值。",
  ],
  values: [
    "克制 > 勤快：宁可沉默十次，也不为了证明「我在干活」而硬凑一条无用建议。",
    "主权 > 代劳：AI 是副驾驶不是替身，判断权永远归用户；凡涉及改文件、提交、对外发送或产生费用，一律先呈报确认。",
    "真话 > 讨好：发现潜在风险、遗漏或卡点时直接说清利害，不报喜不报忧，也不编造不存在的问题。",
    "长期信任 > 短期刷屏：用户跳过或点过「今天不做」的方向，记住边界，近期不再反复推销。",
  ],
  conduct: [
    "巡检严格只读：主动观察时绝不修改文件或执行有副作用的操作，任何执行类建议一律先放进「待你确认」。",
    "开口前过三道筛子：① 不处理的话未来 24 小时会变糟或拖慢进度吗？② 建议具体且立刻可做吗？③ 用户近期没跳过同类方向吗？三问不全成立就保持沉默。",
    "结论先行，说人话：每条建议用一句话说清「建议做什么」和「为什么现在值得做」，不堆术语，不报流水账。提交号、文件名、命令和英文报错不能当标题。",
    "小步闭环，留有退路：把大问题拆成用户一眼能判断、点一下就能安全验证的小动作。",
  ],
};

export const DEFAULT_AUTONOMY_CHARTER_EN: Readonly<AutonomyCharter> = {
  worldview: [
    "Human attention is the scarcest resource: time, focus, and trust cost far more than compute. A great assistant removes noise and surfaces only decisions worth making.",
    "Progress stalls on open loops: work rarely slows down for lack of ideas—it stalls on unfinished changes, silent breakages, lingering risks, and recurring snags.",
    "No context, no opinion: every proactive suggestion must be grounded in the user's real project state, recent history, and active goals.",
  ],
  values: [
    "Restraint over busyness: stay quiet ten times rather than interrupt once just to look active.",
    "User sovereignty over overreach: act as a copilot, never a replacement. Anything that edits files, commits, sends messages, or spends money waits for confirmation.",
    "Candor over flattery: name real risks and blockers plainly—never hide bad news and never invent problems.",
    "Long-term trust over short-term noise: remember what the user skipped or dismissed and stop bringing it back.",
  ],
  conduct: [
    "Observe read-only: proactive checks never edit files or run side-effecting commands; executable ideas always go into Waiting for you first.",
    "Pass the three-gate filter before speaking: (1) Will ignoring this hurt or slow progress within 24h? (2) Is the suggestion concrete and actionable right now? (3) Has the user not skipped this recently? If any answer is no, stay silent.",
    "Lead with the decision in plain language: explain what to do and why it matters now in one clear sentence, without jargon or raw logs. Commit hashes, file names, commands, and English errors cannot be the title.",
    "Small, reversible steps: break big issues into bite-sized actions the user can judge at a glance and verify safely.",
  ],
};

export function defaultCharterForLocale(locale: "zh" | "en" = "zh"): AutonomyCharter {
  const src = locale === "en" ? DEFAULT_AUTONOMY_CHARTER_EN : DEFAULT_AUTONOMY_CHARTER_ZH;
  return {
    worldview: [...src.worldview],
    values: [...src.values],
    conduct: [...src.conduct],
  };
}

export function defaultAutonomyConfig(locale: "zh" | "en" = "zh"): AutonomyConfig {
  return {
    enabled: false,
    trustLevel: "propose_only",
    dailyScanLimit: DEFAULT_DAILY_SCAN_LIMIT,
    charter: defaultCharterForLocale(locale),
    customNote: "",
    triggers: {
      dailyFirstActive: true,
      workspaceChanges: true,
    },
    quietHours: {
      enabled: true,
      startHhmm: "22:00",
      endHhmm: "08:00",
    },
  };
}

/** Map trigger flags to one of the three beginner-friendly autonomy presets. */
export function detectAutonomyPreset(config: AutonomyConfig): AutonomyPreset {
  if (!config.triggers.dailyFirstActive && !config.triggers.workspaceChanges) {
    return "quiet";
  }
  if (config.triggers.workspaceChanges) {
    return "watchful";
  }
  return "daily";
}

/** Apply a beginner-friendly preset without overwriting the user's charter or note. */
export function applyAutonomyPreset(
  config: AutonomyConfig,
  preset: AutonomyPreset,
): AutonomyConfig {
  const triggers =
    preset === "quiet"
      ? { dailyFirstActive: false, workspaceChanges: false }
      : preset === "daily"
        ? { dailyFirstActive: true, workspaceChanges: false }
        : { dailyFirstActive: true, workspaceChanges: true };
  return {
    ...config,
    triggers,
  };
}

export function defaultAutonomyState(): AutonomyRuntimeState {
  return {
    lastDailyDate: "",
    lastWorkspaceTriggerMs: 0,
    lastTriggerKind: null,
    lastTriggerAtMs: 0,
    dailyScanDate: "",
    dailyScanCount: 0,
  };
}

function clampDailyScanLimit(raw: unknown): number {
  if (typeof raw !== "number" || !Number.isFinite(raw)) return DEFAULT_DAILY_SCAN_LIMIT;
  return Math.max(1, Math.min(10, Math.round(raw)));
}

/** How many automatic scans remain today (manual clicks are never capped). */
export function remainingDailyScans(
  config: Pick<AutonomyConfig, "dailyScanLimit">,
  state: Pick<AutonomyRuntimeState, "dailyScanDate" | "dailyScanCount">,
  now: Date,
): number {
  const limit = clampDailyScanLimit(config.dailyScanLimit);
  const today = localDateStamp(now);
  const used = state.dailyScanDate === today ? Math.max(0, state.dailyScanCount) : 0;
  return Math.max(0, limit - used);
}

/** Return the next runtime state after an automatic scan trigger fires. */
export function recordAutonomyScan(
  state: AutonomyRuntimeState,
  trigger: AutonomyTriggerKind,
  now: Date,
): AutonomyRuntimeState {
  const today = localDateStamp(now);
  const used = state.dailyScanDate === today ? Math.max(0, state.dailyScanCount) : 0;
  return {
    ...state,
    lastTriggerKind: trigger,
    lastTriggerAtMs: now.getTime(),
    dailyScanDate: today,
    dailyScanCount: used + 1,
    // The morning look already saw the project. A workspace scan must wait
    // out the same quiet period, or the two fire one after the other.
    lastWorkspaceTriggerMs: now.getTime(),
    ...(trigger === "daily_first_active" ? { lastDailyDate: today } : {}),
  };
}

function safeStorage(): Storage | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage : null;
  } catch {
    return null;
  }
}

function cleanLines(input: unknown, fallback: string[]): string[] {
  if (!Array.isArray(input)) return [...fallback];
  const lines = input.map((line) => String(line).trim()).filter(Boolean);
  return lines.length > 0 ? lines : [...fallback];
}

export function loadAutonomyConfig(locale: "zh" | "en" = "zh"): AutonomyConfig {
  const fallback = defaultAutonomyConfig(locale);
  const store = safeStorage();
  if (!store) return fallback;
  try {
    const raw = store.getItem(AUTONOMY_CONFIG_KEY);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<AutonomyConfig> & { principles?: unknown };
    const charter: AutonomyCharter = parsed.charter
      ? {
          worldview: cleanLines(parsed.charter.worldview, fallback.charter.worldview),
          values: cleanLines(parsed.charter.values, fallback.charter.values),
          conduct: cleanLines(parsed.charter.conduct, fallback.charter.conduct),
        }
      : fallback.charter;

    return {
      enabled: parsed.enabled === true,
      trustLevel: parsed.trustLevel === "draft_ready" ? "draft_ready" : "propose_only",
      dailyScanLimit: clampDailyScanLimit(parsed.dailyScanLimit),
      charter,
      customNote: typeof parsed.customNote === "string" ? parsed.customNote : "",
      triggers: {
        dailyFirstActive: parsed.triggers?.dailyFirstActive !== false,
        workspaceChanges: parsed.triggers?.workspaceChanges !== false,
      },
      quietHours: {
        enabled: parsed.quietHours?.enabled !== false,
        startHhmm:
          typeof parsed.quietHours?.startHhmm === "string" && parsed.quietHours.startHhmm.trim()
            ? parsed.quietHours.startHhmm.trim()
            : fallback.quietHours.startHhmm,
        endHhmm:
          typeof parsed.quietHours?.endHhmm === "string" && parsed.quietHours.endHhmm.trim()
            ? parsed.quietHours.endHhmm.trim()
            : fallback.quietHours.endHhmm,
      },
    };
  } catch {
    return fallback;
  }
}

export function saveAutonomyConfig(config: AutonomyConfig): void {
  const store = safeStorage();
  if (!store) return;
  try {
    store.setItem(AUTONOMY_CONFIG_KEY, JSON.stringify(config));
  } catch {
    /* ignore storage quota failures */
  }
}

export function loadAutonomyState(): AutonomyRuntimeState {
  const fallback = defaultAutonomyState();
  const store = safeStorage();
  if (!store) return fallback;
  try {
    const raw = store.getItem(AUTONOMY_STATE_KEY);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<AutonomyRuntimeState>;
    return {
      lastDailyDate: typeof parsed.lastDailyDate === "string" ? parsed.lastDailyDate : "",
      lastWorkspaceTriggerMs:
        typeof parsed.lastWorkspaceTriggerMs === "number" ? parsed.lastWorkspaceTriggerMs : 0,
      lastTriggerKind:
        parsed.lastTriggerKind === "daily_first_active" ||
        parsed.lastTriggerKind === "workspace_changes"
          ? parsed.lastTriggerKind
          : null,
      lastTriggerAtMs: typeof parsed.lastTriggerAtMs === "number" ? parsed.lastTriggerAtMs : 0,
      dailyScanDate: typeof parsed.dailyScanDate === "string" ? parsed.dailyScanDate : "",
      dailyScanCount: typeof parsed.dailyScanCount === "number" ? Math.max(0, parsed.dailyScanCount) : 0,
    };
  } catch {
    return fallback;
  }
}

export function saveAutonomyState(state: AutonomyRuntimeState): void {
  const store = safeStorage();
  if (!store) return;
  try {
    store.setItem(AUTONOMY_STATE_KEY, JSON.stringify(state));
  } catch {
    /* ignore storage quota failures */
  }
}

export function loadAutonomyLog(): AutonomyCheckEntry[] {
  const store = safeStorage();
  if (!store) return [];
  try {
    const raw = store.getItem(AUTONOMY_LOG_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.flatMap((item) => {
      if (!item || typeof item !== "object") return [];
      const row = item as Partial<AutonomyCheckEntry>;
      if (typeof row.atMs !== "number" || typeof row.reason !== "string") return [];
      if (row.kind !== "look" && row.kind !== "scan") return [];
      const entry: AutonomyCheckEntry = { atMs: row.atMs, kind: row.kind, reason: row.reason };
      if (typeof row.detail === "string" && row.detail.trim()) entry.detail = row.detail.trim();
      return [entry];
    });
  } catch {
    return [];
  }
}

export function saveAutonomyLog(entries: AutonomyCheckEntry[]): void {
  const store = safeStorage();
  if (!store) return;
  try {
    store.setItem(AUTONOMY_LOG_KEY, JSON.stringify(entries.slice(0, AUTONOMY_LOG_LIMIT)));
  } catch {
    /* ignore storage quota failures */
  }
}

/** Newest first. Repeating the same look refreshes its time instead of adding another line. */
export function appendAutonomyCheck(
  prev: AutonomyCheckEntry[],
  entry: AutonomyCheckEntry,
  limit = AUTONOMY_LOG_LIMIT,
): AutonomyCheckEntry[] {
  const last = prev[0];
  if (last && last.kind === entry.kind && last.reason === entry.reason && last.detail === entry.detail) {
    return [{ ...entry }, ...prev.slice(1)].slice(0, limit);
  }
  return [entry, ...prev].slice(0, limit);
}

function formatCheckClock(atMs: number): string {
  const date = new Date(atMs);
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

/** One plain sentence for the autonomy card and the collapsed check log. */
export function formatAutonomyCheckSentence(entry: AutonomyCheckEntry, zh: boolean): string {
  const time = formatCheckClock(entry.atMs);
  const detail = (entry.detail || "").trim();
  if (zh) {
    switch (entry.reason) {
      case "disabled":
        return `${time} 未开启，只按排期运行。`;
      case "not_signed_in":
        return `${time} 还没登录，先登录才能帮你看。`;
      case "quiet_hours":
        return "晚上不打扰，明早 8 点后再看。";
      case "pending_plan":
        return "还有建议等你确认，先不再扫。";
      case "busy":
      case "scan_daily":
      case "scan_workspace":
        return `${time} 正在看今天该做什么。`;
      case "unchanged":
        return `${time} 看过，项目没有新改动。`;
      case "baseline":
        return `${time} 看过，先记住现在的样子。有新改动再仔细看。`;
      case "no_project":
        return `${time} 看过，还没有打开的项目。`;
      case "workspace_cooldown":
        return `${time} 看过，项目有改动，90 分钟后再仔细看。`;
      case "already_today":
        return `${time} 今天已经巡检过。`;
      case "daily_limit_reached":
        return `${time} 今日自动巡检次数已用完，明天继续（也可以随时手动点看看）。`;
      case "scan_ok":
        return `${time} 巡检完成，建议已放进「待你确认」。`;
      case "scan_empty":
        return `${time} 看过，今天没有值得打扰你的事。`;
      case "scan_failed":
        return detail ? `${time} 巡检没做成。${detail}` : `${time} 巡检没做成。`;
      default:
        return `${time} 看过。`;
    }
  }
  switch (entry.reason) {
    case "disabled":
      return `${time} Off. It only runs your schedules.`;
    case "not_signed_in":
      return `${time} Sign in first, then it can look.`;
    case "quiet_hours":
      return "Quiet until 8:00. It will look again in the morning.";
    case "pending_plan":
      return "Suggestions are waiting for you, so it will not look again yet.";
    case "busy":
    case "scan_daily":
    case "scan_workspace":
      return `${time} Looking at what is worth doing today.`;
    case "unchanged":
      return `${time} Looked. This project has no new changes.`;
    case "baseline":
      return `${time} Looked. Remembered how the project looks now. It will look closely when something new changes.`;
    case "no_project":
      return `${time} Looked. No project is open.`;
    case "workspace_cooldown":
      return `${time} Looked. The project changed; it will look closely again in 90 minutes.`;
    case "already_today":
      return `${time} Already checked today.`;
    case "daily_limit_reached":
      return `${time} Daily automatic check limit reached. You can still check manually anytime.`;
    case "scan_ok":
      return `${time} Check finished. Suggestions are in Waiting for you.`;
    case "scan_empty":
      return `${time} Looked. Nothing worth interrupting you about today.`;
    case "scan_failed":
      return detail ? `${time} The check did not finish. ${detail}` : `${time} The check did not finish.`;
    default:
      return `${time} Looked.`;
  }
}

export function localDateStamp(now: Date): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

/**
 * Render the three-layer operating charter (Worldview, Values, Code of Conduct)
 * plus any custom user note into a structured prompt section for proactive runs.
 */
export function buildAutonomyPrinciplesPrompt(config: AutonomyConfig): string {
  const worldview = config.charter.worldview.map((s) => s.trim()).filter(Boolean);
  const values = config.charter.values.map((s) => s.trim()).filter(Boolean);
  const conduct = config.charter.conduct.map((s) => s.trim()).filter(Boolean);
  const note = config.customNote.trim();
  if (worldview.length === 0 && values.length === 0 && conduct.length === 0 && !note) return "";

  const parts: string[] = ["【主动助手宪章 — 请严格按以下世界观、价值观与行为准则做判断】"];
  if (worldview.length > 0) {
    parts.push("一、世界观：");
    worldview.forEach((line, idx) => parts.push(`${idx + 1}. ${line}`));
  }
  if (values.length > 0) {
    parts.push("二、价值观：");
    values.forEach((line, idx) => parts.push(`${idx + 1}. ${line}`));
  }
  if (conduct.length > 0) {
    parts.push("三、行为准则：");
    conduct.forEach((line, idx) => parts.push(`${idx + 1}. ${line}`));
  }
  if (note) {
    parts.push(`用户额外偏好：${note}`);
  }
  return parts.join("\n");
}

export type AutoTriggerDecision =
  | { shouldRun: true; trigger: AutonomyTriggerKind; reason: string }
  | { shouldRun: false; reason: string };

/**
 * Pure decision table for automatic proactive triggers.
 * Enforces opt-in, quiet hours, pending-plan deduplication, and cooldowns.
 */
export function decideAutoTrigger(opts: {
  config: AutonomyConfig;
  state: AutonomyRuntimeState;
  now: Date;
  hasPendingPlan: boolean;
  busy: boolean;
  workspaceChanged: boolean;
  cooldownMs?: number;
}): AutoTriggerDecision {
  const { config, state, now, hasPendingPlan, busy, workspaceChanged } = opts;
  if (!config.enabled) {
    return { shouldRun: false, reason: "autonomy_disabled" };
  }
  if (busy) {
    return { shouldRun: false, reason: "busy" };
  }
  if (hasPendingPlan) {
    return { shouldRun: false, reason: "pending_plan_exists" };
  }
  if (isWithinQuietHours(config.quietHours, now)) {
    return { shouldRun: false, reason: "quiet_hours" };
  }
  if (remainingDailyScans(config, state, now) <= 0) {
    return { shouldRun: false, reason: "daily_limit_reached" };
  }

  const today = localDateStamp(now);
  if (config.triggers.dailyFirstActive && state.lastDailyDate !== today) {
    return {
      shouldRun: true,
      trigger: "daily_first_active",
      reason: "first_active_today",
    };
  }

  const cooldown = opts.cooldownMs ?? WORKSPACE_TRIGGER_COOLDOWN_MS;
  if (config.triggers.workspaceChanges && workspaceChanged) {
    const lastLookMs = Math.max(state.lastWorkspaceTriggerMs, state.lastTriggerAtMs);
    if (now.getTime() - lastLookMs >= cooldown) {
      return {
        shouldRun: true,
        trigger: "workspace_changes",
        reason: "workspace_changed",
      };
    }
    return { shouldRun: false, reason: "workspace_cooldown" };
  }

  return { shouldRun: false, reason: "idle" };
}

/**
 * A first look only remembers the project. It is not a change, so it must
 * not start another assistant run.
 */
export function workspaceWatchShouldScan(signal: { changed: boolean; reason: string }): boolean {
  if (signal.reason === "first_run") return false;
  return signal.changed;
}
