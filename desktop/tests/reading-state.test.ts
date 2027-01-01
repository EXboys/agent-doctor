import assert from "node:assert/strict";

const storage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  configurable: true,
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

const { anchorToPersist, createReadingState } = await import("../src/chat/reading-state.ts");
const { loadReadingAnchor, saveReadingAnchor } = await import("../src/chat/reading-position.ts");

const saved = { messageId: "m40", offset: 24, pin: false };

// following -> restoring -> reading
const state = createReadingState();
assert.equal(state.mode(), "following");
assert.equal(state.allowsAutoPin(), true, "a fresh chat follows the newest line");

assert.equal(state.begin("s1", saved), "restoring");
assert.equal(state.allowsAutoPin(), false, "restoring never auto-pins to the bottom");
assert.equal(state.isRestoring("s1"), true);
assert.equal(state.isRestoring("s2"), false, "a restore belongs to the session it was saved for");

// A miss (anchor row not mounted yet) keeps restoring.
state.notePlaced(false);
assert.equal(state.mode(), "restoring");
assert.deepEqual(state.pending(), { sessionId: "s1", anchor: saved });

// Layout noise that looks pinned does not end the restore.
state.notePin(true);
assert.equal(state.mode(), "restoring");

state.notePlaced(true);
assert.equal(state.snapshot().placed, true);
assert.equal(state.mode(), "restoring", "placing the anchor once does not end the restore early");

assert.equal(state.settle(), "reading");
assert.equal(state.mode(), "reading");
assert.equal(state.pending(), null);
assert.equal(state.allowsAutoPin(), false, "after a restore the reader stays where they were reading");

// A restore whose anchor never matched still does not fall back to following.
state.begin("s1", saved);
state.notePlaced(false);
state.settle();
assert.equal(state.mode(), "reading");
assert.equal(state.allowsAutoPin(), false);

// Pinned or missing anchors follow the bottom.
assert.equal(state.begin("s1", { messageId: "", offset: 0, pin: true }), "following");
assert.equal(state.begin("s1", null), "following");

// The reader takes over.
state.begin("s1", saved);
state.userMoved(false);
assert.equal(state.mode(), "reading");
assert.equal(state.pending(), null, "a reader scroll cancels the pending restore");
state.begin("s1", saved);
state.userMoved(true);
assert.equal(state.mode(), "following");
state.begin("s1", saved);
state.followBottom();
assert.equal(state.mode(), "following", "sending or jumping to the bottom cancels the restore");

state.notePin(false);
assert.equal(state.mode(), "reading");
state.notePin(true);
assert.equal(state.mode(), "following");

// Persistence keeps the pending anchor while restoring.
const log = {
  dataset: { pin: "1" },
  scrollTop: 0,
  scrollHeight: 100,
  clientHeight: 100,
  getBoundingClientRect: () => ({ top: 0 }),
  querySelectorAll: () => [],
} as unknown as HTMLElement;
state.begin("s1", saved);
assert.deepEqual(anchorToPersist(log, "s1", state), saved, "a transient pinned layout does not overwrite the saved place");
saveReadingAnchor("s1", anchorToPersist(log, "s1", state)!);
assert.deepEqual(loadReadingAnchor("s1"), saved);
state.settle();
assert.deepEqual(anchorToPersist(log, "s1", state), { messageId: "", offset: 0, pin: true }, "once settled the live place is captured");

console.log("reading state ok");
