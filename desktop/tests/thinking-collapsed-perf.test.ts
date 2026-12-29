import assert from "node:assert/strict";
import { parseHTML } from "linkedom";

const mem = new Map<string, string>();
(globalThis as unknown as { localStorage: Storage }).localStorage = {
  getItem: (k: string) => mem.get(k) ?? null,
  setItem: (k: string, v: string) => {
    mem.set(k, String(v));
  },
  removeItem: (k: string) => {
    mem.delete(k);
  },
  clear: () => mem.clear(),
  key: (i: number) => [...mem.keys()][i] ?? null,
  get length() {
    return mem.size;
  },
};

const { document, window } = parseHTML("<!doctype html><html><body><div id='log'></div></body></html>");
(globalThis as unknown as { document: Document }).document = document;
const rafQueue: FrameRequestCallback[] = [];
(window as unknown as { requestAnimationFrame: (cb: FrameRequestCallback) => number }).requestAnimationFrame = (cb) => {
  rafQueue.push(cb);
  return rafQueue.length;
};
(window as unknown as { cancelAnimationFrame: () => void }).cancelAnimationFrame = () => {};
(globalThis as unknown as { window: Window }).window = window as unknown as Window;
(globalThis as unknown as { CSS: { escape: (s: string) => string } }).CSS = {
  escape: (s: string) => s,
};

const { createThinkingController } = await import("../src/chat/thinking");

const logEl = document.getElementById("log") as HTMLElement;
let stored = "";

const ctrl = createThinkingController({
  logEl,
  isViewingRunningSession: () => true,
  beforeBlock: () => {},
  endReply: () => {},
  persistMessage: () => ({ id: "think-1", role: "thinking", content: "", at: Date.now() }),
  updateMessage: (_id, content) => {
    stored = content;
  },
});

// 1. Frame 1 mounts collapsed block; Frame 2 updates inline snippet WITHOUT touching hidden body text
ctrl.append("第一步：检查配置文件");
assert.equal(rafQueue.length, 1);
rafQueue.shift()!(16);

const block = logEl.querySelector<HTMLDetailsElement>(".chat-thinking");
assert.ok(block, "thinking block should be mounted");
assert.equal(block.open, false);
const snippet = block.querySelector<HTMLElement>(".chat-thinking-snippet");
const body = block.querySelector<HTMLElement>(".chat-thinking-body");
const bodyAfterFirstFrame = body?.textContent ?? "";

ctrl.append("\n第二步：核对路由表");
assert.equal(rafQueue.length, 1);
rafQueue.shift()!(32);

assert.ok(snippet?.textContent?.includes("核对路由表"), "inline snippet must update while collapsed");
assert.equal(body?.textContent, bodyAfterFirstFrame, "collapsed live block should not rewrite hidden body every frame");
assert.ok(stored.includes("核对路由表"), "message store still holds full text");

// 2. Sealing writes the full thinking text so expanding later shows everything
ctrl.seal();
assert.equal(body?.textContent, "第一步：检查配置文件\n第二步：核对路由表");

console.log("thinking-collapsed-perf: ok");
