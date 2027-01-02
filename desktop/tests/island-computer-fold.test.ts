/**
 * Run from desktop/: node --import tsx tests/island-computer-fold.test.ts
 */
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { parseHTML } from "linkedom";
import { islandComputerCanCollapse, islandComputerCollapsed } from "../src/island/computer-chrome";
import { mergeConsecutiveComputerSteps } from "../src/island/computer-step-merge";

const base = {
  armed: false,
  listening: false,
  liveActive: false,
  liveDropped: false,
  phase: "idle",
  userExpanded: false,
  modesOpen: false,
  hasRecent: false,
};
const finished = { ...base, phase: "done", hasRecent: true };

// Pure idle is a fixed single row, even if an earlier panel was expanded.
assert.equal(islandComputerCollapsed(base), true);
assert.equal(islandComputerCollapsed({ ...base, userExpanded: true }), true);
assert.equal(islandComputerCanCollapse(base), false);
assert.equal(islandComputerCanCollapse({ ...base, userExpanded: true }), false);
assert.equal(islandComputerCanCollapse({ ...base, phase: "done" }), false);

// A finished run (done or error) with recent steps can expand and fold back.
for (const phase of ["done", "error"]) {
  const ended = { ...finished, phase };
  assert.equal(islandComputerCollapsed(ended), true, phase + " folds by default");
  assert.equal(islandComputerCanCollapse(ended), true, phase + " can expand/collapse");
  assert.equal(islandComputerCanCollapse({ ...ended, userExpanded: true }), true);
  assert.equal(islandComputerCollapsed({ ...ended, userExpanded: true }), false);
}

// The mode picker opens directly in either state.
assert.equal(islandComputerCollapsed({ ...base, modesOpen: true }), false);
assert.equal(islandComputerCollapsed({ ...finished, modesOpen: true }), false);

// States that need attention stay expanded.
assert.equal(islandComputerCollapsed({ ...base, armed: true, phase: "working" }), false);
assert.equal(islandComputerCollapsed({ ...base, listening: true }), false);
assert.equal(islandComputerCollapsed({ ...base, liveActive: true }), false);
assert.equal(islandComputerCollapsed({ ...base, liveDropped: true }), false);
for (const phase of ["paused", "thinking"]) {
  assert.equal(islandComputerCollapsed({ ...base, phase }), false);
  assert.equal(islandComputerCanCollapse({ ...base, phase }), false, phase + " offers no collapse");
  assert.equal(islandComputerCanCollapse({ ...finished, phase }), false, phase + " offers no collapse");
}
assert.equal(islandComputerCanCollapse({ ...finished, armed: true }), false);

// Step merging.
type Step = { id: number; label: string; status: "doing" | "done" | "error" };
const step = (id: number, label: string, status: Step["status"] = "done"): Step => ({ id, label, status });
const summary = (steps: Step[]) =>
  mergeConsecutiveComputerSteps(steps).map((item) => item.label + "/" + item.status + "/" + item.repeat);

assert.deepEqual(mergeConsecutiveComputerSteps([]), []);
assert.deepEqual(
  summary([step(1, "打开浏览器"), step(2, "查看打开的软件"), step(3, "点击")]),
  ["打开浏览器/done/1", "查看打开的软件/done/1", "点击/done/1"],
);
assert.deepEqual(
  summary([step(1, "随机任务"), step(2, "查看打开的软件"), step(3, "查看打开的软件"), step(4, "完成")]),
  ["随机任务/done/1", "查看打开的软件/done/2", "完成/done/1"],
);
assert.deepEqual(
  summary([step(1, "查看打开的软件"), step(2, "查看打开的软件"), step(3, "查看打开的软件")]),
  ["查看打开的软件/done/3"],
);
// Non-consecutive repeats stay separate.
assert.deepEqual(
  summary([step(1, "查看打开的软件"), step(2, "点击"), step(3, "查看打开的软件")]),
  ["查看打开的软件/done/1", "点击/done/1", "查看打开的软件/done/1"],
);
// Same label but different status does not merge.
assert.deepEqual(
  summary([step(1, "查看打开的软件", "done"), step(2, "查看打开的软件", "doing")]),
  ["查看打开的软件/done/1", "查看打开的软件/doing/1"],
);
assert.deepEqual(
  summary([step(1, "点击", "error"), step(2, "点击", "done")]),
  ["点击/error/1", "点击/done/1"],
);

// Input is not mutated.
const input = [step(1, "a"), step(2, "a")];
mergeConsecutiveComputerSteps(input);
assert.equal("repeat" in input[0], false);
assert.equal(input.length, 2);


// Integration: click the actual Island computer bar with mocked native commands.
async function checkCompactActions(): Promise<void> {
  const parsed = parseHTML(
    '<!doctype html><html><body><div id="outer"><div id="island-computer-bar" class="island-computer-bar"></div></div></body></html>',
  );
  const doc = parsed.document;
  const win = parsed.window;
  const storage = new Map<string, string>([["agent-doctor.locale", "zh"]]);
  const setGlobal = (key: string, value: unknown) =>
    Object.defineProperty(globalThis, key, { configurable: true, writable: true, value });

  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  const callbacks = new Map<number, (event: unknown) => void>();
  const listeners = new Map<string, (event: unknown) => void>();
  let nextId = 1;
  let hasKey = true;
  let liveEnabled = false;
  const liveOff = {
  "active": false,
  "phase": "off",
  "region": "domestic",
  "adapter": "local-loopback",
  "aecActive": false,
  "muted": false,
  "micRms": 0,
  "elapsedSecs": 0,
  "billedSecs": 0,
  "endedIdle": false,
  "bargeCount": 0,
  "userTranscript": "",
  "assistantTranscript": "",
  "error": "",
  "task": {
    "state": "idle",
    "text": ""
  }
};
  const invoke = async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "plugin:event|listen":
        listeners.set(String(args.event), callbacks.get(Number(args.handler))!);
        return nextId++;
      case "computer_live_state":
        return { armed: false, mode: "background", phase: "idle", reason: null, startedAtMs: null, steps: [] };
      case "computer_set_mode":
        return { mode: args.mode, effective_mode: args.mode, env_override: false };
      case "computer_get_companion":
        return { mouseTakeover: true };
      case "voice_ptt_state":
        return { phase: "idle", text: "", error: "" };
      case "live_duplex_state":
        return liveOff;
      case "live_duplex_key_status":
        return { doubao: hasKey, qwen: false, gemini: false, openai: false };
      case "live_duplex_get_prefs":
        return { enabled: liveEnabled, region: "domestic", aecEnabled: true, idleTimeoutSecs: 20 };
      default:
        return null;
    }
  };

  setGlobal("document", doc);
  setGlobal("window", win);
  setGlobal("localStorage", {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value),
    removeItem: (key: string) => storage.delete(key),
  });
  setGlobal("navigator", { language: "zh-CN", platform: "MacIntel" });
  Object.assign(win, {
    setTimeout: () => 1,
    clearTimeout: () => {},
    setInterval: () => 1,
    clearInterval: () => {},
    requestAnimationFrame: () => 1,
    __TAURI_INTERNALS__: {
      invoke,
      transformCallback: (callback: (event: unknown) => void) => {
        const id = nextId++;
        callbacks.set(id, callback);
        return id;
      },
    },
  });

  const flush = () => new Promise<void>((resolve) => setImmediate(resolve));
  const { bindIslandComputerBar, refreshIslandComputerBar } = await import("../src/island/computer-bar.ts");
  const { t } = await import("../src/i18n.ts");
  bindIslandComputerBar();
  await flush();
  await flush();

  const bar = doc.querySelector<HTMLElement>("#island-computer-bar")!;
  const settle = async () => {
    refreshIslandComputerBar();
    for (let i = 0; i < 8; i++) await flush();
  };
  const outer = doc.querySelector<HTMLElement>("#outer")!;
  let outerClicks = 0;
  outer.addEventListener("click", () => { outerClicks++; });

  const element = (selector: string, root: ParentNode = bar): HTMLButtonElement => {
    const found = root.querySelector<HTMLButtonElement>(selector);
    assert.ok(found, "missing " + selector);
    return found;
  };
  const count = (cmd: string) => calls.filter((call) => call.cmd === cmd).length;
  const click = async (selector: string) => {
    const target = element(selector);
    assert.equal(Boolean(target.disabled), false, selector + " is enabled");
    target.dispatchEvent(new win.Event("click", { bubbles: true, cancelable: true }));
    await flush();
  };
  const send = async (event: string, payload: unknown) => {
    const listener = listeners.get(event);
    assert.ok(listener, "missing listener " + event);
    listener({ event, payload, id: 1 });
    await flush();
  };
  const assertCompact = (duplex = true) => {
    assert.equal(bar.hidden, false);
    assert.equal(bar.classList.contains("is-folded"), true);
    assert.equal(bar.children.length, 1);
    const row = element(".island-computer-compact");
    assert.equal(row.children.length, 2);
    assert.equal(row.querySelector("button button"), null, "buttons are not nested");
    for (const selector of [
      ".island-computer-mode-chip",
      ".island-computer-voice-mic",
      ".island-computer-gear",
    ]) {
      assert.equal(row.querySelectorAll(selector).length, 1, selector);
    }
    const left = element(".island-computer-compact-main", row);
    if (bar.dataset.phase === "done") {
      assert.equal(left.tagName, "BUTTON");
      assert.equal(left.getAttribute("aria-expanded"), "false");
      assert.equal(row.querySelectorAll(".island-computer-compact-chevron").length, 1);
    } else {
      assert.equal(left.tagName, "DIV");
      assert.equal(left.hasAttribute("aria-expanded"), false);
      assert.equal(left.hasAttribute("role"), false);
      assert.equal(left.hasAttribute("tabindex"), false);
      assert.equal(bar.querySelector(".island-computer-compact-chevron"), null);
      assert.equal(bar.querySelector(".island-computer-collapse"), null);
    }
    assert.equal(row.querySelectorAll(".island-duplex-btn").length, duplex ? 1 : 0, "duplex button follows live talk");
  };
  const collapse = async () => {
    if (bar.dataset.phase === "done") {
      assert.equal(element(".island-computer-collapse").getAttribute("aria-expanded"), "true");
      await click(".island-computer-collapse");
    } else {
      assert.equal(bar.querySelector(".island-computer-collapse"), null);
    }
    assertCompact();
  };
  const finish = async () => {
    await send("computer-control-armed", { armed: true, phase: "working" });
    for (const id of [1, 2]) {
      await send("computer-step", {
        id, tool: "look", label: "查看打开的软件", status: "done", phase: "working", atMs: id,
      });
    }
    await send("computer-control-armed", { armed: false, phase: "done" });
    assertCompact();
  };

  assert.equal(bar.hidden, true, "idle island hides computer control until it is needed");

  // Live talk can appear on its own once it is on and keyed.
  liveEnabled = true;
  await settle();
  assert.equal(bar.hidden, false);
  const liveRow = element(".island-computer-compact");
  assert.equal(liveRow.querySelector(".island-computer-title")?.textContent, t("island.liveDuplexStart"));
  assert.equal(liveRow.querySelector(".island-duplex-btn") !== null, true);
  assert.equal(liveRow.querySelector(".island-computer-mode-chip"), null);
  assert.equal(liveRow.querySelector(".island-computer-gear"), null);
  assert.equal(liveRow.querySelector(".island-computer-compact-chevron"), null);
  assert.equal(element(".island-computer-compact-main").tagName, "DIV");
  assert.equal(liveRow.querySelector(".island-computer-compact-status"), null);

  storage.set("agent-doctor-computer-use", "on");
  await settle();
  assertCompact();

  for (const state of ["idle", "done"]) {
    if (state === "done") await finish();
    assertCompact();
    outerClicks = 0;

    // Compare compact controls with the same controls in the expanded panel.
    const selectors = [
      ".island-computer-mode-chip",
      ".island-computer-voice-mic",
      ".island-duplex-btn",
      ".island-computer-gear",
    ];
    const attributes = () => selectors.map((selector) => {
      const btn = element(selector);
      return [btn.title, btn.getAttribute("aria-label"), btn.getAttribute("aria-pressed"), Boolean(btn.disabled)];
    });
    const compactAttributes = attributes();
    const beforeLeftClick = bar.innerHTML;
    await click(".island-computer-compact-main");
    if (state === "done") {
      assert.equal(bar.classList.contains("is-folded"), false);
      assert.deepEqual(attributes(), compactAttributes);
      element(".island-computer-now");
      assert.equal(element(".island-computer-step-text").textContent, "查看打开的软件");
      assert.equal(element(".island-computer-step-repeat").textContent, "×2");
      await collapse();
    } else {
      assert.equal(bar.innerHTML, beforeLeftClick, "clicking the idle label does nothing");
      assertCompact();
    }
    outerClicks = 0;

    // Mode chip opens the picker directly; choosing a mode folds back.
    await click(".island-computer-mode-chip");
    assert.equal(bar.querySelectorAll(".island-computer-mode-btn").length, 4);
    assert.equal(element(".island-computer-mode-chip").getAttribute("aria-expanded"), "true");
    await click(".island-computer-mode-chip");
    assertCompact();

    const settingsBefore = count("plugin:event|emit");
    await click(".island-computer-gear");
    assert.equal(count("plugin:event|emit"), settingsBefore + 1);
    assert.equal(
      calls.filter((call) => call.cmd === "plugin:event|emit").at(-1)?.args.event,
      "island-open-computer-settings",
    );
    assertCompact();

    // One click starts voice; the native listening event opens the live view.
    const voiceBefore = count("voice_ptt_toggle");
    await click(".island-computer-voice-mic");
    assert.equal(count("voice_ptt_toggle"), voiceBefore + 1);
    await send("voice-ptt-state", { phase: "listening", text: "", error: "" });
    assert.equal(bar.classList.contains("is-folded"), false);
    assert.equal(element(".island-computer-voice").dataset.phase, "listening");
    await send("voice-ptt-state", { phase: "idle", text: "", error: "" });
    await collapse();

    // One click starts a live duplex call and shows the active view.
    const duplexBefore = count("live_duplex_start");
    await click(".island-duplex-btn");
    assert.equal(count("live_duplex_start"), duplexBefore + 1);
    await send("live-duplex-state", { ...liveOff, active: true, phase: "listening" });
    assert.equal(bar.classList.contains("is-folded"), false);
    element(".island-live-duplex");
    await send("live-duplex-state", liveOff);
    assertCompact();

    assert.equal(outerClicks, 0, "direct actions do not bubble to the outer island");
  }

  // Dismissing the finished steps returns to the fixed idle row.
  await click(".island-computer-compact-main");
  await click(".island-computer-dismiss");
  assert.equal(bar.dataset.phase, "idle");
  assertCompact();

  // Selecting another mode saves it and returns to the compact row.
  await click(".island-computer-mode-chip");
  const guide = Array.from(bar.querySelectorAll<HTMLButtonElement>(".island-computer-mode-btn"))
    .find((btn) => btn.textContent === t("chat.computerModeGuide"));
  assert.ok(guide);
  guide.dispatchEvent(new win.Event("click", { bubbles: true, cancelable: true }));
  await flush();
  assert.equal(calls.filter((call) => call.cmd === "computer_set_mode").at(-1)?.args.mode, "guide");
  assertCompact();
  assert.equal(element(".island-computer-mode-chip").textContent, t("chat.computerModeGuide"));

  // Without a saved key, the live-talk button stays off the strip.
  hasKey = false;
  await settle();
  assertCompact(false);
  assert.equal(bar.querySelector(".island-duplex-btn"), null);

  // A just-finished computer task stays visible even if computer use is turned off.
  await send("computer-control-armed", { armed: true, phase: "working" });
  await send("computer-control-armed", { armed: false, phase: "done" });
  storage.delete("agent-doctor-computer-use");
  hasKey = true;
  await settle();
  assert.equal(bar.hidden, false);
  assert.equal(element(".island-computer-title").textContent, t("island.computerTitle"));
  assert.equal(bar.querySelector(".island-computer-mode-chip") !== null, true);

  const css = readFileSync(new URL("../src/styles/island/computer.css", import.meta.url), "utf8");
  assert.match(css, /\.island-computer-compact\s*\{[^}]*flex-wrap:\s*nowrap/);
  assert.match(css, /\.island-computer-compact-main\s*\{[^}]*height:\s*28px/);
}

await checkCompactActions();
console.log("island computer fold + step merge ok");
