/**
 * Jobs handed over by voice. The live call passes the person's words here; the
 * chat runs them like any other message and reports back, so the talk can go on.
 */
import { t } from "../i18n";
import type { LiveTaskState } from "../ipc";
import type { StopResult, SteerResult } from "./send";
import type { FollowDraft } from "./follow-queue";
import type { ChatSession, PromptSessionEvent } from "./types";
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
};

type Task = {
  sessionId: string;
  request: string;
  state: Exclude<LiveTaskState, "idle"> | "stopped";
  /** Said while this one ran, and waiting for their turn. */
  next: string[];
  result: string;
  /** The old turn was stopped only to make room for the correction. */
  restarting: boolean;
  /** How the turn ended while a correction was on its way. */
  endedMeanwhile: string | null;
  waitingFor: string | null;
};

const SEND_SETTLE_MS = 50;
const SEND_SETTLE_TRIES = 60;
/** Auto-approve answers within this time. Only a card that stays is worth saying. */
const ASK_SETTLE_MS = 1200;
const KEPT_TASKS = 6;

export function createLiveTasks(deps: LiveTaskDeps) {
  const wait = deps.wait ?? ((ms: number) => new Promise<void>((done) => setTimeout(done, ms)));
  /** Oldest first. The last open one is what "it" means in the talk. */
  let tasks: Task[] = [];

  const isOpen = (task: Task) => task.state === "running" || task.state === "needs_you";
  const taskIn = (sessionId: string) => tasks.find((task) => task.sessionId === sessionId);

  function current(): Task | undefined {
    return [...tasks].reverse().find(isOpen);
  }

  function track(sessionId: string, request: string): Task {
    const task: Task = {
      sessionId,
      request,
      state: "running",
      next: [],
      result: "",
      restarting: false,
      endedMeanwhile: null,
      waitingFor: null,
    };
    tasks = [...tasks.filter((item) => item.sessionId !== sessionId), task].slice(-KEPT_TASKS);
    return task;
  }

  function publish(task: Task, speech = ""): void {
    // Another job may still be going; keep showing that one.
    const shown = isOpen(task) ? task : (current() ?? task);
    const state = shown.state === "stopped" ? "idle" : shown.state;
    deps.report(state, state === "idle" ? "" : shown.request, speech);
  }

  function draft(sessionId: string, text: string): FollowDraft {
    return { id: crypto.randomUUID(), sessionId, text, attachments: [], mentions: [], fromVoice: true };
  }

  async function start(request: string): Promise<LiveTaskReply> {
    if (!request) return { output: { status: "empty", note: "Ask the user what they want done." }, isError: true };
    const sessionId = deps.activeId();
    if (deps.isRunning(sessionId)) {
      const task = taskIn(sessionId);
      if (task && isOpen(task)) task.next.push(request);
      deps.queue(draft(sessionId, request));
      return { output: { status: "queued", note: "It starts after the job that is running now." } };
    }
    const task = track(sessionId, request);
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
      if (isOpen(task)) publish(task);
      // An agent that fails to start sends no closing event.
      void sent.then(() => {
        if (isOpen(task) && !deps.isRunning(sessionId)) finish(task, "failed");
      });
      return { output: { status: "started" } };
    }
    tasks = tasks.filter((item) => item !== task);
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
    const existing = taskIn(sessionId);
    const task = existing && isOpen(existing) ? existing : track(sessionId, request);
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
      else tasks = tasks.filter((item) => item !== task);
      return nothingRunning;
    }
    task.request = request;
    task.state = "running";
    task.waitingFor = null;
    publish(task);
    if (result === "added" && task.endedMeanwhile) settle(task, task.endedMeanwhile);
    return { output: { status: "changed" } };
  }

  async function stop(): Promise<LiveTaskReply> {
    const sessionId = targetId();
    if (!sessionId) return nothingRunning;
    const task = taskIn(sessionId);
    await deps.stop(sessionId);
    if (task) {
      task.state = "stopped";
      task.restarting = false;
      task.next = [];
      publish(task);
    }
    return { output: { status: "stopped" } };
  }

  function check(): LiveTaskReply {
    const listed = tasks.map((task) => {
      const session = deps.sessionById(task.sessionId);
      const plan = session?.plan?.items ?? [];
      return {
        request: task.request,
        state: task.state,
        ...(isOpen(task) && plan.length
          ? { steps_done: plan.filter((item) => item.state === "done").length, steps: plan.map((item) => item.text) }
          : {}),
        ...(isOpen(task) ? { latest: latestReply(session) } : { result: task.result }),
        ...(task.state === "needs_you" ? { note: "It waits for a click in the chat window. Only the user can do that." } : {}),
      };
    });
    if (listed.length === 0 && deps.isRunning(deps.activeId())) {
      return { output: { jobs: [{ state: "running", latest: latestReply(deps.sessionById(deps.activeId())) }] } };
    }
    return { output: { jobs: listed } };
  }

  function finish(task: Task, state: "done" | "failed"): void {
    const session = deps.sessionById(task.sessionId);
    task.result = latestReply(session);
    task.waitingFor = null;
    const speech =
      state === "done" ? t("live.saidDone", { result: task.result }).trim() : t("live.saidFailed");
    if (task.next.length && deps.queuedCount(task.sessionId) > 0) {
      // The queue sends everything that waited as one message.
      task.request = task.next.join(" ");
      task.next = [];
      task.state = "running";
    } else {
      task.state = state;
    }
    publish(task, speech);
  }

  function settle(task: Task, status: string): void {
    if (status === "cancelled") {
      task.state = "stopped";
      task.next = [];
      publish(task);
    } else {
      finish(task, status === "succeeded" ? "done" : "failed");
    }
  }

  function onChatEvent(sessionId: string, event: PromptSessionEvent): void {
    const task = taskIn(sessionId);
    if (!task || !isOpen(task)) return;
    if (event.type === "started") {
      task.restarting = false;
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
    } else if (event.type === "permission_resolved" || event.type === "tool" || event.type === "delta") {
      if (event.type === "permission_resolved" && event.request_id !== task.waitingFor) return;
      task.waitingFor = null;
      if (task.state === "needs_you") {
        task.state = "running";
        publish(task);
      }
    } else if (event.type === "completed") {
      if (task.restarting) task.endedMeanwhile = event.status;
      else settle(task, event.status);
    }
  }

  async function handle(request: LiveTaskRequest): Promise<LiveTaskReply> {
    const words = request.request.trim();
    switch (request.action) {
      case "start_task":
        return start(words);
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
    /** The call says this result itself, so nothing else should read it aloud. */
    speaksFor: (sessionId: string | undefined) => {
      const task = sessionId ? taskIn(sessionId) : undefined;
      return Boolean(task && isOpen(task));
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
