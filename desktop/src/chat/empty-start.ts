import type { ChatSession } from "./types";

/** True once the user or assistant has said anything in this session. */
export function sessionHasChatContent(session: ChatSession): boolean {
  if (session.messages.some((m) => m.role === "user" || m.role === "assistant")) return true;
  return (session.messageCount ?? 0) > 0;
}

export function clearEmptyChatStart(log: HTMLElement): void {
  log.querySelectorAll(".chat-start").forEach((el) => el.remove());
}
