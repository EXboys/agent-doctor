import { invoke } from "@tauri-apps/api/core";

export type SpeechCapability = {
  available: boolean;
  backend: string;
  reason?: string | null;
};

export type SpeechResult = {
  text: string;
  confidence: number;
  isFinal: boolean;
};

export type VoicePttPhase = "idle" | "listening" | "sent" | "stopped" | "cancelled" | "error";

export type VoicePttState = {
  phase: VoicePttPhase;
  text: string;
  error: string;
};

export function voicePttToggle(): Promise<void> {
  return invoke("voice_ptt_toggle");
}

export function voicePttCancel(): Promise<void> {
  return invoke("voice_ptt_cancel");
}

export function voicePttSetRoute(route: "local" | "cloud"): Promise<void> {
  return invoke("voice_ptt_set_route", { route });
}

export function voicePttState(): Promise<VoicePttState> {
  return invoke("voice_ptt_state");
}

export type LiveRegion = "official" | "domestic" | "overseas";

export type LivePhase =
  | "off"
  | "connecting"
  | "reconnecting"
  | "listening"
  | "speaking"
  | "working"
  | "interrupted"
  | "error";

export type LivePrefs = {
  enabled: boolean;
  region: LiveRegion;
  aecEnabled: boolean;
  idleTimeoutSecs: number;
};

export type LiveSnapshot = {
  active: boolean;
  phase: LivePhase;
  region: LiveRegion;
  adapter: string;
  aecActive: boolean;
  muted: boolean;
  micRms: number;
  elapsedSecs: number;
  /** Connected time the vendor charges for. */
  billedSecs: number;
  /** Nobody spoke, so the call hung up by itself. */
  endedIdle: boolean;
  bargeCount: number;
  userTranscript: string;
  assistantTranscript: string;
  error: string;
  /** The job handed over by voice. It goes on while the talk does. */
  task: { state: LiveTaskState; text: string };
};

export type LiveTaskState = "idle" | "running" | "needs_you" | "done" | "failed";

export function liveTaskReply(id: string, output: Record<string, unknown>, isError: boolean): Promise<boolean> {
  return invoke("live_task_reply", { id, output, isError });
}

export function liveTaskReport(state: LiveTaskState, text: string, speech: string): Promise<void> {
  return invoke("live_task_report", { state, text, speech });
}

export type LiveKeyStatus = {
  doubao: boolean;
  qwen: boolean;
  gemini: boolean;
  openai: boolean;
  /** Official live relay is open for this signed-in account. */
  official?: boolean;
};

export function liveDuplexKeyStatus(): Promise<LiveKeyStatus> {
  return invoke("live_duplex_key_status");
}

export function liveDuplexSaveKey(
  vendor: "doubao" | "qwen" | "gemini" | "openai",
  apiKey: string,
): Promise<LiveKeyStatus> {
  return invoke("live_duplex_save_key", { vendor, apiKey });
}

export function liveDuplexGetPrefs(): Promise<LivePrefs> {
  return invoke("live_duplex_get_prefs");
}

export function liveDuplexSetPrefs(prefs: LivePrefs): Promise<LivePrefs> {
  return invoke("live_duplex_set_prefs", { prefs });
}

export function liveDuplexState(): Promise<LiveSnapshot> {
  return invoke("live_duplex_state");
}

export function liveDuplexStart(region?: LiveRegion, directToAgent = false): Promise<LiveSnapshot> {
  return invoke("live_duplex_start", { region: region ?? null, directToAgent });
}

export function liveDuplexStop(): Promise<LiveSnapshot> {
  return invoke("live_duplex_stop");
}

export function liveDuplexSetMuted(muted: boolean): Promise<LiveSnapshot> {
  return invoke("live_duplex_set_muted", { muted });
}

export function liveDuplexTestAec(): Promise<LiveSnapshot> {
  return invoke("live_duplex_test_aec");
}

export function speechCapability(): Promise<SpeechCapability> {
  return invoke("speech_capability_command");
}

export function voiceCloudReady(): Promise<boolean> {
  return invoke("voice_cloud_ready_command");
}

export function speechDictate(args: {
  language?: string | null;
  route?: "local" | "cloud" | null;
}): Promise<SpeechResult> {
  return invoke("speech_dictate_command", args);
}

export function speechCancelDictation(): Promise<void> {
  return invoke("speech_cancel_dictation_command");
}

export function voiceListenStart(args: {
  language?: string | null;
  route?: "local" | "cloud" | null;
}): Promise<void> {
  return invoke("voice_listen_start_command", args);
}

export function voiceListenStop(): Promise<void> {
  return invoke("voice_listen_stop_command");
}

export function voiceSpeak(args: {
  text: string;
  language?: string | null;
  route?: "local" | "cloud" | null;
}): Promise<void> {
  return invoke("voice_speak_command", args);
}

export function voiceSpeakStop(): Promise<void> {
  return invoke("voice_speak_stop_command");
}

export function voiceHostedReduce<S, E>(args: {
  state: S;
  input: unknown;
}): Promise<{ state: S; effects: E[] }> {
  return invoke("voice_hosted_reduce_command", args);
}

export function voiceTurnEnd(args: {
  text: string;
}): Promise<{ thinking: boolean; holdMs: number; textToSend: string }> {
  return invoke("voice_turn_end_command", args);
}
