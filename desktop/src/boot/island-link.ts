import { emit, listen } from "@tauri-apps/api/event";
import { chatState } from "../chat-state";
import type { LiveTaskRequest } from "../chat/live-tasks";
import { liveTaskReply } from "../ipc";
import { fileNameFromPath, isImagePath } from "../chat/copy-ui";
import { MAX_PARALLEL_RUNS, backgroundChoiceCount, isChatRunning, liveRun, runningCount } from "../chat/live-runs";
import { startIslandPublisher } from "../island/publish";
import { promptEl } from "../chat-dom";
import { islandProjectLabel, sessionWorkspaceName } from "../chat/session-workspace";
import { TASK_RUN_RESUME_EVENT, type TaskRunResumeRequest } from "../task-resume";

export function bindIslandLink(): void {
  void listen<string>("island-open-session", (event) => {
    const id = event.payload;
    if (!id || !chatState.sessions?.openSessionFromIsland) return;
    chatState.sessions.openSessionFromIsland(id);
  });
  // Home "Continue" on a task interrupted by an app restart. Only sent after
  // the user clicks; nothing resumes on its own.
  void listen<TaskRunResumeRequest>(TASK_RUN_RESUME_EVENT, (event) => {
    const sessionId = event.payload?.sessionId?.trim() ?? "";
    const text = event.payload?.text?.trim() ?? "";
    if (!sessionId || !text || !chatState.send) return;
    if (!chatState.store?.sessions?.some((session) => session.id === sessionId)) return;
    chatState.sessions?.openSessionFromIsland?.(sessionId);
    const draft = { id: crypto.randomUUID(), sessionId, text, attachments: [], mentions: [] };
    void chatState.send.sendAsk({ draft });
  });
  void listen<LiveTaskRequest>("live-task-request", (event) => {
    const { id } = event.payload;
    void chatState.liveTasks
      ?.handle(event.payload)
      .catch(() => ({ output: { status: "failed" }, isError: true }))
      .then((reply) => liveTaskReply(id, reply.output, reply.isError === true))
      .catch(() => {});
  });
  void listen<{ sessionId?: string; text?: string; paths?: string[]; fromVoice?: boolean }>("island-send-text", (event) => {
    const text = event.payload?.text?.trim() ?? "";
    const sessionId = event.payload?.sessionId || chatState.store?.activeId || "";
    const fromVoice = Boolean(event.payload?.fromVoice);
    const report = (status: "sent" | "queued" | "busy" | "failed") => {
      void emit("island-send-result", { sessionId, status }).catch(() => {});
    };
    if (!text || !chatState.send || !sessionId) {
      report("failed");
      return;
    }
    const attachments = (event.payload?.paths ?? [])
      .map((path) => path.trim())
      .filter(Boolean)
      .map((path) => ({
        id: crypto.randomUUID(),
        path,
        name: fileNameFromPath(path),
        kind: isImagePath(path) ? ("image" as const) : ("file" as const),
      }));
    const draft = { id: crypto.randomUUID(), sessionId, text, attachments, mentions: [], fromVoice };
    if (isChatRunning(sessionId)) {
      void chatState.send.sendAsk({ draft, fromVoice });
      report("queued");
      return;
    }
    if (runningCount() >= MAX_PARALLEL_RUNS) {
      report("busy");
      return;
    }
    // Start this chat without leaving the one on screen. Both can run together.
    void chatState.send.sendAsk({ draft, fromVoice });
    report("sent");
  });

  startIslandPublisher(promptEl, () => ({
    activeId: chatState.store?.activeId ?? "",
    attentionId: chatState.runningChatSessionId || chatState.store?.activeId || "",
    sessions: (chatState.store?.sessions ?? []).map((session) => {
      const wsName = sessionWorkspaceName(session, chatState.workspaceDoc);
      const project = wsName ? islandProjectLabel(wsName, chatState.workspaceDoc) : undefined;
      const run = liveRun(session.id);
      const waiting = backgroundChoiceCount(session.id) > 0;
      const running = isChatRunning(session.id) && !waiting;
      return {
        id: session.id,
        runtime: session.runtime,
        title: session.title,
        updatedAt: session.updatedAt,
        messages: session.messages ?? [],
        plan: session.plan?.items,
        project,
        working: running,
        needsYou: waiting,
        liveSpoken: run?.assistantRaw || undefined,
      };
    }),
  }));
}
