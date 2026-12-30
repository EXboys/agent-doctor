import { READ_MESSAGES, islandHooks, islandState } from "./state";
import type { IslandFeedRow } from "./state";
import { STORAGE_KEY } from "../chat/types";
import type { ChatSession, SessionStore } from "../chat/types";
import { applyOpenChatId, parseStoreRaw } from "../chat/store";
import { islandProjectLabel, sessionWorkspaceName } from "../chat/session-workspace";
import { listWorkspaces, loadChatStore } from "../ipc";
import { buildIslandRows } from "./track";

export function activeChatStore(): SessionStore | null {
  if (islandState.cachedStore) return applyOpenChatId(islandState.cachedStore);
  const raw = localStorage.getItem(STORAGE_KEY);
  if (!raw) return null;
  const parsed = parseStoreRaw(raw);
  return parsed ? applyOpenChatId(parsed) : null;
}

export function sessionProjectLabel(session: ChatSession): string | undefined {
  const wsName = sessionWorkspaceName(session, islandState.cachedWorkspaceDoc);
  if (!wsName) return undefined;
  const label = islandProjectLabel(wsName, islandState.cachedWorkspaceDoc).trim();
  return label || undefined;
}

export function projectForSessionId(id: string): string | undefined {
  const store = activeChatStore();
  const session = store?.sessions.find((item) => item.id === id);
  return session ? sessionProjectLabel(session) : undefined;
}

export function refreshLocalBacking(force = false): void {
  if (islandState.backingRefreshInFlight) return;
  const now = Date.now();
  if (!force && now - islandState.lastBackingRefreshAt < 1500) return;
  islandState.backingRefreshInFlight = true;
  islandState.lastBackingRefreshAt = now;
  void Promise.allSettled([loadChatStore(), listWorkspaces()])
    .then(([storeRes, wsRes]) => {
      let changed = false;
      if (storeRes.status === "fulfilled" && typeof storeRes.value === "string" && storeRes.value) {
        if (storeRes.value !== islandState.cachedStoreRaw) {
          const parsed = parseStoreRaw(storeRes.value);
          if (parsed) {
            islandState.cachedStoreRaw = storeRes.value;
            islandState.cachedStore = parsed;
            changed = true;
          }
        }
      }
      if (wsRes.status === "fulfilled" && wsRes.value) {
        const stamp = JSON.stringify(wsRes.value);
        if (stamp !== islandState.cachedWorkspaceStamp) {
          islandState.cachedWorkspaceStamp = stamp;
          islandState.cachedWorkspaceDoc = wsRes.value;
          changed = true;
        }
      }
      if (changed && islandState.lastView) {
        islandState.feedSig = "";
        islandHooks.render(islandState.lastView);
      }
    })
    .finally(() => {
      islandState.backingRefreshInFlight = false;
    });
}

export function makeProjectPill(project: string | undefined): HTMLSpanElement | null {
  const text = project?.trim();
  if (!text) return null;
  const pill = document.createElement("span");
  pill.className = "island-project";
  pill.textContent = text;
  pill.title = text;
  return pill;
}

export function rowsFromChat(): IslandFeedRow[] {
  const store = activeChatStore();
  if (!store) return [];
  return buildIslandRows(
    store.sessions.map((session) => ({
      id: session.id,
      runtime: session.runtime,
      title: session.title,
      updatedAt: session.updatedAt,
      messages: session.messages ?? [],
      plan: session.plan?.items,
      project: sessionProjectLabel(session),
    })),
    store.activeId,
  );
}

export function messagesFor(id: string): { role: string; content: string }[] {
  const store = activeChatStore();
  const session = store?.sessions.find((item) => item.id === id);
  if (!session) return [];
  return (session.messages ?? [])
    .filter((m) => (m.role === "user" || m.role === "assistant") && m.content.trim())
    .slice(-READ_MESSAGES)
    .map((m) => ({ role: m.role, content: m.content.trim() }));
}

/** The latest thing you said, and the latest reply after it. Live snapshot fields win over disk. */
export function latestExchange(row: IslandFeedRow): { you: string; reply: string } {
  const you = row.sent.trim();
  const reply = row.spoken.trim();
  if (you || reply) return { you, reply };
  const messages = messagesFor(row.id);
  let fallbackYou = "";
  let fallbackReply = "";
  for (const message of messages) {
    if (message.role === "user") {
      fallbackYou = message.content.trim();
      fallbackReply = "";
    } else {
      fallbackReply = message.content.trim();
    }
  }
  return { you: fallbackYou, reply: fallbackReply };
}

export function conversationTurns(row: IslandFeedRow): { role: "user" | "assistant"; content: string }[] {
  if (row.turns && row.turns.length > 0) return row.turns;
  const fromStore = messagesFor(row.id).filter(
    (m): m is { role: "user" | "assistant"; content: string } =>
      m.role === "user" || m.role === "assistant",
  );
  if (fromStore.length > 0) return fromStore;
  const out: { role: "user" | "assistant"; content: string }[] = [];
  if (row.sent.trim()) out.push({ role: "user", content: row.sent.trim() });
  if (row.spoken.trim()) out.push({ role: "assistant", content: row.spoken.trim() });
  return out;
}
