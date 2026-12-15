/**
 * The home's agent tiles: the built-in doctor is an agent, so a machine with
 * a single CLI still gets the doctor tile. A fresh Windows box with only
 * Claude Code used to lose it, and the built-in agent became unreachable.
 * Run from desktop/: node --import tsx tests/agent-tiles.test.ts
 */

import assert from "node:assert/strict";

const { planAgentTiles, agentTileShouldSwitchChat, HOME_AGENT_VISIBLE, DOCTOR_RUNTIME_ID } =
  await import("../src/agent-tiles");

// Solo machine: one CLI installed.
const solo = planAgentTiles(["claude-code"], "claude-code", false);
assert.equal(solo.doctor, true, "a solo machine still shows the doctor tile");
assert.equal(solo.visibleCount, 1, "the one installed CLI is painted");
assert.equal(solo.overflow, false, "one CLI never overflows");

// Nothing installed: the empty state owns the layout, still no CLI tiles.
const empty = planAgentTiles([], "claude-code", false);
assert.equal(empty.doctor, true, "the doctor tile survives an empty machine");
assert.equal(empty.visibleCount, 0, "no CLI tiles without a CLI");
assert.equal(empty.overflow, false, "nothing to overflow");

// Two CLIs: both painted, no overflow.
const pair = planAgentTiles(["claude-code", "codex"], "claude-code", false);
assert.equal(pair.doctor, true, "the doctor tile comes first");
assert.equal(pair.visibleCount, 2, "both CLIs are painted");
assert.equal(pair.overflow, false, "two CLIs fit");

// A full home: the doctor takes the first slot, the rest overflow.
const many = Array.from({ length: HOME_AGENT_VISIBLE + 1 }, (_, i) => `rt-${i}`);
const last = many[many.length - 1]!;
const packed = planAgentTiles(many, many[0]!, false);
assert.equal(packed.overflow, true, "more CLIs than tiles overflow");
assert.equal(packed.visibleCount, HOME_AGENT_VISIBLE - 1, "the doctor takes one tile");
assert.equal(packed.hiddenCount, many.length - (HOME_AGENT_VISIBLE - 1), "the rest hide behind more");
assert.equal(packed.expandForSelection, false, "a visible selection does not expand the list");

// Selecting an agent past the window expands the list to reveal it.
const hidden = planAgentTiles(many, last, false);
assert.equal(hidden.expandForSelection, true, "a hidden selection expands the list");
assert.equal(hidden.visibleCount, many.length, "the expanded list shows every CLI");

// Collapsing explicitly while a deep agent is selected still collapses and keeps that agent visible.
const collapsedDeep = planAgentTiles(many, last, false, true);
assert.equal(collapsedDeep.expandForSelection, false, "user collapse overrides auto-expand");
assert.equal(collapsedDeep.visibleCount, HOME_AGENT_VISIBLE - 1, "collapsed count matches budget");
assert.ok(collapsedDeep.visibleIds.includes(last), "selected deep agent stays visible when collapsed");
assert.ok(collapsedDeep.hiddenCount > 0, "remaining tiles hide behind show-more");

// The user opened the overflow list themselves.
const opened = planAgentTiles(many, many[0]!, true);
assert.equal(opened.visibleCount, many.length, "the opened list shows every CLI");
assert.equal(opened.hiddenCount, 0, "an opened list hides nothing");
assert.equal(opened.expandForSelection, false, "opening the list is not a selection change");

// The doctor is never a CLI tile, so its own selection keeps the list packed.
const doctorSelected = planAgentTiles(many, DOCTOR_RUNTIME_ID, false);
assert.equal(doctorSelected.expandForSelection, false, "the doctor is not a hidden CLI");
assert.equal(doctorSelected.visibleCount, HOME_AGENT_VISIBLE - 1, "the list stays packed");

// The home tile can look selected while the chat is still on another agent.
assert.equal(
  agentTileShouldSwitchChat("openclaw", "openclaw", "claude-code"),
  true,
  "a selected tile still switches a chat that is on another agent",
);
assert.equal(
  agentTileShouldSwitchChat("claude-code", "openclaw", "claude-code"),
  true,
  "picking a different tile switches the chat",
);
assert.equal(
  agentTileShouldSwitchChat("openclaw", "openclaw", "openclaw"),
  false,
  "tile and chat already on the same agent is a no-op",
);
assert.equal(
  agentTileShouldSwitchChat("openclaw", "openclaw", null),
  true,
  "an unknown open chat still follows the tile",
);

console.log("agent tiles ok");
