
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { formatPermissionDetail } from "../format";
import { getLocale, t } from "../../i18n";
import {
  liveDuplexKeyStatus,
  liveDuplexStart,
  liveDuplexState,
  liveDuplexStop,
  voiceHostedReduce,
  voiceTurnEnd,
  voiceListenStart,
  voiceListenStop,
  voiceSpeak,
  voiceSpeakStop,
  resolvePermissionSession,
  speechCapability,
  type LiveSnapshot,
} from "../../ipc";
import { activeVoiceRoute, type VoiceRoute } from "../voice/route";

type HostedState = {
  active: boolean;
  modelBusy: boolean;
  speaking: boolean;
  permissionSpoken: boolean;
  awaitingPermission: boolean;
  held: string | null;
  queuedReply: string | null;
};

type HostedInput =
  | { type: "enter" }
  | { type: "leave" }
  | { type: "heard"; text: string; statusLine: string; zh: boolean }
  | { type: "modelFinished"; text: string; announce: boolean; zh: boolean; failed?: boolean }
  | { type: "speakFinished" }
  | { type: "permissionNeeded"; summary: string; command: string; zh: boolean }
  | { type: "listenFailed" };

type HostedEffect =
  | { type: "startListen" }
  | { type: "stopListen" }
  | { type: "stopSpeak" }
  | { type: "speak"; text: string }
  | { type: "send"; text: string }
  | { type: "decide"; allow: boolean }
  | { type: "leave" };

type SpeechEventDto =
  | { type: "partial"; text: string }
  | { type: "final"; text: string; confidence?: number }
  | { type: "error"; code: string; detail: string }
  | { type: "cancelled" }
  | { type: "barge" };

export type HostedDeps = {
  mainEl: HTMLElement;
  dialogModeEl: HTMLButtonElement;
  voiceModeEl: HTMLButtonElement;
  islandEl: HTMLButtonElement;
  islandTitleEl: HTMLElement;
  islandDetailEl: HTMLElement;
  promptEl: HTMLTextAreaElement;
  setStatus: (text: string, tone?: "ok" | "warn" | "error" | "muted") => void;
  latestActivity: () => string;
  sendAsk: (opts?: { fromVoice?: boolean }) => Promise<void>;
  stopDictation: () => Promise<void>;
  syncDictation: () => void;
  hideChoice: () => void;
};

function emptyState(): HostedState {
  return {
    active: false,
    modelBusy: false,
    speaking: false,
    permissionSpoken: false,
    awaitingPermission: false,
    held: null,
    queuedReply: null,
  };
}

function useChinese(): boolean {
  return getLocale() === "zh";
}

function speechLanguage(): string {
  return useChinese() ? "zh-CN" : "en-US";
}

function voiceDecision(text: string): "allow" | "deny" | null {
  const normalized = text.replace(/[\s，。！？、,.!?]/g, "").toLowerCase();
  if (!normalized) return null;
  if (
    normalized.includes("不允许") ||
    normalized.includes("拒绝") ||
    normalized === "不行" ||
    normalized === "不可以" ||
    normalized === "no" ||
    normalized === "deny"
  ) {
    return "deny";
  }
  if (
    normalized.includes("允许") ||
    normalized.includes("同意") ||
    normalized === "allow" ||
    normalized === "yes"
  ) {
    return "allow";
  }
  return null;
}

function permissionBrief(summary: string, command: string): string {
  const blob = `${summary}\n${command}`.toLowerCase();
  const high =
    /api[_-]?key|secret|password|credential|\btoken\b|sudo|\brm\b|curl|wget|chmod|\.env|settings\.json|printenv/.test(
      blob,
    );
  const medium = /\bnpm\b|\bpnpm\b|\byarn\b|git\s+(commit|push|reset|clean)|\binstall\b/.test(blob);
  if (useChinese()) {
    if (high) {
      return "它想查看设置或密钥。危险程度高，不建议允许。说「允许」或「拒绝」。没听清就问「确认的是什么」。";
    }
    if (medium) {
      return "它想在这台电脑上执行一条命令。危险程度中等，请你看完屏幕上的内容再决定。说「允许」或「拒绝」。没听清就问「确认的是什么」。";
    }
    return "它想做几项只读检查，看看这台电脑的情况。危险程度低，可以允许。说「允许」或「拒绝」。没听清就问「确认的是什么」。";
  }
  if (high) {
    return "It wants to look at settings or secrets. Risk is high. Allowing is not recommended. Say allow or deny.";
  }
  if (medium) {
    return "It wants to run a command on this computer. Risk is medium. Read the screen, then say allow or deny.";
  }
  return "It wants to run a few checks that only look. Risk is low. Allowing is fine. Say allow or deny.";
}

function failureCopy(raw: string, cloud = false): string {
  if (cloud && /cloud_unready/i.test(raw)) return t("chat.hostedCloudUnready");
  if (cloud && /cloud_down|failed/i.test(raw)) return t("chat.hostedCloudRetry");
  if (/permission_denied/i.test(raw)) return t("chat.hostedPermission");
  if (/unavailable/i.test(raw)) return cloud ? t("chat.hostedCloudRetry") : t("chat.hostedUnavailable");
  if (/no_speech|no speech|no match/i.test(raw)) return t("chat.hostedNoSpeech");
  if (/busy/i.test(raw)) return t("chat.hostedBusy");
  if (/not found|unknown command|command .* not/i.test(raw)) return t("chat.hostedNeedRestart");
  return t("chat.hostedNoSpeech");
}

export function createHostedController(deps: HostedDeps) {
  let state = emptyState();
  let available = false;
  let partial = "";
  let kept = "";
  let lastUtterance = "";
  let queue: HostedInput[] = [];
  let pumping = false;
  let sessionRoute: VoiceRoute = "local";
  let listenEpoch = 0;
  let listenPromise: Promise<void> | null = null;
  let speakEpoch = 0;
  let sessionUnlisten: UnlistenFn | null = null;
  let failDetail = "";
  let partialTimer: number | null = null;
  let sentUtterance = "";
  let turnWasBusy = false;
  let asking = false;
  let islandError = "";
  let entering = false;
  let duplexActive = false;
  let enterGuardUntil = 0;
  let confirmLine = "";
  let voicePermission: { sessionId: string; requestId: string } | null = null;

  function render(): void {
    if (state.active) entering = false;
    const on = state.active || entering;
    const busyNow = state.modelBusy || state.speaking;
    if (turnWasBusy && !busyNow) {
      sentUtterance = "";
      asking = false;
    }
    if (state.modelBusy) asking = true;
    turnWasBusy = busyNow;
    deps.mainEl.classList.toggle("is-voice", on);
    const choice = deps.islandEl.parentElement?.querySelector<HTMLElement>("#chat-island-choice");
    const confirming = on && state.awaitingPermission;
    if (choice) choice.hidden = !confirming;
    deps.islandEl.parentElement?.classList.toggle("is-confirming", confirming);
    deps.dialogModeEl.classList.toggle("is-on", !on);
    const voiceOn = on || duplexActive;
    deps.voiceModeEl.classList.toggle("is-on", voiceOn);
    deps.dialogModeEl.setAttribute("aria-pressed", on ? "false" : "true");
    deps.voiceModeEl.setAttribute("aria-pressed", voiceOn ? "true" : "false");
    deps.islandEl.setAttribute("aria-pressed", on ? "true" : "false");
    const stage = deps.islandEl.closest<HTMLElement>(".chat-voice-stage");
    if (stage) stage.hidden = !on;

    let title = t("chat.hostedListening");
    let detail = "";
    const voiceLabel = duplexActive ? t("chat.hostedStop") : t("chat.modeVoice");
    deps.voiceModeEl.title = voiceLabel;
    deps.voiceModeEl.setAttribute("aria-label", voiceLabel);
    deps.islandEl.classList.remove("is-listening", "is-thinking", "is-speaking");
    if (!on) {
      deps.syncDictation();
      return;
    }
    if (state.awaitingPermission) {
      title = t("chat.hostedConfirm");
      detail = confirmLine;
      deps.islandEl.classList.add(state.speaking ? "is-speaking" : "is-listening");
    } else if (state.speaking) {
      title = t("chat.hostedSpeaking");
      deps.islandEl.classList.add("is-speaking");
    } else if (state.held && state.modelBusy) {
      title = t("chat.hostedHeld");
      deps.islandEl.classList.add("is-thinking");
    } else if (asking || state.modelBusy) {
      title = t("chat.hostedThinking");
      detail = lastUtterance;
      deps.islandEl.classList.add("is-thinking");
    } else {
      detail =
        sessionRoute === "cloud" ? t("chat.hostedCloudWillSend") : t("chat.hostedWillSend");
      deps.islandEl.classList.add("is-listening");
    }
    if (islandError && !state.speaking && !state.modelBusy && !asking) {
      title = t("chat.hostedListenRetry");
      detail = islandError;
      deps.islandEl.classList.add("is-listening");
    }
    if (!asking && !state.modelBusy && !state.speaking && partial.trim()) {
      title = t("chat.hostedListening");
      detail = partial.trim();
      deps.islandEl.classList.add("is-listening");
    }
    deps.islandTitleEl.textContent = title;
    deps.islandDetailEl.textContent = detail;
    deps.islandEl.title = state.speaking ? t("chat.islandInterrupt") : t("chat.modeVoiceHint");
    deps.syncDictation();
  }

  async function reduce(input: HostedInput): Promise<void> {
    const step = await voiceHostedReduce<HostedState, HostedEffect>({ state, input });
    state = step.state ?? state;
    if (voicePermission) state = { ...state, awaitingPermission: true };
    render();
    for (const effect of step.effects ?? []) {
      await runEffect(effect);
    }
  }

  function commitUtterance(text: string): void {
    const heard = text.trim();
    if (!heard) return;
    if (voicePermission) {
      const decision = voiceDecision(heard);
      if (decision) {
        void decidePermission(decision === "allow");
        return;
      }
      if (!state.speaking) void speakPermission(confirmLine || permissionBrief("", ""));
      return;
    }
    if (state.speaking) return;
    if (heard === sentUtterance) return;
    sentUtterance = heard;
    cancelHold();
    partial = "";
    kept = "";
    lastUtterance = heard;
    islandError = "";
    deps.setStatus("", "muted");
    render();
    enqueue({
      type: "heard",
      text: heard,
      statusLine: deps.latestActivity(),
      zh: useChinese(),
    });
  }

  // Fallback when the pause decision cannot be reached.
  const HOLD_MS = 2500;
  let holdGen = 0;

  function collapseStutter(text: string): string {
    const s = text.trim();
    if (s.length < 12) return s;
    for (let len = Math.floor(s.length / 2); len >= 6; len -= 1) {
      const head = s.slice(0, len);
      if (!s.startsWith(head + head)) continue;
      let i = 0;
      while (i + head.length <= s.length && s.startsWith(head, i)) i += head.length;
      const rest = s.slice(i);
      return `${head}${rest}`;
    }
    return s;
  }

  function joinHeard(earlier: string, latest: string): string {
    const a = earlier.trim();
    const b = latest.trim();
    if (!a) return b;
    if (!b) return a;
    if (b.startsWith(a)) return b;
    if (a.startsWith(b) || a.endsWith(b)) return a;
    let shared = 0;
    const ac = Array.from(a);
    const bc = Array.from(b);
    while (shared < ac.length && shared < bc.length && ac[shared] === bc[shared]) shared += 1;
    if (shared >= 2) return bc.length >= ac.length ? b : a;
    return a;
  }

  function rememberSpeech(text: string, isFinal: boolean): void {
    const next = collapseStutter(text);
    if (!next) return;
    if (!isFinal) {
      const live = joinHeard(partial, next);
      if (live !== partial) cancelHold();
      partial = live;
      islandError = "";
      render();
      return;
    }
    if (sessionRoute === "cloud") {
      partial = next;
      islandError = "";
      render();
      commitUtterance(next);
      return;
    }
    kept = joinHeard(partial, next);
    partial = kept;
    islandError = "";
    render();
    armPartialTimer(partial);
  }

  function cancelHold(): void {
    holdGen += 1;
    if (partialTimer != null) {
      window.clearTimeout(partialTimer);
      partialTimer = null;
    }
  }

  function armPartialTimer(text: string): void {
    if (partialTimer != null) window.clearTimeout(partialTimer);
    partialTimer = null;
    const gen = ++holdGen;
    void (async () => {
      let hold = 0;
      let toSend = text;
      try {
        const decision = await voiceTurnEnd({ text });
        // The microphone stayed open for this pause. The sentence on screen is already the whole listen.
        toSend = decision.textToSend ?? text;
      } catch {
        hold = HOLD_MS;
      }
      if (gen !== holdGen || partial.trim() !== text.trim()) return;
      partialTimer = window.setTimeout(() => {
        partialTimer = null;
        if (gen !== holdGen || partial.trim() !== text.trim()) return;
        if (!toSend.trim()) {
          cancelHold();
          partial = "";
          kept = "";
          render();
          return;
        }
        commitUtterance(toSend);
      }, hold);
    })();
  }

  function enqueue(input: HostedInput): void {
    queue.push(input);
    void pump();
  }

  async function pump(): Promise<void> {
    if (pumping) return;
    pumping = true;
    try {
      while (queue.length > 0) {
        const next = queue.shift();
        if (!next) break;
        await reduce(next);
      }
    } catch (error) {
      console.error("voice chat failed", error);
      asking = false;
      islandError = failureCopy(String(error), sessionRoute === "cloud");
      if (!state.active) entering = false;
      render();
      if (state.active && !state.modelBusy && !state.speaking) {
        enqueue({ type: "listenFailed" });
      }
    } finally {
      pumping = false;
      if (queue.length > 0) void pump();
    }
  }

  let listenStarting = false;

  async function startListen(): Promise<void> {
    if (listenPromise || listenStarting) return;
    listenStarting = true;
    if ((state.modelBusy || state.speaking) && !state.awaitingPermission) {
      listenStarting = false;
      return;
    }
    const epoch = ++listenEpoch;
    cancelHold();
    partial = "";
    kept = "";
    sessionUnlisten = await listen<SpeechEventDto>("speech-event", (event) => {
      if (epoch !== listenEpoch) return;
      const payload = event.payload;
      if (payload?.type === "barge") {
        void voiceSpeakStop();
        return;
      }
      if (payload?.type === "partial" && typeof payload.text === "string") {
        rememberSpeech(payload.text, false);
        return;
      }
      if (payload?.type === "final" && typeof payload.text === "string" && payload.text.trim()) {
        rememberSpeech(payload.text, true);
      }
    });
    const detach = sessionUnlisten;
    listenPromise = (async () => {
      let lastError: unknown = null;
      for (let attempt = 0; attempt < 5; attempt += 1) {
        if (epoch !== listenEpoch) return;
        try {
          await voiceListenStart({ language: speechLanguage(), route: sessionRoute });
          if (epoch === listenEpoch && state.active) {
            islandError = "";
            render();
          }
          return;
        } catch (error) {
          lastError = error;
          if (epoch !== listenEpoch || !/busy/i.test(String(error))) throw error;
          await new Promise((resolve) => window.setTimeout(resolve, 250));
        }
      }
      throw lastError;
    })()
      .catch((error: unknown) => {
        console.error("voice listen failed", error);
        if (epoch !== listenEpoch || !state.active) return;
        const raw = String(error);
        islandError = failureCopy(raw, sessionRoute === "cloud");
        render();
        if (sessionRoute === "cloud" && /cloud_unready|capture is unavailable/i.test(raw)) return;
        window.setTimeout(() => enqueue({ type: "listenFailed" }), sessionRoute === "cloud" ? 700 : 0);
      })
      .finally(() => {
        if (detach) {
          try {
            detach();
          } catch {
            /* ignore */
          }
        }
        if (epoch === listenEpoch) {
          sessionUnlisten = null;
          listenPromise = null;
        }
        listenStarting = false;
      });
  }

  async function stopListen(): Promise<void> {
    if (sessionRoute === "cloud" && state.active) return;
    listenEpoch += 1;
    cancelHold();
    partial = "";
    kept = "";
    const pending = listenPromise;
    listenPromise = null;
    try {
      await voiceListenStop();
    } catch {
      /* ignore */
    }
    void pending;
  }

  async function speak(text: string): Promise<void> {
    const epoch = ++speakEpoch;
    try {
      await voiceSpeak({ text, language: speechLanguage(), route: sessionRoute });
    } catch (error) {
      const raw = String(error);
      if (epoch === speakEpoch && !/cancelled/i.test(raw) && state.active && !state.awaitingPermission) {
        const copy =
          sessionRoute !== "cloud"
            ? t("chat.hostedFailed")
            : /cloud_unready/i.test(raw)
              ? t("chat.hostedCloudVoiceUnready")
              : t("chat.hostedCloudRetry");
        deps.setStatus(copy, "warn");
      }
    }
    if (epoch === speakEpoch && state.active) enqueue({ type: "speakFinished" });
  }

  async function decidePermission(allow: boolean): Promise<void> {
    const pending = voicePermission;
    voicePermission = null;
    confirmLine = "";
    speakEpoch += 1;
    state = { ...state, awaitingPermission: false, speaking: false };
    asking = false;
    render();
    try {
      await voiceSpeakStop();
    } catch {
      /* ignore */
    }
    await stopListen();
    if (!pending) return;
    try {
      await resolvePermissionSession({
        sessionId: pending.sessionId,
        requestId: pending.requestId,
        allow,
      });
    } catch (error) {
      confirmLine = t("chat.hostedConfirmFailed");
      voicePermission = pending;
      state = { ...state, awaitingPermission: true };
      render();
      console.error("voice permission failed", error);
    }
  }

  async function speakPermission(script: string): Promise<void> {
    confirmLine = script;
    state = { ...state, awaitingPermission: true, speaking: true };
    asking = false;
    render();
    const epoch = ++speakEpoch;
    await stopListen();
    try {
      await voiceSpeakStop();
    } catch {
      /* ignore */
    }
    try {
      await voiceSpeak({ text: script, language: speechLanguage(), route: sessionRoute });
    } catch (error) {
      console.error("voice confirm failed", error);
    }
    if (epoch !== speakEpoch || !state.active || !voicePermission) return;
    state = { ...state, speaking: false, awaitingPermission: true };
    render();
    await startListen();
  }

  function sendText(text: string): void {
    deps.promptEl.value = text;
    void deps.sendAsk({ fromVoice: true });
  }

  async function runEffect(effect: HostedEffect): Promise<void> {
    switch (effect.type) {
      case "startListen":
        await startListen();
        break;
      case "stopListen":
        await stopListen();
        break;
      case "stopSpeak":
        speakEpoch += 1;
        try {
          await voiceSpeakStop();
        } catch {
          /* ignore */
        }
        break;
      case "speak":
        if (voicePermission) break;
        confirmLine = effect.text;
        await speak(effect.text);
        break;
      case "decide":
        await decidePermission(effect.allow);
        break;
      case "send":
        sendText(effect.text);
        break;
      case "leave":
        if (failDetail) {
          deps.setStatus(failureCopy(failDetail, sessionRoute === "cloud"), "warn");
          failDetail = "";
        }
        cancelHold();
        partial = "";
        kept = "";
        render();
        break;
      default:
        break;
    }
  }

  async function enterVoice(): Promise<void> {
    if (state.active || entering) return;
    if (!available) {
      deps.setStatus(t("chat.hostedUnavailable"), "warn");
      return;
    }
    sessionRoute = await activeVoiceRoute();
    entering = true;
    enterGuardUntil = Date.now() + 800;
    deps.hideChoice();
    render();
    await new Promise((resolve) => {
      window.requestAnimationFrame(() => window.requestAnimationFrame(() => resolve(undefined)));
    });
    try {
      await deps.stopDictation();
    } catch {
      /* ignore */
    }
    deps.setStatus("", "muted");
    islandError = "";
    asking = false;
    enqueue({ type: "enter" });
  }

  async function leaveVoice(): Promise<void> {
    if (Date.now() < enterGuardUntil) return;
    entering = false;
    if (!state.active && !state.speaking) return;
    enqueue({ type: "leave" });
  }

  async function interruptSpeech(): Promise<void> {
    if (!state.speaking) return;
    try {
      await voiceSpeakStop();
    } catch {
      /* ignore */
    }
  }

  async function refreshCapability(): Promise<void> {
    try {
      const cap = await speechCapability();
      available = !!cap?.available;
    } catch {
      available = false;
    }
    render();
  }

  let lastVoicePress = 0;
  async function toggleUnifiedVoice(): Promise<void> {
    if (duplexActive) {
      await liveDuplexStop().catch(() => {});
      return;
    }
    const keys = await liveDuplexKeyStatus().catch(() => null);
    const hasDuplexKey = Boolean(
      keys && (keys.doubao || keys.qwen || keys.gemini || keys.openai || keys.official),
    );
    if (hasDuplexKey) {
      await deps.stopDictation().catch(() => {});
      try {
        const snap = await liveDuplexStart();
        duplexActive = Boolean(snap.active);
        render();
        return;
      } catch (err) {
        deps.setStatus(err instanceof Error ? err.message : t("chat.hostedFailed"), "error");
        return;
      }
    }
    await enterVoice();
  }

  const pressVoice = (event: Event) => {
    event.stopPropagation();
    const now = Date.now();
    if (now - lastVoicePress < 400) return;
    lastVoicePress = now;
    enterGuardUntil = now + 800;
    void toggleUnifiedVoice();
  };
  const pressDialog = (event: Event) => {
    if (Date.now() < enterGuardUntil) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    void leaveVoice();
  };
  deps.voiceModeEl.addEventListener("pointerdown", pressVoice);
  deps.voiceModeEl.addEventListener("click", pressVoice);
  deps.dialogModeEl.addEventListener("pointerdown", pressDialog);
  deps.dialogModeEl.addEventListener("click", pressDialog);
  deps.islandEl.addEventListener("click", () => {
    void interruptSpeech();
  });
  deps.islandEl.parentElement
    ?.querySelector("#chat-island-allow")
    ?.addEventListener("click", () => {
      void decidePermission(true);
    });
  deps.islandEl.parentElement
    ?.querySelector("#chat-island-deny")
    ?.addEventListener("click", () => {
      void decidePermission(false);
    });
  void refreshCapability();
  void liveDuplexState()
    .then((snap) => {
      duplexActive = Boolean(snap.active);
      render();
    })
    .catch(() => {});
  void listen<LiveSnapshot>("live-duplex-state", (event) => {
    const next = Boolean(event.payload?.active);
    if (next !== duplexActive) {
      duplexActive = next;
      render();
    }
  }).catch(() => {});
  render();

  return {
    applyI18n: render,
    isActive: () => state.active,
    noteTurnCompleted(text: string, status: string) {
      if (!state.active) return;
      if (status === "cancelled" || status === "succeeded" || !state.modelBusy) {
        asking = false;
        if (status === "cancelled" || status === "succeeded") {
          voicePermission = null;
          confirmLine = "";
          speakEpoch += 1;
        }
        state = {
          ...state,
          modelBusy: status === "succeeded" ? state.modelBusy : false,
          speaking: false,
          awaitingPermission: false,
        };
        render();
      }
      if (!state.modelBusy && status !== "cancelled") return;
      const failed = status !== "succeeded" && status !== "cancelled";
      enqueue({
        type: "modelFinished",
        text,
        announce: failed || (status === "succeeded" && text.trim().length > 0),
        failed,
        zh: useChinese(),
      });
    },
    notePermission(payload: {
      session_id: string;
      request_id: string;
      tool_name: string;
      detail: string;
    }) {
      if (!state.active) return;
      if (voicePermission?.requestId === payload.request_id) return;
      voicePermission = {
        sessionId: payload.session_id,
        requestId: payload.request_id,
      };
      const formatted = formatPermissionDetail(payload.detail || payload.tool_name);
      const script = permissionBrief(
        formatted.summary || payload.tool_name,
        formatted.full || payload.detail || "",
      );
      void speakPermission(script);
    },
  };
}

export type HostedApi = ReturnType<typeof createHostedController>;
