/** One Feishu conversation stays one desktop chat. Missing id shares one chat. */
export function channelKeyOf(chat: string | undefined | null): string {
  const key = chat?.trim() ?? "";
  return key || "feishu";
}

const DESK_PREFIX = "desk:";

/**
 * The phone points at one of this computer's own chats with `desk:<sessionId>`.
 * Returns that session id, or "" when the key is not such a pointer.
 */
export function deskChatIdOf(chat: string | undefined | null): string {
  const key = chat?.trim() ?? "";
  if (!key.startsWith(DESK_PREFIX)) return "";
  return key.slice(DESK_PREFIX.length).trim();
}

/** The chat a channel key names, or null when no chat answers to it. */
export function findChannelSession<T extends ChannelSessionRef>(
  sessions: T[],
  chat: string | undefined | null,
): T | null {
  const deskId = deskChatIdOf(chat);
  if (deskId) return sessions.find((session) => session.id === deskId) ?? null;
  const key = channelKeyOf(chat);
  return sessions.find((session) => session.channelKey === key) ?? null;
}

export function channelSessionTitle(text: string): string {
  const line = text.trim().split("\n")[0] ?? "";
  if (line.length <= 28) return line;
  return `${line.slice(0, 28)}…`;
}

export type ChannelSessionRef = {
  id: string;
  channelKey?: string | null;
};

/** Find the chat for this Feishu conversation, or place a new one at the front. */
export function placeChannelSession<T extends ChannelSessionRef>(
  sessions: T[],
  chat: string | undefined | null,
  create: () => T,
): { sessions: T[]; session: T; created: boolean } {
  const key = channelKeyOf(chat);
  const existing = sessions.find((session) => session.channelKey === key);
  if (existing) return { sessions, session: existing, created: false };
  const session = create();
  session.channelKey = key;
  return { sessions: [session, ...sessions], session, created: true };
}

/**
 * Where a channel key writes. A `desk:<id>` key is the phone naming one of this
 * computer's own chats: answer in that chat and never open another for it. Any
 * other key follows the one-conversation-one-chat rule of placeChannelSession.
 *
 * `byId` is true whenever the key was a `desk:` pointer. The caller then
 * leaves the chat's project alone: a local chat already knows its project, and
 * a chat opened here for a pointer whose chat was deleted must not be re-pinned
 * to a project the phone chose for some other conversation.
 */
export function placeChannelChat<T extends ChannelSessionRef>(
  sessions: T[],
  chat: string | undefined | null,
  create: () => T,
): { sessions: T[]; session: T; created: boolean; byId: boolean } {
  const deskId = deskChatIdOf(chat);
  if (deskId) {
    const own = sessions.find((session) => session.id === deskId);
    if (own) return { sessions, session: own, created: false, byId: true };
    // The chat is gone on this computer. The sentence still deserves an answer,
    // so it opens one under the same key and later sentences land there too.
    return { ...placeChannelSession(sessions, chat, create), byId: true };
  }
  return { ...placeChannelSession(sessions, chat, create), byId: false };
}
