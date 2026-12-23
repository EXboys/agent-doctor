/**
 * Run from desktop/: node --import tsx tests/chat-store-lazy.test.ts
 *
 * Opening Ask lists headers first. An unloaded chat must not rewrite its body.
 */
import type { ChatMessage, ChatSession, SessionStore } from "../src/chat/types";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  writable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
    removeItem: (key: string) => storage.delete(key),
  },
});
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  writable: true,
  value: { language: "zh" },
});
Object.defineProperty(globalThis, "document", {
  configurable: true,
  writable: true,
  value: { documentElement: { lang: "zh" } },
});

const { mergeChatStores } = await import("../src/chat/store.ts");
const { diffChatWrite, memoryFromStore } = await import("../src/chat/store-patch.ts");

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
  console.log(`ok - ${msg}`);
}

const message = (id: string, content: string, at: number): ChatMessage => ({
  id,
  role: "user",
  content,
  at,
});

const session = (id: string, extra: Partial<ChatSession> = {}): ChatSession => ({
  id,
  title: id,
  runtime: "claude-code",
  createdAt: 1,
  updatedAt: 2,
  messages: [],
  ...extra,
});

const disk: SessionStore = {
  activeId: "a",
  sessions: [
    session("a", { bodyLoaded: false, messageCount: 2, messages: [] }),
    session("b", { bodyLoaded: false, messageCount: 1, messages: [], title: "乙" }),
  ],
};
const local: SessionStore = {
  activeId: "a",
  sessions: [
    session("a", {
      bodyLoaded: true,
      messageCount: 2,
      messages: [message("m1", "浏览器里的尾巴", 1)],
    }),
  ],
};

const merged = mergeChatStores(disk, local);
const opened = merged?.sessions.find((item) => item.id === "a");
assert(opened?.bodyLoaded === false, "a listed chat stays unloaded after merging the browser copy");
assert((opened?.messageCount ?? 0) === 2, "the list still knows how many lines are on disk");

const memory = memoryFromStore(disk);
opened!.title = "甲改名";
const patch = diffChatWrite(merged!, memory).patch;
const header = patch?.sessions.find((item) => item.id === "a");
assert(header?.headerOnly === true, "renaming an unloaded chat only writes the header");
assert((header?.messages.length ?? -1) === 0, "the unloaded body is not sent back as empty");
