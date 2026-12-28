/**
 * Run from desktop/: node --import tsx tests/computer-takeover.test.ts
 */
import assert from "node:assert/strict";
import { parseHTML } from "linkedom";

const { document, window } = parseHTML(`<!doctype html>
<html>
  <body>
    <div class="chat-settings-row" data-settings-item="computer_takeover">
      <div class="chat-settings-copy">
        <strong id="chat-settings-computer-takeover-title">动一下鼠标就停下</strong>
        <span id="chat-settings-computer-takeover-hint" data-i18n="chat.computerTakeoverHint"></span>
      </div>
      <input id="chat-settings-computer-takeover" type="checkbox" checked />
    </div>
  </body>
</html>`);
(globalThis as { document: Document }).document = document;
(globalThis as { window: Window }).window = window;
const storage = new Map<string, string>([["agent-doctor.locale", "zh"]]);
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
  value: { language: "zh-CN" },
});

const { computerTakeoverApplies, paintComputerTakeoverRow } = await import(
  "../src/chat/computer-takeover.ts"
);

assert.equal(computerTakeoverApplies("drive"), true);
assert.equal(computerTakeoverApplies("background"), false);
assert.equal(computerTakeoverApplies("guide"), false);
assert.equal(computerTakeoverApplies("dry-run"), false);

const title = document.querySelector<HTMLElement>("#chat-settings-computer-takeover-title");
const hint = document.querySelector<HTMLElement>("#chat-settings-computer-takeover-hint");
const toggle = document.querySelector<HTMLInputElement>("#chat-settings-computer-takeover");
assert.ok(title && hint && toggle);

paintComputerTakeoverRow("drive", true, document);
assert.equal(title.hidden, false);
assert.equal(toggle.hidden, false);
assert.equal(toggle.disabled, false);
assert.equal(toggle.checked, true);
assert.match(hint.textContent ?? "", /一动鼠标或按键就会停下/);

paintComputerTakeoverRow("background", true, document);
assert.equal(title.hidden, true);
assert.equal(toggle.hidden, true);
assert.equal(toggle.disabled, true);
assert.equal(toggle.checked, true, "saved takeover choice stays on while the switch is hidden");
assert.equal(hint.textContent, "这时动鼠标不会停下，连按两次 Esc 仍可停下。");
assert.equal(hint.dataset.i18n, "chat.computerTakeoverIdleHint");

paintComputerTakeoverRow("guide", false, document);
assert.equal(toggle.hidden, true);
assert.equal(toggle.checked, false, "saved off choice is kept for the next Normal switch");
assert.equal(hint.textContent, "这时动鼠标不会停下，连按两次 Esc 仍可停下。");

paintComputerTakeoverRow("drive", false, document);
assert.equal(title.hidden, false);
assert.equal(toggle.hidden, false);
assert.equal(toggle.disabled, false);
assert.equal(toggle.checked, false);
assert.match(hint.textContent ?? "", /一动鼠标或按键就会停下/);

console.log("computer takeover linkage ok");
