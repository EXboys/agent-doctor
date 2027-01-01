/**
 * Run from desktop/: node --import tsx tests/file-links-retry.test.ts
 */
import assert from "node:assert/strict";
import { parseHTML } from "linkedom";
import type { ChatMessage } from "../src/chat/types.ts";

const { document, window } = parseHTML("<!doctype html><html><body></body></html>");
const timers = new Map<number, () => void>();
let nextTimer = 0;
const root = "/tmp/ad-file-links-test";
const existing = new Set<string>(["existing.md"]);
const calls: string[] = [];
let held: Promise<void> | null = null;

function define(name: string, value: unknown): void {
  Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
}
define("document", document);
define("window", {
  setTimeout(fn: () => void) {
    const id = ++nextTimer;
    timers.set(id, fn);
    return id;
  },
  clearTimeout(id: number) {
    timers.delete(id);
  },
  dispatchEvent: window.dispatchEvent.bind(window),
  __TAURI_INTERNALS__: {
    invoke: async (cmd: string, args: { root: string; query: string }) => {
      assert.equal(cmd, "find_workspace_path_command");
      calls.push(args.query);
      // Capture the filesystem state at the time the lookup starts.
      const match = existing.has(args.query)
        ? { relativePath: args.query, isDir: false, external: false }
        : null;
      if (held) await held;
      return match;
    },
  },
});

let now = 10_000;
Date.now = () => now;

const {
  findTurnToolStep,
  linkFileMentions,
  retryTurnFileLinks,
  setFileLinkRoot,
  shouldRetryFileLinks,
} = await import("../src/chat/file-links.ts");
setFileLinkRoot(() => root);

async function settle(): Promise<void> {
  for (let i = 0; i < 10; i += 1) {
    const pending = [...timers.values()];
    timers.clear();
    for (const fn of pending) fn();
    await new Promise<void>((resolve) => setImmediate(resolve));
  }
}

const log = document.createElement("div");
document.body.appendChild(log);
function bubble(id: string, html: string): HTMLElement {
  const el = document.createElement("div");
  el.className = "chat-bubble assistant chat-md";
  el.dataset.messageId = id;
  el.innerHTML = html;
  log.appendChild(el);
  return el as unknown as HTMLElement;
}
function message(id: string, role: ChatMessage["role"], extra: Partial<ChatMessage> = {}): ChatMessage {
  return { id, role, content: "", at: now, ...extra };
}
function code(el: HTMLElement, text: string): HTMLElement {
  const found = [...el.querySelectorAll<HTMLElement>("code")].find((c) => c.textContent === text);
  assert.ok(found, "missing code " + text);
  return found;
}
const linked = (el: HTMLElement, text = "report.md") => code(el, text).classList.contains("chat-file-link");
const count = (query: string) => calls.filter((c) => c === query).length;

const old = bubble("old", "<code>report.md</code>");
const first = bubble(
  "first",
  "<code>report.md</code><code>existing.md</code><code>console.log</code><pre><code>report.md</code></pre><a><code>linked.md</code></a>",
);
const second = bubble("second", "<code>report.md</code>");
const messages: ChatMessage[] = [
  message("u0", "user"),
  message("old", "assistant"),
  message("u1", "user"),
  message("first", "assistant"),
  message("t1", "tool", { step: { id: "write-1", kind: "write", status: "running" } }),
  message("steer", "user", { added: true }),
  message("second", "assistant"),
];

linkFileMentions(log as unknown as HTMLElement);
await settle();
assert.equal(linked(first), false);
assert.equal(linked(first, "existing.md"), true);
assert.equal(count("report.md"), 1);

existing.add("report.md");
now += 100;
linkFileMentions(first);
await settle();
assert.equal(linked(first), false, "ordinary scans still honor the recent miss cache");
assert.equal(count("report.md"), 1);

const previous = findTurnToolStep(messages, "write-1");
assert.equal(shouldRetryFileLinks(previous, { id: "write-1", status: "done" }), true);
assert.equal(shouldRetryFileLinks(previous, { id: "write-1", status: "running" }), false);
assert.equal(shouldRetryFileLinks(previous, { id: "write-1", status: "failed" }), false);
assert.equal(shouldRetryFileLinks({ ...previous!, status: "done" }, { id: "write-1", status: "done" }), false);
assert.equal(shouldRetryFileLinks({ id: "r", kind: "read", status: "running" }, { id: "r", status: "done" }), false);
assert.equal(findTurnToolStep([...messages, message("u2", "user")], "write-1"), undefined);

retryTurnFileLinks(log as unknown as HTMLElement, messages);
retryTurnFileLinks(log as unknown as HTMLElement, messages);
await settle();
assert.equal(linked(first), true);
assert.equal(linked(second), true);
assert.equal(code(first, "report.md").dataset.filePath, "report.md");
assert.equal(code(first, "report.md").getAttribute("role"), "link");
assert.equal(count("report.md"), 2, "repeated mentions and burst retries share one fresh lookup");
assert.equal(count("existing.md"), 1, "positive cache entries are preserved");
assert.equal(linked(old), false, "earlier turns are not rescanned");
assert.equal(first.querySelector("pre code")?.classList.contains("chat-file-link"), false);
assert.equal(count("linked.md"), 0);
assert.equal(count("console.log"), 0);

retryTurnFileLinks(log as unknown as HTMLElement, messages);
await settle();
assert.equal(count("report.md"), 2, "already linked elements are not checked again");

const direct = bubble("direct", "<code>direct.md</code>");
linkFileMentions(direct);
await settle();
existing.add("direct.md");
linkFileMentions(direct, true);
await settle();
assert.equal(linked(direct, "direct.md"), true);

// A lookup that started before the file existed must not hide the newly created file.
const race = bubble("race", "<code>race.md</code>");
let release!: () => void;
held = new Promise<void>((resolve) => {
  release = resolve;
});
linkFileMentions(race);
await settle();
assert.equal(count("race.md"), 1);
existing.add("race.md");
linkFileMentions(race, true);
held = null;
release();
await settle();
assert.equal(linked(race, "race.md"), true);
assert.equal(count("race.md"), 2);

console.log("file link retry ok");

