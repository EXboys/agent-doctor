import { t } from "./i18n";
import type { LiveRegion, LiveSnapshot } from "./ipc";

/**
 * What a minute of voice costs, without screen frames. Checked 2026-12-28:
 * docs.volcengine.com/docs/doubao-voice/billing-instructions
 * ai.google.dev/gemini-api/docs/pricing (thinking tokens are extra)
 */
const PER_MINUTE: Record<LiveRegion, number> = { official: 0, domestic: 0.2, overseas: 0.09 };

const ERROR_COPY = {
  doubao_key_rejected: "live.errDoubaoKey",
  doubao_busy: "live.errDoubaoBusy",
  doubao_network: "live.errDoubaoNetwork",
  doubao_unavailable: "live.errDoubaoService",
  gemini_key_rejected: "chat.liveDuplexErrKey",
  gemini_region_blocked: "chat.liveDuplexErrRegion",
  gemini_quota: "chat.liveDuplexErrQuota",
  gemini_network: "chat.liveDuplexErrNetwork",
  gemini_unavailable: "chat.liveDuplexErrService",
  gemini_ended: "chat.liveDuplexErrEnded",
  mic_lost: "live.errMicLost",
  mic_denied: "chat.liveDuplexStartFailedMic",
  mic_start_failed: "live.errMicStart",
  live_disabled: "live.errOfficialDisabled",
  live_busy: "live.errOfficialBusy",
  live_exhausted: "live.errOfficialExhausted",
  live_unavailable: "live.errOfficialUnavailable",
  live_network: "live.errOfficialNetwork",
  live_overseas: "live.errOfficialOverseas",
  live_unauthorized: "live.errOfficialUnauthorized",
} as const;

/** Why the call stopped, in one plain sentence. */
export function liveErrorText(error: string): string {
  const known = ERROR_COPY[error as keyof typeof ERROR_COPY];
  return t(known ?? "live.errMicStart");
}

export function liveElapsed(secs: number): string {
  return `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
}

/** Empty for a microphone test, which costs nothing. */
export function liveCost(state: Pick<LiveSnapshot, "region" | "billedSecs">): string {
  if (!state.billedSecs || state.region === "official") return "";
  const amount = (state.billedSecs / 60) * PER_MINUTE[state.region];
  const text = Math.max(amount, 0.01).toFixed(2);
  return t(state.region === "overseas" ? "live.costUsd" : "live.costCny", { amount: text });
}

/** How the last call went. Empty when there was none. */
export function liveLastCall(state: LiveSnapshot): string {
  const cost = liveCost(state);
  if (state.active || !cost) return "";
  const summary = t("live.lastCall", { elapsed: liveElapsed(state.elapsedSecs), cost });
  return state.endedIdle ? `${t("live.endedIdle")}${summary}` : summary;
}
