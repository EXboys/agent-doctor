import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { createPositionSender } from "../src/dock/drag-coalesce";

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

const tick = () => new Promise<void>((r) => setTimeout(r, 0));

describe("dock drag position coalescing", () => {
  it("sends only the newest position once per frame", async () => {
    const frames: Array<() => void> = [];
    const sent: Array<[number, number]> = [];
    const sender = createPositionSender(
      async (x, y) => {
        sent.push([x, y]);
      },
      (cb) => frames.push(cb),
    );
    sender.push(1, 1);
    sender.push(2, 2);
    sender.push(3, 3);
    assert.equal(frames.length, 1);
    assert.deepEqual(sent, []);
    frames.shift()!();
    await tick();
    assert.deepEqual(sent, [[3, 3]]);
  });

  it("keeps one update in flight and lets newer coordinates replace pending ones", async () => {
    const frames: Array<() => void> = [];
    const sent: Array<[number, number]> = [];
    const gates: Array<ReturnType<typeof deferred>> = [];
    const sender = createPositionSender(
      (x, y) => {
        sent.push([x, y]);
        const gate = deferred();
        gates.push(gate);
        return gate.promise;
      },
      (cb) => frames.push(cb),
    );
    sender.push(1, 0);
    frames.shift()!();
    await tick();
    assert.deepEqual(sent, [[1, 0]]);

    sender.push(2, 0);
    sender.push(3, 0);
    sender.push(4, 0);
    assert.equal(frames.length, 0, "no frame scheduled while an update is in flight");
    gates[0].resolve();
    await tick();
    assert.equal(frames.length, 1);
    frames.shift()!();
    await tick();
    assert.deepEqual(sent, [
      [1, 0],
      [4, 0],
    ]);
    gates[1].resolve();
    await tick();
    assert.equal(frames.length, 0);
  });

  it("settle drops unsent positions and waits for the in-flight update", async () => {
    const frames: Array<() => void> = [];
    const sent: Array<[number, number]> = [];
    const gate = deferred();
    const sender = createPositionSender(
      (x, y) => {
        sent.push([x, y]);
        return gate.promise;
      },
      (cb) => frames.push(cb),
    );
    sender.push(1, 0);
    frames.shift()!();
    sender.push(2, 0);
    await tick();

    let settled = false;
    const done = sender.settle().then(() => {
      settled = true;
    });
    await tick();
    assert.equal(settled, false);
    gate.resolve();
    await done;
    assert.equal(settled, true);
    assert.deepEqual(sent, [[1, 0]]);

    sender.push(9, 9);
    for (const frame of frames.splice(0)) frame();
    await tick();
    assert.deepEqual(sent, [[1, 0]], "positions pushed after settle are ignored");
  });

  it("a failed send does not stall later positions", async () => {
    const frames: Array<() => void> = [];
    const sent: Array<[number, number]> = [];
    let fail = true;
    const sender = createPositionSender(
      async (x, y) => {
        sent.push([x, y]);
        if (fail) {
          fail = false;
          throw new Error("ipc failed");
        }
      },
      (cb) => frames.push(cb),
    );
    sender.push(1, 0);
    frames.shift()!();
    await tick();
    sender.push(2, 0);
    frames.shift()!();
    await tick();
    assert.deepEqual(sent, [
      [1, 0],
      [2, 0],
    ]);
  });
});
