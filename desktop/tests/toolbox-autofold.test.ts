/**
 * Run from desktop/: node --import tsx tests/toolbox-autofold.test.ts
 */
import assert from "node:assert/strict";
import { parseHTML } from "linkedom";
import { setTimeout as nodeTimeout, clearTimeout as nodeClearTimeout } from "node:timers";
import { bindToolboxAutofold } from "../src/dock/toolbox-autofold";

const { document, window } = parseHTML('<!doctype html><html><body><nav id="main-tabs"><button id="tab">Tabs</button></nav><section id="panel" hidden><div id="personal-form-view" hidden><input id="key" type="password"><button id="save">Save</button></div><div id="video-form-view" hidden></div><div id="subscription-login" hidden></div><div id="subscription-detail" hidden></div><details id="remote-bootstrap-host"><summary>Add</summary><input></details></section><div id="fields"></div></body></html>');
let focused = true;
let clock = 1000;
let active: Element = document.body;
const sent: boolean[] = [];
const setGlobal = (key: string, value: unknown) =>
  Object.defineProperty(globalThis, key, { configurable: true, writable: true, value });
setGlobal("document", document);
setGlobal("window", window);
Object.defineProperty(document, "activeElement", { configurable: true, get: () => active });
Object.defineProperty(document, "hasFocus", { configurable: true, value: () => focused });

const nativeCalls: ((value: unknown) => void)[] = [];
const nativeInvoke = () => new Promise((resolve) => nativeCalls.push(resolve));
Object.assign(window, {
  setTimeout: (fn: () => void, ms?: number) => nodeTimeout(fn, ms),
  clearTimeout: (id: ReturnType<typeof setTimeout>) => nodeClearTimeout(id),
  getComputedStyle: (el: HTMLElement) => ({
    display: el.getAttribute("data-display") ?? "",
    visibility: "",
  }),
  __TAURI_INTERNALS__: { invoke: nativeInvoke },
});
Object.defineProperty(window.HTMLElement.prototype, "hidden", {
  configurable: true,
  get(this: Element) { return this.hasAttribute("hidden"); },
  set(this: Element, value: boolean) {
    if (value) this.setAttribute("hidden", "");
    else this.removeAttribute("hidden");
  },
});

const wait = () => new Promise<void>((resolve) => setTimeout(resolve, 50));
async function expect(held: boolean, message: string): Promise<void> {
  await wait();
  assert.equal(sent[sent.length - 1], held, message);
}
const $ = (selector: string): HTMLElement => {
  const el = document.querySelector<HTMLElement>(selector);
  assert.ok(el, selector);
  return el;
};
function fire(target: EventTarget, type: string, relatedTarget?: EventTarget): void {
  const event = new window.Event(type, { bubbles: target !== window, cancelable: true });
  Object.defineProperty(event, "relatedTarget", { value: relatedTarget ?? null });
  target.dispatchEvent(event);
}
function focus(el: HTMLElement): void {
  active = el;
  fire(el, "focusin");
}
function click(selector: string): void {
  const el = $(selector);
  const previous = active;
  fire(el, "pointerdown");
  if (previous !== document.body && previous !== el) {
    active = document.body;
    fire(previous, "focusout");
  }
}
function leaveWindow(inputAlsoBlurs: boolean): void {
  if (inputAlsoBlurs && active !== document.body) {
    const previous = active;
    active = document.body;
    fire(previous, "focusout");
  }
  focused = false;
  fire(window, "blur");
}
function returnWindow(el?: HTMLElement): void {
  focused = true;
  if (el) active = el;
  fire(window, "focus");
}

const dispose = bindToolboxAutofold(
  window as unknown as Window,
  async (held) => { sent.push(held); },
  () => clock,
);
await expect(false, "initial page has no hold");

const fields = $("#fields");
fields.innerHTML = '<input id="text" type="text"><input id="pass" type="password"><input id="url" type="url"><input id="search" type="search"><input id="email" type="email"><input id="number" type="number"><input id="default"><textarea id="area"></textarea><select id="select"></select><div id="rich" contenteditable="true"><span id="rich-child">x</span></div><input id="check" type="checkbox"><label id="label" for="text">Label</label>';

for (const id of ["text", "pass", "url", "search", "email", "number", "default", "area", "select", "rich-child"]) {
  focus($("#" + id));
  await expect(true, id + " holds while focused");
  click("#tab");
  await expect(false, "clicking non-editable UI releases " + id);
}
focus($("#check"));
await expect(false, "checkbox does not hold");

focus($("#pass"));
leaveWindow(true);
await expect(true, "input blur immediately followed by window blur keeps hold");
clock += 5000;
fields.append(document.createElement("span"));
await expect(true, "hold remains while copying a key");
returnWindow($("#pass"));
await expect(true, "returning to input keeps hold");
leaveWindow(false);
await expect(true, "window blur with retained active input keeps hold");
returnWindow($("#pass"));
click("#tab");
leaveWindow(false);
await expect(false, "switching away after leaving input does not hold");
returnWindow();

focus($("#text"));
focused = false;
active = document.body;
fire($("#text"), "focusout");
await wait();
clock += 100;
fire(window, "blur");
await expect(true, "window blur retains recent editable focus");
returnWindow($("#text"));
click("#tab");
await expect(false, "released");
click("#label");
await expect(true, "clicking an input label holds");
click("#tab");
await expect(false, "released again");

focus($("#text"));
active = $("#tab");
fire($("#text"), "focusout", $("#tab"));
fire($("#tab"), "focusin");
await expect(false, "tabbing to a button releases hold");
active = document.body;

$("#panel").hidden = false;
for (const id of ["personal-form-view", "video-form-view", "subscription-login", "subscription-detail"]) {
  const form = $("#" + id);
  form.hidden = false;
  await expect(true, id + " open");
  click("#" + id);
  await expect(true, id + " stays held after clicking inside it");
  form.hidden = true;
  await expect(false, id + " closed");
}
$("#personal-form-view").hidden = false;
await expect(true, "provider form reopened");
$("#panel").hidden = true;
await expect(false, "switching away from provider panel releases hold");

$("#panel").hidden = false;
$("#personal-form-view").hidden = true;
const details = $("#remote-bootstrap-host");
details.setAttribute("open", "");
fire(details, "toggle");
await expect(true, "remote form expanded");
details.removeAttribute("open");
fire(details, "toggle");
await expect(false, "remote form collapsed");
$("#panel").hidden = true;

for (const markup of [
  "<dialog open></dialog>",
  '<div role="dialog"></div>',
  '<div role="alertdialog"></div>',
  '<div aria-modal="true"></div>',
  '<div class="modal"></div>',
  '<div class="modal-backdrop"></div>',
]) {
  const wrapper = document.createElement("div");
  wrapper.innerHTML = markup;
  document.body.append(wrapper);
  const modal = wrapper.firstElementChild as HTMLElement;
  await expect(true, markup + " visible");
  modal.hidden = true;
  await expect(false, markup + " hidden");
  modal.hidden = false;
  modal.setAttribute("data-display", "none");
  modal.setAttribute("style", "display:none");
  await expect(false, markup + " display none");
  modal.removeAttribute("data-display");
  modal.removeAttribute("style");
  await expect(true, markup + " shown again");
  wrapper.remove();
  await expect(false, markup + " removed");
}

focus($("#text"));
await expect(true, "dynamic field focused");
fields.remove();
active = document.body;
await expect(false, "removing focused field releases hold");

const internals = (window as unknown as {
  __TAURI_INTERNALS__: { invoke: (command: string) => Promise<unknown> };
}).__TAURI_INTERNALS__;
const picker = internals.invoke("plugin:dialog|open");
await expect(true, "native file picker holds");
nativeCalls.shift()!(null);
await picker;
await expect(false, "native file picker completion releases hold");

const before = sent.length;
document.body.append(document.createElement("div"));
await wait();
assert.equal(sent.length, before, "unchanged hold is not resent");

dispose();
assert.equal(internals.invoke, nativeInvoke, "cleanup restores native invoke");
console.log("toolbox autofold tests passed");
