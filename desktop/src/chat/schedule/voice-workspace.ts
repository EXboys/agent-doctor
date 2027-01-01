/**
 * Dedicated "Live" (实时) full-page duplex voice studio + slim mini bar on Tasks/Roles tabs.
 *
 * - On the Live tab:
 *   - Idle: calm centered voice orb + CTA + example hints (+ recent call tasks if any).
 *   - Active: full-height 2-column studio (left: conversational transcript stream + floating
 *     bottom control dock; right: spacious live task progress panel).
 * - On Tasks / Roles tabs during an active call:
 *   - Slim 40px mini bar inside #chat-autonomy-card with waveform, status, task badge,
 *     "Open Live", Mute, and End.
 * - Clicking "语音对话" on the Tasks/Roles card switches straight to the Live tab and starts.
 */

import { listen } from "@tauri-apps/api/event";
import { t } from "../../i18n";
import {
  liveDuplexGetPrefs,
  liveDuplexKeyStatus,
  liveDuplexSetMuted,
  liveDuplexStart,
  liveDuplexState,
  liveDuplexStop,
  teamupsAccountStatus,
  type LiveSnapshot,
} from "../../ipc";
import { liveAnyReady, liveLineReady } from "../../live-access";
import { liveCost, liveElapsed, liveErrorText } from "../../live-copy";
import type { LiveTaskView } from "../live-tasks";
import { openChatSettings } from "../settings-page";
import { paintFlowSections, selectSessionCard } from "./board";
import { applyAssistantTab } from "./roles-ui";
import { scheduleState } from "./state";

type VoiceTurn = {
  id: string;
  speaker: "user" | "assistant" | "task";
  text: string;
  live: boolean;
  at: number;
  sessionId?: string;
  taskId?: string;
};

const MAX_TURNS = 48;

let lastSnap: LiveSnapshot | null = null;
let duplexActive = false;
let duplexConnecting = false;
let startingCall = false;
let railManualOpen = false;

let callStartedAt = 0;
let turns: VoiceTurn[] = [];
let turnSeq = 0;
let transcriptVersion = 0;
let renderedTranscriptKey = "";
let renderedStudioTasksSig: string | null = null;
let renderedIdleTasksSig: string | null = null;
let lastUserText = "";
let lastAssistantText = "";
let lastErrorShown = "";
let idleNotice = "";
let seenTaskIds = new Set<string>();
let liveDuplexAvailable = false;
let repaintHandle: (() => void) | null = null;
let refreshAvailabilityHandle: (() => void) | null = null;

function isContinuation(prev: string, next: string): boolean {
  if (!prev || !next) return false;
  if (next === prev || next.startsWith(prev) || prev.startsWith(next)) return true;
  const probe = prev.slice(0, Math.min(8, prev.length));
  return probe.length >= 3 && next.startsWith(probe);
}

function spokenKey(text: string): string {
  return text.replace(/[\s，。！？、；：,.!?;…]/g, "");
}

/** ASR often revises the same sentence after the assistant has already started answering. */
function sameSpokenLine(prev: string, next: string): boolean {
  if (isContinuation(prev, next)) return true;
  const a = spokenKey(prev);
  const b = spokenKey(next);
  if (!a || !b) return false;
  if (a === b) return true;
  if (a.length >= 4 && b.length >= 4 && (b.includes(a) || a.includes(b))) return true;
  const shorter = a.length <= b.length ? a : b;
  const longer = a.length <= b.length ? b : a;
  if (shorter.length < 6 || longer.length - shorter.length > 8) return false;
  return longer.includes(shorter.slice(-6));
}

const SPOKEN_REVISION_MS = 3000;

function finalizeLiveTurns(exceptSpeaker?: "user" | "assistant"): void {
  let changed = false;
  for (const turn of turns) {
    if (turn.live && turn.speaker !== exceptSpeaker) {
      turn.live = false;
      changed = true;
    }
  }
  if (changed) transcriptVersion += 1;
}

/** True while a live-dispatched chat is actually running tools (not just waiting to talk). */
function agentIsWorking(items: LiveTaskView[]): boolean {
  return items.some(
    (item) =>
      item.state === "running" &&
      (item.sending || item.steps.some((step) => step.status === "running")),
  );
}

function cleanTranscriptText(raw: string): string {
  const collapsed = raw.replace(/\s+/g, " ").trim();
  if (!collapsed) return "";
  // Live ASR streams often insert spaces between Chinese characters and CJK punctuation.
  const cjk = "\\u3400-\\u9fff\\uf900-\\ufaff\\u3000-\\u303f\\uff00-\\uffef";
  const betweenCjk = new RegExp(`([${cjk}])\\s+(?=[${cjk}])`, "g");
  const beforePunct = new RegExp(`\\s+([，。！？；：、）】》”’])`, "g");
  return collapsed.replace(betweenCjk, "$1").replace(beforePunct, "$1");
}

function upsertSpeakerTurn(speaker: "user" | "assistant", rawText: string, isLive: boolean): void {
  const text = cleanTranscriptText(rawText);
  if (!text) return;
  finalizeLiveTurns(speaker);
  const now = Date.now();
  const last = turns[turns.length - 1];
  if (last && last.speaker === speaker && (last.live || sameSpokenLine(last.text, text))) {
    if (last.text !== text || last.live !== isLive) {
      last.text = text;
      last.live = isLive;
      last.at = now;
      transcriptVersion += 1;
    }
    return;
  }
  if (speaker === "user") {
    let prevUser: VoiceTurn | undefined;
    for (let i = turns.length - 1; i >= 0; i -= 1) {
      const turn = turns[i];
      if (!turn || turn.speaker === "task") continue;
      if (turn.speaker === "user") {
        prevUser = turn;
        break;
      }
    }
    if (
      prevUser &&
      now - prevUser.at <= SPOKEN_REVISION_MS &&
      sameSpokenLine(prevUser.text, text)
    ) {
      prevUser.text = text;
      prevUser.live = isLive;
      prevUser.at = now;
      transcriptVersion += 1;
      return;
    }
  }
  turnSeq += 1;
  turns.push({
    id: `vt-${turnSeq}`,
    speaker,
    text,
    live: isLive,
    at: now,
  });
  if (turns.length > MAX_TURNS) {
    turns = turns.slice(-MAX_TURNS);
  }
  transcriptVersion += 1;
}

function appendTaskChip(task: LiveTaskView): void {
  finalizeLiveTurns();
  turnSeq += 1;
  turns.push({
    id: `vt-task-${turnSeq}`,
    speaker: "task",
    text: task.request,
    live: false,
    at: Date.now(),
    sessionId: task.sessionId,
    taskId: task.id,
  });
  if (turns.length > MAX_TURNS) {
    turns = turns.slice(-MAX_TURNS);
  }
  transcriptVersion += 1;
}

function relevantTasks(): LiveTaskView[] {
  const all = scheduleState.deps.liveTasks?.() ?? [];
  if (all.length === 0) return [];
  if (callStartedAt <= 0) {
    return all;
  }
  return all.filter(
    (item) =>
      item.startedAt >= callStartedAt - 1000 ||
      item.state === "running" ||
      item.state === "needs_you",
  );
}

/** Idle live page shows the latest three voice tasks, newest first. */
function recentIdleTasks(): LiveTaskView[] {
  return (scheduleState.deps.liveTasks?.() ?? []).slice(0, 3);
}

function syncNewTaskChips(items: LiveTaskView[]): void {
  const ordered = [...items].reverse();
  for (const item of ordered) {
    if (seenTaskIds.has(item.id)) continue;
    seenTaskIds.add(item.id);
    if (duplexActive || duplexConnecting) {
      appendTaskChip(item);
    }
  }
}

function absorbSnapshot(snap: LiveSnapshot): void {
  const wasActive = duplexActive;
  lastSnap = snap;
  duplexActive = Boolean(snap.active);
  duplexConnecting = Boolean(snap.active && snap.phase === "connecting");

  if (!wasActive && duplexActive) {
    idleNotice = "";
    callStartedAt = Date.now();
    turns = [];
    transcriptVersion += 1;
    lastUserText = "";
    lastAssistantText = "";
    lastErrorShown = "";
    seenTaskIds = new Set(
      (scheduleState.deps.liveTasks?.() ?? [])
        .filter((item) => item.state !== "running" && item.state !== "needs_you")
        .map((item) => item.id),
    );
  }

  if (snap.phase === "error" && snap.error && snap.error !== lastErrorShown) {
    lastErrorShown = snap.error;
    idleNotice = liveErrorText(snap.error);
    scheduleState.deps.setStatus(idleNotice, "error");
  }

  if (!duplexActive) {
    finalizeLiveTurns();
    return;
  }

  const heard = snap.userTranscript.trim();
  const reply = snap.assistantTranscript.trim();

  if (heard && heard !== lastUserText) {
    upsertSpeakerTurn("user", heard, snap.phase === "listening");
    lastUserText = heard;
  }
  if (reply && reply !== lastAssistantText) {
    upsertSpeakerTurn("assistant", reply, snap.phase === "speaking");
    lastAssistantText = reply;
  } else if (snap.phase === "speaking") {
    finalizeLiveTurns("assistant");
  } else if (snap.phase === "listening") {
    finalizeLiveTurns("user");
  } else if (snap.phase === "interrupted") {
    finalizeLiveTurns();
  }
}

function statusLabelFor(state: LiveTaskView["state"]): string {
  switch (state) {
    case "running":
      return t("chat.autonomyVoiceTaskRunning");
    case "needs_you":
      return t("chat.autonomyVoiceTaskNeedsYou");
    case "done":
      return t("chat.autonomyVoiceTaskDone");
    case "failed":
      return t("chat.autonomyVoiceTaskFailed");
    case "stopped":
      return t("chat.autonomyVoiceTaskStopped");
  }
}

function buildMiniTaskSummary(items: LiveTaskView[]): { text: string; tone: string } | null {
  if (items.length === 0) return null;
  const needsYou = items.filter((item) => item.state === "needs_you").length;
  if (needsYou > 0) {
    return { text: t("chat.autonomyVoiceMiniNeedsYou", { count: String(needsYou) }), tone: "needs-you" };
  }
  const running = items.filter((item) => item.state === "running").length;
  if (running > 0) {
    return { text: t("chat.autonomyVoiceMiniRunning", { count: String(running) }), tone: "running" };
  }
  const done = items.filter((item) => item.state === "done").length;
  if (done > 0) {
    return { text: t("chat.autonomyVoiceMiniDone", { count: String(done) }), tone: "done" };
  }
  return null;
}

function buildStepList(steps: LiveTaskView["steps"], limit?: number): HTMLElement {
  const list = document.createElement("ul");
  list.className = "chat-live-exec-steps";
  const hiddenCount = limit && steps.length > limit ? steps.length - limit : 0;
  if (hiddenCount > 0) {
    const earlier = document.createElement("li");
    earlier.className = "chat-live-exec-step is-earlier";
    earlier.textContent = t("chat.autonomyVoiceTaskStepsEarlier", { count: String(hiddenCount) });
    list.append(earlier);
  }
  const shown = hiddenCount > 0 ? steps.slice(-limit!) : steps;
  for (const step of shown) {
    const row = document.createElement("li");
    row.className = `chat-live-exec-step is-${step.status}`;
    const mark = document.createElement("span");
    mark.className = "chat-live-exec-step-mark";
    mark.setAttribute("aria-hidden", "true");
    mark.textContent = step.status === "done" ? "✓" : step.status === "failed" ? "×" : "";
    const text = document.createElement("span");
    text.className = "chat-live-exec-step-label";
    text.textContent = step.label;
    row.append(mark, text);
    list.append(row);
  }
  return list;
}

function buildInlineTaskCard(item: LiveTaskView, openTraceIds: Set<string>): HTMLElement {
  const card = document.createElement("div");
  card.className = `chat-live-exec-card is-${item.state}`;
  card.dataset.taskId = item.id;

  const head = document.createElement("div");
  head.className = "chat-live-exec-head";

  const left = document.createElement("div");
  left.className = "chat-live-exec-status";

  const pill = document.createElement("span");
  pill.className = `chat-autonomy-voice-task-pill is-${item.state}`;
  pill.textContent = item.sending ? t("chat.liveAgentSending") : statusLabelFor(item.state);
  left.append(pill);

  if (item.steps.length > 0) {
    const meta = document.createElement("span");
    meta.className = "chat-live-exec-meta";
    meta.textContent = t("chat.autonomyVoiceTaskStepsCount", { count: String(item.steps.length) });
    left.append(meta);
  }

  const actions = document.createElement("div");
  actions.className = "chat-autonomy-voice-task-actions";

  if (item.state === "needs_you") {
    const confirmBtn = document.createElement("button");
    confirmBtn.type = "button";
    confirmBtn.className = "chat-autonomy-voice-task-btn is-primary";
    confirmBtn.textContent = t("chat.autonomyVoiceTaskConfirm");
    confirmBtn.addEventListener("click", () => {
      scheduleState.deps.switchSession(item.sessionId);
    });
    actions.append(confirmBtn);
  } else if (item.sending) {
    actions.hidden = true;
  } else if (item.state === "running") {
    const viewBtn = document.createElement("button");
    viewBtn.type = "button";
    viewBtn.className = "chat-autonomy-voice-task-btn";
    viewBtn.textContent = t("chat.autonomyVoiceTaskView");
    viewBtn.addEventListener("click", () => selectSessionCard(item.sessionId));

    const stopBtn = document.createElement("button");
    stopBtn.type = "button";
    stopBtn.className = "chat-autonomy-voice-task-btn is-danger";
    stopBtn.textContent = t("chat.autonomyVoiceTaskStop");
    stopBtn.addEventListener("click", () => {
      stopBtn.disabled = true;
      void scheduleState.deps.stopLiveTask?.(item.sessionId);
    });
    actions.append(viewBtn, stopBtn);
  } else {
    const resultBtn = document.createElement("button");
    resultBtn.type = "button";
    resultBtn.className = "chat-autonomy-voice-task-btn";
    resultBtn.textContent = t("chat.autonomyVoiceTaskResult");
    resultBtn.addEventListener("click", () => selectSessionCard(item.sessionId));
    actions.append(resultBtn);
  }

  head.append(left, actions);

  const title = document.createElement("p");
  title.className = "chat-live-exec-title";
  title.textContent = item.request;

  card.append(head, title);

  const open = item.state === "running" || item.state === "needs_you";
  if (open) {
    if (item.steps.length > 0) {
      card.append(buildStepList(item.steps, 4));
    } else if (item.step) {
      card.append(
        buildStepList([{ id: "current", label: item.step, status: "running", at: item.updatedAt }]),
      );
    }
  } else {
    if (item.result) {
      const result = document.createElement("p");
      result.className = "chat-live-exec-result";
      result.textContent = item.result;
      card.append(result);
    }
    if (item.steps.length > 0) {
      const trace = document.createElement("details");
      trace.className = "chat-live-exec-trace";
      trace.dataset.taskId = item.id;
      if (openTraceIds.has(item.id)) trace.open = true;
      const summary = document.createElement("summary");
      summary.textContent = t("chat.autonomyVoiceTaskStepsToggle", { count: String(item.steps.length) });
      trace.append(summary, buildStepList(item.steps));
      card.append(trace);
    }
  }

  if (item.queued.length > 0) {
    const queued = document.createElement("p");
    queued.className = "chat-autonomy-voice-task-queued";
    queued.textContent = t("chat.autonomyVoiceTaskQueued", {
      count: String(item.queued.length),
    });
    card.append(queued);
  }

  return card;
}

function buildTaskCard(item: LiveTaskView): HTMLElement {
  const card = document.createElement("div");
  card.className = `chat-autonomy-voice-task is-${item.state}`;

  const head = document.createElement("div");
  head.className = "chat-autonomy-voice-task-head";

  const pill = document.createElement("span");
  pill.className = `chat-autonomy-voice-task-pill is-${item.state}`;
  pill.textContent = item.sending ? t("chat.liveAgentSending") : statusLabelFor(item.state);

  const actions = document.createElement("div");
  actions.className = "chat-autonomy-voice-task-actions";

  if (item.state === "needs_you") {
    const confirmBtn = document.createElement("button");
    confirmBtn.type = "button";
    confirmBtn.className = "chat-autonomy-voice-task-btn is-primary";
    confirmBtn.textContent = t("chat.autonomyVoiceTaskConfirm");
    confirmBtn.addEventListener("click", () => {
      scheduleState.deps.switchSession(item.sessionId);
    });
    actions.append(confirmBtn);
  } else if (item.sending) {
    actions.hidden = true;
  } else if (item.state === "running") {
    const viewBtn = document.createElement("button");
    viewBtn.type = "button";
    viewBtn.className = "chat-autonomy-voice-task-btn";
    viewBtn.textContent = t("chat.autonomyVoiceTaskView");
    viewBtn.addEventListener("click", () => selectSessionCard(item.sessionId));

    const stopBtn = document.createElement("button");
    stopBtn.type = "button";
    stopBtn.className = "chat-autonomy-voice-task-btn is-danger";
    stopBtn.textContent = t("chat.autonomyVoiceTaskStop");
    stopBtn.addEventListener("click", () => {
      stopBtn.disabled = true;
      void scheduleState.deps.stopLiveTask?.(item.sessionId);
    });
    actions.append(viewBtn, stopBtn);
  } else {
    const resultBtn = document.createElement("button");
    resultBtn.type = "button";
    resultBtn.className = "chat-autonomy-voice-task-btn";
    resultBtn.textContent = t("chat.autonomyVoiceTaskResult");
    resultBtn.addEventListener("click", () => selectSessionCard(item.sessionId));
    actions.append(resultBtn);
  }

  head.append(pill, actions);

  const title = document.createElement("p");
  title.className = "chat-autonomy-voice-task-title";
  title.textContent = item.request;

  card.append(head, title);

  const detailText =
    item.state === "running" || item.state === "needs_you" ? item.step : item.result;
  if (detailText) {
    const detail = document.createElement("p");
    detail.className = "chat-autonomy-voice-task-detail";
    detail.textContent = detailText;
    card.append(detail);
  }

  if (item.queued.length > 0) {
    const queued = document.createElement("p");
    queued.className = "chat-autonomy-voice-task-queued";
    queued.textContent = t("chat.autonomyVoiceTaskQueued", {
      count: String(item.queued.length),
    });
    card.append(queued);
  }

  return card;
}

function renderTranscript(container: HTMLElement, taskById: Map<string, LiveTaskView>): void {
  const nearBottom =
    container.scrollHeight - container.scrollTop - container.clientHeight < 48;
  const openTraceIds = new Set<string>();
  container.querySelectorAll<HTMLDetailsElement>("details.chat-live-exec-trace[open]").forEach((el) => {
    if (el.dataset.taskId) openTraceIds.add(el.dataset.taskId);
  });
  container.replaceChildren();

  if (turns.length === 0) {
    const empty = document.createElement("p");
    empty.className = "chat-live-stage-empty";
    empty.textContent = t("chat.autonomyVoiceTranscriptEmpty");
    container.append(empty);
    return;
  }

  for (const turn of turns) {
    if (turn.speaker === "task") {
      const liveTask = turn.taskId ? taskById.get(turn.taskId) : undefined;
      if (liveTask) {
        container.append(buildInlineTaskCard(liveTask, openTraceIds));
        continue;
      }
      // A refused send is removed from liveTasks; never label it as dispatched.
      if (turn.taskId) continue;
      const chip = document.createElement("button");
      chip.type = "button";
      chip.className = "chat-live-dispatch-card";
      const label = document.createElement("span");
      label.className = "chat-live-dispatch-card-text";
      label.textContent = t("chat.autonomyVoiceDispatchedChip", { text: turn.text });
      const arrow = document.createElement("span");
      arrow.setAttribute("aria-hidden", "true");
      arrow.textContent = "→";
      chip.append(label, arrow);
      if (turn.sessionId) {
        const sid = turn.sessionId;
        chip.addEventListener("click", () => selectSessionCard(sid));
      }
      container.append(chip);
      continue;
    }

    const row = document.createElement("div");
    row.className = `chat-live-msg is-${turn.speaker}${turn.live ? " is-live" : ""}`;
    const role = document.createElement("span");
    role.className = "chat-live-msg-role";
    role.textContent =
      turn.speaker === "user"
        ? t("chat.autonomyVoiceSpeakerYou")
        : t("chat.autonomyVoiceSpeakerAssistant");
    const body = document.createElement("div");
    body.className = "chat-live-msg-body";
    body.textContent = turn.text;
    row.append(role, body);
    container.append(row);
  }

  if (nearBottom) {
    container.scrollTop = container.scrollHeight;
  }
}

function renderTaskList(
  container: HTMLElement,
  countEl: HTMLElement | null,
  items: LiveTaskView[],
  emptyText: string,
): void {
  container.replaceChildren();
  if (countEl) {
    countEl.textContent = String(items.length);
    countEl.hidden = items.length === 0;
  }
  if (items.length === 0) {
    const empty = document.createElement("p");
    empty.className = "chat-live-tasks-empty";
    empty.textContent = emptyText;
    container.append(empty);
    return;
  }
  for (const item of items) {
    container.append(buildTaskCard(item));
  }
}

export function syncVoicePanelTabMode(): void {
  repaintHandle?.();
  refreshAvailabilityHandle?.();
}

export function bindVoiceWorkspace(): void {
  // Tab button & indicator dot
  const liveTabBtn = document.querySelector<HTMLButtonElement>('[data-assistant-tab="live"]');
  const tabDot = document.querySelector<HTMLElement>("#chat-assistant-live-dot");
  const deliveryNotice = document.querySelector<HTMLElement>("#chat-live-delivery-notice");
  const liveIdleNotice = document.querySelector<HTMLElement>("#chat-live-idle-notice");
  const liveHeroMeta = document.querySelector<HTMLElement>(".chat-live-hero-meta");
  let availabilityVersion = 0;
  let officialSecondsLeft: number | null = null;

  const officialLeftText = (seconds: number): string => {
    const time =
      seconds >= 60
        ? t("chat.liveTabOfficialMinutes", { count: String(Math.floor(seconds / 60)) })
        : t("chat.liveTabOfficialSeconds", { count: String(seconds) });
    return t("chat.liveTabOfficialLeft", { time });
  };

  const refreshOfficialQuota = () => {
    void teamupsAccountStatus()
      .then((account) => {
        const left = account.live?.seconds_left;
        officialSecondsLeft = typeof left === "number" ? left : null;
        paint();
      })
      .catch(() => {});
  };

  const applyLiveTabVisibility = () => {
    const show = liveDuplexAvailable || duplexActive || duplexConnecting;
    if (liveTabBtn) liveTabBtn.hidden = !show;
    if (!show && scheduleState.assistantTab === "live") {
      applyAssistantTab("tasks");
    }
  };

  const refreshAvailability = () => {
    const version = ++availabilityVersion;
    void Promise.all([liveDuplexGetPrefs(), liveDuplexKeyStatus()])
      .then(([, keys]) => {
        if (version !== availabilityVersion) return;
        liveDuplexAvailable = liveAnyReady(keys);
        applyLiveTabVisibility();
      })
      .catch(() => {
        if (version !== availabilityVersion) return;
        liveDuplexAvailable = false;
        applyLiveTabVisibility();
      });
  };
  refreshAvailabilityHandle = refreshAvailability;

  // Slim mini bar (shown on Tasks/Roles tabs during an active call)
  const miniBar = document.querySelector<HTMLElement>("#chat-autonomy-voice-mini");
  const miniPhase = document.querySelector<HTMLElement>("#chat-autonomy-voice-mini-phase");
  const miniTask = document.querySelector<HTMLElement>("#chat-autonomy-voice-mini-task");
  const miniText = document.querySelector<HTMLElement>("#chat-autonomy-voice-mini-text");
  const miniOpenBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-voice-mini-open");
  const miniMuteBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-voice-mini-mute");
  const miniEndBtn = document.querySelector<HTMLButtonElement>("#chat-autonomy-voice-mini-end");

  // Full Live tab elements
  const livePane = document.querySelector<HTMLElement>("#chat-assistant-live-pane");
  const liveIdle = document.querySelector<HTMLElement>("#chat-live-idle");
  const liveRingBtn = document.querySelector<HTMLButtonElement>("#chat-live-ring-btn");
  const liveHeroBtn = document.querySelector<HTMLButtonElement>("#chat-live-hero-start");
  const liveRecentWrap = document.querySelector<HTMLElement>("#chat-live-recent");
  const liveRecentList = document.querySelector<HTMLElement>("#chat-live-recent-list");

  const liveStudio = document.querySelector<HTMLElement>("#chat-live-studio");
  const livePhase = document.querySelector<HTMLElement>("#chat-live-stage-phase");
  const liveMeta = document.querySelector<HTMLElement>("#chat-live-stage-meta");
  const liveRailToggle = document.querySelector<HTMLButtonElement>("#chat-live-rail-toggle");
  const liveRailToggleCount = document.querySelector<HTMLElement>("#chat-live-rail-toggle-count");
  const liveTasksPanel = document.querySelector<HTMLElement>("#chat-live-tasks-panel");
  const liveTranscript = document.querySelector<HTMLElement>("#chat-live-transcript");
  const liveTasksList = document.querySelector<HTMLElement>("#chat-live-tasks-list");
  const liveTasksCount = document.querySelector<HTMLElement>("#chat-live-tasks-count");
  const liveDockMute = document.querySelector<HTMLButtonElement>("#chat-live-dock-mute");
  const liveDockMuteLabel = document.querySelector<HTMLElement>("#chat-live-dock-mute-label");
  const liveDockEnd = document.querySelector<HTMLButtonElement>("#chat-live-dock-end");

  const computeStatusCopy = (phase: string, muted: boolean): { phaseText: string; captionText: string } => {
    if (phase === "connecting") {
      return {
        phaseText: t("chat.autonomyVoiceConnecting"),
        captionText: t("chat.liveDuplexStatusConnecting"),
      };
    }
    if (phase === "reconnecting") {
      return { phaseText: t("live.reconnecting"), captionText: t("live.reconnecting") };
    }
    if (muted) {
      return {
        phaseText: t("island.liveDuplexUnmute"),
        captionText: t("chat.autonomyVoiceMutedHint"),
      };
    }
    if (phase === "speaking") {
      const reply = cleanTranscriptText(lastSnap?.assistantTranscript || "");
      return {
        phaseText: t("chat.autonomyVoicePhaseSpeaking"),
        captionText: reply || t("chat.autonomyVoiceSpeaking"),
      };
    }
    if (phase === "interrupted") {
      return {
        phaseText: t("island.liveDuplexInterrupted"),
        captionText: t("chat.liveDuplexStatusInterrupted"),
      };
    }
    const heard = cleanTranscriptText(lastSnap?.userTranscript || "");
    return {
      phaseText: t(lastSnap?.adapter === "gemini-live-agent" ? "chat.liveAgentListening" : "chat.autonomyVoicePhaseListening"),
      captionText: heard ? t("chat.autonomyVoiceHeard", { text: heard }) : t("chat.autonomyVoiceListening"),
    };
  };

  const paint = (snap?: LiveSnapshot | null) => {
    if (snap) absorbSnapshot(snap);

    const items = relevantTasks();
    syncNewTaskChips(items);

    const on = duplexActive || duplexConnecting;
    const voicePhase = duplexConnecting || !lastSnap ? "connecting" : lastSnap.phase;
    const executing = on && voicePhase === "listening" && agentIsWorking(items);
    const uiPhase = executing ? "working" : voicePhase;
    const muted = Boolean(on && lastSnap?.muted);
    const level = on ? Math.min(1, Math.max(0.15, (lastSnap?.micRms ?? 0) * 14)) : 0.15;
    let { phaseText, captionText } = computeStatusCopy(voicePhase, muted);
    if (uiPhase === "working") {
      phaseText = t("chat.autonomyVoicePhaseWorking");
      const active = items.find((item) => item.state === "running");
      const stepHint = active?.step?.trim();
      captionText = stepHint
        ? t("chat.autonomyVoiceWorkingStep", { step: stepHint })
        : t("chat.autonomyVoiceTaskRunning");
    }
    const muteText = muted ? t("island.liveDuplexUnmute") : t("island.liveDuplexMute");
    const metaText =
      on && lastSnap && uiPhase !== "connecting"
        ? [liveElapsed(lastSnap.elapsedSecs), liveCost(lastSnap)].filter(Boolean).join(" · ")
        : "";
    const tasksSig = items
      .map(
        (item) =>
          `${item.id}:${item.state}:${item.sending}:${item.step}:${item.steps.map((s) => `${s.id}=${s.status}:${s.label}`).join(",")}:${item.result}:${item.queued.length}`,
      )
      .join("|");
    const taskById = new Map(items.map((item) => [item.id, item]));
    const hasOpenTask = items.some((item) => item.state === "running" || item.state === "needs_you");

    // 1. Live tab visibility & green dot
    applyLiveTabVisibility();
    if (tabDot) tabDot.hidden = !on;

    // 2. Slim mini bar (only when active AND not on Live tab)
    if (miniBar) {
      const showMini = on && scheduleState.assistantTab !== "live";
      miniBar.hidden = !showMini;
      if (showMini) {
        miniBar.dataset.phase = uiPhase;
        miniBar.dataset.muted = muted ? "true" : "false";
        miniBar.style.setProperty("--voice-level", level.toFixed(2));
        if (miniPhase) miniPhase.textContent = phaseText;
        if (miniText) miniText.textContent = captionText;
        const miniSummary = buildMiniTaskSummary(items);
        if (miniTask) {
          if (miniSummary) {
            miniTask.hidden = false;
            miniTask.textContent = miniSummary.text;
            miniTask.dataset.tone = miniSummary.tone;
          } else {
            miniTask.hidden = true;
          }
        }
        if (miniMuteBtn) {
          miniMuteBtn.hidden = uiPhase === "connecting";
          miniMuteBtn.classList.toggle("is-muted", muted);
          miniMuteBtn.setAttribute("aria-pressed", muted ? "true" : "false");
          miniMuteBtn.textContent = muteText;
        }
      }
    }

    // 4. Full Live tab pane
    if (livePane) {
      livePane.dataset.phase = on ? uiPhase : "off";
      livePane.dataset.muted = muted ? "true" : "false";
      livePane.style.setProperty("--voice-level", level.toFixed(2));
    }

    if (liveIdle) liveIdle.hidden = on;
    if (liveStudio) liveStudio.hidden = !on;

    if (!on) {
      if (liveIdleNotice) {
        liveIdleNotice.hidden = !idleNotice;
        liveIdleNotice.textContent = idleNotice;
      }
      if (liveHeroMeta && officialSecondsLeft !== null && officialSecondsLeft > 0) {
        liveHeroMeta.textContent = officialLeftText(officialSecondsLeft);
      }
      const recent = recentIdleTasks();
      const recentSig = recent
        .map(
          (item) =>
            `${item.id}:${item.state}:${item.sending}:${item.step}:${item.result}:${item.queued.length}`,
        )
        .join("|");
      if (liveRecentWrap && liveRecentList) {
        liveRecentWrap.hidden = recent.length === 0;
        if (recent.length > 0 && recentSig !== renderedIdleTasksSig) {
          renderedIdleTasksSig = recentSig;
          renderTaskList(liveRecentList, null, recent, "");
        }
      }
      return;
    }

    if (livePhase) livePhase.textContent = phaseText;
    if (liveMeta) liveMeta.textContent = metaText;
    // Right task rail is an on-demand overview drawer; inline cards own live execution in the stream.
    const showTasksRail = railManualOpen;
    if (liveStudio) liveStudio.classList.toggle("has-tasks-rail", showTasksRail);
    if (liveTasksPanel) liveTasksPanel.hidden = !showTasksRail;
    if (liveRailToggle) {
      liveRailToggle.setAttribute("aria-pressed", showTasksRail ? "true" : "false");
      liveRailToggle.classList.toggle("has-running", hasOpenTask);
    }
    if (liveRailToggleCount) {
      liveRailToggleCount.textContent = String(items.length);
      liveRailToggleCount.hidden = items.length === 0;
    }
    if (liveDockMute) {
      liveDockMute.hidden = uiPhase === "connecting";
      liveDockMute.classList.toggle("is-muted", muted);
      liveDockMute.setAttribute("aria-pressed", muted ? "true" : "false");
      if (liveDockMuteLabel) liveDockMuteLabel.textContent = muteText;
      else liveDockMute.textContent = muteText;
    }
    const transcriptKey = `${transcriptVersion}::${tasksSig}`;
    if (liveTranscript && renderedTranscriptKey !== transcriptKey) {
      renderedTranscriptKey = transcriptKey;
      renderTranscript(liveTranscript, taskById);
    }
    if (liveTasksList && tasksSig !== renderedStudioTasksSig) {
      renderedStudioTasksSig = tasksSig;
      renderTaskList(liveTasksList, liveTasksCount, items, t("chat.autonomyVoiceTasksEmpty"));
    }
  };

  repaintHandle = () => paint();

  const stopCall = () => {
    startingCall = false;
    duplexActive = false;
    duplexConnecting = false;
    railManualOpen = false;
    paint();
    void liveDuplexStop()
      .then((snap) => {
        paint(snap);
        refreshOfficialQuota();
      })
      .catch(() => {});
  };

  const startCall = () => {
    if (duplexActive || duplexConnecting || startingCall) return;
    if (deliveryNotice) deliveryNotice.hidden = true;
    startingCall = true;
    railManualOpen = false;
    idleNotice = "";
    paint();
    void (async () => {
      try {
        const [prefs, keys] = await Promise.all([liveDuplexGetPrefs(), liveDuplexKeyStatus()]);
        if (!startingCall) return;
        const hasKey = liveLineReady(prefs.region, keys);
        if (!hasKey) {
          startingCall = false;
          paint();
          scheduleState.deps.setStatus(t("chat.autonomyVoiceNeedsKey"), "warn");
          openChatSettings("voice", "live");
          return;
        }
        if (prefs.region === "official") {
          const account = await teamupsAccountStatus().catch(() => null);
          if (!startingCall) return;
          const left = account?.live?.seconds_left;
          if (typeof left === "number") officialSecondsLeft = left;
          if (left === 0) {
            idleNotice = t("live.errOfficialExhausted");
            startingCall = false;
            paint();
            scheduleState.deps.setStatus(idleNotice, "warn");
            return;
          }
        }
        duplexConnecting = true;
        paint();
        scheduleState.deps.prewarmChat?.({ fastTurn: true });
        const snap = await liveDuplexStart(prefs.region, true);
        if (!startingCall) return;
        paint(snap);
      } catch (err) {
        duplexActive = false;
        duplexConnecting = false;
        idleNotice =
          err instanceof Error
            ? err.message.startsWith("live_") || err.message.startsWith("doubao_") || err.message.startsWith("gemini_") || err.message.startsWith("mic_")
              ? liveErrorText(err.message)
              : err.message
            : t("chat.hostedFailed");
        paint();
        scheduleState.deps.setStatus(idleNotice, "error");
      } finally {
        startingCall = false;
      }
    })();
  };

  const toggleMute = () => {
    if (!lastSnap?.active) return;
    void liveDuplexSetMuted(!lastSnap.muted)
      .then((snap) => paint(snap))
      .catch(() => {});
  };

  liveRingBtn?.addEventListener("click", startCall);
  liveHeroBtn?.addEventListener("click", startCall);
  liveRailToggle?.addEventListener("click", () => {
    railManualOpen = !railManualOpen;
    paint();
  });
  liveDockMute?.addEventListener("click", toggleMute);
  liveDockEnd?.addEventListener("click", stopCall);
  miniMuteBtn?.addEventListener("click", toggleMute);
  miniEndBtn?.addEventListener("click", stopCall);
  miniOpenBtn?.addEventListener("click", () => applyAssistantTab("live"));

  scheduleState.deps.onLiveTasksChange?.(() => {
    if (deliveryNotice && relevantTasks().some((task) => task.sending)) deliveryNotice.hidden = true;
    paint();
    paintFlowSections();
  });

  window.addEventListener("live-duplex-availability-changed", refreshAvailability);
  void listen("teamups-account-changed", () => refreshAvailability());
  void listen<string>("live-task-delivery", ({ payload }) => {
    if (!deliveryNotice || !duplexActive) return;
    const delivered =
      payload === "started" ||
      payload === "queued" ||
      payload === "changed" ||
      payload === "allowed" ||
      payload === "denied";
    deliveryNotice.hidden = delivered;
    if (!deliveryNotice.hidden) {
      deliveryNotice.textContent = t(
        payload === "needs_switch" ? "chat.liveAgentBlocked"
        : payload === "too_many" ? "chat.liveAgentBusy"
        : payload === "no_answer" ? "chat.liveAgentUnknown"
        : payload === "needs_you" ? "chat.permissionAllowMissed"
        : "chat.liveAgentFailed",
      );
    }
  }).catch(() => {});
  refreshAvailability();
  refreshOfficialQuota();

  void liveDuplexState()
    .then((snap) => paint(snap))
    .catch(() => {});
  void listen<LiveSnapshot>("live-duplex-state", (event) => {
    paint(event.payload);
  }).catch(() => {});
}
