/**
 * Run from desktop/: node --import tsx tests/session-drafts.test.ts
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

const {
  appendSessionDraftAttachments,
  clearSessionDraft,
  readSessionDraft,
  writeSessionDraft,
} = await import("../src/chat/session-drafts");

writeSessionDraft("a", {
  text: "还没发",
  attachments: [{ id: "f1", path: "/tmp/a.txt", name: "a.txt", kind: "file" }],
  mentions: [],
});
writeSessionDraft("b", { text: "乙", attachments: [], mentions: [] });

assert(readSessionDraft("a").text === "还没发", "each chat keeps its own draft");
assert(readSessionDraft("b").text === "乙", "the other chat keeps a different draft");

appendSessionDraftAttachments("a", [
  { id: "f2", path: "/tmp/late.txt", name: "late.txt", kind: "file" },
]);
assert(readSessionDraft("a").attachments.length === 2, "a file chosen after leaving still lands on that chat");
assert(readSessionDraft("b").attachments.length === 0, "the open chat does not receive the other chat's file");

clearSessionDraft("a");
assert(readSessionDraft("a").text === "", "sending clears that chat's draft");
assert(readSessionDraft("b").text === "乙", "clearing one draft leaves the other");
