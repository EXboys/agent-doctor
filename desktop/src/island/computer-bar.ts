import { emit, listen } from "@tauri-apps/api/event";
import { activeVoiceRoute } from "../chat/voice/route";
import { t, type MessageKey } from "../i18n";
import { islandComputerChrome } from "./computer-chrome";
import {
  computerGetCompanion,
  computerGetMode,
  computerLiveState,
  computerSetMode,
  computerStopRuns,
  liveDuplexKeyStatus,
  liveDuplexSetMuted,
  liveDuplexStart,
  liveDuplexState,
  liveDuplexStop,
  voicePttCancel,
  voicePttSetRoute,
  voicePttState,
  voicePttToggle,
  type ComputerMode,
  type ComputerPhase,
  type ComputerStep,
  type LiveSnapshot,
  type VoicePttPhase,
  type VoicePttState,
} from "../ipc";
import { liveCost, liveElapsed, liveErrorText } from "../live-copy";
import { liveTaskLine } from "../live-task-line";

const MODES: readonly {
  id: ComputerMode;
  labelKey: MessageKey;
  hintKey: MessageKey;
}[] = [
  { id: "dry-run", labelKey: "chat.computerModeDryRun", hintKey: "chat.computerModeHintDryRun" },
  { id: "guide", labelKey: "chat.computerModeGuide", hintKey: "chat.computerModeHintGuide" },
  { id: "background", labelKey: "chat.computerModeBackground", hintKey: "chat.computerModeHintBackground" },
  { id: "drive", labelKey: "chat.computerModeDrive", hintKey: "chat.computerModeHintDrive" },
];

const LINGER_MS = 18_000;
const MAX_STEPS = 12;

let currentMode: ComputerMode = "background";
let mouseTakeover = true;
let armed = false;
let phase: ComputerPhase = "idle";
let stopReason: "esc" | "takeover" | null = null;
let armedSinceMs: number | null = null;
let stoppedAtMs: number | null = null;
let steps: ComputerStep[] = [];
let taskTitle = "";
let modeNotice = "";
let modesOpen = false;
let lingerDismissed = false;
let lingerTimer: number | null = null;
let timerId: number | null = null;
let bound = false;
let resizeCallback: (() => void) | null = null;
let voiceState: VoicePttState = { phase: "idle", text: "", error: "" };
let liveDuplex: LiveSnapshot = {
  active: false,
  phase: "off",
  region: "domestic",
  adapter: "local-loopback",
  aecActive: false,
  muted: false,
  micRms: 0,
  elapsedSecs: 0,
  billedSecs: 0,
  endedIdle: false,
  bargeCount: 0,
  userTranscript: "",
  assistantTranscript: "",
  error: "",
  task: { state: "idle", text: "" },
};

/** The call broke off, and nobody closed that notice yet. */
let liveDropped = false;
let liveRestarting = false;

const barEl = () => document.querySelector<HTMLElement>("#island-computer-bar");
const tagEl = () => document.querySelector<HTMLElement>("#island-computer-tag");

const PTT_SHORTCUT =
  typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent || "")
    ? "⌃Space"
    : "Ctrl+Space";

function isValidVoicePhase(raw: unknown): raw is VoicePttPhase {
  return (
    raw === "idle" ||
    raw === "listening" ||
    raw === "sent" ||
    raw === "stopped" ||
    raw === "cancelled" ||
    raw === "error"
  );
}

function applyVoiceState(raw: unknown): void {
  if (!raw || typeof raw !== "object") return;
  const payload = raw as { phase?: unknown; text?: unknown; error?: unknown };
  const nextPhase = isValidVoicePhase(payload.phase) ? payload.phase : "idle";
  const nextText = typeof payload.text === "string" ? payload.text : "";
  const nextError = typeof payload.error === "string" ? payload.error : "";
  if (
    voiceState.phase === nextPhase &&
    voiceState.text === nextText &&
    voiceState.error === nextError
  ) {
    return;
  }
  voiceState = { phase: nextPhase, text: nextText, error: nextError };
  if (nextPhase === "listening") modesOpen = false;
  refreshIslandComputerBar();
}

function isValidMode(raw: unknown): raw is ComputerMode {
  return raw === "drive" || raw === "background" || raw === "guide" || raw === "dry-run";
}

function isValidPhase(raw: unknown): raw is ComputerPhase {
  return (
    raw === "idle" ||
    raw === "thinking" ||
    raw === "looking" ||
    raw === "working" ||
    raw === "paused" ||
    raw === "done" ||
    raw === "error"
  );
}

function modeEntry(mode: ComputerMode) {
  return MODES.find((item) => item.id === mode) ?? MODES[MODES.length - 1]!;
}

function modeHintKey(mode: ComputerMode): MessageKey {
  if (mode === "drive" && !mouseTakeover) return "chat.computerModeHintDriveEsc";
  return modeEntry(mode).hintKey;
}

function hasRecentNow(): boolean {
  return (
    !lingerDismissed &&
    (steps.length > 0 ||
      phase === "paused" ||
      phase === "done" ||
      phase === "error" ||
      stopReason === "esc")
  );
}

function phaseLabel(current: ComputerPhase | "listening"): string {
  switch (current) {
    case "listening":
      return t("island.computerPhaseListening");
    case "thinking":
      return t("island.computerPhaseThinking");
    case "looking":
      return t("island.computerPhaseLooking");
    case "working":
      return t("island.computerPhaseWorking");
    case "paused":
      return t("island.computerPhasePaused");
    case "done":
      return t("island.computerPhaseDone");
    case "error":
      return t("island.computerPhaseError");
    default:
      return t("island.computerPhaseIdle");
  }
}

function formatElapsed(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return `${mins}:${secs.toString().padStart(2, "0")}`;
}

function clearLingerTimer(): void {
  if (lingerTimer !== null) {
    window.clearTimeout(lingerTimer);
    lingerTimer = null;
  }
}

function scheduleLingerClear(): void {
  clearLingerTimer();
  if (armed || phase === "paused") return;
  lingerTimer = window.setTimeout(() => {
    lingerTimer = null;
    if (!armed) {
      lingerDismissed = true;
      phase = "idle";
      stopReason = null;
      refreshIslandComputerBar();
    }
  }, LINGER_MS);
}

function syncTimer(): void {
  if (armed) {
    if (armedSinceMs === null) armedSinceMs = Date.now();
    stoppedAtMs = null;
    if (timerId === null) {
      timerId = window.setInterval(() => {
        const el = document.querySelector<HTMLElement>("#island-computer-clock");
        if (el && armedSinceMs !== null) {
          el.textContent = formatElapsed(Date.now() - armedSinceMs);
        }
      }, 1000);
    }
    return;
  }
  if (armedSinceMs !== null && stoppedAtMs === null) {
    stoppedAtMs = Date.now();
  }
  if (timerId !== null) {
    window.clearInterval(timerId);
    timerId = null;
  }
}

function createDropIcon(): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "16");
  svg.setAttribute("height", "16");
  svg.setAttribute("class", "island-computer-drop");
  svg.setAttribute("aria-hidden", "true");

  const body = document.createElementNS(ns, "path");
  body.setAttribute(
    "d",
    "M4.4 4.4c3.9.4 9.5 3.1 12.1 6.7 2.5 3.4 1.6 7.8-1.6 9.8-3.2 2-7.5 1-9.6-2.4C3 14.9 4 8.3 4.4 4.4Z",
  );
  body.setAttribute("fill", "currentColor");
  body.setAttribute("stroke", "rgba(255,255,255,0.75)");
  body.setAttribute("stroke-width", "1.4");
  body.setAttribute("stroke-linejoin", "round");

  const sheen = document.createElementNS(ns, "path");
  sheen.setAttribute("d", "M12.6 10.6c1.6 1.5 2.1 3.7 1.1 5.1");
  sheen.setAttribute("fill", "none");
  sheen.setAttribute("stroke", "rgba(255,255,255,0.5)");
  sheen.setAttribute("stroke-width", "1.6");
  sheen.setAttribute("stroke-linecap", "round");

  svg.append(body, sheen);
  return svg;
}

function createGearIcon(): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  // Path + stroke extend past 0–20, especially the bottom teeth (y≈21.9).
  svg.setAttribute("viewBox", "-1 -1 22 24");
  svg.setAttribute("width", "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("aria-hidden", "true");

  const path = document.createElementNS(ns, "path");
  path.setAttribute(
    "d",
    "M8.4 2.5h3.2l.4 1.9c.5.16.96.39 1.4.68l1.82-.74 2.26 2.26-.74 1.82c.29.44.52.9.68 1.4l1.9.4v3.2l-1.9.4c-.16.5-.39.96-.68 1.4l.74 1.82-2.26 2.26-1.82-.74c-.44.29-.9.52-1.4.68l-.4 1.9H8.4l-.4-1.9c-.5-.16-.96-.39-1.4-.68l-1.82.74-2.26-2.26.74-1.82c-.29-.44-.52-.9-.68-1.4l-1.9-.4V8.4l1.9-.4c.16-.5.39-.96.68-1.4l-.74-1.82 2.26-2.26 1.82.74c.44-.29.9-.52 1.4-.68l.4-1.9Z",
  );
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.55");
  path.setAttribute("stroke-linejoin", "round");

  const center = document.createElementNS(ns, "circle");
  center.setAttribute("cx", "10");
  center.setAttribute("cy", "10");
  center.setAttribute("r", "2.6");
  center.setAttribute("fill", "none");
  center.setAttribute("stroke", "currentColor");
  center.setAttribute("stroke-width", "1.55");

  svg.append(path, center);
  return svg;
}

function createMicIcon(): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 20 20");
  svg.setAttribute("width", "13");
  svg.setAttribute("height", "13");
  svg.setAttribute("aria-hidden", "true");

  const capsule = document.createElementNS(ns, "rect");
  capsule.setAttribute("x", "7");
  capsule.setAttribute("y", "2.5");
  capsule.setAttribute("width", "6");
  capsule.setAttribute("height", "9.5");
  capsule.setAttribute("rx", "3");
  capsule.setAttribute("fill", "currentColor");

  const arc = document.createElementNS(ns, "path");
  arc.setAttribute("d", "M4.5 9.8a5.5 5.5 0 0 0 11 0M10 15.3V17.5M7.4 17.5h5.2");
  arc.setAttribute("fill", "none");
  arc.setAttribute("stroke", "currentColor");
  arc.setAttribute("stroke-width", "1.6");
  arc.setAttribute("stroke-linecap", "round");

  svg.append(capsule, arc);
  return svg;
}

function renderVoiceStrip(): HTMLElement {
  const listening = voiceState.phase === "listening";
  const row = document.createElement("div");
  row.className = "island-computer-voice";
  row.dataset.phase = voiceState.phase;
  row.addEventListener("click", (event) => {
    event.stopPropagation();
    void voicePttToggle().catch(() => {});
  });

  const mic = document.createElement("button");
  mic.type = "button";
  mic.className = "island-computer-voice-mic";
  mic.classList.toggle("is-listening", listening);
  const micAria = listening ? t("island.voiceStopAria") : t("island.voiceStartAria");
  mic.title = micAria;
  mic.setAttribute("aria-label", micAria);
  mic.setAttribute("aria-pressed", listening ? "true" : "false");
  mic.append(createMicIcon());
  mic.addEventListener("click", (event) => {
    event.stopPropagation();
    void voicePttToggle().catch(() => {});
  });

  const text = document.createElement("span");
  text.className = "island-computer-voice-text";
  const trimmed = voiceState.text.trim();
  if (listening) {
    text.textContent = trimmed || t("island.voiceListening");
    text.classList.toggle("is-placeholder", !trimmed);
  } else if (voiceState.phase === "sent") {
    text.textContent = `${t("island.voiceSent")}${trimmed}`;
  } else if (voiceState.phase === "stopped") {
    text.textContent = t("island.voiceStopped");
  } else if (voiceState.phase === "cancelled") {
    text.textContent = t("island.voiceCancelled");
  } else if (voiceState.phase === "error") {
    text.textContent = voiceState.error.trim() || t("island.voiceCancelled");
  } else {
    text.textContent = t("island.voicePlaceholder");
    text.classList.add("is-placeholder");
  }
  if (text.textContent) text.title = text.textContent;

  row.append(mic, text);

  if (listening) {
    const cancel = document.createElement("button");
    cancel.type = "button";
    cancel.className = "island-computer-voice-cancel";
    cancel.textContent = "Esc";
    const cancelAria = t("island.voiceCancelAria");
    cancel.title = cancelAria;
    cancel.setAttribute("aria-label", cancelAria);
    cancel.addEventListener("click", (event) => {
      event.stopPropagation();
      void voicePttCancel().catch(() => {});
    });
    row.append(cancel);
  } else {
    const kbd = document.createElement("kbd");
    kbd.className = "island-computer-voice-kbd";
    kbd.textContent = PTT_SHORTCUT;
    row.append(kbd);
  }

  return row;
}

function appendHintWithEsc(parent: HTMLElement, text: string): void {
  const parts = text.split("Esc");
  parts.forEach((part, idx) => {
    if (part) parent.append(document.createTextNode(part));
    if (idx < parts.length - 1) {
      const kbd = document.createElement("kbd");
      kbd.className = "island-computer-kbd";
      kbd.textContent = "Esc";
      parent.append(kbd);
    }
  });
}

function renderTag(): void {
  const tag = tagEl();
  if (!tag) return;
  if (voiceState.phase === "listening") {
    tag.hidden = false;
    tag.classList.add("is-armed");
    tag.dataset.phase = "listening";
    const dot = document.createElement("span");
    dot.className = "island-computer-tag-dot";
    dot.setAttribute("aria-hidden", "true");
    const label = document.createElement("span");
    label.textContent = t("island.computerPhaseListening");
    tag.replaceChildren(dot, label);
    return;
  }
  if (armed) {
    tag.hidden = false;
    tag.classList.add("is-armed");
    tag.dataset.phase = phase;
    const dot = document.createElement("span");
    dot.className = "island-computer-tag-dot";
    dot.setAttribute("aria-hidden", "true");
    const label = document.createElement("span");
    label.textContent =
      phase === "looking"
        ? t("island.computerPhaseLooking")
        : currentMode === "drive"
          ? t("island.computerTagArmed")
          : t(modeEntry(currentMode).labelKey);
    tag.replaceChildren(dot, label);
    return;
  }
  if (phase === "paused" && !lingerDismissed) {
    tag.hidden = false;
    tag.classList.add("is-armed");
    tag.dataset.phase = "paused";
    const dot = document.createElement("span");
    dot.className = "island-computer-tag-dot";
    dot.setAttribute("aria-hidden", "true");
    const label = document.createElement("span");
    label.textContent = t("island.computerPhasePaused");
    tag.replaceChildren(dot, label);
    return;
  }
  if (currentMode !== "drive") {
    tag.hidden = false;
    tag.classList.remove("is-armed");
    delete tag.dataset.phase;
    tag.textContent = t(modeEntry(currentMode).labelKey);
    return;
  }
  tag.hidden = true;
  tag.classList.remove("is-armed");
  delete tag.dataset.phase;
  tag.textContent = "";
}

function renderNowCard(): HTMLElement | null {
  const hasRecent =
    !lingerDismissed &&
    (steps.length > 0 ||
      phase === "paused" ||
      phase === "done" ||
      phase === "error" ||
      stopReason === "esc");
  if (!armed && !hasRecent) return null;

  const wrap = document.createElement("div");
  wrap.className = "island-computer-now-wrap";

  const kickerRow = document.createElement("div");
  kickerRow.className = "island-computer-kicker-row";
  const kicker = document.createElement("span");
  kicker.className = "island-computer-kicker";
  kicker.textContent = armed ? t("island.computerNow") : t("island.computerJustNow");
  kickerRow.append(kicker);

  if (!armed) {
    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.className = "island-computer-dismiss";
    dismiss.textContent = t("island.computerDismiss");
    dismiss.addEventListener("click", (event) => {
      event.stopPropagation();
      clearLingerTimer();
      lingerDismissed = true;
      phase = "idle";
      stopReason = null;
      steps = [];
      refreshIslandComputerBar();
    });
    kickerRow.append(dismiss);
  }
  wrap.append(kickerRow);

  const card = document.createElement("div");
  card.className = "island-computer-now";
  card.dataset.phase = armed ? phase : phase === "idle" ? "done" : phase;

  const head = document.createElement("div");
  head.className = "island-computer-now-head";
  const title = document.createElement("span");
  title.className = "island-computer-now-title";
  const resolvedTitle = taskTitle.trim() || t("island.computerTaskFallback");
  title.textContent = resolvedTitle;
  title.title = resolvedTitle;

  const controls = document.createElement("div");
  controls.className = "island-computer-now-controls";

  if (armedSinceMs !== null) {
    const clock = document.createElement("span");
    clock.id = "island-computer-clock";
    clock.className = "island-computer-clock";
    const endMs = armed ? Date.now() : (stoppedAtMs ?? Date.now());
    clock.textContent = formatElapsed(endMs - armedSinceMs);
    controls.append(clock);
  }

  if (armed) {
    const stop = document.createElement("button");
    stop.type = "button";
    stop.className = "island-computer-stop";
    const sq = document.createElement("span");
    sq.className = "island-computer-stop-sq";
    sq.setAttribute("aria-hidden", "true");
    const label = document.createElement("span");
    label.textContent = t("island.computerStop");
    stop.append(sq, label);
    stop.addEventListener("click", (event) => {
      event.stopPropagation();
      void computerStopRuns().catch(() => {});
    });
    controls.append(stop);
  }

  head.append(title, controls);
  card.append(head);

  const list = document.createElement("ol");
  list.className = "island-computer-steps";
  const visibleSteps = steps.length > 0
    ? steps
    : armed
      ? [
          {
            id: 0,
            tool: "",
            label: t("island.computerWaitingStep"),
            status: "doing" as const,
            phase: "thinking" as const,
            atMs: Date.now(),
          },
        ]
      : [];

  for (const step of visibleSteps) {
    const li = document.createElement("li");
    li.className = "island-computer-step";
    li.dataset.status = step.status;
    const node = document.createElement("span");
    node.className = "island-computer-step-node";
    node.setAttribute("aria-hidden", "true");
    if (step.status === "done") node.textContent = "✓";
    else if (step.status === "error") node.textContent = "×";
    const text = document.createElement("span");
    text.className = "island-computer-step-text";
    text.textContent = step.label;
    li.append(node, text);
    list.append(li);
  }
  if (visibleSteps.length > 0) {
    card.append(list);
    window.requestAnimationFrame(() => {
      list.scrollTop = list.scrollHeight;
    });
  }

  const foot = document.createElement("p");
  foot.className = "island-computer-foot";
  if (armed) {
    const raw =
      currentMode === "drive" && mouseTakeover
        ? t("island.computerLiveHint")
        : t("island.computerLiveHintEsc");
    appendHintWithEsc(foot, raw);
    card.append(foot);
  } else if (phase === "paused") {
    foot.dataset.tone = "paused";
    foot.textContent = t("island.computerPausedNotice");
    card.append(foot);
  } else if (stopReason === "esc") {
    foot.textContent = t("island.computerStoppedNotice");
    card.append(foot);
  } else if (phase === "done" && steps.length === 0) {
    foot.dataset.tone = "done";
    foot.textContent = t("island.computerDoneNotice");
    card.append(foot);
  }

  wrap.append(card);
  return wrap;
}

function createGearButton(): HTMLButtonElement {
  const gear = document.createElement("button");
  gear.type = "button";
  gear.className = "island-computer-gear";
  const settingsLabel = t("island.computerSettings");
  gear.title = settingsLabel;
  gear.setAttribute("aria-label", settingsLabel);
  gear.append(createGearIcon());
  gear.addEventListener("click", (event) => {
    event.stopPropagation();
    modesOpen = false;
    void emit("island-open-computer-settings", {}).catch(() => {});
  });
  return gear;
}

function createModeChip(): HTMLButtonElement {
  const chip = document.createElement("button");
  chip.type = "button";
  chip.className = "island-computer-mode-chip";
  chip.classList.toggle("is-open", modesOpen);
  chip.classList.toggle("is-alt", currentMode !== "drive");
  const name = t(modeEntry(currentMode).labelKey);
  chip.textContent = name;
  const aria = t("island.computerModeChipAria", { name });
  chip.title = aria;
  chip.setAttribute("aria-label", aria);
  chip.setAttribute("aria-expanded", modesOpen ? "true" : "false");
  chip.addEventListener("click", (event) => {
    event.stopPropagation();
    modesOpen = !modesOpen;
    refreshIslandComputerBar();
  });
  return chip;
}

function renderModePicker(): HTMLElement[] {
  const group = document.createElement("div");
  group.className = "island-computer-modes";
  group.setAttribute("role", "tablist");
  group.setAttribute("aria-label", t("chat.computerModeTitle"));

  for (const item of MODES) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "island-computer-mode-btn";
    btn.setAttribute("role", "tab");
    const active = item.id === currentMode;
    btn.classList.toggle("is-on", active);
    btn.setAttribute("aria-selected", active ? "true" : "false");
    btn.textContent = t(item.labelKey);
    btn.addEventListener("click", (event) => {
      event.stopPropagation();
      if (item.id === currentMode) {
        modesOpen = false;
        refreshIslandComputerBar();
        return;
      }
      currentMode = item.id;
      modeNotice = "";
      modesOpen = false;
      refreshIslandComputerBar();
      void computerSetMode(item.id)
        .then((res) => {
          currentMode = res.effective_mode;
          modeNotice = res.env_override ? t("chat.computerModeEnvOverride") : "";
          refreshIslandComputerBar();
        })
        .catch(() => {
          modeNotice = t("chat.computerModeSaveFailed");
          modesOpen = true;
          void computerGetMode()
            .then((saved) => {
              if (isValidMode(saved)) currentMode = saved;
              refreshIslandComputerBar();
            })
            .catch(() => refreshIslandComputerBar());
        });
    });
    group.append(btn);
  }

  const desc = document.createElement("p");
  desc.className = "island-computer-desc";
  desc.textContent = t(modeHintKey(currentMode));

  const nodes: HTMLElement[] = [group, desc];
  if (modeNotice) {
    const notice = document.createElement("p");
    notice.className = "island-computer-notice";
    notice.textContent = modeNotice;
    nodes.push(notice);
  }
  return nodes;
}

function renderLiveHeader(displayPhase: ComputerPhase | "listening"): HTMLElement {
  const header = document.createElement("div");
  header.className = "island-computer-head";

  const brand = document.createElement("div");
  brand.className = "island-computer-brand";
  brand.append(createDropIcon());
  const title = document.createElement("span");
  title.className = "island-computer-title";
  title.textContent = t("island.computerTitle");
  brand.append(title);

  const right = document.createElement("div");
  right.className = "island-computer-head-right";

  const status = document.createElement("span");
  status.className = "island-computer-status";
  status.dataset.phase = displayPhase;
  const sDot = document.createElement("span");
  sDot.className = "island-computer-status-dot";
  sDot.setAttribute("aria-hidden", "true");
  const sText = document.createElement("span");
  sText.textContent = phaseLabel(displayPhase);
  status.append(sDot, sText);

  const hudBadge = document.createElement("span");
  hudBadge.className = "island-computer-hud-badge";
  hudBadge.textContent = t("island.computerHudBadge");

  right.append(status, hudBadge, createGearButton());
  header.append(brand, right);
  return header;
}

function createDuplexWaveIcon(): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", "M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.9");
  path.setAttribute("stroke-linecap", "round");
  svg.append(path);
  return svg;
}

function createDuplexStartButton(): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "island-duplex-btn";
  const label = t("island.liveDuplexStart");
  btn.title = label;
  btn.setAttribute("aria-label", label);
  btn.append(createDuplexWaveIcon());
  btn.addEventListener("click", (event) => {
    event.stopPropagation();
    void liveDuplexKeyStatus()
      .then((keys) => {
        const hasKey = Boolean(keys.doubao || keys.qwen || keys.gemini || keys.openai);
        if (!hasKey) {
          modeNotice = t("island.liveDuplexNeedsSetup");
          refreshIslandComputerBar();
          return;
        }
        modeNotice = "";
        liveRestarting = true;
        return liveDuplexStart(liveDuplex.region).catch((err) => {
          liveRestarting = false;
          modeNotice = liveErrorText(err instanceof Error ? err.message : String(err));
          refreshIslandComputerBar();
        });
      })
      .catch(() => {
        void liveDuplexStart(liveDuplex.region).catch((err) => {
          modeNotice = liveErrorText(err instanceof Error ? err.message : String(err));
          refreshIslandComputerBar();
        });
      });
  });
  return btn;
}

function renderIdleRow(showModeChip: boolean, showGear: boolean): HTMLElement {
  const row = document.createElement("div");
  row.className = "island-computer-idle";
  row.append(renderVoiceStrip(), createDuplexStartButton());
  if (showModeChip) row.append(createModeChip());
  if (showGear) row.append(createGearButton());
  return row;
}

function renderLiveDuplexStrip(): HTMLElement {
  const row = document.createElement("div");
  row.className = "island-live-duplex";
  row.dataset.phase = liveDuplex.phase;

  const dot = document.createElement("span");
  dot.className = "island-live-duplex-dot";
  dot.setAttribute("aria-hidden", "true");

  const label = document.createElement("span");
  label.className = "island-live-duplex-label";
  const elapsed = [liveElapsed(liveDuplex.elapsedSecs), liveCost(liveDuplex)].filter(Boolean).join(" · ");
  row.title = elapsed;
  const job = liveTaskLine(liveDuplex.task);
  if (liveDuplex.phase === "reconnecting") {
    label.textContent = t("live.reconnecting");
  } else if (job) {
    label.textContent = job;
    label.title = liveDuplex.task.text;
  } else if (liveDuplex.phase === "speaking") {
    const reply = liveDuplex.assistantTranscript.trim();
    label.textContent = reply ? reply.slice(-28) : t("island.liveDuplexSpeaking");
  } else if (liveDuplex.phase === "interrupted") {
    label.textContent = t("island.liveDuplexInterrupted");
  } else {
    const heard = liveDuplex.userTranscript.trim();
    label.textContent = heard
      ? heard.slice(-28)
      : t("island.liveDuplexListening", { elapsed });
  }

  const muteBtn = document.createElement("button");
  muteBtn.type = "button";
  muteBtn.className = `island-live-duplex-mute${liveDuplex.muted ? " is-muted" : ""}`;
  muteBtn.textContent = liveDuplex.muted ? t("island.liveDuplexUnmute") : t("island.liveDuplexMute");
  muteBtn.setAttribute("aria-pressed", liveDuplex.muted ? "true" : "false");
  muteBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    void liveDuplexSetMuted(!liveDuplex.muted).catch(() => {});
  });

  const stopBtn = document.createElement("button");
  stopBtn.type = "button";
  stopBtn.className = "island-live-duplex-stop";
  stopBtn.textContent = t("island.liveDuplexStop");
  stopBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    void liveDuplexStop().catch(() => {});
  });

  row.append(dot, label, muteBtn, stopBtn);
  return row;
}

function renderLiveDroppedStrip(): HTMLElement {
  const row = document.createElement("div");
  row.className = "island-live-duplex";
  row.dataset.phase = "error";

  const label = document.createElement("span");
  label.className = "island-live-duplex-label";
  label.textContent = liveErrorText(liveDuplex.error);

  const restart = document.createElement("button");
  restart.type = "button";
  restart.className = "island-live-duplex-stop";
  restart.textContent = t("live.restart");
  restart.addEventListener("click", (event) => {
    event.stopPropagation();
    liveRestarting = true;
    void liveDuplexStart(liveDuplex.region).catch(() => {});
  });

  const dismiss = document.createElement("button");
  dismiss.type = "button";
  dismiss.className = "island-live-duplex-stop";
  dismiss.textContent = "×";
  dismiss.title = t("live.dismiss");
  dismiss.setAttribute("aria-label", t("live.dismiss"));
  dismiss.addEventListener("click", (event) => {
    event.stopPropagation();
    liveDropped = false;
    refreshIslandComputerBar();
  });

  row.append(label, restart, dismiss);
  return row;
}

function renderBar(): void {
  const bar = barEl();
  if (!bar) return;
  const listening = voiceState.phase === "listening";
  const hasRecent = hasRecentNow();
  const chrome = islandComputerChrome({ armed, listening, modesOpen, hasRecent });
  const displayPhase: ComputerPhase | "listening" = listening
    ? "listening"
    : armed
      ? phase
      : lingerDismissed
        ? "idle"
        : phase;
  bar.hidden = false;
  bar.classList.toggle("is-armed", armed);
  bar.classList.toggle("is-voice-listening", listening);
  bar.classList.toggle("is-compact", !chrome.showLiveHeader && !chrome.showModePicker);
  bar.classList.toggle("is-modes-open", chrome.showModePicker);
  bar.dataset.phase = displayPhase;

  const nodes: HTMLElement[] = [];
  if (chrome.showLiveHeader) nodes.push(renderLiveHeader(displayPhase));
  if (chrome.showIdleRow && !liveDuplex.active) nodes.push(renderIdleRow(chrome.showModeChip, chrome.showIdleGear));
  if (chrome.showModePicker) nodes.push(...renderModePicker());
  else if (modeNotice && chrome.showIdleRow && !liveDuplex.active) {
    const notice = document.createElement("p");
    notice.className = "island-computer-notice";
    notice.textContent = modeNotice;
    nodes.push(notice);
  }
  if (chrome.showNowCard) {
    const nowCard = renderNowCard();
    if (nowCard) nodes.push(nowCard);
  }
  if (liveDuplex.active) {
    nodes.push(renderLiveDuplexStrip());
  } else if (liveDropped) {
    nodes.push(renderLiveDroppedStrip());
  }

  bar.replaceChildren(...nodes);
  if (resizeCallback) {
    const cb = resizeCallback;
    window.requestAnimationFrame(() => cb());
  }
}

function upsertStep(incoming: ComputerStep): void {
  const idx = steps.findIndex((item) => item.id === incoming.id);
  if (idx >= 0) {
    steps[idx] = incoming;
  } else {
    steps = [...steps, incoming].slice(-MAX_STEPS);
  }
}

export function setIslandComputerTaskTitle(next: string): void {
  const cleaned = next.replace(/\s+/g, " ").trim();
  if (cleaned === taskTitle) return;
  taskTitle = cleaned;
  if (armed || (!lingerDismissed && steps.length > 0)) {
    renderBar();
  }
}

export function refreshIslandComputerBar(): void {
  syncTimer();
  renderTag();
  renderBar();
}

export function bindIslandComputerBar(options?: { onResize?: () => void }): void {
  if (options?.onResize) resizeCallback = options.onResize;
  if (bound) return;
  bound = true;
  refreshIslandComputerBar();

  const bar = barEl();
  if (bar && typeof ResizeObserver !== "undefined") {
    new ResizeObserver(() => resizeCallback?.()).observe(bar);
  }

  void activeVoiceRoute()
    .then((route) => voicePttSetRoute(route))
    .catch(() => {});

  void voicePttState()
    .then((state) => applyVoiceState(state))
    .catch(() => {});

  void liveDuplexState()
    .then((state) => {
      liveDuplex = state;
      if (state.active) refreshIslandComputerBar();
    })
    .catch(() => {});

  void computerGetCompanion()
    .then((companion) => {
      mouseTakeover = companion.mouse_takeover;
      refreshIslandComputerBar();
    })
    .catch(() => {});

  void computerLiveState()
    .then((state) => {
      if (isValidMode(state.mode)) currentMode = state.mode;
      if (typeof state.mouseTakeover === "boolean") mouseTakeover = state.mouseTakeover;
      armed = Boolean(state.armed);
      phase = isValidPhase(state.phase) ? state.phase : armed ? "thinking" : "idle";
      stopReason = state.reason === "esc" || state.reason === "takeover" ? state.reason : null;
      armedSinceMs = typeof state.startedAtMs === "number" ? state.startedAtMs : null;
      steps = Array.isArray(state.steps) ? state.steps.slice(-MAX_STEPS) : [];
      lingerDismissed = !armed && steps.length === 0 && phase === "idle";
      if (!armed && !lingerDismissed) scheduleLingerClear();
      refreshIslandComputerBar();
    })
    .catch(() => {
      void Promise.all([computerGetMode(), computerGetCompanion()])
        .then(([mode, companion]) => {
          if (isValidMode(mode)) currentMode = mode;
          mouseTakeover = companion.mouse_takeover;
          refreshIslandComputerBar();
        })
        .catch(() => {});
    });

  try {
    void listen<{
      armed?: boolean;
      mode?: unknown;
      phase?: unknown;
      reason?: unknown;
      startedAtMs?: unknown;
    }>("computer-control-armed", (event) => {
      const payload = event.payload ?? {};
      const nextArmed = Boolean(payload.armed);
      if (isValidMode(payload.mode)) currentMode = payload.mode;
      if (nextArmed) {
        clearLingerTimer();
        armed = true;
        modesOpen = false;
        phase = isValidPhase(payload.phase) ? payload.phase : "thinking";
        stopReason = null;
        lingerDismissed = false;
        armedSinceMs = typeof payload.startedAtMs === "number" ? payload.startedAtMs : Date.now();
        stoppedAtMs = null;
        steps = [];
      } else {
        armed = false;
        stopReason =
          payload.reason === "esc" || payload.reason === "takeover" ? payload.reason : null;
        phase = isValidPhase(payload.phase)
          ? payload.phase
          : stopReason === "takeover"
            ? "paused"
            : stopReason === "esc"
              ? "idle"
              : "done";
        stoppedAtMs = Date.now();
        lingerDismissed = false;
        scheduleLingerClear();
      }
      refreshIslandComputerBar();
    }).catch(() => {});

    void listen<{ mouseTakeover?: unknown }>("computer-companion-changed", (event) => {
      if (typeof event.payload?.mouseTakeover === "boolean") {
        mouseTakeover = event.payload.mouseTakeover;
        refreshIslandComputerBar();
      }
    }).catch(() => {});

    void listen<{ mode?: unknown }>("computer-mode-changed", (event) => {
      if (isValidMode(event.payload?.mode)) {
        currentMode = event.payload.mode;
        modeNotice = "";
        refreshIslandComputerBar();
      }
    }).catch(() => {});

    void listen<ComputerStep>("computer-step", (event) => {
      const step = event.payload;
      if (!step || typeof step.id !== "number" || typeof step.label !== "string") return;
      if (isValidPhase(step.phase)) phase = step.phase;
      upsertStep(step);
      lingerDismissed = false;
      refreshIslandComputerBar();
    }).catch(() => {});

    void listen<VoicePttState>("voice-ptt-state", (event) => {
      applyVoiceState(event.payload);
    }).catch(() => {});

    void listen<LiveSnapshot>("live-duplex-state", (event) => {
      if (!event.payload) return;
      const wasActive = liveDuplex.active;
      const prevPhase = liveDuplex.phase;
      const prevSecs = liveDuplex.elapsedSecs;
      liveDuplex = event.payload;
      // A start that fails in settings is explained there, next to the button.
      liveDropped =
        !liveDuplex.active &&
        Boolean(liveDuplex.error) &&
        (liveDropped || (wasActive && (liveDuplex.elapsedSecs > 0 || liveRestarting)));
      if (!liveDuplex.active || liveDuplex.phase === "listening") liveRestarting = false;
      if (wasActive || liveDuplex.active || prevPhase !== liveDuplex.phase || prevSecs !== liveDuplex.elapsedSecs) {
        refreshIslandComputerBar();
      }
    }).catch(() => {});
  } catch {
    // Non-Tauri environments have no active event runtime.
  }
}
