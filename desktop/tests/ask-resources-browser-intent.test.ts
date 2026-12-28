/**
 * Run from desktop/: node_modules/.bin/tsx tests/ask-resources-browser-intent.test.ts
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
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  writable: true,
  value: { language: "zh" },
});

function assert(cond: boolean, msg: string) {
  if (!cond) throw new Error(msg);
}

async function main() {
  const { ensureBrowserMention } = await import("../src/ask-resources");
  const browserMention = { kind: "mcp" as const, id: "browser", label: "browser" };

  storage.set("agent-doctor-browser-tools", "off");
  const stripped = ensureBrowserMention([browserMention], "打开百度", []);
  assert(stripped.length === 0, "switch off strips a browser mention");

  storage.set("agent-doctor-browser-tools", "on");
  const kept = ensureBrowserMention([], "你好", []);
  assert(kept.length === 0, "switch on does not invent a browser mention from keywords");
  const selected = ensureBrowserMention([browserMention], "你好", []);
  assert(selected.length === 1 && selected[0]?.id === "browser", "switch on keeps a chosen browser mention");

  console.log("ask-resources-browser-intent ok");
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
