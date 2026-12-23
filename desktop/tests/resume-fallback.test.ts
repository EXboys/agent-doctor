/**
 * Run from desktop/: node --import tsx tests/resume-fallback.test.ts
 */

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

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
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  writable: true,
  value: { language: "zh" },
});

async function main() {
  const { buildPromptWithHistory, buildResumeFallback } = await import("../src/chat/context.ts");
  const session = {
    id: "s1",
    title: "t",
    runtime: "codex" as const,
    createdAt: 1,
    updatedAt: 1,
    runtimeThreadId: "thr_1",
    messages: [
      { id: "m1", role: "user" as const, content: "上一句", createdAt: 1 },
      { id: "m2", role: "assistant" as const, content: "上一答", createdAt: 2 },
      { id: "m3", role: "user" as const, content: "这一句", createdAt: 3 },
    ],
  };

  const prompt = buildPromptWithHistory("这一句", [], session);
  assert(!prompt.includes("Conversation so far"), "resume prompt stays this turn");
  assert(!prompt.includes("上一句"), "resume prompt does not repeat the last question");

  const fallback = buildResumeFallback(session);
  assert(Boolean(fallback?.includes("上一句")), "fallback keeps the last question");
  assert(Boolean(fallback?.includes("上一答")), "fallback keeps the last answer");
  assert(!fallback?.includes("这一句"), "fallback leaves out the turn being sent");

  console.log("resume-fallback ok");
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
