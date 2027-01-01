import assert from "node:assert/strict";
import { parseHTML } from "linkedom";

const { document, window } = parseHTML("<!doctype html><html><body></body></html>");
(globalThis as { document: Document }).document = document;
(globalThis as { window: Window }).window = window;

const {
  bindUserFoldMemory,
  decideLiveGroup,
  rememberUserFold,
  syncLiveGroupFold,
  userFoldOf,
} = await import("../src/chat/activity-fold.ts");

// Hysteresis: fold above 8, unfold only below 5, hold in between.
assert.deepEqual(decideLiveGroup({ rows: 9, open: true }), { open: false, showSummary: true });
assert.equal(decideLiveGroup({ rows: 6, open: true }).open, true, "6 rows stays open");
assert.equal(decideLiveGroup({ rows: 6, open: false }).open, false, "a folded group at 6 rows stays folded");
assert.equal(decideLiveGroup({ rows: 8, open: false }).open, false);
assert.equal(decideLiveGroup({ rows: 5, open: false }).open, false, "5 rows does not unfold yet");
assert.equal(decideLiveGroup({ rows: 4, open: false }).open, true, "below 5 rows unfolds");

// Manual choices win in both directions.
assert.equal(decideLiveGroup({ rows: 4, open: false, user: "collapsed" }).open, false, "manual collapse survives few rows");
assert.equal(decideLiveGroup({ rows: 6, open: false, user: "collapsed" }).open, false);
assert.equal(decideLiveGroup({ rows: 20, open: true, user: "expanded" }).open, true, "manual expand survives many rows");
assert.equal(decideLiveGroup({ rows: 4, open: false, user: "collapsed" }).showSummary, true, "a collapsed group keeps its summary");

function makeGroup(): HTMLDetailsElement {
  const group = document.createElement("details") as unknown as HTMLDetailsElement;
  group.className = "chat-tool-group is-live";
  group.open = true;
  group.innerHTML = '<summary hidden></summary><div class="chat-tool-list"><details class="chat-tool-row"><summary class="chat-tool-row-summary">x</summary></details></div>';
  document.body.appendChild(group);
  bindUserFoldMemory(group);
  return group;
}

function clickSummary(group: HTMLDetailsElement): void {
  const summary = group.querySelector(":scope > summary")!;
  summary.dispatchEvent(new window.Event("click", { bubbles: true }));
  group.open = !group.open; // default action
}

// Manual collapse at 6 rows stays collapsed across later stream ticks.
const g = makeGroup();
const summary = g.querySelector<HTMLElement>(":scope > summary")!;
syncLiveGroupFold(g, summary, 6, "6");
assert.equal(summary.hidden, false, "the summary is reachable at 6 rows so the reader can collapse");
clickSummary(g);
assert.equal(g.open, false);
assert.equal(userFoldOf(g), "collapsed");
for (const rows of [6, 7, 5, 4, 3]) {
  syncLiveGroupFold(g, summary, rows, String(rows));
  assert.equal(g.open, false, "manual collapse is not overridden at " + rows + " rows");
}
clickSummary(g);
assert.equal(userFoldOf(g), "expanded");
syncLiveGroupFold(g, summary, 12, "12");
assert.equal(g.open, true, "manual expand is not overridden by auto-fold");

// Clicking a row summary is not a group fold choice.
const h = makeGroup();
h.querySelector(".chat-tool-row-summary")!.dispatchEvent(new window.Event("click", { bubbles: true }));
assert.equal(userFoldOf(h), undefined);

// Streaming flap: rows oscillating 8/9 without a choice.
const k = makeGroup();
const ks = k.querySelector<HTMLElement>(":scope > summary")!;
const states: boolean[] = [];
for (const rows of [8, 9, 8, 9, 8]) {
  syncLiveGroupFold(k, ks, rows, String(rows));
  states.push(k.open);
}
assert.deepEqual(states, [true, false, false, false, false], "no flapping around the fold threshold");

rememberUserFold(k, "expanded");
console.log("activity fold ok");
