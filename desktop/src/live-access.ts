import type { LiveKeyStatus, LiveRegion } from "./ipc/voice";

type LiveKeys = Pick<LiveKeyStatus, "doubao" | "qwen" | "gemini" | "openai" | "official">;

/** The selected line can start a real talk. */
export function liveLineReady(region: LiveRegion | string, keys: LiveKeys): boolean {
  if (region === "official") return Boolean(keys.official);
  if (region === "overseas") return Boolean(keys.gemini || keys.openai);
  return Boolean(keys.doubao || keys.qwen);
}

/** The live tab stays available when any line can talk. */
export function liveAnyReady(keys: LiveKeys): boolean {
  return Boolean(keys.official || keys.doubao || keys.qwen || keys.gemini || keys.openai);
}
