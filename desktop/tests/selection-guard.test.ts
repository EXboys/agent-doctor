import assert from "node:assert/strict";

type FakeNode = { id: string; contains(n: unknown): boolean; isConnected: boolean };
const bubble: FakeNode = { id: "bubble", contains: (n) => (n as FakeNode)?.id === "inside" || n === bubble, isConnected: true };
const inside = { id: "inside", contains: () => false, isConnected: true };
const outside = { id: "outside", contains: () => false, isConnected: true };

let selection: unknown = null;
const { createSelectionPaintGate, selectionIntersects } = await import("../src/chat/selection-guard.ts");

const sel = (collapsed: boolean, start: unknown, end: unknown = start) => ({
  isCollapsed: collapsed,
  rangeCount: 1,
  getRangeAt: () => ({ startContainer: start as Node, endContainer: end as Node }),
});

assert.equal(selectionIntersects(bubble as unknown as Node, null), false);
assert.equal(selectionIntersects(bubble as unknown as Node, sel(true, inside)), false, "a caret is not a selection");
assert.equal(selectionIntersects(bubble as unknown as Node, sel(false, inside)), true);
assert.equal(selectionIntersects(bubble as unknown as Node, sel(false, outside, inside)), true, "a selection ending inside counts");
assert.equal(selectionIntersects(bubble as unknown as Node, sel(false, outside)), false);

const gate = createSelectionPaintGate({ getSelection: () => selection as never, retryMs: 20, listen: false });
let paints = 0;
const flush = () => {
  paints += 1;
};

selection = sel(false, inside);
assert.equal(gate.allow(bubble as unknown as Node, flush), false, "a selection inside the bubble defers the repaint");
assert.equal(gate.deferred(), true);
assert.equal(paints, 0);

// Retry ticks while the selection is held keep deferring.
await new Promise((r) => setTimeout(r, 60));
assert.equal(paints, 0, "the deferred repaint waits while the reader keeps the selection");
assert.equal(gate.deferred(), true);

selection = sel(true, inside);
gate.recheck();
assert.equal(paints, 1, "clearing the selection flushes the deferred repaint");
assert.equal(gate.deferred(), false);

// Retry timer flushes on its own once the selection is gone.
selection = sel(false, inside);
gate.allow(bubble as unknown as Node, flush);
selection = null;
await new Promise((r) => setTimeout(r, 60));
assert.equal(paints, 2, "the retry tick flushes once the selection is gone");

// No selection: repaint runs now.
assert.equal(gate.allow(bubble as unknown as Node, flush), true);

// Selection elsewhere does not block this bubble.
selection = sel(false, outside);
assert.equal(gate.allow(bubble as unknown as Node, flush), true);

console.log("selection guard ok");
