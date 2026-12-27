/**
 * Run from desktop/: node --import tsx tests/chat-log-cap.test.ts
 *
 * A run log is capped on disk. The failure usually sits at the end, so the
 * saved copy has to keep that ending.
 */
const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
  writable: true,
  value: {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => {
      storage.set(key, value);
    },
    removeItem: (key: string) => {
      storage.delete(key);
    },
  },
});

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error(msg);
  console.log(`ok - ${msg}`);
}

const { chatStoreForDisk } = await import("../src/chat/store");

const head = `HEAD-MARKER ${"startup chatter ".repeat(2_000)}`;
const tail = "HTTP 402 insufficient_quota";
const log = `${head}${tail}`;
assert(log.length > 16_000, "the sample log is longer than the disk cap");

const store = {
  activeId: "a",
  sessions: [
    {
      id: "a",
      title: "",
      runtime: "openclaw" as const,
      createdAt: 1,
      updatedAt: 1,
      runtimeThreadId: null,
      workspaceName: null,
      autoApprove: false,
      messages: [
        { id: "u", role: "user" as const, content: "你好", at: 1 },
        { id: "log", role: "meta" as const, content: log, at: 2, log: true },
        { id: "tool", role: "tool" as const, content: log, at: 3, step: { output: log } },
      ],
    },
  ],
};

const capped = chatStoreForDisk(store as never);
const messages = capped.sessions[0]!.messages;
const savedLog = messages[1]!.content;
assert(savedLog.startsWith("…\n"), "a long log keeps its ending");
assert(savedLog.endsWith(tail), "the failure at the end of the log is still there");
assert(!savedLog.includes("HEAD-MARKER"), "the startup chatter at the head is the part that is cut");
assert(messages[2]!.content.startsWith("HEAD-MARKER"), "tool output still keeps its beginning");
assert(messages[2]!.content.endsWith("\n…"), "tool output is still cut at the end");
assert(messages[2]!.step?.output?.endsWith("\n…"), "tool step output is still cut at the end");

console.log("chat log cap ok");
