import { teamupsAccountStatus, voiceCloudReady, voicePttSetRoute } from "../../ipc";

const KEY = "agent-doctor-voice-route";
const PTT_AUTO_SPEAK_KEY = "agent-doctor-voice-ptt-tts";
const pendingPttReplySessions = new Set<string>();

export type VoiceRoute = "local" | "cloud";

/** Whether replies to global push-to-talk prompts are read aloud briefly. */
export function readVoicePttAutoSpeak(): boolean {
  try {
    return localStorage.getItem(PTT_AUTO_SPEAK_KEY) === "1";
  } catch {
    return false;
  }
}

export function writeVoicePttAutoSpeak(enabled: boolean): void {
  try {
    localStorage.setItem(PTT_AUTO_SPEAK_KEY, enabled ? "1" : "0");
  } catch {
    /* ignore */
  }
}

export function markVoicePttPendingReply(sessionId: string): void {
  if (sessionId) pendingPttReplySessions.add(sessionId);
}

export function consumeVoicePttPendingReply(sessionId?: string): boolean {
  if (sessionId && pendingPttReplySessions.delete(sessionId)) return true;
  if (!sessionId && pendingPttReplySessions.size > 0) {
    const first = pendingPttReplySessions.values().next().value;
    if (first) pendingPttReplySessions.delete(first);
    return true;
  }
  return false;
}

/** Trim a markdown assistant reply into one or two plain spoken sentences. */
export function summarizeForSpeech(raw: string, maxChars = 160): string {
  const cleaned = raw
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/!\[[^\]]*\]\([^)]+\)/g, " ")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/https?:\/\/\S+/g, " ")
    .replace(/^\s*\|?[\s:-]+\|[\s|:-]*$/gm, " ")
    .replace(/\|/g, " ")
    .replace(/^#{1,6}\s+/gm, "")
    .replace(/^\s*[-*+>\d.]+\s+/gm, "")
    .replace(/[*_~]+/g, "")
    .replace(/\s+/g, " ")
    .trim();
  if (!cleaned) return "";
  if (cleaned.length <= maxChars) return cleaned;
  const slice = cleaned.slice(0, maxChars);
  const stop = Math.max(
    slice.lastIndexOf("。"),
    slice.lastIndexOf("！"),
    slice.lastIndexOf("？"),
    slice.lastIndexOf(". "),
    slice.lastIndexOf("! "),
    slice.lastIndexOf("? "),
  );
  if (stop >= 20) return slice.slice(0, stop + 1).trim();
  return `${slice.trim()}…`;
}

/** Local is the default. Cloud is only kept when the person is signed in. */
export function readVoiceRoute(): VoiceRoute {
  try {
    return localStorage.getItem(KEY) === "cloud" ? "cloud" : "local";
  } catch {
    return "local";
  }
}

export function writeVoiceRoute(route: VoiceRoute): void {
  try {
    localStorage.setItem(KEY, route);
  } catch {
    /* ignore */
  }
  void voicePttSetRoute(route).catch(() => {});
}

/** The route for this listen or reply. A signed-out cloud choice falls back to this computer. */
export async function activeVoiceRoute(): Promise<VoiceRoute> {
  if (readVoiceRoute() !== "cloud") return "local";
  try {
    const [account, ready] = await Promise.all([
      teamupsAccountStatus(),
      voiceCloudReady(),
    ]);
    if (account?.signed_in && ready) return "cloud";
  } catch {
    /* stay local */
  }
  return "local";
}
