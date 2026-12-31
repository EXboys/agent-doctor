import { formatPermissionDetail, HAND_MISSING_PHASE, preferPlainSummary, stripMarkdown } from "../chat/format";
import type { PromptSessionEvent } from "../chat/types";
import { looksLikeBrowserToolCall } from "../chat/verify";
import { planShort, type PlanStep } from "../plan";

export type IslandPendingKind = "choice" | "line" | "secret" | "options";

export type IslandPending = {
  kind: IslandPendingKind;
  requestId: string;
  sessionId: string;
  title: string;
  detail: string;
  inputJson?: string;
  /** What the assistant wants to run, e.g. Edit or Bash. */
  tool?: string;
};

/** How the last turn ended. Empty while a turn is still going. */
export type IslandOutcome = "" | "ok" | "failed" | "stopped";

/** What the short top bar should emphasize. */
export type IslandTone = "" | "working" | "waiting" | "done" | "failed" | "stopped";

export type IslandTrack = {
  active: boolean;
  browser: boolean;
  detail: string;
  /** Latest words from the assistant. Kept after the turn ends. */
  spoken: string;
  /** The last thing the user sent. Kept after the turn ends. */
  sent: string;
  pending: IslandPending | null;
  outcome: IslandOutcome;
};

export type IslandLabels = {
  idle: string;
  browser: string;
  working: string;
  needsConfirm: string;
  needsReply: string;
  needsAnswer: string;
};

export type IslandSnapshot = {
  active: boolean;
  browser: boolean;
  composing: boolean;
  title: string;
  detail: string;
  /** How many conversations the expanded card should make room for. */
  rows: number;
  pending: IslandPending | null;
  /** Absent until a turn is running. Default on. */
  hideWhenIdle: boolean;
  /** The turn just finished, so the bar stays a moment longer. */
  lingering: boolean;
  /** working, waiting, done, failed, or stopped. Empty when idle. */
  tone: IslandTone;
};

export type IslandView = {
  shown: boolean;
  expanded: boolean;
  title: string;
  detail: string;
  attention: boolean;
  pending: IslandPending | null;
  tone?: IslandTone | string;
  computerHud?: boolean;
};

export function emptyIslandTrack(): IslandTrack {
  return { active: false, browser: false, detail: "", spoken: "", sent: "", pending: null, outcome: "" };
}

const READ_LIMIT = 4000;

function tidy(text: string): string {
  return text
    .replace(/\r\n/g, "\n")
    .split("\n")
    .map((line) => line.replace(/[ \t]+/g, " ").trimEnd())
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function clipStart(text: string, max = READ_LIMIT): string {
  const one = tidy(text);
  if (!one) return "";
  if (one.length <= max) return one;
  return `${one.slice(0, max - 1)}…`;
}

function clipEnd(text: string, max = READ_LIMIT): string {
  const one = tidy(text);
  if (!one) return "";
  if (one.length <= max) return one;
  return `…${one.slice(one.length - (max - 1))}`;
}

/** Last user line, plus the reply that came after it. */
export function latestExchange(messages: { role: string; content: string }[]): {
  sent: string;
  spoken: string;
} {
  let sentIdx = -1;
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    if (messages[i]?.role === "user" && messages[i].content.trim()) {
      sentIdx = i;
      break;
    }
  }
  if (sentIdx < 0) return { sent: "", spoken: "" };
  let spoken = "";
  for (let i = messages.length - 1; i > sentIdx; i -= 1) {
    if (messages[i]?.role === "assistant" && messages[i].content.trim()) {
      spoken = messages[i].content;
      break;
    }
  }
  return { sent: clipStart(messages[sentIdx].content), spoken: clipStart(spoken) };
}

export function rememberIslandSent(track: IslandTrack, text: string): IslandTrack {
  const sent = clipStart(text);
  if (!sent || sent === track.sent) return track;
  return { ...track, sent, spoken: "" };
}

function shorten(message: string): string {
  const one = message.replace(/\s+/g, " ").trim();
  if (!one) return "";
  return one.length > 72 ? `${one.slice(0, 72)}…` : one;
}

function pendingKind(mode: string | undefined): IslandPendingKind {
  if (mode === "line") return "line";
  if (mode === "secret") return "secret";
  if (mode === "options") return "options";
  return "choice";
}

function browserNoise(message: string): boolean {
  return looksLikeBrowserToolCall(message);
}

export function reduceIslandTrack(track: IslandTrack, event: PromptSessionEvent): IslandTrack {
  switch (event.type) {
    case "started":
      return { ...track, active: true, browser: false, detail: "", spoken: "", pending: null, outcome: "" };
    case "status": {
      if (event.phase === HAND_MISSING_PHASE) return { ...track, active: true };
      const browser = track.browser || browserNoise(event.message);
      const nextDetail = browserNoise(event.message) ? track.detail : shorten(event.message);
      return {
        ...track,
        active: true,
        browser,
        detail: nextDetail || track.detail,
      };
    }
    case "delta":
    case "stdout_line": {
      const chunk = event.type === "delta" ? event.text : event.line;
      if (browserNoise(chunk)) {
        return { ...track, active: true, browser: true };
      }
      const spoken = clipEnd(`${track.spoken}${chunk}`);
      return {
        ...track,
        active: true,
        spoken: spoken || track.spoken,
      };
    }
    case "permission_request": {
      const summary = formatPermissionDetail(event.detail).summary;
      const browser =
        track.browser || browserNoise(event.tool_name) || browserNoise(event.detail);
      return {
        ...track,
        active: true,
        browser,
        detail: summary || track.detail,
        pending: {
          kind: pendingKind(event.input_mode),
          requestId: event.request_id,
          sessionId: event.session_id,
          title: "",
          detail: summary,
          inputJson: event.input_json,
          tool: event.tool_name,
        },
      };
    }
    case "permission_resolved":
      if (track.pending?.requestId !== event.request_id) return track;
      return { ...track, pending: null };
    case "plan":
      return track;
    case "completed":
      return {
        active: false,
        browser: false,
        detail: "",
        spoken: track.spoken || clipStart(preferPlainSummary(event.summary ?? "")),
        sent: track.sent,
        pending: null,
        outcome: islandOutcome(event.status),
      };
    default:
      return track;
  }
}

export function islandTitle(track: IslandTrack, labels: IslandLabels): string {
  if (!track.active) return labels.idle;
  if (track.pending?.kind === "choice") return labels.needsConfirm;
  if (track.pending?.kind === "line" || track.pending?.kind === "secret") return labels.needsReply;
  if (track.pending?.kind === "options") return labels.needsAnswer;
  if (track.browser) return labels.browser;
  return labels.working;
}

const AGENT_NAMES: Record<string, { name: string; badge: string }> = {
  "claude-code": { name: "Claude Code", badge: "Claude" },
  codex: { name: "Codex", badge: "Codex" },
  hermes: { name: "Hermes", badge: "Hermes" },
  openclaw: { name: "OpenClaw", badge: "OpenClaw" },
  "deepseek-harness": { name: "DeepSeek", badge: "DeepSeek" },
  pi: { name: "Pi", badge: "Pi" },
  zcode: { name: "ZCode", badge: "ZCode" },
  qoder: { name: "Qoder", badge: "Qoder" },
  cursor: { name: "Cursor", badge: "Cursor" },
  workbuddy: { name: "WorkBuddy", badge: "WorkBuddy" },
  acp: { name: "ACP", badge: "ACP" },
  antigravity: { name: "Antigravity", badge: "Antigravity" },
  doctor: { name: "Agent Doctor", badge: "Doctor" },
};

export type IslandSessionSource = {
  id: string;
  runtime: string;
  title: string;
  updatedAt: number;
  messages: { role: string; content: string }[];
  plan?: PlanStep[];
  /** Human-readable project / workspace label. */
  project?: string;
  /** Per-session live state when running in parallel in Ask. */
  working?: boolean;
  needsYou?: boolean;
  liveSpoken?: string;
};

export type IslandTurn = {
  role: "user" | "assistant";
  content: string;
};

export type IslandRow = {
  id: string;
  agent: string;
  badge: string;
  runtime: string;
  project?: string;
  preview: string;
  sent: string;
  spoken: string;
  turns?: IslandTurn[];
  at: number;
  current: boolean;
  needsYou: boolean;
  /** This conversation is the one turn that is running. */
  working: boolean;
  plan?: PlanStep[];
  /** Was still running when the app restarted. */
  interrupted?: boolean;
  /** Recently finished turn surfaced as an outcome card. */
  outcome?: IslandOutcome;
};

function agentOf(runtime: string): { name: string; badge: string } {
  return AGENT_NAMES[runtime] ?? { name: runtime || "助手", badge: runtime || "助手" };
}

function clipPreview(line: string): string {
  if (!line) return "";
  return line.length > 42 ? `${line.slice(0, 42)}…` : line;
}

function previewLine(title: string, sent: string): string {
  const line = (title.trim() || sent).split("\n")[0]?.trim() ?? "";
  return clipPreview(line);
}

/** The outcome, not the original request. "收到密钥了（已按你的要求…）" → "收到密钥了". */
function leadSentence(text: string): string {
  const line = text
    .split("\n")
    .map((part) => part.trim())
    .find(Boolean);
  if (!line) return "";
  const plain = stripMarkdown(line);
  const cut = plain.split(/[。！？!?（(]/)[0]?.trim() ?? "";
  return cut || plain;
}

const ROW_CAP = 20;
const TURN_CAP = 12;
const TURN_CHARS_CAP = 2000;

function clipTurnContent(text: string): string {
  const trimmed = text.trim();
  return trimmed.length > TURN_CHARS_CAP ? `${trimmed.slice(0, TURN_CHARS_CAP)}…` : trimmed;
}

function recentTurns(
  messages: { role: string; content: string }[],
  exchange: { sent: string; spoken: string },
  live: { sent: string; spoken: string },
  hasLive: boolean,
): IslandTurn[] {
  const turns: IslandTurn[] = [];
  for (const m of messages) {
    if (m.role !== "user" && m.role !== "assistant") continue;
    const content = clipTurnContent(m.content);
    if (!content) continue;
    turns.push({ role: m.role, content });
  }
  const sliced = turns.slice(-TURN_CAP);
  if (!hasLive) return sliced;
  const liveSent = clipTurnContent(live.sent);
  const liveSpoken = clipTurnContent(live.spoken);
  if (liveSent && liveSent !== clipTurnContent(exchange.sent)) {
    sliced.push({ role: "user", content: liveSent });
    if (liveSpoken) sliced.push({ role: "assistant", content: liveSpoken });
  } else if (liveSpoken) {
    const last = sliced[sliced.length - 1];
    if (last?.role === "assistant") last.content = liveSpoken;
    else sliced.push({ role: "assistant", content: liveSpoken });
  }
  return sliced.slice(-TURN_CAP);
}

/** Recent conversations for the expanded island. Live text wins for the running/open one. */
export function buildIslandRows(
  sessions: IslandSessionSource[],
  activeId: string,
  live: { sent: string; spoken: string } = { sent: "", spoken: "" },
  opts: { now?: number; needsYouId?: string; workingId?: string } = {},
): IslandRow[] {
  const needsYouId = opts.needsYouId ?? "";
  const workingId = opts.workingId ?? "";
  const liveTargetId = workingId || needsYouId || activeId;
  return [...sessions]
    .map((session) => {
      const messages = session.messages ?? [];
      const exchange = latestExchange(messages);
      const current = Boolean(activeId) && session.id === activeId;
      const isLiveTarget = Boolean(liveTargetId) && session.id === liveTargetId;
      let sent = exchange.sent;
      let spoken = exchange.spoken;
      const sessionLiveSpoken = session.liveSpoken?.trim() ?? "";
      if (isLiveTarget && live.sent) {
        sent = live.sent;
        spoken = live.sent === exchange.sent ? live.spoken || exchange.spoken : live.spoken;
      } else if (isLiveTarget && live.spoken) {
        spoken = live.spoken;
      } else if (sessionLiveSpoken) {
        spoken = sessionLiveSpoken;
      }
      const rowLive = isLiveTarget
        ? live
        : sessionLiveSpoken
          ? { sent: "", spoken: sessionLiveSpoken }
          : { sent: "", spoken: "" };
      const turns = recentTurns(
        messages,
        exchange,
        rowLive,
        isLiveTarget || Boolean(sessionLiveSpoken),
      );
      const agent = agentOf(session.runtime);
      const needsYou = Boolean(session.needsYou) || (Boolean(needsYouId) && session.id === needsYouId);
      const working =
        !needsYou && (Boolean(session.working) || (Boolean(workingId) && session.id === workingId));
      const done = needsYou ? "" : leadSentence(spoken);
      const project = session.project?.trim() || undefined;
      return {
        id: session.id,
        agent: agent.name,
        badge: agent.badge,
        runtime: session.runtime,
        project,
        preview: clipPreview(done) || previewLine(session.title, sent),
        sent,
        spoken,
        turns: turns.length ? turns : undefined,
        at: session.updatedAt,
        current,
        needsYou,
        working,
        plan: session.plan?.length ? session.plan.slice(0, 24) : undefined,
      };
    })
    .filter((row) => Boolean(row.needsYou || row.working || row.sent || row.spoken))
    .sort((a, b) => rowRank(b) - rowRank(a) || b.at - a.at)
    .slice(0, ROW_CAP);
}

function rowRank(row: IslandRow): number {
  if (row.needsYou) return 2;
  if (row.working) return 1;
  return 0;
}

function chipTitle(track: IslandTrack, status: string, current: IslandRow | undefined): string {
  const who = current?.badge || current?.agent || "";
  // The Windows bar is one short line. Lead with the state so it is not cut off.
  if (track.pending || track.active) return status;
  const bit = current?.preview ?? "";
  if (who && bit) {
    const short = bit.length > 10 ? `${bit.slice(0, 10)}…` : bit;
    return `${who} · ${short}`;
  }
  return who || status;
}

function visibleDetail(track: IslandTrack): string {
  if (track.pending?.detail) return track.pending.detail;
  const sent = track.sent.trim();
  const spoken = track.spoken.trim();
  if (sent && spoken && sent !== spoken) return `${sent}\u0001${spoken}`;
  return spoken || sent || track.detail.trim();
}

export type IslandProactiveProposal = {
  proposalId: string;
  title: string;
  reason: string;
  category?: "project" | "knowledge" | "memory" | "skill";
  expectedValue?: string;
  permission: "readonly" | "write_with_backup";
  riskLevel?: "low" | "medium" | "high";
  riskNote?: string;
  hasDraft?: boolean;
};

export type IslandProactivePlan = {
  planId: string;
  date: string;
  projectName: string | null;
  proposals: IslandProactiveProposal[];
};

export type IslandProactiveHint = {
  count: number;
  title: string;
  plan?: IslandProactivePlan;
};

export function islandSnapshot(
  track: IslandTrack,
  labels: IslandLabels,
  composing: boolean,
  rows: IslandRow[] = [],
  proactive?: IslandProactiveHint,
): IslandSnapshot {
  const status = islandTitle(track, labels);
  const pending = track.pending ? { ...track.pending, title: status } : null;
  const current = rows.find((row) => row.needsYou) ?? rows.find((row) => row.current);
  const hasProactive = !track.active && !track.pending && Boolean(proactive && proactive.count > 0);
  const title = hasProactive && proactive ? proactive.title : chipTitle(track, status, current);
  const planned = rows.find((row) => row.working) ?? rows.find((row) => row.needsYou);
  const withPlan =
    track.active && planned?.plan?.length ? `${title} ${planShort(planned.plan)}` : title;
  const payload =
    rows.length > 0 || proactive?.plan
      ? JSON.stringify({
          v: 1,
          rows,
          ...(proactive?.plan ? { proactivePlan: proactive.plan } : {}),
        })
      : visibleDetail(track);
  return {
    active: track.active,
    browser: track.browser,
    composing,
    title: withPlan,
    detail: payload,
    rows: Math.max(1, rows.length + (proactive?.plan ? 1 : 0)),
    pending,
    hideWhenIdle: false,
    lingering: false,
    tone: hasProactive ? "waiting" : islandTone(track),
  };
}

export function islandOutcome(status: "succeeded" | "failed" | "cancelled" | "timed_out"): IslandOutcome {
  if (status === "succeeded") return "ok";
  if (status === "cancelled") return "stopped";
  return "failed";
}

export function islandTone(track: IslandTrack): IslandTone {
  if (track.pending) return "waiting";
  if (track.active) return "working";
  return "";
}

/** The sentence the bar keeps for a few seconds after a turn ends. */
export function islandLinger(
  track: IslandTrack,
  done: string,
  failed: string,
  stopped: string,
): { title: string; tone: IslandTone } {
  if (track.outcome === "failed") return { title: failed, tone: "failed" };
  if (track.outcome === "stopped") return { title: stopped, tone: "stopped" };
  return { title: done, tone: "done" };
}
