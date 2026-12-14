/**
 * Pick the phone conversation the user actually looks at, so a pending
 * proactive plan can land where they can reply.
 *
 * Schedule threads (`sched-*`) stay out of this pick: those replies already
 * go back to the schedule job, and beginners usually open the everyday chat
 * with this computer.
 */

export type PhoneChatHint = {
  channelKey?: string | null;
  updatedAt?: number;
};

/** Site chat id: empty string means the one shared Feishu conversation. */
export function siteChatId(channelKey: string): string {
  const bare = channelKey.trim().replace(/^phone:/, "");
  if (!bare || bare === "feishu" || bare === "default") return "";
  return bare;
}

export function isEverydayPhoneChat(channelKey: string | null | undefined): boolean {
  const raw = channelKey?.trim() ?? "";
  if (!raw) return false;
  const bare = raw.replace(/^phone:/, "");
  if (!bare || bare.startsWith("sched-") || bare === "local-daily-plan") return false;
  return raw.startsWith("phone:") || raw === "feishu" || raw === "default";
}

/**
 * Most recently updated everyday phone chat. Falls back to the shared Feishu
 * chat (`""`) when this computer has no everyday phone conversation yet.
 */
export function resolveUserPhoneChat(sessions: readonly PhoneChatHint[]): string {
  let best: { chat: string; at: number } | null = null;
  for (const session of sessions) {
    if (!isEverydayPhoneChat(session.channelKey)) continue;
    const at = session.updatedAt ?? 0;
    const chat = siteChatId(session.channelKey ?? "");
    if (!best || at > best.at) best = { chat, at };
  }
  return best?.chat ?? "";
}
