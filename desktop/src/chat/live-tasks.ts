/**
 * Jobs handed over by voice. The live call passes the person's words here; the
 * chat runs them like any other message and reports back, so the talk can go on.
 */
import { t } from "../i18n";
import type { LiveTaskState } from "../ipc";
import type { StopResult, SteerResult } from "./send";
import type { FollowDraft } from "./follow-queue";
import { plainRunningToolText } from "./format";
import type { ChatSession, PromptSessionEvent, ToolStep } from "./types";
import { summarizeForSpeech } from "./voice/route";

export type LiveTaskRequest = {
  id: string;
  action: string;
  request: string;
  /** Only an explicit follow-up continues the current chat for start_task. */
  continueCurrent?: boolean;
  continue_current?: boolean;
};
export type LiveTaskReply = { output: Record<string, unknown>; isError?: boolean };

export type LiveTaskDeps = {
  activeId: () => string;
  /** Opens a fresh chat with the same settings and returns its id. */
  createSession?: (fromId: string) => string;
  /** True when no more chats can start working at the same time. */
  atCapacity?: () => boolean;
  sessionById: (id: string) => ChatSession | undefined;
  isRunning: (id: string) => boolean;
  /** Settles when the turn ends, or right away when it could not start. */
  send: (draft: FollowDraft) => Promise<string>;
  queue: (draft: FollowDraft) => void;
  queuedCount: (id: string) => number;
  steer: (id: string, text: string) => Promise<SteerResult>;
  stop: (id: string) => Promise<StopResult>;
  report: (state: LiveTaskState, text: string, speech: string) => void;
  wait?: (ms: number) => Promise<void>;
  now?: () => number;
  /** Local zero-model fast path. handled: false when it does not apply. */
  tryInstant?: (request: string) => Promise<{ handled: boolean; answer: string }>;
  /** Writes a finished local action into the chat so the person can see it. */
  recordInstant?: (sessionId: string, request: string, answer: string) => void;
  /** Answers a waiting permission card. `sessionId` is the chat, not the backend run. */
  resolvePermission?: (
    sessionId: string,
    requestId: string,
    allow: boolean,
    text?: string,
  ) => Promise<boolean>;
};

/** Spoken allow / deny while a live task is waiting on a confirmation card. */
export function voicePermissionDecision(request: string): "allow" | "deny" | null {
  const compact = request
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[\s，。！？、；：,.!?;…]+/g, "");
  const stripped = compact.replace(/^(?:嗯|那么|那|请你|请|麻烦你|麻烦|那就)+/, "");
  const spoken = stripped || compact;
  if (!spoken) return null;
  if (
    /^(?:拒绝|不要|不行|不可以|别做|别打开|取消|否|不用|先不要|不要了)$/.test(spoken) ||
    /^(?:no|deny|reject|don't|donot|cancel)$/.test(spoken)
  ) {
    return "deny";
  }
  if (
    /^(?:确认|允许|同意|可以|好|好的|好吧|行|是|是的|继续|做吧|批准|全部允许|都允许|允许全部)$/.test(spoken) ||
    /^(?:yes|ok|okay|allow|confirm|goahead|approve)$/.test(spoken)
  ) {
    return "allow";
  }
  return null;
}

export type LiveTaskStep = {
  id: string;
  label: string;
  status: "running" | "done" | "failed";
  at: number;
};

export type LiveTaskView = {
  id: string;
  sessionId: string;
  request: string;
  sending: boolean;
  state: Exclude<LiveTaskState, "idle"> | "stopped";
  step: string;
  steps: LiveTaskStep[];
  result: string;
  queued: string[];
  startedAt: number;
  updatedAt: number;
};

type Task = {
  id: string;
  sessionId: string;
  request: string;
  sending: boolean;
  state: Exclude<LiveTaskState, "idle"> | "stopped";
  /** Said while this one ran, and waiting for their turn. */
  next: string[];
  step: string;
  steps: LiveTaskStep[];
  result: string;
  /** The old turn was stopped only to make room for the correction. */
  restarting: boolean;
  /** How the turn ended while a correction was on its way. */
  endedMeanwhile: string | null;
  waitingFor: string | null;
  startedAt: number;
  updatedAt: number;
  endedAt?: number;
  lastProgressAt: number;
  lastProgressLabel: string;
  progressCount: number;
};

const SEND_SETTLE_MS = 50;
const SEND_SETTLE_TRIES = 60;
/** Auto-approve answers within this time. Only a card that stays is worth saying. */
const ASK_SETTLE_MS = 1200;
const KEPT_TASKS = 12;
const KEPT_STEPS = 16;
const CHECK_COOLDOWN_MS = 15_000;
/** Only announce mid-task progress when a job runs longer than this. */
const PROGRESS_FIRST_AFTER_MS = 6_000;
/** Minimum gap between two mid-task voice progress notices. */
const PROGRESS_MIN_GAP_MS = 9_000;
/** Cap mid-task progress notices so long jobs stay calm and concise. */
const PROGRESS_MAX_COUNT = 3;

function formatStepLabel(step: ToolStep): string {
  const plain = plainRunningToolText(step).replace(/\s+/g, " ").trim();
  if (plain) return plain;
  return (step.title || step.name || "").replace(/\s+/g, " ").trim();
}

function formatProgressSpeech(label: string): string {
  const cleaned = label.replace(/[…\.。!！?？]+$/g, "").trim();
  if (!cleaned) return "";
  // Skip raw paths or technical identifiers so beginners only hear plain words.
  if (/[\\/]/.test(cleaned) || /^[a-z0-9_.-]+$/i.test(cleaned)) return "";
  const clipped = cleaned.length > 22 ? cleaned.slice(0, 22).trim() : cleaned;
  const hasCjk = /[\u4e00-\u9fff]/.test(clipped);
  return `${clipped}${hasCjk ? "。" : "."}`;
}

function normalizeStepStatus(status: string | undefined): LiveTaskStep["status"] {
  if (status === "failed" || status === "error") return "failed";
  if (status === "done" || status === "succeeded" || status === "completed") return "done";
  return "running";
}

/** Long requests are treated as instructions: a missed status check is safer than a swallowed change. */
const PROGRESS_QUERY_MAX_CHARS = 60;

const zhDone = ["做", "做好", "做完", "好", "完成", "完事", "搞定", "弄好", "弄完", "处理完", "算完", "算好", "结束"];
const zhDoneEndings = ["了吗", "了么", "了没有", "了没", "没有", "没"];
const zhWhere = ["到", "做到", "做到了", "进行到", "进行到了", "跑到", "跑到了"];

const ZH_PROGRESS_QUERIES = [
  ...zhDone.flatMap((verb) =>
    zhDoneEndings.map((ending) => verb + ending),
  ),
  ...zhWhere.flatMap((verb) =>
    ["哪", "哪里", "哪儿", "哪一步", "哪步", "哪个步骤", "第几步"].flatMap((where) => [verb + where, verb + where + "了"]),
  ),
  "进度", "的进度", "状态", "的状态", "进度怎么样", "进度怎么样了", "进度如何", "进度怎样", "进度怎样了", "进度如何了", "进度到哪了", "进度到哪里了", "进度到哪一步了",
  "进度是多少", "进度多少了", "进度百分之多少", "的进度怎么样", "的进度如何", "进展如何", "进展怎么样", "进展怎么样了", "有进展吗", "有进展没", "有进展了吗", "有没有进展",
  "查进度", "查一下进度", "查下进度", "查询进度", "查看进度", "检查进度", "看看进度", "看下进度", "看一下进度", "问一下进度", "汇报进度", "汇报一下进度",
  "报告一下进度", "说说进度", "查一下状态", "查看状态", "查询状态", "看看状态", "问进度", "检查任务进度", "怎么样了", "怎样了", "进行得怎么样", "进行得怎么样了",
  "进行得如何", "做得怎么样", "做得怎么样了", "做得如何", "什么情况", "啥情况", "是什么情况", "什么状态", "啥状态", "是什么状态", "状态如何", "状态怎么样",
  "有结果了吗", "有结果吗", "有结果没", "有结果了没", "有结果没有", "有没有结果", "有结果了没有", "结果出来了吗", "结果出来没", "结果出来了没", "结果出来没有",
  "结果出来了没有", "结果有了吗", "结果有了没", "出来了吗", "出来没", "出来了没", "出来没有", "出来了没有", "还在跑吗", "还在跑没", "还在做吗", "还在运行吗",
  "还在处理吗", "还在进行吗", "还在忙吗", "还在继续吗", "在做什么", "在做啥", "在干嘛", "在干什么", "正在做什么", "正在干嘛", "卡住了吗", "卡住了没", "卡住了没有",
  "卡住没", "卡住没有", "卡了吗", "卡了没", "卡住了", "是不是卡住了", "是不是卡住了吗", "是不是卡了", "是否卡住了", "有没有卡住", "是不是还在做", "还没好", "还没好吗",
  "还没好啊", "还没做完", "还没做完吗", "还没完成吗", "怎么还没好", "怎么还没做好", "怎么还没做完", "怎么还没完成", "怎么还没结束", "怎么还没结果", "为什么还没好",
  "为什么还没完成", "怎么这么慢", "怎么那么慢", "为什么这么慢", "怎么这么久", "怎么要这么久", "还要多久", "还需要多久", "要多久", "需要多久", "还要多长时间",
  "还需要多长时间", "还要等多久", "还得等多久", "还要等一会儿吗", "多久能好", "多久能完成", "多久能做完", "多久做好", "多久完成", "什么时候好", "什么时候能好",
  "什么时候完成", "什么时候能完成", "什么时候做完", "什么时候能做完", "快好了吗", "快好了没", "快好了没有", "快完成了吗", "差不多了吗", "好了没好", "完成了没完成",
  "做完没做完",
];

const ZH_PROGRESS_PREFIXES = [
  "喂", "你好", "哈喽", "嗨", "嘿", "嗯", "呃", "额", "诶", "哎", "那个", "请问", "问一下", "我想问一下", "想问一下", "我问一下", "麻烦", "麻烦你",
  "帮我", "帮忙", "给我", "能不能", "能否", "可不可以", "看看", "看一下", "看下", "查一下", "查下", "告诉我", "我想知道", "现在", "目前", "当前",
  "这会儿", "这个", "这个任务", "任务", "这次任务", "这件事", "这个事", "你", "你们", "它", "这边", "大概", "大约", "到底", "的", "hey",
  "hello", "hi",
];

const ZH_PROGRESS_SUFFIXES = ["啊", "呀", "呢", "嘛", "啦", "哦", "喔", "哈", "吗", "谢谢", "谢谢你"];

const EN_PROGRESS_QUERIES = [
  "how is it going", "how's it going", "hows it going", "how are you doing", "how are you getting on",
  "how is the task going", "how's the task going", "how is this going", "how are things going",
  "what's the status", "whats the status", "what is the status", "what's the current status",
  "what is the current status", "what's your status", "what is your status", "what's the progress",
  "whats the progress", "what is the progress", "what's the current progress", "what is the current progress",
  "any update", "any updates", "any news", "any progress", "any result", "any results", "is there any update",
  "is there an update", "are there any updates", "is there any result", "is the result ready",
  "are the results ready", "what's the result", "is it done", "is it done yet", "are you done", "are we done",
  "done yet", "finished yet", "is it finished", "are you finished", "have you finished", "has it finished",
  "did you finish", "did it finish", "is it complete", "is it completed", "is it ready", "almost done",
  "are you almost done", "is it almost done", "how long", "how much longer", "how long will it take",
  "how long does it take", "how long will this take", "how long until it's done", "how long until it is done",
  "why is it taking so long", "why is this taking so long", "still running", "are you still running",
  "is it still running", "still working", "are you still working", "are you still working on it",
  "is it still working", "is it stuck", "are you stuck", "did it get stuck", "did you get stuck",
  "has it stuck", "check progress", "check the progress", "check status", "check the status",
  "check current status", "check the current status", "check the current progress", "check on the task",
  "check the task", "where are we", "where are you", "where are you at", "what are you doing",
  "what are you working on", "status", "status update", "progress", "progress update", "current status",
  "current progress",
];

const EN_PROGRESS_PREFIXES = [
  "hey", "hi", "hello", "please", "so", "um", "uh", "ok", "okay", "well", "can you", "could you", "would you",
  "tell me", "let me know", "i want to know", "give me", "give me a",
];

const EN_PROGRESS_SUFFIXES = [
  "please", "now", "right now", "yet", "thanks", "thank you", "so far", "of the task", "of this task",
  "of the current task", "on the task", "on this task", "for this task",
];

/** Match the entire utterance; nothing outside the listed words may remain. */
function matchesWholeProgressQuery(
  text: string,
  prefixes: readonly string[],
  queries: readonly string[],
  suffixes: readonly string[],
  wordBoundaries: boolean,
): boolean {
  const BEFORE = 1;
  const AFTER = 2;
  const states = new Array<number>(text.length + 1).fill(0);
  states[0] = BEFORE;
  for (let i = 0; i < text.length; i += 1) {
    const state = states[i]!;
    if (!state) continue;
    if (text[i] === " ") {
      states[i + 1]! |= state;
      continue;
    }
    const advance = (phrases: readonly string[], next: number) => {
      for (const phrase of phrases) {
        if (!text.startsWith(phrase, i)) continue;
        const end = i + phrase.length;
        if (wordBoundaries && end < text.length && text[end] !== " ") continue;
        states[end]! |= next;
      }
    };
    if (state & BEFORE) {
      advance(prefixes, BEFORE);
      advance(queries, AFTER);
    }
    if (state & AFTER) {
      advance(suffixes, AFTER);
      advance(queries, AFTER);
    }
  }
  return (states[text.length]! & AFTER) !== 0;
}

/**
 * Whether the person is only asking about the running job's progress or result.
 * The whole sentence must match known, harmless wording; any added instruction,
 * correction or cancellation keeps the normal steering path.
 */
export function isProgressCheckQuery(request: string): boolean {
  const raw = request.normalize("NFKC").trim();
  if (!raw || raw.length > PROGRESS_QUERY_MAX_CHARS) return false;
  const text = raw
    .toLowerCase()
    .replace(/[’‘]/g, "'")
    .replace(/[\s，。！？、；：,.!?;…~“”"「」『』()]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (!text) return false;
  if (/[\u4e00-\u9fff]/.test(text)) {
    // Removing spaces is only safe between Chinese characters or around a greeting.
    const compact = text.replace(/ +/g, (space, offset: number) => {
      const before = text[offset - 1] ?? "";
      const after = text[offset + space.length] ?? "";
      return /[a-z]/.test(before) && /[a-z]/.test(after) ? " " : "";
    });
    return matchesWholeProgressQuery(compact, ZH_PROGRESS_PREFIXES, ZH_PROGRESS_QUERIES, ZH_PROGRESS_SUFFIXES, false);
  }
  return matchesWholeProgressQuery(text, EN_PROGRESS_PREFIXES, EN_PROGRESS_QUERIES, EN_PROGRESS_SUFFIXES, true);
}

const DIRECT_FOLLOW_UP_MS = 5 * 60_000;
const DIRECT_FOLLOW_UP_MAX_CHARS = 60;

/** The person asked to leave the current chat and start a separate one. */
export function asksForNewVoiceChat(request: string): boolean {
  const text = request.normalize("NFKC").trim().toLowerCase();
  if (!text) return false;
  return (
    /新任务|新的任务|另一个任务|另外一个任务|新会话|新的会话|新对话|新的对话|换个话题|另起|不要继续|别继续|不用继续/.test(text) ||
    /\b(new task|another task|new chat|new conversation|different topic|separate task)\b/.test(text)
  );
}

/** Direct voice has no model flag, so only short, explicit references continue a job. */
export function isDirectVoiceFollowUp(request: string): boolean {
  const raw = request.normalize("NFKC").trim();
  if (!raw || Array.from(raw).length > DIRECT_FOLLOW_UP_MAX_CHARS) return false;
  const text = raw.toLowerCase();
  if (asksForNewVoiceChat(raw)) return false;
  const compact = text.replace(/[\s，。！？、；：,.!?;…]+/g, "");
  const zh = compact.replace(/^(?:好的|好吧|嗯|那么|那|请你|请|麻烦你|麻烦)+/, "");
  if (/^(?:继续|接着|再帮我|刚才|刚刚那个|刚刚的|把刚才|将刚才|把刚刚|上面|把上面|将上面|把结果|将结果|顺便|解释一下刚才|解释一下上面)/.test(zh)) {
    return true;
  }
  const english = text.replace(/[,.!?;]+/g, " ").replace(/\s+/g, " ").trim();
  return /^(?:(?:ok|okay|please|now|and) )*(?:continue|go on|carry on|keep going|follow up|the previous|the above|that result|(?:save|send|explain|use|copy|translate|export) (?:that result|the result|the previous|the above|the last result))\b/.test(english);
}

export function createLiveTasks(deps: LiveTaskDeps) {
  const wait = deps.wait ?? ((ms: number) => new Promise<void>((done) => setTimeout(done, ms)));
  const nowMs = deps.now ?? (() => Date.now());
  /** Oldest first. The last open one is what "it" means in the talk. */
  let tasks: Task[] = [];
  let seq = 0;
  let lastCheckSig = "";
  let lastCheckAt = 0;
  const listeners = new Set<() => void>();

  const isOpen = (task: Task) => task.state === "running" || task.state === "needs_you";
  const openTaskIn = (sessionId: string) =>
    [...tasks].reverse().find((task) => task.sessionId === sessionId && isOpen(task));

  function emitChange(): void {
    for (const fn of listeners) {
      try {
        fn();
      } catch {
        /* listener errors must not break voice task tracking */
      }
    }
  }

  function currentStepOf(task: Task): string {
    if (task.state === "needs_you") return t("chat.autonomyVoiceTaskNeedsYouHint");
    const session = deps.sessionById(task.sessionId);
    const plan = session?.plan?.items ?? [];
    const activePlan = plan.find((item) => item.state === "doing") ?? plan.find((item) => item.state === "pending");
    if (activePlan?.text?.trim()) return activePlan.text.trim();
    if (task.step.trim()) return task.step.trim();
    const reply = latestReply(session);
    if (reply) return reply;
    return "";
  }

  function recordStep(task: Task, step: ToolStep): boolean {
    const label = formatStepLabel(step);
    if (!label) return false;
    const status = normalizeStepStatus(step.status);
    const id = step.id || `${label}-${task.steps.length}`;
    const now = Date.now();
    const existing = task.steps.find((item) => item.id === id);
    if (existing) {
      if (existing.label === label && existing.status === status) return false;
      existing.label = label;
      existing.status = status;
      existing.at = now;
    } else {
      for (const prev of task.steps) {
        if (prev.status === "running") prev.status = "done";
      }
      task.steps.push({ id, label, status, at: now });
      if (task.steps.length > KEPT_STEPS) {
        task.steps = task.steps.slice(-KEPT_STEPS);
      }
    }
    task.step = label;
    task.updatedAt = now;
    return true;
  }

  function closeRunningSteps(task: Task, outcome: "done" | "failed"): void {
    for (const item of task.steps) {
      if (item.status === "running") item.status = outcome;
    }
  }

  function list(): LiveTaskView[] {
    return [...tasks]
      .reverse()
      .map((task) => ({
        id: task.id,
        sessionId: task.sessionId,
        request: task.request,
        sending: task.sending,
        state: task.state,
        step: isOpen(task) ? currentStepOf(task) : "",
        steps: task.steps.map((item) => ({ ...item })),
        result: task.result,
        queued: [...task.next],
        startedAt: task.startedAt,
        updatedAt: task.updatedAt,
      }));
  }

  function subscribe(fn: () => void): () => void {
    listeners.add(fn);
    return () => {
      listeners.delete(fn);
    };
  }

  function current(): Task | undefined {
    return [...tasks].reverse().find(isOpen);
  }

  function track(sessionId: string, request: string, sending = false): Task {
    const now = nowMs();
    seq += 1;
    const task: Task = {
      id: `live-task-${now}-${seq}`,
      sessionId,
      request,
      sending,
      state: "running",
      next: [],
      step: "",
      steps: [],
      result: "",
      restarting: false,
      endedMeanwhile: null,
      waitingFor: null,
      startedAt: now,
      updatedAt: now,
      lastProgressAt: 0,
      lastProgressLabel: "",
      progressCount: 0,
    };
    tasks = [...tasks, task].slice(-KEPT_TASKS);
    emitChange();
    return task;
  }

  function maybeAnnounceProgress(task: Task, step: ToolStep): void {
    if (task.state !== "running") return;
    if (normalizeStepStatus(step.status) !== "running") return;
    if (task.progressCount >= PROGRESS_MAX_COUNT) return;
    const now = nowMs();
    if (now - task.startedAt < PROGRESS_FIRST_AFTER_MS) return;
    if (task.lastProgressAt > 0 && now - task.lastProgressAt < PROGRESS_MIN_GAP_MS) return;
    const label = formatStepLabel(step);
    if (!label || label === task.lastProgressLabel) return;
    const speech = formatProgressSpeech(label);
    if (!speech) return;
    task.lastProgressAt = now;
    task.lastProgressLabel = label;
    task.progressCount += 1;
    publish(task, speech);
  }

  function publish(task: Task, speech = ""): void {
    task.sending = false;
    task.updatedAt = Date.now();
    // Another job may still be going; keep showing that one.
    const shown = isOpen(task) ? task : (current() ?? task);
    const state = shown.state === "stopped" ? "idle" : shown.state;
    deps.report(state, state === "idle" ? "" : shown.request, speech);
    emitChange();
  }

  function draft(sessionId: string, text: string): FollowDraft {
    return { id: crypto.randomUUID(), sessionId, text, attachments: [], mentions: [], fromVoice: true };
  }

  function sessionRecentlyActive(sessionId: string): boolean {
    const session = deps.sessionById(sessionId);
    if (!session) return false;
    let latest = 0;
    for (const task of tasks) {
      if (task.sessionId === sessionId && !isOpen(task)) {
        latest = Math.max(latest, task.endedAt ?? task.updatedAt);
      }
    }
    for (const message of session.messages ?? []) {
      if (typeof message.at === "number" && Number.isFinite(message.at)) {
        latest = Math.max(latest, message.at);
      }
    }
    if (!latest) latest = session.updatedAt ?? 0;
    const elapsed = nowMs() - latest;
    return latest > 0 && elapsed >= 0 && elapsed <= DIRECT_FOLLOW_UP_MS;
  }

  function continuesRecentSession(sessionId: string, request: string): boolean {
    // A live call keeps talking in the same chat. Only an explicit new-chat
    // request, a still-running job, or a long pause opens another session.
    if (asksForNewVoiceChat(request) || deps.isRunning(sessionId)) return false;
    return sessionRecentlyActive(sessionId);
  }

  function sessionIsEmpty(sessionId: string): boolean {
    const session = deps.sessionById(sessionId);
    return (
      session !== undefined &&
      (session.messages?.length ?? 0) === 0 &&
      !session.runtimeThreadId?.trim() &&
      !deps.isRunning(sessionId) &&
      !openTaskIn(sessionId) &&
      deps.queuedCount(sessionId) === 0 &&
      (session.messageCount ?? 0) === 0 &&
      !(session.bodyLoaded === false && session.messageCount !== 0) &&
      !session.channelKey &&
      !session.interrupted
    );
  }

  function isContinuation(sessionId: string, request: string, mode: "new" | "continue" | "direct"): boolean {
    return mode === "continue" || (mode === "direct" && continuesRecentSession(sessionId, request));
  }

  /**
   * Where a finished local action is written. Mirrors the chat a normal new
   * voice task would use, but never fails the job: when no new chat can open,
   * the note goes into the current chat.
   */
  function placeInstantRecord(request: string, mode: "new" | "continue" | "direct"): string {
    const active = deps.activeId();
    if (!deps.createSession) return active;
    if (sessionIsEmpty(active) || isContinuation(active, request, mode)) return active;
    if (deps.atCapacity?.()) return active;
    try {
      const created = deps.createSession(active);
      return created && created !== active ? created : active;
    } catch {
      return active;
    }
  }

  /** Runs the local fast path. Any error means "not handled". */
  async function tryInstant(request: string): Promise<string | null> {
    if (!deps.tryInstant) return null;
    if (request.includes("\n") || Array.from(request).length > 160) return null;
    try {
      const result = await deps.tryInstant(request);
      const answer = result?.answer?.trim() ?? "";
      return result?.handled && answer ? answer : null;
    } catch {
      return null;
    }
  }

  function finishInstant(
    request: string,
    answer: string,
    mode: "new" | "continue" | "direct",
  ): LiveTaskReply {
    const sessionId = placeInstantRecord(request, mode);
    try {
      deps.recordInstant?.(sessionId, request, answer);
    } catch {
      /* the spoken answer still goes back */
    }
    const task = track(sessionId, request);
    task.state = "done";
    task.result = answer;
    task.endedAt = nowMs();
    task.steps = [{ id: task.id + "-instant", label: answer, status: "done", at: nowMs() }];
    // Direct voice drops tool results, so the computer says the answer itself.
    publish(task, mode === "direct" ? answer : "");
    return {
      output: {
        status: "done",
        result: answer,
        runtime: "instant-local",
        note: "Done locally without a model. Tell the user this result in one short sentence.",
      },
    };
  }

  async function start(request: string, mode: "new" | "continue" | "direct" = "new"): Promise<LiveTaskReply> {
    if (!request) return { output: { status: "empty", note: "Ask the user what they want done." }, isError: true };
    let sessionId = deps.activeId();
    // Zero-model fast path first, for every runtime. Only independent new jobs,
    // and never while another voice job is still running on this computer.
    if (!isContinuation(sessionId, request, mode) && !current() && !deps.isRunning(sessionId)) {
      const instantAnswer = await tryInstant(request);
      if (instantAnswer) return finishInstant(request, instantAnswer, mode);
    }
    if (deps.createSession) {
      const session = deps.sessionById(sessionId);
      const empty =
        session !== undefined &&
        (session.messages?.length ?? 0) === 0 &&
        !session.runtimeThreadId?.trim() &&
        !deps.isRunning(sessionId) &&
        !openTaskIn(sessionId) &&
        deps.queuedCount(sessionId) === 0 &&
        (session.messageCount ?? 0) === 0 &&
        !(session.bodyLoaded === false && session.messageCount !== 0) &&
        !session.channelKey &&
        !session.interrupted;
      const continuation =
        mode === "continue" || (mode === "direct" && continuesRecentSession(sessionId, request));
      if (!empty && !continuation) {
        if (deps.atCapacity?.()) {
          return {
            output: { status: "too_many", note: "Too many chats are working. Wait for one to finish." },
            isError: true,
          };
        }
        try {
          const created = deps.createSession(sessionId);
          if (!created || created === sessionId) throw new Error("No new chat session");
          sessionId = created;
        } catch {
          return {
            output: { status: "failed", note: "Could not open a new chat for this job." },
            isError: true,
          };
        }
      }
    }
    if (deps.isRunning(sessionId)) {
      const task = openTaskIn(sessionId);
      if (task) {
        task.next.push(request);
        task.updatedAt = Date.now();
        emitChange();
      }
      deps.queue(draft(sessionId, request));
      return { output: { status: "queued", note: "It starts after the job that is running now." } };
    }
    const task = track(sessionId, request, true);
    const outcome: { value: string | null } = { value: null };
    const sent = deps
      .send(draft(sessionId, request))
      .catch(() => "failed")
      .then((result) => {
        outcome.value = result;
      });
    for (let i = 0; i < SEND_SETTLE_TRIES && outcome.value === null && !deps.isRunning(sessionId); i += 1) {
      await Promise.race([sent, wait(SEND_SETTLE_MS)]);
    }
    const result = outcome.value;
    if (result === null || !isOpen(task) || deps.isRunning(sessionId)) {
      if (isOpen(task) && deps.isRunning(sessionId)) publish(task);
      // An agent that fails to start sends no closing event.
      void sent.then(() => {
        if (isOpen(task) && !deps.isRunning(sessionId)) finish(task, "failed");
      });
      return { output: { status: task.sending ? "no_answer" : "started" }, isError: task.sending || undefined };
    }
    tasks = tasks.filter((item) => item !== task);
    emitChange();
    if (result === "blocked") {
      return {
        output: { status: "needs_switch", note: "A switch has to be turned on first. The chat window shows which one." },
        isError: true,
      };
    }
    if (result === "capped") {
      return { output: { status: "too_many", note: "Too many chats are working. Wait for one to finish." }, isError: true };
    }
    return { output: { status: "failed", note: "It could not start. The chat window says why." }, isError: true };
  }

  /** The voice job, or whatever the chat on screen is doing. */
  function targetId(): string | null {
    const task = current();
    if (task && deps.isRunning(task.sessionId)) return task.sessionId;
    const active = deps.activeId();
    return deps.isRunning(active) ? active : null;
  }

  const nothingRunning: LiveTaskReply = {
    output: { status: "nothing_running", note: "No job is running. Use start_task for a new one." },
    isError: true,
  };

  async function change(request: string): Promise<LiveTaskReply> {
    if (!request) return { output: { status: "empty", note: "Ask the user what to change." }, isError: true };
    const sessionId = targetId();
    if (!sessionId) return nothingRunning;
    if (isProgressCheckQuery(request)) return check();
    const existing = openTaskIn(sessionId);
    const task = existing ?? track(sessionId, request);
    task.endedMeanwhile = null;
    task.restarting = true;
    let result: SteerResult;
    try {
      result = await deps.steer(sessionId, request);
    } catch {
      result = "idle";
    }
    if (result !== "restarted") task.restarting = false;
    if (result === "idle") {
      if (task === existing) settle(task, task.endedMeanwhile ?? "failed");
      else {
        tasks = tasks.filter((item) => item !== task);
        emitChange();
      }
      return nothingRunning;
    }
    task.request = request;
    task.state = "running";
    task.waitingFor = null;
    publish(task);
    if ((result === "added" || result === "queued") && task.endedMeanwhile) settle(task, task.endedMeanwhile);
    return { output: { status: result === "queued" ? "queued" : "changed" } };
  }

  async function stopTask(sessionId: string): Promise<void> {
    if (!sessionId) return;
    const task = openTaskIn(sessionId);
    await deps.stop(sessionId);
    if (task) {
      task.state = "stopped";
      task.endedAt = nowMs();
      task.restarting = false;
      task.next = [];
      task.step = "";
      closeRunningSteps(task, "done");
      publish(task);
    }
  }

  async function stop(): Promise<LiveTaskReply> {
    const sessionId = targetId();
    if (!sessionId) return nothingRunning;
    await stopTask(sessionId);
    return { output: { status: "stopped" } };
  }

  function check(): LiveTaskReply {
    const listed = tasks.map((task) => {
      const session = deps.sessionById(task.sessionId);
      const plan = session?.plan?.items ?? [];
      const currentStep = isOpen(task) ? currentStepOf(task) : "";
      return {
        request: task.request,
        state: task.state,
        ...(isOpen(task) && plan.length
          ? { steps_done: plan.filter((item) => item.state === "done").length, steps: plan.map((item) => item.text) }
          : {}),
        ...(isOpen(task) && currentStep ? { current_step: currentStep } : {}),
        ...(isOpen(task) ? { latest: latestReply(session) } : { result: task.result }),
        ...(task.state === "needs_you"
          ? { note: "It waits for the user to allow or deny. They can say 允许 or 拒绝, or click in the chat." }
          : {}),
      };
    });
    if (listed.length === 0 && deps.isRunning(deps.activeId())) {
      return {
        output: {
          jobs: [{ state: "running", latest: latestReply(deps.sessionById(deps.activeId())) }],
          note: "Still running. Answer briefly once only if the user asked; do not poll check_task again or repeat waiting messages.",
        },
      };
    }
    const openJobs = tasks.filter(isOpen);
    if (openJobs.length > 0) {
      const sig = openJobs.map((item) => `${item.id}:${item.state}:${item.step}:${item.steps.length}`).join("|");
      const now = Date.now();
      const unchanged = sig === lastCheckSig && now - lastCheckAt < CHECK_COOLDOWN_MS;
      lastCheckSig = sig;
      lastCheckAt = now;
      if (unchanged) {
        return {
          output: {
            status: "unchanged",
            jobs: listed,
            note: "No new progress since your last check. Do NOT speak or repeat 'still waiting' reminders. Stay silent until the user speaks or the computer announces completion.",
          },
        };
      }
      return {
        output: {
          jobs: listed,
          note: "Still running in the background. Mention progress briefly once ONLY if the user just asked; do NOT call check_task again on your own or repeat waiting messages — the computer announces automatically when done.",
        },
      };
    }
    return { output: { jobs: listed } };
  }

  function finish(task: Task, state: "done" | "failed"): void {
    task.endedAt = nowMs();
    const session = deps.sessionById(task.sessionId);
    task.result = latestReply(session);
    task.waitingFor = null;
    closeRunningSteps(task, state === "done" ? "done" : "failed");
    const speech =
      state === "done" ? t("live.saidDone", { result: task.result }).trim() : t("live.saidFailed");
    const queuedRequest = task.next.length && deps.queuedCount(task.sessionId) > 0 ? task.next.join(" ") : "";
    task.next = [];
    task.state = state;
    if (queuedRequest) {
      const nextTask = track(task.sessionId, queuedRequest);
      publish(nextTask, speech);
    } else {
      publish(task, speech);
    }
  }

  function settle(task: Task, status: string): void {
    if (status === "cancelled") {
      task.state = "stopped";
      task.endedAt = nowMs();
      task.next = [];
      closeRunningSteps(task, "done");
      publish(task);
    } else {
      finish(task, status === "succeeded" ? "done" : "failed");
    }
  }

  function onChatEvent(sessionId: string, event: PromptSessionEvent): void {
    const task = openTaskIn(sessionId);
    if (!task) return;
    if (event.type === "started") {
      task.restarting = false;
      if (task.sending) publish(task);
    } else if (event.type === "permission_request") {
      const requestId = event.request_id;
      task.waitingFor = requestId;
      void wait(ASK_SETTLE_MS).then(() => {
        if (task.waitingFor !== requestId || !isOpen(task)) return;
        const asked = deps
          .sessionById(sessionId)
          ?.messages.find((message) => message.permission?.requestId === requestId);
        if (!asked || asked.permission?.allowed != null) return;
        task.state = "needs_you";
        publish(task, t("live.saidNeedsYou"));
      });
    } else if (event.type === "plan") {
      task.updatedAt = Date.now();
      emitChange();
    } else if (event.type === "permission_resolved" || event.type === "tool" || event.type === "delta") {
      if (event.type === "permission_resolved" && event.request_id !== task.waitingFor) return;
      task.waitingFor = null;
      if (event.type === "tool") {
        const changed = recordStep(task, event.step);
        maybeAnnounceProgress(task, event.step);
        if (changed) emitChange();
      }
      if (task.state === "needs_you") {
        task.state = "running";
        publish(task);
      } else if (event.type === "delta") {
        const now = Date.now();
        if (now - task.updatedAt >= 400) {
          task.updatedAt = now;
          emitChange();
        }
      }
    } else if (event.type === "completed") {
      if (task.restarting) task.endedMeanwhile = event.status;
      else settle(task, event.status);
    }
  }

  function pendingPermissions(sessionId: string) {
    return (deps.sessionById(sessionId)?.messages ?? []).filter(
      (message) => message.role === "permission" && message.permission && message.permission.allowed == null,
    );
  }

  async function answerPending(request: string): Promise<LiveTaskReply | null> {
    const task = current();
    if (!task || task.state !== "needs_you" || !deps.resolvePermission) return null;
    const pending = pendingPermissions(task.sessionId);
    if (pending.length === 0) return null;
    const decision = voicePermissionDecision(request);
    const typed = pending.filter((message) => {
      const mode = message.permission?.inputMode;
      return mode === "line" || mode === "options";
    });
    const secret = pending.some((message) => message.permission?.inputMode === "secret");
    if (secret && !decision) {
      return {
        output: { status: "needs_you", note: "That answer has to be typed on the computer." },
        isError: true,
      };
    }
    if (!decision && typed.length === 0) return null;
    const targets = decision ? pending.filter((message) => message.permission?.inputMode !== "secret") : typed;
    if (targets.length === 0) return null;
    let ok = true;
    for (const message of targets) {
      const requestId = message.permission?.requestId;
      if (!requestId) continue;
      const allow = decision !== "deny";
      const text = decision ? undefined : request;
      try {
        const resolved = await deps.resolvePermission(task.sessionId, requestId, allow, text);
        if (!resolved) ok = false;
      } catch {
        ok = false;
      }
    }
    if (!ok) {
      publish(task, t("chat.permissionAllowMissed"));
      return { output: { status: "needs_you", note: "The confirmation did not go through." }, isError: true };
    }
    task.waitingFor = null;
    task.state = "running";
    const speech = decision === "deny" ? t("chat.permissionDenied") : t("chat.permissionContinuing");
    publish(task, speech);
    return { output: { status: decision === "deny" ? "denied" : "allowed" } };
  }

  async function speak(request: string): Promise<LiveTaskReply> {
    if (!request) return { output: { status: "empty", note: "Ask the user what they want done." }, isError: true };
    const answered = await answerPending(request);
    if (answered) return answered;
    if (targetId()) {
      if (isProgressCheckQuery(request)) return check();
      const reply = await change(request);
      if (reply.output.status !== "nothing_running") return reply;
    }
    return start(request, "direct");
  }

  async function handle(request: LiveTaskRequest): Promise<LiveTaskReply> {
    const words = request.request.trim();
    switch (request.action) {
      case "start_task":
        return start(
          words,
          request.continueCurrent === true || request.continue_current === true ? "continue" : "new",
        );
      case "speak_task":
        return speak(words);
      case "change_task":
        return change(words);
      case "stop_task":
        return stop();
      case "check_task":
        return check();
      default:
        return { output: { status: "unknown_tool" }, isError: true };
    }
  }

  return {
    handle,
    onChatEvent,
    list,
    subscribe,
    stopTask,
    /** The call says this result itself, so nothing else should read it aloud. */
    speaksFor: (sessionId: string | undefined) => {
      return Boolean(sessionId && openTaskIn(sessionId));
    },
  };
}

export type LiveTasksApi = ReturnType<typeof createLiveTasks>;

/** The newest thing the agent said since the person's last message, short enough to say. */
function latestReply(session: ChatSession | undefined): string {
  const messages = session?.messages ?? [];
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const message = messages[i];
    if (message?.role === "user") break;
    if (message?.role === "assistant" && message.content.trim()) return summarizeForSpeech(message.content, 120);
  }
  return "";
}
