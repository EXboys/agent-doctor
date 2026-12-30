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

export type LiveTaskRequest = { id: string; action: string; request: string };
export type LiveTaskReply = { output: Record<string, unknown>; isError?: boolean };

export type LiveTaskDeps = {
  activeId: () => string;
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
};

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

  async function start(request: string): Promise<LiveTaskReply> {
    if (!request) return { output: { status: "empty", note: "Ask the user what they want done." }, isError: true };
    const sessionId = deps.activeId();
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
    if (result === "added" && task.endedMeanwhile) settle(task, task.endedMeanwhile);
    return { output: { status: "changed" } };
  }

  async function stopTask(sessionId: string): Promise<void> {
    if (!sessionId) return;
    const task = openTaskIn(sessionId);
    await deps.stop(sessionId);
    if (task) {
      task.state = "stopped";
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
        ...(task.state === "needs_you" ? { note: "It waits for a click in the chat window. Only the user can do that." } : {}),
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

  async function speak(request: string): Promise<LiveTaskReply> {
    if (!request) return { output: { status: "empty", note: "Ask the user what they want done." }, isError: true };
    if (targetId()) {
      const reply = await change(request);
      if (reply.output.status !== "nothing_running") return reply;
    }
    return start(request);
  }

  async function handle(request: LiveTaskRequest): Promise<LiveTaskReply> {
    const words = request.request.trim();
    switch (request.action) {
      case "start_task":
        return start(words);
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
